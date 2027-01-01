use crate::{
    event::{HarnessKind, TokenUsage},
    schemas::{ImplementerOutput, ReviewOutput},
};
use std::{num::NonZeroU64, time::Duration};

#[derive(Debug, thiserror::Error)]
pub enum HarnessError {
    #[error("quota exhausted; retry after {retry_after:?}")]
    QuotaExhausted { retry_after: Duration },
    #[error("schema/parse failure: {0}")]
    InvalidOutput(String),
    #[error("process failed (exit {code:?}): {stderr}")]
    CommandFailed { code: Option<i32>, stderr: String },
}

// M1 adapters resolve the task context by GitHub number.
#[allow(async_fn_in_trait)]
pub trait Reviewer {
    async fn review(&mut self, pr: u64) -> Result<ReviewOutput, HarnessError>;

    fn harness_kind(&self) -> Option<HarnessKind> {
        None
    }

    fn actor_id(&self) -> Option<NonZeroU64> {
        None
    }

    fn last_usage(&self) -> Option<TokenUsage> {
        None
    }
}
/// Return the report for the assigned worktree even when work is incomplete.
/// Use a harness error for execution, quota or parsing failures.
#[allow(async_fn_in_trait)]
pub trait Implementer {
    async fn revise(&mut self, pr: u64) -> Result<ImplementerOutput, HarnessError>;
    async fn implement(&mut self, issue: u64) -> Result<ImplementerOutput, HarnessError>;

    fn harness_kind(&self) -> Option<HarnessKind> {
        None
    }

    fn actor_id(&self) -> Option<NonZeroU64> {
        None
    }

    fn last_usage(&self) -> Option<TokenUsage> {
        None
    }
}
