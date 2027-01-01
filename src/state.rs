use crate::{
    event::{
        Clock, EventFields, EventKind, EventOutcome, EventRole, EventSink, JournalError,
        ReasonCode, RunJournal,
    },
    github::{Change, EscalationTarget, GitHub},
    harness::{HarnessError, Implementer, Reviewer},
    schemas::{Contract, ImplementationStatus, Plan, PlannerOutput, Verdict},
};
use std::{
    io::Write,
    num::{NonZeroU32, NonZeroU64},
    time::Duration,
};
use tokio::time::sleep;

/// Sanitized outcome of a recorded scheduler tick.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum RecordedTickError {
    #[error("github_error:{0:?}")]
    GitHub(ReasonCode),
    #[error("journal_error:{0}")]
    Journal(#[from] JournalError),
}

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

    // @implements EVENT-LIVE-001
    /// Execute one scheduler tick while recording redacted events to a run journal.
    pub async fn tick_recorded<G, S, C, W>(
        &self,
        gh: &mut G,
        reviewer: &mut impl Reviewer,
        worker: &mut impl Implementer,
        journal: &mut RunJournal<S>,
        clock: &mut C,
        stderr: &mut W,
    ) -> Result<(), RecordedTickError>
    where
        G: GitHub,
        S: EventSink,
        C: Clock,
        W: Write,
    {
        if journal.is_degraded() {
            let _ = writeln!(
                stderr,
                "recording_error run_id={} code={}",
                journal.run_id().as_str(),
                JournalError::Degraded
            );
            return Err(RecordedTickError::Journal(JournalError::Degraded));
        }

        if journal.has_unresolved_operations() {
            let _ = writeln!(
                stderr,
                "recording_error run_id={} code={}",
                journal.run_id().as_str(),
                JournalError::UnresolvedOperation
            );
            return Err(RecordedTickError::Journal(
                JournalError::UnresolvedOperation,
            ));
        }

        let snapshot = match gh.snapshot().await {
            Ok(s) => s,
            Err(err) => {
                let reason = gh.classify_error(&err);
                emit_event(
                    journal,
                    clock,
                    stderr,
                    EventRole::Scheduler,
                    EventKind::Error,
                    reason,
                    EventFields {
                        outcome: Some(EventOutcome::Failed),
                        ..EventFields::default()
                    },
                )?;
                let _ = writeln!(
                    stderr,
                    "scheduler_error run_id={} reason={reason:?}",
                    journal.run_id().as_str()
                );
                return Err(RecordedTickError::GitHub(reason));
            }
        };

        let action = snapshot.next_action();
        let (target, role, issue, pr, round) = match action {
            Action::Idle => {
                let reason = idle_reason(&snapshot);
                emit_event(
                    journal,
                    clock,
                    stderr,
                    EventRole::Scheduler,
                    EventKind::Decision,
                    reason,
                    EventFields {
                        outcome: Some(EventOutcome::Idle),
                        ..EventFields::default()
                    },
                )?;
                sleep(self.poll_interval).await;
                return Ok(());
            }
            Action::Merge(n) => {
                let pr_num = NonZeroU64::new(n);
                emit_event(
                    journal,
                    clock,
                    stderr,
                    EventRole::Scheduler,
                    EventKind::Decision,
                    ReasonCode::MergeApproved,
                    EventFields {
                        pr: pr_num,
                        ..EventFields::default()
                    },
                )?;
                return apply_recorded_change(
                    gh,
                    journal,
                    clock,
                    stderr,
                    Change::Merge(n),
                    None,
                    pr_num,
                    None,
                )
                .await;
            }
            Action::Review(n, r) => {
                let pr_num = NonZeroU64::new(n);
                let round_num = NonZeroU32::new(r);
                emit_event(
                    journal,
                    clock,
                    stderr,
                    EventRole::Scheduler,
                    EventKind::Decision,
                    ReasonCode::ReviewReady,
                    EventFields {
                        pr: pr_num,
                        round: round_num,
                        ..EventFields::default()
                    },
                )?;
                (
                    EscalationTarget::PullRequest(n),
                    EventRole::Reviewer,
                    None,
                    pr_num,
                    round_num,
                )
            }
            Action::Revise(n) => {
                let pr_num = NonZeroU64::new(n);
                emit_event(
                    journal,
                    clock,
                    stderr,
                    EventRole::Scheduler,
                    EventKind::Decision,
                    ReasonCode::RevisionRequested,
                    EventFields {
                        pr: pr_num,
                        ..EventFields::default()
                    },
                )?;
                (
                    EscalationTarget::PullRequest(n),
                    EventRole::Implementer,
                    None,
                    pr_num,
                    None,
                )
            }
            Action::Implement(n) => {
                let issue_num = NonZeroU64::new(n);
                emit_event(
                    journal,
                    clock,
                    stderr,
                    EventRole::Scheduler,
                    EventKind::Decision,
                    ReasonCode::ImplementReady,
                    EventFields {
                        issue: issue_num,
                        ..EventFields::default()
                    },
                )?;
                emit_event(
                    journal,
                    clock,
                    stderr,
                    EventRole::Scheduler,
                    EventKind::Claim,
                    ReasonCode::ClaimIssue,
                    EventFields {
                        issue: issue_num,
                        ..EventFields::default()
                    },
                )?;
                (
                    EscalationTarget::Issue(n),
                    EventRole::Implementer,
                    issue_num,
                    None,
                    None,
                )
            }
        };

        let mut invalid = false;
        let mut retries = 0;
        let mut retry_of = journal.take_interrupted_attempt(role, issue, pr);

        let change = loop {
            let attempt_id = journal.next_attempt_id().map_err(|err| {
                let _ = writeln!(
                    stderr,
                    "recording_error run_id={} code={err}",
                    journal.run_id().as_str()
                );
                RecordedTickError::Journal(err)
            })?;
            let (harness, actor_id) = match role {
                EventRole::Reviewer => (reviewer.harness_kind(), reviewer.actor_id()),
                EventRole::Implementer => (worker.harness_kind(), worker.actor_id()),
                _ => (None, None),
            };
            emit_event(
                journal,
                clock,
                stderr,
                role,
                EventKind::RoleStart,
                ReasonCode::RoleInvoked,
                EventFields {
                    issue,
                    pr,
                    round,
                    harness,
                    actor_id,
                    attempt_id: Some(attempt_id.clone()),
                    retry_of: retry_of.clone(),
                    ..EventFields::default()
                },
            )?;

            let result = match action {
                Action::Review(pr_id, r) => reviewer.review(pr_id).await.and_then(|output| {
                    output
                        .validate()
                        .map_err(|e| HarnessError::InvalidOutput(e.into()))?;
                    let next = match output.verdict {
                        Verdict::Approve => PrState::Approved,
                        Verdict::Revise if r < self.max_rounds => PrState::NeedsRevision,
                        Verdict::Revise => PrState::NeedsHuman,
                    };
                    let outcome = match next {
                        PrState::Approved => EventOutcome::Approved,
                        PrState::NeedsRevision => EventOutcome::Revise,
                        PrState::NeedsHuman => EventOutcome::NeedsHuman,
                        PrState::AwaitingReview => EventOutcome::Revise,
                    };
                    Ok((
                        Change::Review {
                            pr: pr_id,
                            output,
                            next,
                        },
                        outcome,
                    ))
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
                            let outcome = match output.status {
                                ImplementationStatus::Blocked => EventOutcome::Blocked,
                                ImplementationStatus::Incomplete => EventOutcome::NeedsHuman,
                                ImplementationStatus::Implemented => EventOutcome::Implemented,
                            };
                            return Ok((Change::HoldWork(target, output), outcome));
                        }
                        let change = match target {
                            EscalationTarget::Issue(n) => Change::OpenPullRequest(n, output),
                            EscalationTarget::PullRequest(n) => Change::PushRevision(n, output),
                        };
                        Ok((change, EventOutcome::Implemented))
                    })
                }
                _ => unreachable!(),
            };

            let usage = match role {
                EventRole::Reviewer => reviewer.last_usage(),
                EventRole::Implementer => worker.last_usage(),
                _ => None,
            };

            match result {
                Ok((change, outcome)) => {
                    emit_event(
                        journal,
                        clock,
                        stderr,
                        role,
                        EventKind::RoleEnd,
                        ReasonCode::RoleSucceeded,
                        EventFields {
                            issue,
                            pr,
                            round,
                            harness,
                            actor_id,
                            attempt_id: Some(attempt_id),
                            outcome: Some(outcome),
                            usage,
                            ..EventFields::default()
                        },
                    )?;
                    break change;
                }
                Err(HarnessError::QuotaExhausted { retry_after }) => {
                    emit_event(
                        journal,
                        clock,
                        stderr,
                        role,
                        EventKind::RoleEnd,
                        ReasonCode::ProviderReset,
                        EventFields {
                            issue,
                            pr,
                            round,
                            harness,
                            actor_id,
                            attempt_id: Some(attempt_id.clone()),
                            outcome: Some(EventOutcome::QuotaExhausted),
                            usage,
                            ..EventFields::default()
                        },
                    )?;
                    let wake_at = clock
                        .now()
                        .add_duration(retry_after)
                        .map_err(|e| RecordedTickError::Journal(JournalError::Validation(e)))?;
                    emit_event(
                        journal,
                        clock,
                        stderr,
                        role,
                        EventKind::QuotaWait,
                        ReasonCode::ProviderReset,
                        EventFields {
                            issue,
                            pr,
                            round,
                            harness,
                            actor_id,
                            attempt_id: Some(attempt_id.clone()),
                            wake_at: Some(wake_at),
                            ..EventFields::default()
                        },
                    )?;
                    journal.set_interrupted_attempt(role, issue, pr, attempt_id.clone());
                    sleep(retry_after).await;
                    emit_event(
                        journal,
                        clock,
                        stderr,
                        role,
                        EventKind::QuotaResume,
                        ReasonCode::QuotaResumed,
                        EventFields {
                            issue,
                            pr,
                            round,
                            harness,
                            actor_id,
                            attempt_id: Some(attempt_id),
                            ..EventFields::default()
                        },
                    )?;
                    return Ok(());
                }
                Err(HarnessError::InvalidOutput(_)) if !invalid => {
                    emit_event(
                        journal,
                        clock,
                        stderr,
                        role,
                        EventKind::RoleEnd,
                        ReasonCode::InvalidOutput,
                        EventFields {
                            issue,
                            pr,
                            round,
                            harness,
                            actor_id,
                            attempt_id: Some(attempt_id.clone()),
                            outcome: Some(EventOutcome::Failed),
                            usage,
                            ..EventFields::default()
                        },
                    )?;
                    emit_event(
                        journal,
                        clock,
                        stderr,
                        role,
                        EventKind::Retry,
                        ReasonCode::InvalidOutput,
                        EventFields {
                            issue,
                            pr,
                            round,
                            harness,
                            actor_id,
                            attempt_id: Some(attempt_id.clone()),
                            ..EventFields::default()
                        },
                    )?;
                    retry_of = Some(attempt_id);
                    invalid = true;
                }
                Err(HarnessError::CommandFailed { .. }) if retries < self.max_retries => {
                    emit_event(
                        journal,
                        clock,
                        stderr,
                        role,
                        EventKind::RoleEnd,
                        ReasonCode::CommandFailed,
                        EventFields {
                            issue,
                            pr,
                            round,
                            harness,
                            actor_id,
                            attempt_id: Some(attempt_id.clone()),
                            outcome: Some(EventOutcome::Failed),
                            usage,
                            ..EventFields::default()
                        },
                    )?;
                    emit_event(
                        journal,
                        clock,
                        stderr,
                        role,
                        EventKind::Retry,
                        ReasonCode::RetryBackoff,
                        EventFields {
                            issue,
                            pr,
                            round,
                            harness,
                            actor_id,
                            attempt_id: Some(attempt_id.clone()),
                            ..EventFields::default()
                        },
                    )?;
                    sleep(Duration::from_secs(1 << retries.min(5))).await;
                    retry_of = Some(attempt_id);
                    retries += 1;
                }
                Err(err) => {
                    let failure_reason = match err {
                        HarnessError::InvalidOutput(_) => ReasonCode::InvalidOutput,
                        HarnessError::CommandFailed { .. } => ReasonCode::CommandFailed,
                        HarnessError::QuotaExhausted { .. } => ReasonCode::ProviderReset,
                    };
                    emit_event(
                        journal,
                        clock,
                        stderr,
                        role,
                        EventKind::RoleEnd,
                        failure_reason,
                        EventFields {
                            issue,
                            pr,
                            round,
                            harness,
                            actor_id,
                            attempt_id: Some(attempt_id),
                            outcome: Some(EventOutcome::Failed),
                            usage,
                            ..EventFields::default()
                        },
                    )?;
                    emit_event(
                        journal,
                        clock,
                        stderr,
                        EventRole::Scheduler,
                        EventKind::Escalation,
                        ReasonCode::RetriesExhausted,
                        EventFields {
                            issue,
                            pr,
                            round,
                            outcome: Some(EventOutcome::NeedsHuman),
                            ..EventFields::default()
                        },
                    )?;
                    break Change::Escalate(target);
                }
            }
        };

        apply_recorded_change(gh, journal, clock, stderr, change, issue, pr, round).await
    }
}

fn idle_reason(snapshot: &Snapshot) -> ReasonCode {
    if snapshot
        .prs
        .iter()
        .any(|p| !p.green && matches!(p.state, PrState::Approved | PrState::AwaitingReview))
    {
        return ReasonCode::SkippedNotGreen;
    }
    if snapshot
        .issues
        .iter()
        .any(|(_, s)| *s == IssueState::InProgress)
    {
        return ReasonCode::SkippedInProgress;
    }
    if snapshot.prs.iter().any(|p| p.state == PrState::NeedsHuman)
        || snapshot
            .issues
            .iter()
            .any(|(_, s)| *s == IssueState::NeedsHuman)
    {
        return ReasonCode::SkippedNeedsHuman;
    }
    ReasonCode::Idle
}

fn write_reason(change: &Change) -> ReasonCode {
    match change {
        Change::Merge(_) => ReasonCode::WriteMerge,
        Change::Review { .. } => ReasonCode::WriteReview,
        Change::OpenPullRequest(_, _) => ReasonCode::WriteOpenPr,
        Change::PushRevision(_, _) => ReasonCode::WritePushRevision,
        Change::HoldWork(_, _) => ReasonCode::WriteHoldWork,
        Change::Escalate(_) => ReasonCode::WriteEscalate,
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_event<S: EventSink, C: Clock, W: Write>(
    journal: &mut RunJournal<S>,
    clock: &mut C,
    stderr: &mut W,
    role: EventRole,
    event: EventKind,
    reason: ReasonCode,
    fields: EventFields,
) -> Result<(), RecordedTickError> {
    if let Err(err) = journal.record(clock.now(), role, event, reason, fields) {
        let _ = writeln!(
            stderr,
            "recording_error run_id={} code={err}",
            journal.run_id().as_str()
        );
        return Err(RecordedTickError::Journal(err));
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn apply_recorded_change<G: GitHub, S: EventSink, C: Clock, W: Write>(
    gh: &mut G,
    journal: &mut RunJournal<S>,
    clock: &mut C,
    stderr: &mut W,
    change: Change,
    issue: Option<NonZeroU64>,
    pr: Option<NonZeroU64>,
    round: Option<NonZeroU32>,
) -> Result<(), RecordedTickError> {
    let op_id = journal.next_operation_id().map_err(|err| {
        let _ = writeln!(
            stderr,
            "recording_error run_id={} code={err}",
            journal.run_id().as_str()
        );
        RecordedTickError::Journal(err)
    })?;
    let intent_reason = write_reason(&change);
    emit_event(
        journal,
        clock,
        stderr,
        EventRole::Scheduler,
        EventKind::WriteIntent,
        intent_reason,
        EventFields {
            issue,
            pr,
            round,
            operation_id: Some(op_id.clone()),
            ..EventFields::default()
        },
    )?;

    match gh.apply_recorded(change).await {
        Ok(receipt) => {
            emit_event(
                journal,
                clock,
                stderr,
                EventRole::Scheduler,
                EventKind::WriteResult,
                ReasonCode::WriteConfirmed,
                EventFields {
                    issue,
                    pr: receipt.pr.or(pr),
                    head: receipt.head,
                    round,
                    actor_id: receipt.actor_id,
                    operation_id: Some(op_id),
                    outcome: Some(EventOutcome::Confirmed),
                    ..EventFields::default()
                },
            )?;
            Ok(())
        }
        Err(err) => {
            let (reason, raw_outcome) = gh.classify_write_error(&err);
            let outcome = if raw_outcome == EventOutcome::Failed {
                EventOutcome::Failed
            } else {
                EventOutcome::Unknown
            };
            emit_event(
                journal,
                clock,
                stderr,
                EventRole::Scheduler,
                EventKind::WriteResult,
                reason,
                EventFields {
                    issue,
                    pr,
                    round,
                    operation_id: Some(op_id),
                    outcome: Some(outcome),
                    ..EventFields::default()
                },
            )?;
            let _ = writeln!(
                stderr,
                "github_write_error run_id={} reason={reason:?}",
                journal.run_id().as_str()
            );
            Err(RecordedTickError::GitHub(reason))
        }
    }
}
