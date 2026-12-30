use crate::schemas::ReviewOutput;
use std::time::Duration;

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
}
#[allow(async_fn_in_trait)]
pub trait Implementer {
    async fn revise(&mut self, pr: u64) -> Result<(), HarnessError>;
    async fn implement(&mut self, issue: u64) -> Result<(), HarnessError>;
}
