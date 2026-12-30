use agent_orchestrator::{github::*, harness::*, schemas::*, state::*};
use std::{collections::VecDeque, time::Duration};
use tokio::time::Instant;

#[derive(Default)]
struct MockGh {
    snapshots: VecDeque<Snapshot>,
    writes: Vec<Change>,
}
impl GitHub for MockGh {
    type Error = ();
    async fn snapshot(&mut self) -> Result<Snapshot, ()> {
        self.snapshots.pop_front().ok_or(())
    }
    async fn apply(&mut self, c: Change) -> Result<(), ()> {
        self.writes.push(c);
        Ok(())
    }
}
#[derive(Default)]
struct Reviews(VecDeque<Result<ReviewOutput, HarnessError>>);
impl Reviewer for Reviews {
    async fn review(&mut self, pr: u64) -> Result<ReviewOutput, HarnessError> {
        assert_eq!(pr, 2);
        self.0.pop_front().unwrap()
    }
}
#[derive(Default)]
struct Worker(Vec<Action>);
impl Implementer for Worker {
    async fn implement(&mut self, n: u64) -> Result<(), HarnessError> {
        self.0.push(Action::Implement(n));
        Ok(())
    }
    async fn revise(&mut self, n: u64) -> Result<(), HarnessError> {
        self.0.push(Action::Revise(n));
        Ok(())
    }
}
fn pr(number: u64, state: PrState, green: bool) -> PullRequest {
    PullRequest {
        number,
        state,
        green,
        round: 0,
    }
}
fn queue() -> Snapshot {
    use PrState::*;
    Snapshot {
        prs: vec![
            pr(3, NeedsRevision, false),
            pr(2, AwaitingReview, true),
            pr(1, Approved, true),
        ],
        issues: vec![(5, IssueState::InProgress), (4, IssueState::Ready)],
    }
}
fn approval() -> ReviewOutput {
    ReviewOutput {
        verdict: Verdict::Approve,
        blockers: vec![],
        nits: vec!["rename variable".into()],
    }
}
#[tokio::test]
async fn drains_eligible_work_in_priority_order() {
    let mut gh = MockGh::default();
    for count in (0..=3).rev() {
        let mut s = queue();
        s.prs.truncate(count);
        s.prs.insert(0, pr(6, PrState::Approved, false));
        s.prs.insert(0, pr(7, PrState::AwaitingReview, false));
        gh.snapshots.push_back(s);
    }
    let mut reviewer = Reviews([Ok(approval())].into());
    let mut worker = Worker::default();
    for _ in 0..4 {
        Policy::default()
            .tick(&mut gh, &mut reviewer, &mut worker)
            .await
            .unwrap();
    }
    assert!(matches!(
        gh.writes.as_slice(),
        [
            Change::Merge(1),
            Change::Review {
                pr: 2,
                next: PrState::Approved,
                ..
            },
            Change::PushRevision(3),
            Change::OpenPullRequest(4)
        ]
    ));
    assert_eq!(worker.0, [Action::Revise(3), Action::Implement(4)]);
}
fn review_queue(round: u32) -> Snapshot {
    let mut s = queue();
    s.prs.pop();
    s.prs[1].round = round;
    s
}
#[tokio::test(start_paused = true)]
async fn quota_preserves_state_then_rechecks_priority() {
    let mut gh = MockGh::default();
    gh.snapshots
        .extend([review_queue(1), queue(), Snapshot::default()]);
    let retry_after = Duration::from_secs(3600);
    let mut reviewer = Reviews([Err(HarnessError::QuotaExhausted { retry_after })].into());
    let start = Instant::now();
    let mut worker = Worker::default();
    let policy = Policy::default();
    policy
        .tick(&mut gh, &mut reviewer, &mut worker)
        .await
        .unwrap();
    assert_eq!(start.elapsed(), retry_after);
    assert!(gh.writes.is_empty());
    policy
        .tick(&mut gh, &mut reviewer, &mut worker)
        .await
        .unwrap();
    assert!(matches!(gh.writes.as_slice(), [Change::Merge(1)]));
    policy
        .tick(&mut gh, &mut reviewer, &mut worker)
        .await
        .unwrap();
    assert_eq!(start.elapsed(), retry_after + Duration::from_secs(60));
}
#[tokio::test]
async fn rejects_contradictions_and_caps_revisions() {
    let mut gh = MockGh::default();
    let mut reviewer = Reviews::default();
    for round in [3, 4] {
        gh.snapshots.push_back(review_queue(round));
        let mut r = approval();
        r.verdict = Verdict::Revise;
        reviewer.0.push_back(Ok(r));
        let mut r = approval();
        r.verdict = Verdict::Revise;
        r.blockers.push(ReviewBlocker {
            file: "lib.rs".into(),
            line: 1,
            comment: "broken".into(),
        });
        reviewer.0.push_back(Ok(r));
    }
    gh.snapshots.push_back(review_queue(0));
    for _ in 0..2 {
        reviewer
            .0
            .push_back(Err(HarnessError::InvalidOutput("bad JSON".into())));
    }
    for _ in 0..3 {
        Policy::default()
            .tick(&mut gh, &mut reviewer, &mut Worker::default())
            .await
            .unwrap();
    }
    assert!(matches!(
        gh.writes.as_slice(),
        [
            Change::Review {
                next: PrState::NeedsRevision,
                ..
            },
            Change::Review {
                next: PrState::NeedsHuman,
                ..
            },
            Change::Escalate(EscalationTarget::PullRequest(2))
        ]
    ));
}
#[test]
fn generated_contracts_match_rust() {
    for (file, schema) in [
        (
            include_str!("../schemas/review.schema.json"),
            schemars::schema_for!(ReviewOutput),
        ),
        (
            include_str!("../schemas/planner.schema.json"),
            schemars::schema_for!(PlannerOutput),
        ),
    ] {
        assert_eq!(file, serde_json::to_string_pretty(&schema).unwrap() + "\n");
    }
}

#[tokio::test(start_paused = true)]
async fn command_retries_are_bounded() {
    let mut gh = MockGh::default();
    gh.snapshots.push_back(review_queue(0));
    let mut reviewer = Reviews::default();
    for _ in 0..4 {
        reviewer.0.push_back(Err(HarnessError::CommandFailed {
            code: Some(1),
            stderr: "unavailable".into(),
        }));
    }
    let start = Instant::now();
    Policy::default()
        .tick(&mut gh, &mut reviewer, &mut Worker::default())
        .await
        .unwrap();
    assert_eq!(start.elapsed(), Duration::from_secs(7));
    assert!(reviewer.0.is_empty());
    assert!(matches!(
        gh.writes.as_slice(),
        [Change::Escalate(EscalationTarget::PullRequest(2))]
    ));
}

#[tokio::test]
async fn approval_with_blockers_retries_once_then_escalates() {
    let mut gh = MockGh::default();
    gh.snapshots.push_back(review_queue(0));
    let mut reviewer = Reviews::default();
    for _ in 0..2 {
        let mut output = approval();
        output.blockers.push(ReviewBlocker {
            file: "lib.rs".into(),
            line: 1,
            comment: "broken".into(),
        });
        reviewer.0.push_back(Ok(output));
    }
    Policy::default()
        .tick(&mut gh, &mut reviewer, &mut Worker::default())
        .await
        .unwrap();
    assert!(reviewer.0.is_empty());
    assert!(matches!(
        gh.writes.as_slice(),
        [Change::Escalate(EscalationTarget::PullRequest(2))]
    ));
}

struct FailingWorker;
impl Implementer for FailingWorker {
    async fn implement(&mut self, _: u64) -> Result<(), HarnessError> {
        Err(HarnessError::CommandFailed {
            code: Some(1),
            stderr: "failed".into(),
        })
    }

    async fn revise(&mut self, _: u64) -> Result<(), HarnessError> {
        Err(HarnessError::CommandFailed {
            code: Some(1),
            stderr: "failed".into(),
        })
    }
}

#[tokio::test]
async fn escalation_preserves_the_worker_target() {
    let mut gh = MockGh::default();
    gh.snapshots.extend([
        Snapshot {
            issues: vec![(7, IssueState::Ready)],
            ..Snapshot::default()
        },
        Snapshot {
            prs: vec![pr(7, PrState::NeedsRevision, true)],
            ..Snapshot::default()
        },
    ]);
    let policy = Policy {
        max_retries: 0,
        ..Policy::default()
    };
    for _ in 0..2 {
        policy
            .tick(&mut gh, &mut Reviews::default(), &mut FailingWorker)
            .await
            .unwrap();
    }
    assert!(matches!(
        gh.writes.as_slice(),
        [
            Change::Escalate(EscalationTarget::Issue(7)),
            Change::Escalate(EscalationTarget::PullRequest(7))
        ]
    ));
}
