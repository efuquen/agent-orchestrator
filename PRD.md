# PRD: agent-orchestrator

**Version:** 1.3\
**Status:** Draft  
**Date:** December 30, 2026  

---

## 1. Executive Summary & Goals

### Problem Statement
Running autonomous coding loops across rolling AI subscription quotas (e.g., Antigravity Neon, Codex Astra) is brittle when relying on stateless CI runners or UI-heavy desktop orchestrators. Existing tools either lack unattended auto-merge authority, fail to distinguish between code failures and rolling quota exhaustion, or lock workflows to a single AI provider.

### Solution
Build a lightweight, headless, **single-binary Rust orchestrator daemon** (`agent-orchestrator`) powered by `tokio` and `schemars` that uses **GitHub Issues, Pull Requests, and Labels as the single source of truth (state machine)**. The daemon coordinates two decoupled, swappable AI roles—a **Planner/Reviewer** (e.g., Codex Astra) and an **Implementer** (e.g., Antigravity Neon)—to autonomously execute an entire GitHub Milestone, handle multi-turn PR review feedback, merge approved PRs, and gracefully sleep/resume across quota reset windows.

### Core Objectives
* **Single-Binary Deployment:** Ship one static binary to a headless Linux box or Mac mini with zero `venv`/runtime drift across `launchd`/`systemd` units.
* **Single-Source-of-Truth Schemas:** Generate `review.schema.json`, `planner.schema.json` and `implementer.schema.json` directly from Rust structs via `schemars` so internal state types, prompts, and CLI `--output-schema` contracts cannot drift.
* **Crash- & Quota-Resilient State:** Zero hidden local state required to survive daemon restarts, machine reboots, or multi-hour quota pauses.
* **Harness Agnosticism:** Swap AI CLIs (Codex, Antigravity `agy`, Claude Code, or local models) via `config.toml` without rewriting prompts, skills, or state-machine logic.
* **Strict Separation of Duties:** Separate bot identities/tokens and isolated contexts so no agent self-approves its own code.
* **Safe Unattended Loops:** Hard guardrails against review ping-pong, backlog flooding, and runaway token burn.

---

## 2. Architecture & Component Overview

```
┌─────────────────────────────────────────────────────────────────┐
│                   GitHub (Source of Truth)                      │
│  Milestone Issues  │  PRs & Review Threads  │  Labels  │  CI    │
└──────────────▲───────────────────────────────────▲──────────────┘
               │ (Implementer App)                 │ (Reviewer App)
┌──────────────┴───────────────────────────────────┴──────────────┐
│     agent-orchestrator (Rust / tokio / single binary)           │
│  • State Machine Loop (merge → review → revise → implement)     │
│  • Quota Classifier & tokio::time::sleep Backoff Scheduler      │
│  • Git Worktree Manager & schemars / serde_json Validator       │
└──────────────┬───────────────────────────────────┬──────────────┘
               │                                   │
     ┌─────────▼─────────┐               ┌─────────▼─────────┐
     │ Implementer       │               │ Planner / Reviewer│
     │ Trait Adapter     │               │ Trait Adapter     │
     │ (e.g., agy/Neon)  │               │ (e.g., codex/Astra│
     └───────────────────┘               └───────────────────┘
```

### Key Boundaries
* **Development vs. Execution:** Build and test the orchestrator repository inside an interactive IDE (e.g., Antigravity), then deploy the compiled release binary standalone via `launchd` (macOS) or `systemd` (Linux) so it survives IDE restarts.
* **Deterministic Verification:** Linting, building, and unit tests run in GitHub Actions CI. Neither agent is trusted solely on self-reported test success.
* **Subprocess-First GitHub/Git Integration:** Shell out cleanly to `gh` and `git` via `tokio::process::Command` with isolated configuration. The scheduler supplies a short-lived installation token only to the GitHub or Git operation that needs it. Keep App keys and tokens out of harnesses.

---

### Workflow plugins and authority

Operators may supply a trusted local Markdown workflow independently of the
AI harness. The first supported layout is [dev-plugin](https://github.com/efuquen/dev-plugin).
The orchestrator owns Git operations, labels, issue creation, reviews posted
to GitHub and merges. Agents supply proposed decisions or worktree edits.
A skill cannot grant permission. Live adapters in M2 must enforce isolation
outside the prompt and require explicit, repository-scoped authorization for
external writes, including unattended merges. GitHub remains authoritative
for execution. ROADMAP.md records product intent only.

### Offline previews and response validation

* Choose one of `--simulate`, `--print-prompt planner|implementer|reviewer`,
  `--validate-output ROLE` or `--emit-schemas`. Only the first two accept `--config PATH`.
* Without a profile, use mock roles and no plugin. The [example](dev.toml)
  assigns dev-spec and dev-track to planning, dev-implement and verification
  to implementation, and specification and verification to review. Both
  implementation and review include dev-doc-review. Keep dev-pr and
  dev-bootstrap for interactive use.
* Resolve an enabled plugin relative to the profile. Match plugin.json
  version exactly, load rules/AGENTS.md and read selected skills from
  `skills/<name>/SKILL.md`. Reject traversal, duplicate names per role,
  missing resources, unknown configuration fields and escaping symlinks
  before output. Disabled plugins contribute no context.
* Compose role limits, plugin rules, ordered skill bodies, optional working
  directory AGENTS.md, synthetic task, then the Rust-derived output schema
  for the selected role. Do not execute plugin code or follow links.
* Exercise the real scheduler with a synthetic issue, green CI, blocking
  review, revision, virtual quota pause, fresh snapshot, approval, merge and
  simulated planner completion. Preview commands perform local reads only.
  No live authorization, provider invocation or credential access is needed.

See the [draft requirement](specifications/requirements/REQ-PREVIEW-001.md) and
[CLI contract](specifications/contracts/PREVIEW-CLI-001.yaml).

---

## 3. Recommended Rust Crate Stack

| Purpose | Crate | Role |
| :--- | :--- | :--- |
| **Async Runtime & Subprocesses** | `tokio` (`process`, `time`, `rt-multi-thread`, `macros`) | Async execution of `gh`, `git`, `agy`, and `codex`, plus `tokio::time::sleep` for quota backoff. |
| **Config & Serialization** | `serde`, `serde_json`, `toml` | Typed `config.toml` parsing and strict deserialization of reviewer/planner JSON outputs. |
| **Schema Generation** | `schemars` | Generates all three role contracts via `--emit-schemas`. |
| **Errors & Diagnostics** | `thiserror`, `anyhow`, `tracing`, `tracing-subscriber` | Structured logging and explicit `HarnessError::QuotaExhausted` separation. |
| **CLI Interface** | `clap` (`derive`) | Offline modes include `--emit-schemas`, `--simulate`, `--print-prompt` and `--validate-output`. Live `--dry-run` is planned for M2. |

---

## 4. State Machine & Loop Priority

### Label Taxonomy
All entities use mutually exclusive `state:*` labels mapped to Rust `enum`s in `src/state.rs`:

| Entity | Label | Meaning |
| :--- | :--- | :--- |
| **Issue** | `state:ready` | Queued and ready for the Implementer to claim. |
| **Issue** | `state:in-progress` | Actively being implemented in a worktree / has an open PR. |
| **PR** | `state:awaiting-review` | Head commit pushed; waiting for CI green and Reviewer pass. |
| **PR** | `state:needs-revision` | Reviewer requested changes (`BLOCKER` items present). |
| **PR** | `state:approved` | Reviewer issued `APPROVE` with zero unresolved `BLOCKER`s. |
| **PR / Issue** | `state:needs-human` | Escalated (exceeded `MAX_ROUNDS`, unrecoverable error, or ambiguous spec). |

### Execution Priority (Drain In-Flight Work First)
The following describes the target live loop. Offline ticks propose changes against
a mock repository. Validate all role outputs before requesting any action.
INCOMPLETE and BLOCKED place the original issue or PR on hold for human
inspection with its report. Only IMPLEMENTED permits the publish steps below,
subject to independent worktree checks and the configured permissions.
On every poll tick, the daemon evaluates work in strict priority order:
1. **Merge:** If any PR has `state:approved` and CI is green → squash-merge (`gh pr merge --squash --delete-branch`), close linked issue, and trigger the **Planner** pass to propose issues, request completion checks, wait or ask for a decision.
2. **Review:** If any PR has `state:awaiting-review` and CI is green → run **Reviewer** in read-only mode on `gh pr diff`, CI logs, issue spec, and `AGENTS.md`.
   * If `Verdict::Approve` → swap label to `state:approved`.
   * If `Verdict::Revise` and `round < MAX_ROUNDS` → post structured review comments, increment `round`, swap label to `state:needs-revision`.
   * Else → swap label to `state:needs-human`.
3. **Revise:** If any PR has `state:needs-revision` → run **Implementer** in the PR's worktree with unresolved review comments, commit & push fixes, swap label to `state:awaiting-review`.
4. **Implement:** If any Issue has `state:ready` → swap label to `state:in-progress`, create isolated `git worktree`, run **Implementer**, push branch, open PR with `Closes #N` and `state:awaiting-review`.
5. **Idle:** `tokio::time::sleep(Duration::from_secs(poll_interval_seconds))` (default: `60`).

---

## 5. Harness-Agnostic Trait Contract & Error Types

Any AI CLI can fill either role by implementing thin async traits in `src/harness/mod.rs`:

### 5.1 Standardized Error Hierarchy
```rust
#[derive(Debug, thiserror::Error)]
pub enum HarnessError {
    #[error("quota exhausted; retry after {retry_after:?}")]
    QuotaExhausted { retry_after: std::time::Duration },

    #[error("schema/parse failure: {0}")]
    InvalidOutput(String),

    #[error("process failed (exit {code:?}): {stderr}")]
    CommandFailed { code: Option<i32>, stderr: String },
}
```
* `QuotaExhausted` — Triggers daemon sleep **without** modifying GitHub labels or incrementing `round`.
* `InvalidOutput` — Retries once when a harness emits malformed JSON before escalating.
* `CommandFailed` — Short exponential backoff retry (up to `MAX_RETRIES`), then escalates to `state:needs-human`.

### 5.2 Implementer Trait
* **Inputs:** Isolated `git worktree` path, prompt Markdown (`prompts/implement.md` or `prompts/revise.md`), issue body or unresolved PR review comments, and `AGENTS.md`.
* **Execution:** Write access restricted to the assigned worktree.
* **Outputs:** `Result<ImplementerOutput, HarnessError>` for implementation and revision. Keep worktree changes separate from the report. Treat verification commands as evidence only and never execute their text.

### 5.3 Planner / Reviewer Trait
* **Inputs:** Read-only repo access, `gh pr diff` + CI logs (for review) or Milestone description + repo state (for planning), prompt Markdown (`prompts/review.md` or `prompts/plan.md`), and `AGENTS.md`.
* **Outputs:** `Result<ReviewOutput, HarnessError>` or `Result<PlannerOutput, HarnessError>`.
  * Harnesses with native schema enforcement (e.g., `codex exec --output-schema schemas/review.schema.json`) pass the generated schema file directly.
  * Adapters must extract exactly one JSON object and use `Contract::parse` even when the harness supports native schemas. Treat failures as `InvalidOutput`.

---

## 6. Agent response contracts

Read [Agent contracts](docs/agent-contracts.md) for role decisions, example
payloads, invalid cases and compatibility. [Rust types](src/schemas.rs) define
the format. Generate all three JSON Schemas with `cargo run --locked -- --emit-schemas`.
Prompts include the corresponding schema and field descriptions.

| Role | Response | Decision boundary |
| --- | --- | --- |
| Planner | `PlannerOutput` | Propose work, wait, ask a human or request completion. Reject competing intents. |
| Implementer | `ImplementerOutput` | Report status, summary, checks, remaining risks, blockers and need for human input. Permit publication requests only for IMPLEMENTED with at least one check and all passing. |
| Reviewer | `ReviewOutput` | Explain the verdict in a summary. Only required corrections block approval. Nits may include a file and line. |

All three require the string `schema_version` value `"1"`. Reject unversioned
or unknown revisions, unexpected fields and conflicting decisions. Changing
accepted fields or semantics requires a coordinated version bump. A valid
response does not prove test success, establish milestone completion or
authorize external actions.

Validate one report offline with `--validate-output ROLE` on stdin. Return
nonzero on failure without loading plugins. Only the Rust validator checks
all cross-field invariants. Live adapters remain M2 work and must verify
the current head, CI, open milestone work and available backlog capacity
before performing the corresponding action.

See [REQ-OUTPUT-001](specifications/requirements/REQ-OUTPUT-001.md) and
[OUTPUT-JSON-001](specifications/contracts/OUTPUT-JSON-001.yaml).

---

## 7. Guardrails & Failure-Mode Mitigation

1. **Review Ping-Pong Prevention:** Only non-empty `blockers` can trigger `Verdict::Revise`. Items in `nits` are posted for visibility/optional follow-up but never block merging.
2. **Hard Revision Cap:** `MAX_ROUNDS` (default: `4`) per PR. On exhaustion, swap label to `state:needs-human`.
3. **Backlog Flood Protection:** `MAX_OPEN_READY_ISSUES` (default: `2`). The Planner will not spawn new issues above this cap.
4. **Separate GitHub Identities:** Use [two private GitHub Apps](docs/github-apps.md), one for implementation and one for review and planning. Reject shared Apps, personal credentials and user access tokens. Verify independent approval under sandbox branch protection.
5. **Quota Sleep Hygiene:** If a reset timestamp is parsed from stderr, sleep until that timestamp plus a small jitter buffer (e.g., `+60s`). If no timestamp is provided, use capped exponential backoff (e.g., `5m → 15m → 30m → 60m`) while leaving all GitHub labels untouched.
6. **Optional Provider Fallback:** `config.toml` may define ordered fallback lists per role (e.g., `reviewers = ["codex", "claude"]`) or strictly wait for the primary provider to reset.

---

## 8. Proposed Repository Layout

```text
agent-orchestrator/
├── Cargo.toml
├── config.toml                  # Repo, milestone, role bindings, limits, backoff
├── AGENTS.md                    # Shared repo invariants
├── prompts/
│   ├── implement.md             # Portable task instructions for Implementer
│   ├── revise.md                # Portable PR revision instructions
│   ├── review.md                # Rubric (BLOCKER vs NIT) for Reviewer
│   └── plan.md                  # Milestone auditing & stop criteria for Planner
├── schemas/                     # Generated via `cargo run -- --emit-schemas`
│   ├── implementer.schema.json
│   ├── review.schema.json
│   └── planner.schema.json
├── src/
│   ├── main.rs                  # clap CLI entrypoint, --emit-schemas, poll loop
│   ├── config.rs                # serde/toml config structs
│   ├── state.rs                 # GitHub label state machine & enums
│   ├── github.rs                # gh CLI wrapper (issues, PRs, labels, merge)
│   ├── git.rs                   # Isolated git worktree management
│   ├── schemas.rs               # Rust contracts for all three roles
│   └── harness/
│       ├── mod.rs               # Implementer / Reviewer traits & HarnessError
│       ├── codex.rs             # codex exec --output-schema adapter
│       ├── agy.rs               # Antigravity CLI (agy) adapter
│       └── generic_cli.rs       # Fallback adapter for Claude Code / Ollama / custom CLIs
└── deploy/
    ├── com.user.agent-orchestrator.plist  # macOS launchd service
    └── agent-orchestrator.service         # Linux systemd unit
```

---

## 9. Milestones & Acceptance Criteria

* **M1 — Cargo Scaffold & Mocked Loop:** `Cargo.toml`, `src/schemas.rs` (`--emit-schemas`), `src/state.rs`, and unit tests passing with mocked `gh` and harness adapters (covering `merge → review → revise → implement` and `HarnessError::QuotaExhausted` sleeps).
* **M1.5 — Offline workflow previews:** Run all three prompt previews and a deterministic simulation with and without dev-plugin. Verify role isolation, fail-closed configuration and virtual quota recovery through CLI tests.
* **M1.6 — Agent contracts:** Export all three versioned schemas, match the role previews, validate the documented examples offline, and test holds, contradictions and retries without provider or GitHub calls.
* **M2 — Real Adapters:** Working `src/harness/codex.rs` and `src/harness/agy.rs` adapters with distinct GitHub bot tokens tested against a sandbox repository.
* **M3 — Unattended Milestone Run:** Compile release binary, deploy via `launchd`/`systemd`, and complete a multi-issue Milestone end-to-end with at least one simulated or real quota pause and automatic resume.
