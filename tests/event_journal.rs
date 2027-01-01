use agent_orchestrator::{
    event::{
        Clock, CommitSha, EventFields, EventKind, EventOutcome, EventRole, EventSink,
        FileEventSink, FixedClock, HarnessKind, Identifier, JournalError, ReasonCode, RepositoryId,
        RunJournal, SystemClock, TokenUsage, UtcTimestamp,
    },
    github::{Change, GitHub, WriteReceipt},
    harness::{HarnessError, Implementer, Reviewer},
    schemas::{
        CheckResult, ImplementationStatus, ImplementerOutput, ReviewBlocker, ReviewOutput, Verdict,
        Verification, Version,
    },
    state::{IssueState, Policy, PrState, PullRequest, RecordedTickError, Snapshot},
};
use serde_json::Value;
use std::{
    collections::VecDeque,
    fs,
    num::NonZeroU64,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};

fn unique_temp_dir(label: &str) -> PathBuf {
    static COUNTER: AtomicU64 = AtomicU64::new(1);
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let base = fs::canonicalize(std::env::temp_dir()).unwrap();
    let dir = base.join(format!(
        "agent-orchestrator-event-test-{}-{label}-{n}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
    }
    dir
}

fn read_jsonl(path: &Path) -> Vec<Value> {
    let raw = fs::read_to_string(path).unwrap();
    raw.lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .collect()
}

fn implemented_output(summary: &str) -> ImplementerOutput {
    ImplementerOutput {
        schema_version: Version::V1,
        status: ImplementationStatus::Implemented,
        summary: summary.into(),
        verification: vec![Verification {
            command: "cargo test".into(),
            result: CheckResult::Pass,
        }],
        remaining_risks: vec![],
        blockers: vec![],
        requires_human_input: false,
    }
}

fn approve_output() -> ReviewOutput {
    ReviewOutput {
        schema_version: Version::V1,
        summary: "Looks good".into(),
        verdict: Verdict::Approve,
        blockers: vec![],
        nits: vec![],
    }
}

struct SyntheticGh {
    snapshots: VecDeque<Result<Snapshot, String>>,
    opened_pr: Option<NonZeroU64>,
    apply_error: Option<String>,
    uncertain_apply_error: bool,
    snapshot_calls: usize,
    apply_calls: usize,
    fail_with_auth: bool,
}

impl Default for SyntheticGh {
    fn default() -> Self {
        Self {
            snapshots: VecDeque::new(),
            opened_pr: NonZeroU64::new(8),
            apply_error: None,
            uncertain_apply_error: false,
            snapshot_calls: 0,
            apply_calls: 0,
            fail_with_auth: false,
        }
    }
}

impl GitHub for SyntheticGh {
    type Error = String;

    async fn snapshot(&mut self) -> Result<Snapshot, Self::Error> {
        self.snapshot_calls += 1;
        self.snapshots
            .pop_front()
            .unwrap_or_else(|| Ok(Snapshot::default()))
    }

    async fn apply(&mut self, _change: Change) -> Result<(), Self::Error> {
        self.apply_calls += 1;
        if let Some(err) = self.apply_error.clone() {
            return Err(err);
        }
        Ok(())
    }

    async fn apply_recorded(&mut self, change: Change) -> Result<WriteReceipt, Self::Error> {
        self.apply_calls += 1;
        if let Some(err) = self.apply_error.clone() {
            return Err(err);
        }
        let pr = match change {
            Change::OpenPullRequest(_, _) => self.opened_pr,
            Change::Merge(n) | Change::Review { pr: n, .. } | Change::PushRevision(n, _) => {
                NonZeroU64::new(n)
            }
            _ => None,
        };
        Ok(WriteReceipt {
            pr,
            head: CommitSha::parse("0123456789abcdef0123456789abcdef01234567").ok(),
            actor_id: NonZeroU64::new(20),
        })
    }

    fn classify_error(&self, _err: &Self::Error) -> ReasonCode {
        if self.fail_with_auth {
            ReasonCode::AuthFailed
        } else {
            ReasonCode::WriteFailed
        }
    }

    fn classify_write_error(&self, err: &Self::Error) -> (ReasonCode, EventOutcome) {
        if self.uncertain_apply_error {
            (ReasonCode::WriteUnknown, EventOutcome::Unknown)
        } else {
            (self.classify_error(err), EventOutcome::Failed)
        }
    }
}

struct ScriptedReviewer {
    responses: VecDeque<Result<ReviewOutput, HarnessError>>,
    usage: Option<TokenUsage>,
}

impl Reviewer for ScriptedReviewer {
    async fn review(&mut self, _pr: u64) -> Result<ReviewOutput, HarnessError> {
        self.responses.pop_front().unwrap()
    }

    fn harness_kind(&self) -> Option<HarnessKind> {
        Some(HarnessKind::Codex)
    }

    fn actor_id(&self) -> Option<NonZeroU64> {
        NonZeroU64::new(30)
    }

    fn last_usage(&self) -> Option<TokenUsage> {
        self.usage
    }
}

struct ScriptedWorker {
    responses: VecDeque<Result<ImplementerOutput, HarnessError>>,
    usage: Option<TokenUsage>,
    calls: usize,
}

impl Implementer for ScriptedWorker {
    async fn implement(&mut self, _issue: u64) -> Result<ImplementerOutput, HarnessError> {
        self.calls += 1;
        self.responses.pop_front().unwrap()
    }

    async fn revise(&mut self, _pr: u64) -> Result<ImplementerOutput, HarnessError> {
        self.calls += 1;
        self.responses.pop_front().unwrap()
    }

    fn harness_kind(&self) -> Option<HarnessKind> {
        Some(HarnessKind::Agy)
    }

    fn actor_id(&self) -> Option<NonZeroU64> {
        NonZeroU64::new(20)
    }

    fn last_usage(&self) -> Option<TokenUsage> {
        self.usage
    }
}

struct FaultingSink {
    lines: Vec<String>,
    fail_on_write_result: bool,
    fail_all: bool,
}

impl EventSink for FaultingSink {
    fn append_line(&mut self, line: &str) -> Result<(), JournalError> {
        if self.fail_all {
            return Err(JournalError::AppendFailed);
        }
        if self.fail_on_write_result && line.contains("\"event\":\"write_result\"") {
            return Err(JournalError::AppendFailed);
        }
        self.lines.push(line.to_owned());
        Ok(())
    }
}

// @verifies EVENT-LIVE-001/POST-01 integration
// @verifies EVENT-LIVE-001/POST-02 integration
#[tokio::test]
async fn run_links_issue_attempt_and_opened_pr_in_append_order() {
    let dir = unique_temp_dir("b01");
    let sink = FileEventSink::open(&dir).expect("open private journal");
    let mut journal = RunJournal::new(
        sink,
        RepositoryId::parse("example/sandbox").unwrap(),
        NonZeroU64::new(4).unwrap(),
        Identifier::parse("R1").unwrap(),
    );
    let mut clock = FixedClock::new(UtcTimestamp::parse_rfc3339("2026-01-01T12:00:00Z").unwrap());
    let mut stderr = Vec::new();

    journal.start_run(clock.now()).unwrap();

    let mut gh = SyntheticGh {
        snapshots: VecDeque::from([Ok(Snapshot {
            issues: vec![(4, IssueState::Ready)],
            prs: vec![],
        })]),
        opened_pr: NonZeroU64::new(8),
        ..Default::default()
    };
    let mut reviewer = ScriptedReviewer {
        responses: VecDeque::new(),
        usage: None,
    };
    let mut worker = ScriptedWorker {
        responses: VecDeque::from([Ok(implemented_output("Implemented issue 4"))]),
        usage: Some(TokenUsage {
            input_tokens: Some(120),
            output_tokens: Some(30),
        }),
        calls: 0,
    };

    Policy::default()
        .tick_recorded(
            &mut gh,
            &mut reviewer,
            &mut worker,
            &mut journal,
            &mut clock,
            &mut stderr,
        )
        .await
        .unwrap();
    journal
        .stop_run(clock.now(), ReasonCode::Completed)
        .unwrap();

    assert!(stderr.is_empty());
    let records = read_jsonl(&dir.join("events.jsonl"));
    assert!(records.len() >= 7);

    // Contiguous sequence starting at 1 and exact 21 keys on every record.
    for (idx, rec) in records.iter().enumerate() {
        let obj = rec.as_object().unwrap();
        assert_eq!(obj.len(), 21);
        assert_eq!(rec["version"], 1);
        assert_eq!(rec["repository"], "example/sandbox");
        assert_eq!(rec["milestone"], 4);
        assert_eq!(rec["run_id"], "R1");
        assert_eq!(rec["seq"], (idx + 1) as u64);
    }

    let kinds: Vec<&str> = records
        .iter()
        .map(|r| r["event"].as_str().unwrap())
        .collect();
    assert_eq!(
        kinds,
        vec![
            "run_start",
            "decision",
            "claim",
            "role_start",
            "role_end",
            "write_intent",
            "write_result",
            "run_stop",
        ]
    );

    // Decision selects issue 4 with reason implement_ready.
    assert_eq!(records[1]["issue"], 4);
    assert_eq!(records[1]["reason"], "implement_ready");

    // Attempt ID links role_start and role_end, with token usage.
    let attempt_id = records[3]["attempt_id"].as_str().unwrap();
    assert_eq!(records[4]["attempt_id"], attempt_id);
    assert_eq!(records[4]["usage"]["input_tokens"], 120);
    assert_eq!(records[4]["usage"]["output_tokens"], 30);

    // write_intent and write_result share operation_id, and write_result links issue 4 + PR 8 + confirmed.
    let op_id = records[5]["operation_id"].as_str().unwrap();
    assert_eq!(records[6]["operation_id"], op_id);
    assert_eq!(records[6]["issue"], 4);
    assert_eq!(records[6]["pr"], 8);
    assert_eq!(records[6]["outcome"], "confirmed");

    fs::remove_dir_all(dir).unwrap();
}

// @verifies EVENT-LIVE-001/INV-01 integration
#[tokio::test]
async fn sentinel_secrets_never_appear_in_journal_or_diagnostics_on_failure() {
    let sentinel = "SECRET_SENTINEL_9f8e7d6c";
    let dir = unique_temp_dir("b02");
    let sink = FileEventSink::open(&dir).expect("open private journal");
    let mut journal = RunJournal::new(
        sink,
        RepositoryId::parse("example/sandbox").unwrap(),
        NonZeroU64::new(4).unwrap(),
        Identifier::parse("R2").unwrap(),
    );
    let mut clock = FixedClock::new(UtcTimestamp::parse_rfc3339("2026-01-01T12:00:00Z").unwrap());
    let mut stderr = Vec::new();

    journal.start_run(clock.now()).unwrap();

    // 1. Auth failure on snapshot containing sentinel in error string.
    let mut gh_auth = SyntheticGh {
        snapshots: VecDeque::from([Err(format!("token={sentinel} auth failed"))]),
        fail_with_auth: true,
        ..Default::default()
    };
    let mut reviewer = ScriptedReviewer {
        responses: VecDeque::new(),
        usage: None,
    };
    let mut worker = ScriptedWorker {
        responses: VecDeque::new(),
        usage: None,
        calls: 0,
    };
    let err = Policy::default()
        .tick_recorded(
            &mut gh_auth,
            &mut reviewer,
            &mut worker,
            &mut journal,
            &mut clock,
            &mut stderr,
        )
        .await
        .unwrap_err();
    assert_eq!(err, RecordedTickError::GitHub(ReasonCode::AuthFailed));

    // 2. Provider execution failure with sentinel in stderr, branch name, and prompt.
    let mut gh_exec = SyntheticGh {
        snapshots: VecDeque::from([Ok(Snapshot {
            issues: vec![(4, IssueState::Ready)],
            prs: vec![],
        })]),
        ..Default::default()
    };
    let mut failing_worker = ScriptedWorker {
        responses: VecDeque::from([Err(HarnessError::CommandFailed {
            code: Some(1),
            stderr: format!("branch=feat/{sentinel} prompt={sentinel} stderr={sentinel}"),
        })]),
        usage: None,
        calls: 0,
    };
    let policy = Policy {
        max_retries: 0,
        ..Policy::default()
    };
    policy
        .tick_recorded(
            &mut gh_exec,
            &mut reviewer,
            &mut failing_worker,
            &mut journal,
            &mut clock,
            &mut stderr,
        )
        .await
        .unwrap();

    let raw_log = fs::read_to_string(dir.join("events.jsonl")).unwrap();
    let raw_stderr = String::from_utf8(stderr).unwrap();
    assert!(
        !raw_log.contains(sentinel),
        "sentinel leaked into events.jsonl"
    );
    assert!(
        !raw_stderr.contains(sentinel),
        "sentinel leaked into stderr"
    );
    assert!(!format!("{err}").contains(sentinel));

    fs::remove_dir_all(dir).unwrap();
}

// @verifies EVENT-LIVE-001/ERR-01 integration
#[tokio::test]
async fn lost_write_result_degrades_journal_preserves_prior_lines_and_stops_dispatches() {
    let sink = FaultingSink {
        lines: Vec::new(),
        fail_on_write_result: true,
        fail_all: false,
    };
    let mut journal = RunJournal::new(
        sink,
        RepositoryId::parse("example/sandbox").unwrap(),
        NonZeroU64::new(4).unwrap(),
        Identifier::parse("R3").unwrap(),
    );
    let mut clock = FixedClock::new(UtcTimestamp::parse_rfc3339("2026-01-01T12:00:00Z").unwrap());
    let mut stderr = Vec::new();
    journal.start_run(clock.now()).unwrap();

    let mut gh = SyntheticGh {
        snapshots: VecDeque::from([
            Ok(Snapshot {
                issues: vec![(4, IssueState::Ready)],
                prs: vec![],
            }),
            Ok(Snapshot {
                issues: vec![(5, IssueState::Ready)],
                prs: vec![],
            }),
        ]),
        opened_pr: NonZeroU64::new(8),
        ..Default::default()
    };
    let mut reviewer = ScriptedReviewer {
        responses: VecDeque::new(),
        usage: None,
    };
    let mut worker = ScriptedWorker {
        responses: VecDeque::from([
            Ok(implemented_output("PR 8")),
            Ok(implemented_output("Should never run")),
        ]),
        usage: None,
        calls: 0,
    };

    // First tick: PR request succeeds, write_result append fails -> degraded + unresolved operation.
    let err = Policy::default()
        .tick_recorded(
            &mut gh,
            &mut reviewer,
            &mut worker,
            &mut journal,
            &mut clock,
            &mut stderr,
        )
        .await
        .unwrap_err();
    assert_eq!(err, RecordedTickError::Journal(JournalError::AppendFailed));
    assert!(journal.is_degraded());
    assert_eq!(journal.unresolved_operations().len(), 1);
    assert_eq!(gh.apply_calls, 1);
    assert_eq!(worker.calls, 1);
    assert!(!stderr.is_empty());

    // Second tick: must stop new dispatches immediately without calling snapshot, worker, or GitHub apply.
    let err2 = Policy::default()
        .tick_recorded(
            &mut gh,
            &mut reviewer,
            &mut worker,
            &mut journal,
            &mut clock,
            &mut stderr,
        )
        .await
        .unwrap_err();
    assert_eq!(err2, RecordedTickError::Journal(JournalError::Degraded));
    assert_eq!(gh.snapshot_calls, 1);
    assert_eq!(gh.apply_calls, 1);
    assert_eq!(worker.calls, 1);

    // Direct journal record attempts must also fail closed with Degraded.
    assert_eq!(
        journal.record(
            clock.now(),
            EventRole::Scheduler,
            EventKind::Decision,
            ReasonCode::Idle,
            EventFields::default(),
        ),
        Err(JournalError::Degraded)
    );
}

// @verifies EVENT-LIVE-001/ERR-01 unit
#[tokio::test]
async fn unwritable_log_before_dispatch_prevents_github_writes() {
    let sink = FaultingSink {
        lines: Vec::new(),
        fail_on_write_result: false,
        fail_all: true,
    };
    let mut journal = RunJournal::new(
        sink,
        RepositoryId::parse("example/sandbox").unwrap(),
        NonZeroU64::new(4).unwrap(),
        Identifier::parse("R4").unwrap(),
    );
    let mut clock = FixedClock::new(UtcTimestamp::parse_rfc3339("2026-01-01T12:00:00Z").unwrap());
    let mut stderr = Vec::new();

    let mut gh = SyntheticGh {
        snapshots: VecDeque::from([Ok(Snapshot {
            prs: vec![PullRequest {
                number: 8,
                state: PrState::Approved,
                green: true,
                round: 1,
            }],
            issues: vec![],
        })]),
        ..Default::default()
    };
    let mut reviewer = ScriptedReviewer {
        responses: VecDeque::new(),
        usage: None,
    };
    let mut worker = ScriptedWorker {
        responses: VecDeque::new(),
        usage: None,
        calls: 0,
    };

    let err = Policy::default()
        .tick_recorded(
            &mut gh,
            &mut reviewer,
            &mut worker,
            &mut journal,
            &mut clock,
            &mut stderr,
        )
        .await
        .unwrap_err();
    assert_eq!(err, RecordedTickError::Journal(JournalError::AppendFailed));
    assert_eq!(gh.apply_calls, 0);
    assert!(journal.is_degraded());
}

// @verifies EVENT-LIVE-001/POST-01 integration
// @verifies EVENT-LIVE-001/POST-02 integration
#[tokio::test]
async fn quota_wait_and_resume_link_interrupted_attempt_and_retry_of() {
    tokio::time::pause();
    let dir = unique_temp_dir("quota");
    let sink = FileEventSink::open(&dir).expect("open private journal");
    let mut journal = RunJournal::new(
        sink,
        RepositoryId::parse("example/sandbox").unwrap(),
        NonZeroU64::new(4).unwrap(),
        Identifier::parse("R5").unwrap(),
    );
    journal.link_issue_pr(NonZeroU64::new(4).unwrap(), NonZeroU64::new(8).unwrap());
    let mut clock = FixedClock::new(UtcTimestamp::parse_rfc3339("2026-01-01T12:00:00Z").unwrap());
    let mut stderr = Vec::new();
    journal.start_run(clock.now()).unwrap();

    let pr8 = PullRequest {
        number: 8,
        state: PrState::AwaitingReview,
        green: true,
        round: 2,
    };
    let mut gh = SyntheticGh {
        snapshots: VecDeque::from([
            Ok(Snapshot {
                prs: vec![pr8.clone()],
                issues: vec![(4, IssueState::InProgress)],
            }),
            Ok(Snapshot {
                prs: vec![pr8],
                issues: vec![(4, IssueState::InProgress)],
            }),
        ]),
        ..Default::default()
    };
    let mut reviewer = ScriptedReviewer {
        responses: VecDeque::from([
            Err(HarnessError::QuotaExhausted {
                retry_after: Duration::from_secs(360),
            }),
            Ok(approve_output()),
        ]),
        usage: Some(TokenUsage {
            input_tokens: Some(50),
            output_tokens: None,
        }),
    };
    let mut worker = ScriptedWorker {
        responses: VecDeque::new(),
        usage: None,
        calls: 0,
    };

    // Tick 1: quota exhaustion ends attempt, emits quota_wait with wake_at, sleeps, emits quota_resume.
    Policy::default()
        .tick_recorded(
            &mut gh,
            &mut reviewer,
            &mut worker,
            &mut journal,
            &mut clock,
            &mut stderr,
        )
        .await
        .unwrap();

    // Tick 2: resumes with new attempt linked via retry_of to interrupted attempt.
    clock.advance(Duration::from_secs(360)).unwrap();
    Policy::default()
        .tick_recorded(
            &mut gh,
            &mut reviewer,
            &mut worker,
            &mut journal,
            &mut clock,
            &mut stderr,
        )
        .await
        .unwrap();

    let records = read_jsonl(&dir.join("events.jsonl"));
    let quota_wait = records.iter().find(|r| r["event"] == "quota_wait").unwrap();
    let quota_resume = records
        .iter()
        .find(|r| r["event"] == "quota_resume")
        .unwrap();
    let role_starts: Vec<&Value> = records
        .iter()
        .filter(|r| r["event"] == "role_start")
        .collect();
    assert_eq!(role_starts.len(), 2);

    let first_attempt = role_starts[0]["attempt_id"].as_str().unwrap();
    assert_eq!(quota_wait["attempt_id"], first_attempt);
    assert_eq!(quota_wait["wake_at"], "2026-01-01T12:06:00Z");
    assert_eq!(quota_wait["issue"], 4);
    assert_eq!(quota_wait["pr"], 8);
    assert_eq!(quota_resume["attempt_id"], first_attempt);
    assert_eq!(role_starts[1]["retry_of"], first_attempt);

    fs::remove_dir_all(dir).unwrap();
}

// @verifies EVENT-LIVE-001/PRE-01 unit
#[test]
fn storage_rejects_symlinks_shared_permissions_checkouts_and_second_lock() {
    // 1. Exclusive lock prevents second writer.
    let dir = unique_temp_dir("lock");
    let _first = FileEventSink::open(&dir).expect("first lock succeeds");
    assert_eq!(
        FileEventSink::open(&dir).err(),
        Some(JournalError::LockUnavailable)
    );
    drop(_first);
    fs::remove_dir_all(&dir).unwrap();

    // 2. Rejects state directory inside a git checkout.
    let repo_dir = unique_temp_dir("inside-git");
    fs::create_dir(repo_dir.join(".git")).unwrap();
    let nested = repo_dir.join("state");
    fs::create_dir(&nested).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&nested, fs::Permissions::from_mode(0o700)).unwrap();
    }
    assert_eq!(
        FileEventSink::open(&nested).err(),
        Some(JournalError::InsideCheckoutRejected)
    );
    fs::remove_dir_all(&repo_dir).unwrap();

    // 3. Rejects symlinks and shared permissions on Unix.
    #[cfg(unix)]
    {
        use std::os::unix::fs::{PermissionsExt, symlink};

        let real_dir = unique_temp_dir("sym-real");
        let link_dir = real_dir.with_file_name("sym-link-dir");
        let _ = fs::remove_file(&link_dir);
        symlink(&real_dir, &link_dir).unwrap();
        assert_eq!(
            FileEventSink::open(&link_dir).err(),
            Some(JournalError::SymlinkRejected)
        );
        fs::remove_file(&link_dir).unwrap();

        let target_file = real_dir.join("other.jsonl");
        fs::write(&target_file, "").unwrap();
        symlink(&target_file, real_dir.join("events.jsonl")).unwrap();
        assert_eq!(
            FileEventSink::open(&real_dir).err(),
            Some(JournalError::SymlinkRejected)
        );
        fs::remove_dir_all(&real_dir).unwrap();

        let shared_dir = unique_temp_dir("shared");
        fs::set_permissions(&shared_dir, fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(
            FileEventSink::open(&shared_dir).err(),
            Some(JournalError::SharedPermissionsRejected)
        );
        fs::remove_dir_all(&shared_dir).unwrap();
    }
}

// @verifies EVENT-LIVE-001/INV-01 unit
#[test]
fn validators_reject_untrusted_identifiers_and_malformed_events() {
    assert!(RepositoryId::parse("example/sandbox").is_ok());
    assert!(RepositoryId::parse("example/sand box").is_err());
    assert!(RepositoryId::parse("../escape").is_err());
    assert!(RepositoryId::parse("no-slash").is_err());

    assert!(Identifier::parse("R1").is_ok());
    assert!(Identifier::parse("attempt_1-a").is_ok());
    assert!(Identifier::parse("").is_err());
    assert!(Identifier::parse("bad/id").is_err());
    assert!(Identifier::parse("secret token").is_err());

    assert!(CommitSha::parse("0123456789abcdef0123456789abcdef01234567").is_ok());
    assert!(CommitSha::parse("not-a-sha").is_err());
    assert!(CommitSha::parse("0123456789ABCDEF0123456789ABCDEF01234567").is_err());

    let sink = FaultingSink {
        lines: Vec::new(),
        fail_on_write_result: false,
        fail_all: false,
    };
    let mut journal = RunJournal::new(
        sink,
        RepositoryId::parse("example/sandbox").unwrap(),
        NonZeroU64::new(4).unwrap(),
        Identifier::parse("R6").unwrap(),
    );
    let now = UtcTimestamp::parse_rfc3339("2026-01-01T12:00:00Z").unwrap();
    // quota_wait requires attempt_id and wake_at.
    assert!(
        journal
            .record(
                now,
                EventRole::Reviewer,
                EventKind::QuotaWait,
                ReasonCode::ProviderReset,
                EventFields::default(),
            )
            .is_err()
    );
    // quota_resume, role_start, write_intent, write_result invariants.
    assert!(
        journal
            .record(
                now,
                EventRole::Reviewer,
                EventKind::QuotaResume,
                ReasonCode::QuotaResumed,
                EventFields::default(),
            )
            .is_err()
    );
    assert!(
        journal
            .record(
                now,
                EventRole::Reviewer,
                EventKind::RoleStart,
                ReasonCode::RoleInvoked,
                EventFields::default(),
            )
            .is_err()
    );
    assert!(
        journal
            .record(
                now,
                EventRole::Scheduler,
                EventKind::WriteIntent,
                ReasonCode::WriteMerge,
                EventFields::default(),
            )
            .is_err()
    );
    assert!(
        journal
            .record(
                now,
                EventRole::Scheduler,
                EventKind::WriteResult,
                ReasonCode::WriteConfirmed,
                EventFields {
                    operation_id: Some(Identifier::parse("op1").unwrap()),
                    ..EventFields::default()
                },
            )
            .is_err()
    );

    // Timestamp round-trip and leap year boundaries.
    let leap = UtcTimestamp::parse_rfc3339("2024-02-29T23:59:59Z").unwrap();
    assert_eq!(leap.to_string(), "2024-02-29T23:59:59Z");
    assert_eq!(
        leap.add_duration(Duration::from_secs(1))
            .unwrap()
            .to_string(),
        "2024-03-01T00:00:00Z"
    );
    assert!(UtcTimestamp::parse_rfc3339("2025-02-29T00:00:00Z").is_err());
    assert!(UtcTimestamp::parse_rfc3339("1969-12-31T23:59:59Z").is_err());
    assert!(UtcTimestamp::from_unix_secs(-1).is_err());
    assert!(UtcTimestamp::now().unix_secs() >= 0);
}

// @verifies EVENT-LIVE-001/POST-02 integration
#[tokio::test]
async fn idle_skipped_retries_and_write_failures_are_recorded_without_leaks() {
    tokio::time::pause();
    let dir = unique_temp_dir("paths");
    let sink = FileEventSink::open(&dir).expect("open private journal");
    let mut journal = RunJournal::new(
        sink,
        RepositoryId::parse("example/sandbox").unwrap(),
        NonZeroU64::new(4).unwrap(),
        Identifier::parse("R7").unwrap(),
    );
    let mut clock = FixedClock::new(UtcTimestamp::parse_rfc3339("2026-01-01T12:00:00Z").unwrap());
    let mut stderr = Vec::new();
    journal.start_run(clock.now()).unwrap();

    // 1. SkippedNotGreen, SkippedInProgress, SkippedNeedsHuman, and Idle decisions.
    let mut gh = SyntheticGh {
        snapshots: VecDeque::from([
            Ok(Snapshot {
                prs: vec![PullRequest {
                    number: 10,
                    state: PrState::Approved,
                    green: false,
                    round: 1,
                }],
                issues: vec![],
            }),
            Ok(Snapshot {
                prs: vec![],
                issues: vec![(11, IssueState::InProgress)],
            }),
            Ok(Snapshot {
                prs: vec![],
                issues: vec![(12, IssueState::NeedsHuman)],
            }),
            Ok(Snapshot::default()),
            // 5. Revise with retry on InvalidOutput, then write failure with sentinel.
            Ok(Snapshot {
                prs: vec![PullRequest {
                    number: 13,
                    state: PrState::NeedsRevision,
                    green: false,
                    round: 1,
                }],
                issues: vec![],
            }),
        ]),
        apply_error: Some("token=WRITE_SECRET_SENTINEL".into()),
        ..Default::default()
    };
    let mut reviewer = ScriptedReviewer {
        responses: VecDeque::new(),
        usage: None,
    };
    let mut worker = ScriptedWorker {
        responses: VecDeque::from([
            Err(HarnessError::InvalidOutput(
                "bad json WRITE_SECRET_SENTINEL".into(),
            )),
            Ok(implemented_output("Revised PR 13")),
        ]),
        usage: Some(TokenUsage {
            input_tokens: None,
            output_tokens: Some(42),
        }),
        calls: 0,
    };

    for _ in 0..4 {
        Policy::default()
            .tick_recorded(
                &mut gh,
                &mut reviewer,
                &mut worker,
                &mut journal,
                &mut clock,
                &mut stderr,
            )
            .await
            .unwrap();
    }

    let err = Policy::default()
        .tick_recorded(
            &mut gh,
            &mut reviewer,
            &mut worker,
            &mut journal,
            &mut clock,
            &mut stderr,
        )
        .await
        .unwrap_err();
    assert_eq!(err, RecordedTickError::GitHub(ReasonCode::WriteFailed));

    let raw = fs::read_to_string(dir.join("events.jsonl")).unwrap();
    assert!(!raw.contains("WRITE_SECRET_SENTINEL"));
    assert!(
        !String::from_utf8(stderr)
            .unwrap()
            .contains("WRITE_SECRET_SENTINEL")
    );

    let records = read_jsonl(&dir.join("events.jsonl"));
    let decision_reasons: Vec<&str> = records
        .iter()
        .filter(|r| r["event"] == "decision")
        .map(|r| r["reason"].as_str().unwrap())
        .collect();
    assert_eq!(
        decision_reasons,
        vec![
            "skipped_not_green",
            "skipped_in_progress",
            "skipped_needs_human",
            "idle",
            "revision_requested",
        ]
    );
    let retry_starts: Vec<&Value> = records
        .iter()
        .filter(|r| r["event"] == "role_start")
        .collect();
    assert_eq!(retry_starts.len(), 2);
    assert_eq!(retry_starts[1]["retry_of"], retry_starts[0]["attempt_id"]);

    let write_res = records
        .iter()
        .find(|r| r["event"] == "write_result")
        .unwrap();
    assert_eq!(write_res["outcome"], "failed");

    fs::remove_dir_all(dir).unwrap();
}

// @verifies EVENT-LIVE-001/PRE-01 integration
#[test]
fn offline_simulate_never_creates_journal_files() {
    let dir = unique_temp_dir("offline");
    let status = std::process::Command::new(env!("CARGO_BIN_EXE_agent-orchestrator"))
        .arg("--simulate")
        .current_dir(&dir)
        .status()
        .expect("run --simulate");
    assert!(status.success());
    assert!(!dir.join("events.jsonl").exists());
    assert!(!dir.join("scheduler.lock").exists());
    fs::remove_dir_all(dir).unwrap();
}

struct MinimalGh {
    snapshots: VecDeque<Snapshot>,
    fail_apply: bool,
    writes: usize,
}
impl GitHub for MinimalGh {
    type Error = ();
    async fn snapshot(&mut self) -> Result<Snapshot, ()> {
        self.snapshots.pop_front().ok_or(())
    }
    async fn apply(&mut self, _change: Change) -> Result<(), ()> {
        self.writes += 1;
        if self.fail_apply { Err(()) } else { Ok(()) }
    }
}
struct MinimalReviewer(VecDeque<Result<ReviewOutput, HarnessError>>);
impl Reviewer for MinimalReviewer {
    async fn review(&mut self, _pr: u64) -> Result<ReviewOutput, HarnessError> {
        self.0.pop_front().unwrap()
    }
}
struct MinimalWorker(VecDeque<Result<ImplementerOutput, HarnessError>>);
impl Implementer for MinimalWorker {
    async fn implement(&mut self, _issue: u64) -> Result<ImplementerOutput, HarnessError> {
        self.0.pop_front().unwrap()
    }
    async fn revise(&mut self, _pr: u64) -> Result<ImplementerOutput, HarnessError> {
        self.0.pop_front().unwrap()
    }
}

fn revise_output() -> ReviewOutput {
    ReviewOutput {
        schema_version: Version::V1,
        summary: "Fix edge case".into(),
        verdict: Verdict::Revise,
        blockers: vec![ReviewBlocker {
            file: "src/lib.rs".into(),
            line: std::num::NonZeroU32::MIN,
            comment: "Handle empty input".into(),
        }],
        nits: vec![],
    }
}

fn hold_output(status: ImplementationStatus) -> ImplementerOutput {
    let blocked = status == ImplementationStatus::Blocked;
    ImplementerOutput {
        schema_version: Version::V1,
        status,
        summary: "Needs maintainer input".into(),
        verification: vec![],
        remaining_risks: vec!["Remaining work".into()],
        blockers: if blocked {
            vec!["Ambiguous spec".into()]
        } else {
            vec![]
        },
        requires_human_input: blocked,
    }
}

// @verifies EVENT-LIVE-001/POST-01 unit
// @verifies EVENT-LIVE-001/POST-02 integration
#[tokio::test]
async fn merge_review_verdicts_hold_work_command_retries_and_defaults_are_recorded() {
    tokio::time::pause();
    let dir = unique_temp_dir("full-branches");
    let sink = FileEventSink::open(&dir).expect("open private journal");
    let repo = RepositoryId::parse("example/sandbox").unwrap();
    assert_eq!(repo.as_str(), "example/sandbox");
    let sha = CommitSha::parse("0123456789abcdef0123456789abcdef01234567").unwrap();
    assert_eq!(sha.as_str().len(), 40);

    let mut journal = RunJournal::new(
        sink,
        repo,
        NonZeroU64::new(4).unwrap(),
        Identifier::parse("R8").unwrap(),
    );
    journal.link_issue_pr(NonZeroU64::new(4).unwrap(), NonZeroU64::new(8).unwrap());
    let mut clock = FixedClock::new(UtcTimestamp::parse_rfc3339("2026-04-30T12:00:00Z").unwrap());
    let mut stderr = Vec::new();
    journal.start_run(clock.now()).unwrap();
    assert_eq!(journal.last_seq(), 1);

    let mut gh = MinimalGh {
        snapshots: VecDeque::from([
            // 1. Merge approved PR 8 (uses default apply_recorded).
            Snapshot {
                prs: vec![PullRequest {
                    number: 8,
                    state: PrState::Approved,
                    green: true,
                    round: 1,
                }],
                issues: vec![],
            },
            // 2. Review -> Revise (round < max_rounds).
            Snapshot {
                prs: vec![PullRequest {
                    number: 8,
                    state: PrState::AwaitingReview,
                    green: true,
                    round: 1,
                }],
                issues: vec![],
            },
            // 3. Review -> Revise (round == max_rounds -> NeedsHuman).
            Snapshot {
                prs: vec![PullRequest {
                    number: 8,
                    state: PrState::AwaitingReview,
                    green: true,
                    round: 4,
                }],
                issues: vec![],
            },
            // 4. Implement -> Blocked (HoldWork), after one CommandFailed backoff retry.
            Snapshot {
                prs: vec![],
                issues: vec![(4, IssueState::Ready)],
            },
            // 5. Implement -> Incomplete (HoldWork).
            Snapshot {
                prs: vec![],
                issues: vec![(5, IssueState::Ready)],
            },
            // 6. Review -> InvalidOutput twice -> escalates with InvalidOutput.
            Snapshot {
                prs: vec![PullRequest {
                    number: 9,
                    state: PrState::AwaitingReview,
                    green: true,
                    round: 1,
                }],
                issues: vec![],
            },
            // 7. PR NeedsHuman -> SkippedNeedsHuman idle decision.
            Snapshot {
                prs: vec![PullRequest {
                    number: 9,
                    state: PrState::NeedsHuman,
                    green: false,
                    round: 1,
                }],
                issues: vec![],
            },
        ]),
        fail_apply: false,
        writes: 0,
    };

    let mut reviewer = MinimalReviewer(VecDeque::from([
        Ok(revise_output()),
        Ok(revise_output()),
        Err(HarnessError::InvalidOutput("bad1".into())),
        Err(HarnessError::InvalidOutput("bad2".into())),
    ]));
    let mut worker = MinimalWorker(VecDeque::from([
        Err(HarnessError::CommandFailed {
            code: Some(1),
            stderr: "transient".into(),
        }),
        Ok(hold_output(ImplementationStatus::Blocked)),
        Ok(hold_output(ImplementationStatus::Incomplete)),
    ]));

    let policy = Policy::default();
    for _ in 0..7 {
        policy
            .tick_recorded(
                &mut gh,
                &mut reviewer,
                &mut worker,
                &mut journal,
                &mut clock,
                &mut stderr,
            )
            .await
            .unwrap();
    }

    // 8. Default classify_error on snapshot failure.
    let err = policy
        .tick_recorded(
            &mut gh,
            &mut reviewer,
            &mut worker,
            &mut journal,
            &mut clock,
            &mut stderr,
        )
        .await
        .unwrap_err();
    assert_eq!(err, RecordedTickError::GitHub(ReasonCode::WriteFailed));

    // Verify interrupted-attempt lookup via issue-only key when linked to PR.
    journal.set_interrupted_attempt(
        EventRole::Implementer,
        NonZeroU64::new(4),
        None,
        Identifier::parse("int1").unwrap(),
    );
    assert_eq!(
        journal.take_interrupted_attempt(EventRole::Implementer, None, NonZeroU64::new(8)),
        Some(Identifier::parse("int1").unwrap())
    );

    assert_eq!(gh.writes, 6);
    let records = read_jsonl(&dir.join("events.jsonl"));
    assert!(records.iter().any(|r| r["reason"] == "write_merge"));
    assert!(records.iter().any(|r| r["reason"] == "write_hold_work"));
    assert!(records.iter().any(|r| r["reason"] == "retry_backoff"));
    assert!(records.iter().any(|r| r["reason"] == "skipped_needs_human"));
    assert!(records.iter().any(|r| r["outcome"] == "blocked"));
    assert!(records.iter().any(|r| r["outcome"] == "needs_human"));

    fs::remove_dir_all(dir).unwrap();
}

// @verifies EVENT-LIVE-001/PRE-01 unit
// @verifies EVENT-LIVE-001/INV-01 unit
#[test]
fn storage_and_timestamp_edge_cases_fail_closed() {
    // Nonexistent state dir and file-as-state-dir.
    let dir = unique_temp_dir("edge-storage");
    let missing = dir.join("does-not-exist");
    assert_eq!(
        FileEventSink::open(&missing).err(),
        Some(JournalError::UnsafeStateDir)
    );
    let file_as_dir = dir.join("regular-file");
    fs::write(&file_as_dir, "x").unwrap();
    assert_eq!(
        FileEventSink::open(&file_as_dir).err(),
        Some(JournalError::UnsafeStateDir)
    );

    // events.jsonl as directory is rejected.
    let bad_journal_dir = unique_temp_dir("journal-is-dir");
    fs::create_dir(bad_journal_dir.join("events.jsonl")).unwrap();
    assert_eq!(
        FileEventSink::open(&bad_journal_dir).err(),
        Some(JournalError::UnsafeStateDir)
    );
    fs::remove_dir_all(&bad_journal_dir).unwrap();

    // Shared permissions on existing events.jsonl are rejected on Unix.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let shared_file_dir = unique_temp_dir("shared-file");
        let events_path = shared_file_dir.join("events.jsonl");
        fs::write(&events_path, "").unwrap();
        fs::set_permissions(&events_path, fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(
            FileEventSink::open(&shared_file_dir).err(),
            Some(JournalError::SharedPermissionsRejected)
        );
        fs::remove_dir_all(&shared_file_dir).unwrap();
    }

    fs::remove_dir_all(&dir).unwrap();

    // Timestamp serde deserialize, SystemClock, and malformed inputs.
    let ts: UtcTimestamp = serde_json::from_str("\"2026-06-15T08:30:45Z\"").unwrap();
    assert_eq!(ts.to_string(), "2026-06-15T08:30:45Z");
    assert!(serde_json::from_str::<UtcTimestamp>("\"2026-13-01T00:00:00Z\"").is_err());
    assert!(UtcTimestamp::parse_rfc3339("2026-01-01 12:00:00Z").is_err());
    assert!(UtcTimestamp::parse_rfc3339("202a-01-01T12:00:00Z").is_err());
    assert!(UtcTimestamp::parse_rfc3339("2026-04-31T00:00:00Z").is_err());
    assert!(UtcTimestamp::parse_rfc3339("2026-00-01T00:00:00Z").is_err());
    assert!(UtcTimestamp::parse_rfc3339("2026-01-01T24:00:00Z").is_err());
    let mut sys = SystemClock;
    assert!(sys.now().unix_secs() >= 0);
}

// @verifies EVENT-LIVE-001/POST-02 integration
// @verifies EVENT-LIVE-001/ERR-01 integration
#[tokio::test]
async fn uncertain_write_outcome_records_unknown_and_blocks_repeat_until_reconciled() {
    let dir = unique_temp_dir("uncertain-write");
    let sink = FileEventSink::open(&dir).expect("open private journal");
    let mut journal = RunJournal::new(
        sink,
        RepositoryId::parse("example/sandbox").unwrap(),
        NonZeroU64::new(4).unwrap(),
        Identifier::parse("R9").unwrap(),
    );
    let mut clock = FixedClock::new(UtcTimestamp::parse_rfc3339("2026-01-01T12:00:00Z").unwrap());
    let mut stderr = Vec::new();
    journal.start_run(clock.now()).unwrap();

    // GitHub creates PR 8, then the response times out (uncertain outcome).
    let mut gh = SyntheticGh {
        snapshots: VecDeque::from([
            Ok(Snapshot {
                issues: vec![(4, IssueState::Ready)],
                prs: vec![],
            }),
            Ok(Snapshot {
                issues: vec![(4, IssueState::Ready)],
                prs: vec![],
            }),
            Ok(Snapshot::default()),
        ]),
        apply_error: Some("response timeout after PR creation".into()),
        uncertain_apply_error: true,
        ..Default::default()
    };
    let mut reviewer = ScriptedReviewer {
        responses: VecDeque::new(),
        usage: None,
    };
    let mut worker = ScriptedWorker {
        responses: VecDeque::from([
            Ok(implemented_output("Created PR 8")),
            Ok(implemented_output("Must not repeat before reconciliation")),
        ]),
        usage: None,
        calls: 0,
    };

    let err = Policy::default()
        .tick_recorded(
            &mut gh,
            &mut reviewer,
            &mut worker,
            &mut journal,
            &mut clock,
            &mut stderr,
        )
        .await
        .unwrap_err();
    assert_eq!(err, RecordedTickError::GitHub(ReasonCode::WriteUnknown));
    assert!(!journal.is_degraded());
    assert!(journal.has_unresolved_operations());
    assert_eq!(journal.unresolved_operations().len(), 1);
    let unresolved_op = journal.unresolved_operations()[0].clone();

    let records = read_jsonl(&dir.join("events.jsonl"));
    let write_res = records
        .iter()
        .find(|r| r["event"] == "write_result")
        .unwrap();
    assert_eq!(write_res["outcome"], "unknown");
    assert_eq!(write_res["reason"], "write_unknown");
    assert_eq!(write_res["operation_id"], unresolved_op.as_str());

    // Subsequent tick must be blocked before snapshot, worker, or repeating the write.
    let blocked = Policy::default()
        .tick_recorded(
            &mut gh,
            &mut reviewer,
            &mut worker,
            &mut journal,
            &mut clock,
            &mut stderr,
        )
        .await
        .unwrap_err();
    assert_eq!(
        blocked,
        RecordedTickError::Journal(JournalError::UnresolvedOperation)
    );
    assert_eq!(gh.snapshot_calls, 1);
    assert_eq!(gh.apply_calls, 1);
    assert_eq!(worker.calls, 1);

    // After GitHub reconciliation observes PR 8 and clears the unresolved operation, scheduling resumes.
    assert!(journal.reconcile_operation(&unresolved_op));
    assert!(!journal.has_unresolved_operations());
    gh.snapshots = VecDeque::from([Ok(Snapshot::default())]);
    gh.apply_error = None;
    tokio::time::pause();
    Policy::default()
        .tick_recorded(
            &mut gh,
            &mut reviewer,
            &mut worker,
            &mut journal,
            &mut clock,
            &mut stderr,
        )
        .await
        .unwrap();
    assert_eq!(gh.snapshot_calls, 2);

    fs::remove_dir_all(dir).unwrap();
}

// @verifies EVENT-LIVE-001/PRE-01 unit
#[cfg(unix)]
#[test]
fn storage_rejects_symlink_in_parent_directory_before_creating_files() {
    use std::os::unix::fs::{PermissionsExt, symlink};

    let root = unique_temp_dir("parent-symlink");
    let real_parent = root.join("real");
    let private_dir = real_parent.join("private");
    fs::create_dir_all(&private_dir).unwrap();
    fs::set_permissions(&real_parent, fs::Permissions::from_mode(0o700)).unwrap();
    fs::set_permissions(&private_dir, fs::Permissions::from_mode(0o700)).unwrap();

    let link_parent = root.join("link");
    symlink(&real_parent, &link_parent).unwrap();
    let through_symlink = link_parent.join("private");

    assert_eq!(
        FileEventSink::open(&through_symlink).err(),
        Some(JournalError::SymlinkRejected)
    );
    assert!(!private_dir.join("scheduler.lock").exists());
    assert!(!private_dir.join("events.jsonl").exists());

    fs::remove_dir_all(&root).unwrap();
}

// @verifies EVENT-LIVE-001/POST-01 unit
#[test]
fn derived_attempt_and_operation_ids_stay_bounded_at_max_run_id_and_digit_boundary() {
    let max_run_id = Identifier::parse(&"r".repeat(64)).unwrap();
    let sink = FaultingSink {
        lines: Vec::new(),
        fail_on_write_result: false,
        fail_all: false,
    };
    let mut journal = RunJournal::new(
        sink,
        RepositoryId::parse("example/sandbox").unwrap(),
        NonZeroU64::new(4).unwrap(),
        max_run_id,
    );

    let mut attempts = std::collections::BTreeSet::new();
    let mut ops = std::collections::BTreeSet::new();
    for _ in 0..12 {
        let att = journal.next_attempt_id().expect("attempt id within limit");
        let op = journal
            .next_operation_id()
            .expect("operation id within limit");
        assert!(att.as_str().len() <= 64);
        assert!(op.as_str().len() <= 64);
        assert!(attempts.insert(att));
        assert!(ops.insert(op));
    }
    assert_eq!(attempts.len(), 12);
    assert_eq!(ops.len(), 12);
}

// @verifies EVENT-LIVE-001/POST-02 integration
// @verifies EVENT-LIVE-001/ERR-01 integration
#[tokio::test]
async fn default_write_error_classifier_fails_closed_until_reconciled() {
    let dir = unique_temp_dir("default-write-unknown");
    let sink = FileEventSink::open(&dir).expect("open private journal");
    let mut journal = RunJournal::new(
        sink,
        RepositoryId::parse("example/sandbox").unwrap(),
        NonZeroU64::new(4).unwrap(),
        Identifier::parse("R10").unwrap(),
    );
    let mut clock = FixedClock::new(UtcTimestamp::parse_rfc3339("2026-01-01T12:00:00Z").unwrap());
    let mut stderr = Vec::new();
    journal.start_run(clock.now()).unwrap();

    // MinimalGh uses the default GitHub::classify_write_error implementation.
    let mut gh = MinimalGh {
        snapshots: VecDeque::from([
            Snapshot {
                prs: vec![PullRequest {
                    number: 8,
                    state: PrState::Approved,
                    green: true,
                    round: 1,
                }],
                issues: vec![],
            },
            Snapshot {
                prs: vec![PullRequest {
                    number: 8,
                    state: PrState::Approved,
                    green: true,
                    round: 1,
                }],
                issues: vec![],
            },
        ]),
        fail_apply: true,
        writes: 0,
    };
    let mut reviewer = MinimalReviewer(VecDeque::new());
    let mut worker = MinimalWorker(VecDeque::new());

    let err = Policy::default()
        .tick_recorded(
            &mut gh,
            &mut reviewer,
            &mut worker,
            &mut journal,
            &mut clock,
            &mut stderr,
        )
        .await
        .unwrap_err();
    assert_eq!(err, RecordedTickError::GitHub(ReasonCode::WriteUnknown));
    assert!(journal.has_unresolved_operations());
    assert_eq!(gh.writes, 1);

    let records = read_jsonl(&dir.join("events.jsonl"));
    let write_res = records
        .iter()
        .find(|r| r["event"] == "write_result")
        .unwrap();
    assert_eq!(write_res["outcome"], "unknown");
    assert_eq!(write_res["reason"], "write_unknown");

    // Subsequent dispatch must remain blocked until reconciliation clears the operation.
    let blocked = Policy::default()
        .tick_recorded(
            &mut gh,
            &mut reviewer,
            &mut worker,
            &mut journal,
            &mut clock,
            &mut stderr,
        )
        .await
        .unwrap_err();
    assert_eq!(
        blocked,
        RecordedTickError::Journal(JournalError::UnresolvedOperation)
    );
    assert_eq!(gh.writes, 1);

    let op_id = journal.unresolved_operations()[0].clone();
    assert!(journal.reconcile_operation(&op_id));
    assert!(!journal.has_unresolved_operations());

    gh.snapshots = VecDeque::from([Snapshot::default()]);
    gh.fail_apply = false;
    tokio::time::pause();
    Policy::default()
        .tick_recorded(
            &mut gh,
            &mut reviewer,
            &mut worker,
            &mut journal,
            &mut clock,
            &mut stderr,
        )
        .await
        .unwrap();

    fs::remove_dir_all(dir).unwrap();
}
