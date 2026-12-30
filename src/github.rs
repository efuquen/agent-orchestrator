use crate::{
    schemas::ReviewOutput,
    state::{PrState, Snapshot},
};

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
    Escalate(u64),
}

#[allow(async_fn_in_trait)]
pub trait GitHub {
    type Error;
    async fn snapshot(&mut self) -> Result<Snapshot, Self::Error>;
    async fn apply(&mut self, change: Change) -> Result<(), Self::Error>;
}
