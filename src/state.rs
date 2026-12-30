use crate::{
    github::{Change, EscalationTarget, GitHub},
    harness::{HarnessError, Implementer, Reviewer},
    schemas::Verdict,
};
use std::time::Duration;
use tokio::time::sleep;

#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize)]
pub enum PrState {
    #[serde(rename = "state:approved")]
    Approved,
    #[serde(rename = "state:awaiting-review")]
    AwaitingReview,
    #[serde(rename = "state:needs-revision")]
    NeedsRevision,
    #[serde(rename = "state:needs-human")]
    NeedsHuman,
}
#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize)]
pub enum IssueState {
    #[serde(rename = "state:ready")]
    Ready,
    #[serde(rename = "state:in-progress")]
    InProgress,
    #[serde(rename = "state:needs-human")]
    NeedsHuman,
}
#[derive(Clone)]
pub struct PullRequest {
    pub number: u64,
    pub state: PrState,
    pub green: bool,
    pub round: u32,
}
#[derive(Clone, Default)]
pub struct Snapshot {
    pub prs: Vec<PullRequest>,
    pub issues: Vec<(u64, IssueState)>,
}
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Action {
    Merge(u64),
    Review(u64, u32),
    Revise(u64),
    Implement(u64),
    Idle,
}

impl Snapshot {
    pub fn next_action(&self) -> Action {
        use PrState::*;
        for state in [Approved, AwaitingReview, NeedsRevision] {
            if let Some(p) = self
                .prs
                .iter()
                .find(|p| p.state == state && (p.green || state == NeedsRevision))
            {
                return match state {
                    Approved => Action::Merge(p.number),
                    AwaitingReview => Action::Review(p.number, p.round),
                    NeedsRevision => Action::Revise(p.number),
                    NeedsHuman => unreachable!(),
                };
            }
        }
        self.issues
            .iter()
            .find(|(_, s)| *s == IssueState::Ready)
            .map_or(Action::Idle, |(n, _)| Action::Implement(*n))
    }
}

pub struct Policy {
    pub max_rounds: u32,
    pub max_retries: u32,
    pub poll_interval: Duration,
}
impl Default for Policy {
    fn default() -> Self {
        Self {
            max_rounds: 4,
            max_retries: 3,
            poll_interval: Duration::from_secs(60),
        }
    }
}

impl Policy {
    // Each tick starts from GitHub again, including after a quota pause.
    pub async fn tick<G: GitHub>(
        &self,
        gh: &mut G,
        reviewer: &mut impl Reviewer,
        worker: &mut impl Implementer,
    ) -> Result<(), G::Error> {
        let action = gh.snapshot().await?.next_action();
        let target = match action {
            Action::Idle => {
                sleep(self.poll_interval).await;
                return Ok(());
            }
            Action::Merge(n) => return gh.apply(Change::Merge(n)).await,
            Action::Review(n, _) | Action::Revise(n) => EscalationTarget::PullRequest(n),
            Action::Implement(n) => EscalationTarget::Issue(n),
        };
        let mut invalid = false;
        let mut retries = 0;
        let change = loop {
            let result = match action {
                Action::Review(pr, round) => reviewer.review(pr).await.and_then(|output| {
                    let next = match (&output.verdict, output.blockers.is_empty()) {
                        (Verdict::Approve, true) => PrState::Approved,
                        (Verdict::Revise, false) if round < self.max_rounds => {
                            PrState::NeedsRevision
                        }
                        (Verdict::Revise, false) => PrState::NeedsHuman,
                        _ => {
                            return Err(HarnessError::InvalidOutput(
                                "verdict contradicts blockers".into(),
                            ));
                        }
                    };
                    Ok(Change::Review { pr, output, next })
                }),
                Action::Revise(n) => worker.revise(n).await.map(|()| Change::PushRevision(n)),
                Action::Implement(n) => worker
                    .implement(n)
                    .await
                    .map(|()| Change::OpenPullRequest(n)),
                _ => unreachable!(),
            };
            match result {
                Ok(change) => break change,
                Err(HarnessError::QuotaExhausted { retry_after }) => {
                    sleep(retry_after).await;
                    return Ok(());
                }
                Err(HarnessError::InvalidOutput(_)) if !invalid => invalid = true,
                Err(HarnessError::CommandFailed { .. }) if retries < self.max_retries => {
                    sleep(Duration::from_secs(1 << retries.min(5))).await;
                    retries += 1;
                }
                Err(_) => break Change::Escalate(target),
            }
        };
        gh.apply(change).await
    }
}
