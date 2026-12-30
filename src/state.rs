use crate::{
    github::{Change, EscalationTarget, GitHub},
    harness::{HarnessError, Implementer, Reviewer},
    schemas::{Contract, ImplementationStatus, Plan, PlannerOutput, Verdict},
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
    /// Check a planner proposal against all open milestone work in this snapshot.
    /// Callers must supply a complete snapshot. A true result grants no write authority.
    pub fn can_complete(&self, proposal: &PlannerOutput) -> Result<bool, &'static str> {
        Ok(matches!(proposal.decision()?, Plan::CheckCompletion)
            && self.issues.is_empty()
            && self.prs.is_empty())
    }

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
                    output
                        .validate()
                        .map_err(|e| HarnessError::InvalidOutput(e.into()))?;
                    let next = match output.verdict {
                        Verdict::Approve => PrState::Approved,
                        Verdict::Revise if round < self.max_rounds => PrState::NeedsRevision,
                        Verdict::Revise => PrState::NeedsHuman,
                    };
                    Ok(Change::Review { pr, output, next })
                }),
                Action::Revise(_) | Action::Implement(_) => {
                    let report = match target {
                        EscalationTarget::Issue(n) => worker.implement(n).await,
                        EscalationTarget::PullRequest(n) => worker.revise(n).await,
                    };
                    report.and_then(|output| {
                        output
                            .validate()
                            .map_err(|e| HarnessError::InvalidOutput(e.into()))?;
                        if output.status != ImplementationStatus::Implemented {
                            return Ok(Change::HoldWork(target, output));
                        }
                        Ok(match target {
                            EscalationTarget::Issue(n) => Change::OpenPullRequest(n, output),
                            EscalationTarget::PullRequest(n) => Change::PushRevision(n, output),
                        })
                    })
                }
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
