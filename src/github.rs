use crate::{
    schemas::ReviewOutput,
    state::{PrState, Snapshot},
};

/// Preserve the resource kind so adapters can route failed work without a lookup.
#[derive(Debug, PartialEq, Eq)]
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
    PushRevision(u64),
    OpenPullRequest(u64),
    Escalate(EscalationTarget),
}

#[allow(async_fn_in_trait)]
pub trait GitHub {
    type Error;
    async fn snapshot(&mut self) -> Result<Snapshot, Self::Error>;
    async fn apply(&mut self, change: Change) -> Result<(), Self::Error>;
}
