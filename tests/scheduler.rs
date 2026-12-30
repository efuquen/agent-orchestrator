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
    async fn implement(&mut self, n: u64) -> Result<ImplementerOutput, HarnessError> {
        self.0.push(Action::Implement(n));
        Ok(done())
    }
    async fn revise(&mut self, n: u64) -> Result<ImplementerOutput, HarnessError> {
        self.0.push(Action::Revise(n));
        Ok(done())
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
fn done() -> ImplementerOutput {
    ImplementerOutput {
        schema_version: Version::V1,
        status: ImplementationStatus::Implemented,
        summary: "Patched".into(),
        verification: vec![Verification {
            command: "cargo test".into(),
            result: CheckResult::Pass,
        }],
        remaining_risks: vec![],
        blockers: vec![],
        requires_human_input: false,
    }
}
fn approval() -> ReviewOutput {
    ReviewOutput {
        schema_version: Version::V1,
        summary: "Looks good".into(),
        verdict: Verdict::Approve,
        blockers: vec![],
        nits: vec![Nit {
            comment: "rename variable".into(),
            file: None,
            line: None,
        }],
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
            Change::PushRevision(3, _),
            Change::OpenPullRequest(4, _)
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
            line: std::num::NonZeroU32::MIN,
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
        (
            include_str!("../schemas/implementer.schema.json"),
            schemars::schema_for!(ImplementerOutput),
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
            line: std::num::NonZeroU32::MIN,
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
    async fn implement(&mut self, _: u64) -> Result<ImplementerOutput, HarnessError> {
        Err(HarnessError::CommandFailed {
            code: Some(1),
            stderr: "failed".into(),
        })
    }

    async fn revise(&mut self, _: u64) -> Result<ImplementerOutput, HarnessError> {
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

struct Reports(VecDeque<ImplementerOutput>);
impl Implementer for Reports {
    async fn implement(&mut self, _: u64) -> Result<ImplementerOutput, HarnessError> {
        Ok(self.0.pop_front().unwrap())
    }
    async fn revise(&mut self, _: u64) -> Result<ImplementerOutput, HarnessError> {
        Ok(self.0.pop_front().unwrap())
    }
}

// @verifies OUTPUT-JSON-001/POST-02 integration
#[tokio::test]
async fn hold_unfinished_work_without_publication_and_retry_only_invalid_reports() {
    let mut gh = MockGh::default();
    let mut worker = Reports(VecDeque::new());
    gh.snapshots.push_back(Snapshot {
        prs: vec![pr(7, PrState::NeedsRevision, true)],
        ..Snapshot::default()
    });
    let mut blocked = done();
    blocked.status = ImplementationStatus::Blocked;
    blocked.requires_human_input = true;
    blocked.blockers.push("Choose a branch".into());
    worker.0.push_back(blocked);
    for id in [8, 9] {
        gh.snapshots.push_back(Snapshot {
            issues: vec![(id, IssueState::Ready)],
            ..Snapshot::default()
        });
    }
    let mut incomplete = done();
    incomplete.status = ImplementationStatus::Incomplete;
    incomplete.verification[0].result = CheckResult::Fail;
    worker.0.push_back(incomplete);
    for _ in 0..2 {
        let mut invalid = done();
        invalid.verification.clear();
        worker.0.push_back(invalid);
    }
    for _ in 0..3 {
        Policy::default()
            .tick(&mut gh, &mut Reviews::default(), &mut worker)
            .await
            .unwrap();
    }
    assert!(worker.0.is_empty());
    assert!(matches!(gh.writes.as_slice(),[
        Change::HoldWork(EscalationTarget::PullRequest(7),report),
        Change::HoldWork(EscalationTarget::Issue(8),partial),
        Change::Escalate(EscalationTarget::Issue(9))
    ] if report.blockers==["Choose a branch"] && report.verification[0].command=="cargo test" && partial.verification[0].result==CheckResult::Fail));
}

// @verifies OUTPUT-JSON-001/INV-01 integration
#[test]
fn planner_cannot_override_open_work() {
    let mut proposal = PlannerOutput {
        schema_version: Version::V1,
        milestone_complete: true,
        new_issues: vec![],
        human_question: None,
    };
    let mut snapshot = Snapshot::default();
    assert_eq!(snapshot.can_complete(&proposal), Ok(true));
    snapshot.issues.push((1, IssueState::NeedsHuman));
    assert_eq!(snapshot.can_complete(&proposal), Ok(false));
    snapshot.issues.clear();
    snapshot.prs.push(pr(2, PrState::Approved, true));
    assert_eq!(snapshot.can_complete(&proposal), Ok(false));
    snapshot.prs.clear();
    proposal.human_question = Some("Ship now?".into());
    assert!(snapshot.can_complete(&proposal).is_err());
    proposal.milestone_complete = false;
    assert_eq!(snapshot.can_complete(&proposal), Ok(false));
}
