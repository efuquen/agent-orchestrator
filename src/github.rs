use crate::{
    schemas::{ImplementerOutput, ReviewOutput},
    state::{PrState, Snapshot},
};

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

#[allow(async_fn_in_trait)]
pub trait GitHub {
    type Error;
    async fn snapshot(&mut self) -> Result<Snapshot, Self::Error>;
    async fn apply(&mut self, change: Change) -> Result<(), Self::Error>;
}
