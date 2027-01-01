//! Redacted, append-only scheduler event journal for M2.0 observability.
//!
//! Enforces `EVENT-LIVE-001`: every event field is a validated typed value,
//! bounded enum, or verified identifier so credentials, prompts, paths, and
//! raw provider errors cannot enter the journal or sanitized diagnostics.

use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fmt,
    fs::{self, File, OpenOptions},
    io::Write,
    num::{NonZeroU32, NonZeroU64},
    path::{Component, Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const MAX_UNIX_SECS: i64 = 253_402_300_799; // 9999-12-31T23:59:59Z
const JOURNAL_FILE_NAME: &str = "events.jsonl";
const LOCK_FILE_NAME: &str = "scheduler.lock";

/// Validation failure for typed journal identifiers and timestamps.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ValidationError {
    #[error("invalid_timestamp")]
    InvalidTimestamp,
    #[error("invalid_repository")]
    InvalidRepository,
    #[error("invalid_identifier")]
    InvalidIdentifier,
    #[error("invalid_commit_sha")]
    InvalidCommitSha,
}

/// Sanitized journal error codes. Never embeds paths, tokens, or raw OS text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum JournalError {
    #[error("state_dir_unsafe")]
    UnsafeStateDir,
    #[error("symlink_rejected")]
    SymlinkRejected,
    #[error("shared_permissions_rejected")]
    SharedPermissionsRejected,
    #[error("inside_checkout_rejected")]
    InsideCheckoutRejected,
    #[error("lock_unavailable")]
    LockUnavailable,
    #[error("append_failed")]
    AppendFailed,
    #[error("degraded_recording")]
    Degraded,
    #[error("unresolved_operation_pending_reconciliation")]
    UnresolvedOperation,
    #[error("invalid_event:{0}")]
    InvalidEvent(&'static str),
    #[error("sequence_overflow")]
    SequenceOverflow,
    #[error("{0}")]
    Validation(#[from] ValidationError),
}

/// UTC timestamp serialized in RFC 3339 format (`YYYY-MM-DDTHH:MM:SSZ`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct UtcTimestamp(i64);

impl UtcTimestamp {
    /// Construct a UTC timestamp from Unix epoch seconds in `[0, 9999-12-31T23:59:59Z]`.
    pub fn from_unix_secs(secs: i64) -> Result<Self, ValidationError> {
        if !(0..=MAX_UNIX_SECS).contains(&secs) {
            return Err(ValidationError::InvalidTimestamp);
        }
        Ok(Self(secs))
    }

    /// Return the current system time truncated to whole UTC seconds.
    pub fn now() -> Self {
        let secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs().min(MAX_UNIX_SECS as u64) as i64)
            .unwrap_or(0);
        Self(secs)
    }

    /// Parse a strict `YYYY-MM-DDTHH:MM:SSZ` UTC timestamp.
    pub fn parse_rfc3339(input: &str) -> Result<Self, ValidationError> {
        let b = input.as_bytes();
        if b.len() != 20
            || b[4] != b'-'
            || b[7] != b'-'
            || b[10] != b'T'
            || b[13] != b':'
            || b[16] != b':'
            || b[19] != b'Z'
        {
            return Err(ValidationError::InvalidTimestamp);
        }
        let year = parse_digits(&b[0..4])?;
        let month = parse_digits(&b[5..7])?;
        let day = parse_digits(&b[8..10])?;
        let hour = parse_digits(&b[11..13])?;
        let minute = parse_digits(&b[14..16])?;
        let second = parse_digits(&b[17..19])?;

        if !(1970..=9999).contains(&year)
            || !(1..=12).contains(&month)
            || !(1..=days_in_month(year, month)).contains(&day)
            || hour > 23
            || minute > 59
            || second > 59
        {
            return Err(ValidationError::InvalidTimestamp);
        }

        let days = days_from_civil(year, month, day);
        let secs = days * 86_400 + hour * 3_600 + minute * 60 + second;
        Self::from_unix_secs(secs)
    }

    /// Add a positive or zero duration, failing on overflow beyond year 9999.
    pub fn add_duration(self, duration: Duration) -> Result<Self, ValidationError> {
        let delta =
            i64::try_from(duration.as_secs()).map_err(|_| ValidationError::InvalidTimestamp)?;
        let next = self
            .0
            .checked_add(delta)
            .ok_or(ValidationError::InvalidTimestamp)?;
        Self::from_unix_secs(next)
    }

    /// Return Unix epoch seconds.
    pub fn unix_secs(self) -> i64 {
        self.0
    }
}

fn parse_digits(bytes: &[u8]) -> Result<i64, ValidationError> {
    if bytes.is_empty() || !bytes.iter().all(u8::is_ascii_digit) {
        return Err(ValidationError::InvalidTimestamp);
    }
    let mut value: i64 = 0;
    for &byte in bytes {
        value = value * 10 + i64::from(byte - b'0');
    }
    Ok(value)
}

fn is_leap_year(year: i64) -> bool {
    (year % 4 == 0 && year % 100 != 0) || (year % 400 == 0)
}

fn days_in_month(year: i64, month: i64) -> i64 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap_year(year) => 29,
        2 => 28,
        _ => 0,
    }
}

fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = year - i64::from(month <= 2);
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = if month > 2 { month - 3 } else { month + 9 };
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = y + i64::from(m <= 2);
    (y, m as u32, d as u32)
}

impl fmt::Display for UtcTimestamp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let days = self.0.div_euclid(86_400);
        let sod = self.0.rem_euclid(86_400);
        let (year, month, day) = civil_from_days(days);
        let hour = sod / 3_600;
        let minute = (sod % 3_600) / 60;
        let second = sod % 60;
        write!(
            f,
            "{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z"
        )
    }
}

impl Serialize for UtcTimestamp {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_string())
    }
}

impl<'de> Deserialize<'de> for UtcTimestamp {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        Self::parse_rfc3339(&s).map_err(serde::de::Error::custom)
    }
}

/// Time source for event timestamps.
pub trait Clock {
    fn now(&mut self) -> UtcTimestamp;
}

/// Wall-clock UTC time source.
#[derive(Clone, Copy, Debug, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&mut self) -> UtcTimestamp {
        UtcTimestamp::now()
    }
}

/// Deterministic clock for offline tests and simulations.
#[derive(Clone, Debug)]
pub struct FixedClock {
    current: UtcTimestamp,
}

impl FixedClock {
    pub fn new(start: UtcTimestamp) -> Self {
        Self { current: start }
    }

    pub fn advance(&mut self, duration: Duration) -> Result<(), ValidationError> {
        self.current = self.current.add_duration(duration)?;
        Ok(())
    }
}

impl Clock for FixedClock {
    fn now(&mut self) -> UtcTimestamp {
        self.current
    }
}

/// Validated `owner/repo` GitHub repository identifier.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(transparent)]
pub struct RepositoryId(String);

impl RepositoryId {
    pub fn parse(input: &str) -> Result<Self, ValidationError> {
        let Some((owner, repo)) = input.split_once('/') else {
            return Err(ValidationError::InvalidRepository);
        };
        if repo.contains('/') || !is_valid_repo_segment(owner) || !is_valid_repo_segment(repo) {
            return Err(ValidationError::InvalidRepository);
        }
        Ok(Self(input.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

fn is_valid_repo_segment(segment: &str) -> bool {
    !segment.is_empty()
        && segment.len() <= 100
        && segment != "."
        && segment != ".."
        && segment
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

/// Validated opaque identifier for `run_id`, `attempt_id`, `retry_of`, and `operation_id`.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(transparent)]
pub struct Identifier(String);

impl Identifier {
    pub fn parse(input: &str) -> Result<Self, ValidationError> {
        if input.is_empty()
            || input.len() > 64
            || !input
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        {
            return Err(ValidationError::InvalidIdentifier);
        }
        Ok(Self(input.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Validated full commit SHA (40 or 64 lowercase hexadecimal characters).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(transparent)]
pub struct CommitSha(String);

impl CommitSha {
    pub fn parse(input: &str) -> Result<Self, ValidationError> {
        if !matches!(input.len(), 40 | 64)
            || !input
                .bytes()
                .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        {
            return Err(ValidationError::InvalidCommitSha);
        }
        Ok(Self(input.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Role emitting an event. Use `Scheduler` for non-agent work.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EventRole {
    Scheduler,
    Planner,
    Implementer,
    Reviewer,
}

/// Fixed event vocabulary from `REQ-EVENT-001`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EventKind {
    RunStart,
    Decision,
    Claim,
    RoleStart,
    RoleEnd,
    Retry,
    QuotaWait,
    QuotaResume,
    WriteIntent,
    WriteResult,
    Escalation,
    Error,
    RunStop,
}

/// Fixed reason codes mapped by the scheduler and adapters.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReasonCode {
    ScheduledStart,
    Completed,
    DegradedRecording,
    MergeApproved,
    ReviewReady,
    RevisionRequested,
    ImplementReady,
    Idle,
    SkippedNotGreen,
    SkippedInProgress,
    SkippedNeedsHuman,
    ClaimIssue,
    RoleInvoked,
    RoleSucceeded,
    InvalidOutput,
    CommandFailed,
    RetryBackoff,
    ProviderReset,
    QuotaResumed,
    WriteMerge,
    WriteReview,
    WriteOpenPr,
    WritePushRevision,
    WriteHoldWork,
    WriteEscalate,
    WriteConfirmed,
    WriteFailed,
    WriteUnknown,
    MaxRoundsExceeded,
    RetriesExhausted,
    HoldWork,
    AuthFailed,
    SnapshotFailed,
    RecordingFailed,
}

/// Bounded harness identifier.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HarnessKind {
    Codex,
    Agy,
    Mock,
}

/// Bounded outcome values for role completions and GitHub writes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EventOutcome {
    Confirmed,
    Failed,
    Unknown,
    Approved,
    Revise,
    Implemented,
    Blocked,
    NeedsHuman,
    QuotaExhausted,
    Idle,
    Degraded,
}

/// Reported provider token usage with independently nullable dimensions.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TokenUsage {
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
}

/// Optional nullable fields for an event record.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EventFields {
    pub issue: Option<NonZeroU64>,
    pub pr: Option<NonZeroU64>,
    pub head: Option<CommitSha>,
    pub round: Option<NonZeroU32>,
    pub harness: Option<HarnessKind>,
    pub actor_id: Option<NonZeroU64>,
    pub attempt_id: Option<Identifier>,
    pub retry_of: Option<Identifier>,
    pub operation_id: Option<Identifier>,
    pub outcome: Option<EventOutcome>,
    pub usage: Option<TokenUsage>,
    pub wake_at: Option<UtcTimestamp>,
}

/// Single JSONL record in `events.jsonl` matching `REQ-EVENT-001`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct EventRecord {
    pub version: u8,
    pub time: UtcTimestamp,
    pub repository: RepositoryId,
    pub milestone: NonZeroU64,
    pub run_id: Identifier,
    pub seq: NonZeroU64,
    pub role: EventRole,
    pub event: EventKind,
    pub reason: ReasonCode,
    pub issue: Option<NonZeroU64>,
    pub pr: Option<NonZeroU64>,
    pub head: Option<CommitSha>,
    pub round: Option<NonZeroU32>,
    pub harness: Option<HarnessKind>,
    pub actor_id: Option<NonZeroU64>,
    pub attempt_id: Option<Identifier>,
    pub retry_of: Option<Identifier>,
    pub operation_id: Option<Identifier>,
    pub outcome: Option<EventOutcome>,
    pub usage: Option<TokenUsage>,
    pub wake_at: Option<UtcTimestamp>,
}

/// Append-only line sink for serialized JSONL event records.
pub trait EventSink {
    fn append_line(&mut self, line: &str) -> Result<(), JournalError>;
}

// @implements EVENT-LIVE-001
/// Scheduler-only, lock-protected append-only `events.jsonl` file sink.
pub struct FileEventSink {
    _lock_file: File,
    journal_file: File,
}

impl FileEventSink {
    /// Open `events.jsonl` inside a private state directory outside any git checkout.
    ///
    /// Rejects symlinks, group/other-accessible permissions, git checkouts, and
    /// concurrent writers holding the repository lock.
    pub fn open(state_dir: &Path) -> Result<Self, JournalError> {
        validate_state_dir(state_dir)?;

        let lock_path = state_dir.join(LOCK_FILE_NAME);
        let lock_file = open_private_file(&lock_path, false)?;
        lock_file
            .try_lock()
            .map_err(|_| JournalError::LockUnavailable)?;

        let journal_path = state_dir.join(JOURNAL_FILE_NAME);
        let journal_file = open_private_file(&journal_path, true)?;

        Ok(Self {
            _lock_file: lock_file,
            journal_file,
        })
    }
}

impl EventSink for FileEventSink {
    fn append_line(&mut self, line: &str) -> Result<(), JournalError> {
        self.journal_file
            .write_all(line.as_bytes())
            .and_then(|()| self.journal_file.write_all(b"\n"))
            .and_then(|()| self.journal_file.flush())
            .and_then(|()| self.journal_file.sync_data())
            .map_err(|_| JournalError::AppendFailed)
    }
}

fn validate_state_dir(state_dir: &Path) -> Result<(), JournalError> {
    let full_path = if state_dir.is_absolute() {
        state_dir.to_path_buf()
    } else {
        std::env::current_dir()
            .map_err(|_| JournalError::UnsafeStateDir)?
            .join(state_dir)
    };

    let mut traversed = PathBuf::new();
    for component in full_path.components() {
        match component {
            Component::Prefix(prefix) => traversed.push(prefix.as_os_str()),
            Component::RootDir => traversed.push(component.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => return Err(JournalError::UnsafeStateDir),
            Component::Normal(part) => {
                traversed.push(part);
                let meta =
                    fs::symlink_metadata(&traversed).map_err(|_| JournalError::UnsafeStateDir)?;
                if meta.file_type().is_symlink() {
                    return Err(JournalError::SymlinkRejected);
                }
                if !meta.is_dir() {
                    return Err(JournalError::UnsafeStateDir);
                }
            }
        }
    }

    let meta = fs::symlink_metadata(&traversed).map_err(|_| JournalError::UnsafeStateDir)?;
    if meta.file_type().is_symlink() {
        return Err(JournalError::SymlinkRejected);
    }
    if !meta.is_dir() {
        return Err(JournalError::UnsafeStateDir);
    }
    check_private_permissions(&meta)?;

    for ancestor in traversed.ancestors() {
        if fs::symlink_metadata(ancestor.join(".git")).is_ok() {
            return Err(JournalError::InsideCheckoutRejected);
        }
    }
    Ok(())
}

fn open_private_file(path: &Path, append: bool) -> Result<File, JournalError> {
    let pre_meta = match fs::symlink_metadata(path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                return Err(JournalError::SymlinkRejected);
            }
            if !meta.is_file() {
                return Err(JournalError::UnsafeStateDir);
            }
            check_private_permissions(&meta)?;
            Some(meta)
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
        Err(_) => return Err(JournalError::UnsafeStateDir),
    };

    let mut opts = OpenOptions::new();
    opts.create(true);
    if append {
        opts.append(true);
    } else {
        opts.read(true).write(true);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }

    let file = opts.open(path).map_err(|_| JournalError::UnsafeStateDir)?;
    let post_link_meta = fs::symlink_metadata(path).map_err(|_| JournalError::UnsafeStateDir)?;
    if post_link_meta.file_type().is_symlink() {
        return Err(JournalError::SymlinkRejected);
    }
    let file_meta = file.metadata().map_err(|_| JournalError::UnsafeStateDir)?;
    if !file_meta.is_file() {
        return Err(JournalError::UnsafeStateDir);
    }
    check_private_permissions(&file_meta)?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if let Some(pre) = pre_meta
            && (pre.ino() != file_meta.ino() || pre.dev() != file_meta.dev())
        {
            return Err(JournalError::UnsafeStateDir);
        }
    }
    #[cfg(not(unix))]
    let _ = pre_meta;

    Ok(file)
}

#[cfg(unix)]
fn check_private_permissions(meta: &fs::Metadata) -> Result<(), JournalError> {
    use std::os::unix::fs::PermissionsExt;
    if meta.permissions().mode() & 0o077 != 0 {
        return Err(JournalError::SharedPermissionsRejected);
    }
    Ok(())
}

#[cfg(not(unix))]
fn check_private_permissions(_meta: &fs::Metadata) -> Result<(), JournalError> {
    Ok(())
}

// @implements EVENT-LIVE-001
/// Stateful per-run event journal enforcing sequence contiguity, issue/PR
/// linkage, write-intent tracking, and degraded-recording halt semantics.
pub struct RunJournal<S: EventSink> {
    sink: S,
    repository: RepositoryId,
    milestone: NonZeroU64,
    run_id: Identifier,
    next_seq: u64,
    degraded: bool,
    pending_operations: Vec<Identifier>,
    unresolved_operations: Vec<Identifier>,
    pr_to_issue: BTreeMap<NonZeroU64, NonZeroU64>,
    issue_to_pr: BTreeMap<NonZeroU64, NonZeroU64>,
    interrupted_attempts: BTreeMap<(EventRole, Option<NonZeroU64>, Option<NonZeroU64>), Identifier>,
    attempt_counter: u64,
    operation_counter: u64,
}

impl<S: EventSink> RunJournal<S> {
    /// Create a new run journal starting at sequence 1 for `run_id`.
    pub fn new(
        sink: S,
        repository: RepositoryId,
        milestone: NonZeroU64,
        run_id: Identifier,
    ) -> Self {
        Self {
            sink,
            repository,
            milestone,
            run_id,
            next_seq: 1,
            degraded: false,
            pending_operations: Vec::new(),
            unresolved_operations: Vec::new(),
            pr_to_issue: BTreeMap::new(),
            issue_to_pr: BTreeMap::new(),
            interrupted_attempts: BTreeMap::new(),
            attempt_counter: 0,
            operation_counter: 0,
        }
    }

    pub fn run_id(&self) -> &Identifier {
        &self.run_id
    }

    pub fn is_degraded(&self) -> bool {
        self.degraded
    }

    pub fn unresolved_operations(&self) -> &[Identifier] {
        &self.unresolved_operations
    }

    pub fn has_unresolved_operations(&self) -> bool {
        !self.unresolved_operations.is_empty()
    }

    /// Mark a previously unresolved operation as reconciled against GitHub.
    pub fn reconcile_operation(&mut self, operation_id: &Identifier) -> bool {
        let before = self.unresolved_operations.len();
        self.unresolved_operations.retain(|id| id != operation_id);
        self.unresolved_operations.len() < before
    }

    pub fn last_seq(&self) -> u64 {
        self.next_seq.saturating_sub(1)
    }

    /// Remember an established link between an issue and a pull request so
    /// subsequent events preserve both identifiers together.
    pub fn link_issue_pr(&mut self, issue: NonZeroU64, pr: NonZeroU64) {
        self.pr_to_issue.insert(pr, issue);
        self.issue_to_pr.insert(issue, pr);
    }

    /// Record an interrupted attempt ID so the next attempt for the same role
    /// and target links back to it via `retry_of`.
    pub fn set_interrupted_attempt(
        &mut self,
        role: EventRole,
        issue: Option<NonZeroU64>,
        pr: Option<NonZeroU64>,
        attempt_id: Identifier,
    ) {
        let key = self.canonical_target_key(role, issue, pr);
        self.interrupted_attempts.insert(key, attempt_id);
    }

    /// Consume any previously interrupted attempt ID for the given role and target.
    pub fn take_interrupted_attempt(
        &mut self,
        role: EventRole,
        issue: Option<NonZeroU64>,
        pr: Option<NonZeroU64>,
    ) -> Option<Identifier> {
        let key = self.canonical_target_key(role, issue, pr);
        self.interrupted_attempts.remove(&key)
    }

    fn canonical_target_key(
        &self,
        role: EventRole,
        mut issue: Option<NonZeroU64>,
        mut pr: Option<NonZeroU64>,
    ) -> (EventRole, Option<NonZeroU64>, Option<NonZeroU64>) {
        match (issue, pr) {
            (None, Some(p)) => issue = self.pr_to_issue.get(&p).copied(),
            (Some(i), None) => pr = self.issue_to_pr.get(&i).copied(),
            _ => {}
        }
        (role, issue, pr)
    }

    /// Allocate the next unique bounded attempt identifier for this run.
    pub fn next_attempt_id(&mut self) -> Result<Identifier, JournalError> {
        self.attempt_counter = self
            .attempt_counter
            .checked_add(1)
            .ok_or(JournalError::SequenceOverflow)?;
        Ok(Identifier::parse(&format!("att-{}", self.attempt_counter))?)
    }

    /// Allocate the next unique bounded write-operation identifier for this run.
    pub fn next_operation_id(&mut self) -> Result<Identifier, JournalError> {
        self.operation_counter = self
            .operation_counter
            .checked_add(1)
            .ok_or(JournalError::SequenceOverflow)?;
        Ok(Identifier::parse(&format!(
            "op-{}",
            self.operation_counter
        ))?)
    }

    /// Emit `run_start` as the opening event of this run.
    pub fn start_run(&mut self, time: UtcTimestamp) -> Result<(), JournalError> {
        self.record(
            time,
            EventRole::Scheduler,
            EventKind::RunStart,
            ReasonCode::ScheduledStart,
            EventFields::default(),
        )
    }

    /// Emit `run_stop` to mark clean run completion.
    pub fn stop_run(&mut self, time: UtcTimestamp, reason: ReasonCode) -> Result<(), JournalError> {
        self.record(
            time,
            EventRole::Scheduler,
            EventKind::RunStop,
            reason,
            EventFields::default(),
        )
    }

    /// Validate and append a single redacted event record.
    pub fn record(
        &mut self,
        time: UtcTimestamp,
        role: EventRole,
        event: EventKind,
        reason: ReasonCode,
        mut fields: EventFields,
    ) -> Result<(), JournalError> {
        if self.degraded {
            return Err(JournalError::Degraded);
        }

        validate_event_invariants(event, &fields)?;

        match (fields.issue, fields.pr) {
            (Some(issue), Some(pr)) => self.link_issue_pr(issue, pr),
            (None, Some(pr)) => fields.issue = self.pr_to_issue.get(&pr).copied(),
            (Some(issue), None) => fields.pr = self.issue_to_pr.get(&issue).copied(),
            (None, None) => {}
        }

        let seq = NonZeroU64::new(self.next_seq).ok_or(JournalError::SequenceOverflow)?;
        let record = EventRecord {
            version: 1,
            time,
            repository: self.repository.clone(),
            milestone: self.milestone,
            run_id: self.run_id.clone(),
            seq,
            role,
            event,
            reason,
            issue: fields.issue,
            pr: fields.pr,
            head: fields.head,
            round: fields.round,
            harness: fields.harness,
            actor_id: fields.actor_id,
            attempt_id: fields.attempt_id,
            retry_of: fields.retry_of,
            operation_id: fields.operation_id.clone(),
            outcome: fields.outcome,
            usage: fields.usage,
            wake_at: fields.wake_at,
        };

        let line = serde_json::to_string(&record).map_err(|_| JournalError::AppendFailed)?;
        if let Err(err) = self.sink.append_line(&line) {
            self.degraded = true;
            if event == EventKind::WriteResult
                && let Some(op_id) = fields.operation_id
            {
                self.pending_operations.retain(|id| id != &op_id);
                if !self.unresolved_operations.contains(&op_id) {
                    self.unresolved_operations.push(op_id);
                }
            }
            return Err(err);
        }

        self.next_seq = self
            .next_seq
            .checked_add(1)
            .ok_or(JournalError::SequenceOverflow)?;

        match event {
            EventKind::WriteIntent => {
                if let Some(op_id) = fields.operation_id {
                    self.pending_operations.push(op_id);
                }
            }
            EventKind::WriteResult => {
                if let Some(op_id) = fields.operation_id {
                    self.pending_operations.retain(|id| id != &op_id);
                    if fields.outcome == Some(EventOutcome::Unknown)
                        && !self.unresolved_operations.contains(&op_id)
                    {
                        self.unresolved_operations.push(op_id);
                    }
                }
            }
            _ => {}
        }

        Ok(())
    }
}

fn validate_event_invariants(event: EventKind, fields: &EventFields) -> Result<(), JournalError> {
    match event {
        EventKind::QuotaWait if fields.attempt_id.is_none() || fields.wake_at.is_none() => Err(
            JournalError::InvalidEvent("quota_wait_requires_attempt_and_wake_at"),
        ),
        EventKind::QuotaResume if fields.attempt_id.is_none() => {
            Err(JournalError::InvalidEvent("quota_resume_requires_attempt"))
        }
        EventKind::RoleStart | EventKind::RoleEnd if fields.attempt_id.is_none() => {
            Err(JournalError::InvalidEvent("role_event_requires_attempt"))
        }
        EventKind::WriteIntent if fields.operation_id.is_none() => Err(JournalError::InvalidEvent(
            "write_intent_requires_operation_id",
        )),
        EventKind::WriteResult
            if fields.operation_id.is_none()
                || !matches!(
                    fields.outcome,
                    Some(EventOutcome::Confirmed | EventOutcome::Failed | EventOutcome::Unknown)
                ) =>
        {
            Err(JournalError::InvalidEvent(
                "write_result_requires_operation_and_outcome",
            ))
        }
        _ => Ok(()),
    }
}
