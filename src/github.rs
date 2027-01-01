use crate::{
    event::{CommitSha, EventOutcome, ReasonCode},
    schemas::{ImplementerOutput, ReviewOutput},
    state::{PrState, Snapshot},
};
use std::num::NonZeroU64;

/// Preserve the resource kind so adapters can route failed work without a lookup.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EscalationTarget {
    Issue(u64),
    PullRequest(u64),
}

#[derive(Debug)]
pub enum Change {
    Merge(u64),
    Review {
        pr: u64,
        output: ReviewOutput,
        next: PrState,
    },
    PushRevision(u64, ImplementerOutput),
    OpenPullRequest(u64, ImplementerOutput),
    /// Request human inspection without publishing. Keep evidence on the original issue or PR.
    HoldWork(EscalationTarget, ImplementerOutput),
    Escalate(EscalationTarget),
}

/// Sanitized metadata returned after a confirmed GitHub write.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WriteReceipt {
    pub pr: Option<NonZeroU64>,
    pub head: Option<CommitSha>,
    pub actor_id: Option<NonZeroU64>,
}

#[allow(async_fn_in_trait)]
pub trait GitHub {
    type Error;
    async fn snapshot(&mut self) -> Result<Snapshot, Self::Error>;
    async fn apply(&mut self, change: Change) -> Result<(), Self::Error>;

    /// Apply a change and return sanitized identifiers confirmed by GitHub.
    async fn apply_recorded(&mut self, change: Change) -> Result<WriteReceipt, Self::Error> {
        self.apply(change).await.map(|()| WriteReceipt::default())
    }

    /// Classify an adapter error into a fixed, non-sensitive reason code.
    fn classify_error(&self, _err: &Self::Error) -> ReasonCode {
        ReasonCode::WriteFailed
    }

    /// Classify a write error into a fixed reason code and outcome.
    ///
    /// Defaults to `(ReasonCode::WriteUnknown, EventOutcome::Unknown)` so
    /// uncertain remote writes remain unresolved until GitHub reconciliation.
    /// Override to return `EventOutcome::Failed` only when the adapter can
    /// confirm GitHub rejected the write before mutating state.
    fn classify_write_error(&self, _err: &Self::Error) -> (ReasonCode, EventOutcome) {
        (ReasonCode::WriteUnknown, EventOutcome::Unknown)
    }
}
