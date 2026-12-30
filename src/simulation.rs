//! Exercise the real policy against a single in-memory issue and scripted agents.
use super::prompt::{Result, Role, Workflow};
use agent_orchestrator::{
    github::{Change, GitHub},
    harness::{HarnessError, Implementer, Reviewer},
    schemas::{PlannerOutput, ReviewBlocker, ReviewOutput, Verdict},
    state::{IssueState, Policy, PrState, PullRequest, Snapshot},
};
use std::time::Duration;

struct Repo {
    state: Snapshot,
    events: String,
    merged: bool,
}

impl GitHub for Repo {
    type Error = Box<dyn std::error::Error>;
    async fn snapshot(&mut self) -> Result<Snapshot> {
        Ok(self.state.clone())
    }
    async fn apply(&mut self, change: Change) -> Result<()> {
        match change {
            Change::OpenPullRequest(1) => {
                self.state.issues[0].1 = IssueState::InProgress;
                self.state.prs.push(PullRequest {
                    number: 2,
                    state: PrState::AwaitingReview,
                    green: true,
                    round: 0,
                });
                self.events.push_str("implement #1 -> open #2 (CI green)\n");
            }
            Change::Review {
                pr: 2,
                output,
                next,
            } => {
                let pr = &mut self.state.prs[0];
                match output.verdict {
                    Verdict::Revise => {
                        pr.round += 1;
                        self.events.push_str("review #2 -> REVISE (empty name)\n");
                    }
                    Verdict::Approve => self.events.push_str("review #2 -> APPROVE\n"),
                }
                pr.state = next;
            }
            Change::PushRevision(2) => {
                self.state.prs[0].state = PrState::AwaitingReview;
                self.events.push_str("revise #2 -> CI green\n");
            }
            Change::Merge(2) => {
                self.state = Snapshot::default();
                self.merged = true;
                self.events.push_str("merge #2 -> close #1\n");
            }
            other => return Err(format!("unexpected simulation change: {other:?}").into()),
        }
        Ok(())
    }
}

#[derive(Default)]
struct ReviewScript {
    attempts: u8,
    quota_hit: bool,
}
impl Reviewer for ReviewScript {
    async fn review(&mut self, _: u64) -> std::result::Result<ReviewOutput, HarnessError> {
        self.attempts += 1;
        match self.attempts {
            1 => Ok(ReviewOutput {
                verdict: Verdict::Revise,
                blockers: vec![ReviewBlocker {
                    file: "src/lib.rs".into(),
                    line: 1,
                    comment: "Handle empty names".into(),
                }],
                nits: vec![],
            }),
            2 => {
                self.quota_hit = true;
                Err(HarnessError::QuotaExhausted {
                    retry_after: Duration::from_secs(300),
                })
            }
            _ => Ok(ReviewOutput {
                verdict: Verdict::Approve,
                blockers: vec![],
                nits: vec![],
            }),
        }
    }
}
struct Worker;
impl Implementer for Worker {
    async fn implement(&mut self, _: u64) -> std::result::Result<(), HarnessError> {
        Ok(())
    }
    async fn revise(&mut self, _: u64) -> std::result::Result<(), HarnessError> {
        Ok(())
    }
}

// @implements PREVIEW-CLI-001
/// Run on a paused Tokio clock. Bound ticks so a scheduler regression cannot loop forever.
pub async fn run(workflow: &Workflow) -> Result<String> {
    let mut repo = Repo {
        state: Snapshot {
            issues: vec![(1, IssueState::Ready)],
            prs: vec![],
        },
        events: "Offline simulation | mock adapters | virtual time\n".into(),
        merged: false,
    };
    for role in [Role::Implementer, Role::Reviewer, Role::Planner] {
        let prompt = workflow.compose(role, role.example())?;
        repo.events.push_str(&format!(
            "{role:?} ({}) sample prompt: {} bytes\n",
            workflow.harness(role),
            prompt.len()
        ));
    }
    let mut reviewer = ReviewScript::default();
    let policy = Policy::default();
    for _ in 0..8 {
        let start = tokio::time::Instant::now();
        policy.tick(&mut repo, &mut reviewer, &mut Worker).await?;
        if std::mem::take(&mut reviewer.quota_hit) {
            repo.events.push_str(&format!(
                "quota pause {:?} -> resume from snapshot\n",
                start.elapsed()
            ));
        }
        if repo.merged {
            let plan = PlannerOutput {
                milestone_complete: repo.state.issues.is_empty(),
                new_issues: vec![],
            };
            repo.events.push_str(&format!(
                "planner -> milestone_complete={}\n",
                plan.milestone_complete
            ));
            return Ok(repo.events);
        }
    }
    Err("simulation did not converge".into())
}
