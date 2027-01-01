# How the scheduler works

Start with [the offline CLI](../README.md#try-it) to follow one synthetic
issue through review and merge. The scheduler chooses an action from a
snapshot. A role can report a result, but only the scheduler can ask the
repository adapter to change state.

The [PRD](PRD.md) defines the product goals. Everything through
[recorded ticks](#recorded-ticks) describes code available today.
[Live operation](#proposed-live-operation) is planned.

## Current components

Arrows show calls. The simulation supplies the repository and roles.
The optional recording path belongs to the Rust library.

```mermaid
flowchart TD
    CLI[Offline CLI] -->|Print prompt| P[Prompt builder]
    CLI -->|Simulate| S[Simulation]
    CLI -->|Validate or export| C[Role contracts]
    S -->|Build prompts| P
    P -->|Get schema| C
    S -->|Run tick| T[Scheduler policy]
    T -->|Read snapshot or apply change| G[In-memory GitHub]
    T -->|Request report| H[Scripted roles]
    T -->|Validate report| C
    T -.->|Recorded ticks only| J[Run journal]
```

[Prompt assembly](../src/prompt.rs) reads an optional local profile and
resolves the plugin relative to it. An enabled plugin must match the pinned
version and supply the requested rules and skills. A missing skill stops
output. Role limits, rules, ordered skills, local agent guidance and the
synthetic task precede the role schema. The simulation reports prompt sizes.
Its scripted verdicts are independent of the text.

[Role types](../src/schemas.rs) drive schema export and validation.
The CLI can validate a single report from stdin without loading a profile.
The scheduler also checks typed reports from [harnesses](../src/harness.rs).
For example, an approval with a blocker fails even if the JSON parses.
See [response examples and compatibility](agent-contracts.md).

## Current scheduling loop

[Snapshot::next_action](../src/state.rs) takes the first eligible item in
the highest priority class. Snapshot order breaks ties. Each tick requests
at most one [change](../src/github.rs).

| Priority | Eligible item | Action |
| --- | --- | --- |
| 1 | Approved PR with green CI | Merge |
| 2 | PR awaiting review with green CI | Review |
| 3 | PR needing revision, regardless of CI | Revise |
| 4 | Ready issue | Implement |
| 5 | No eligible work | Sleep for 60 seconds by default |

The caller starts each tick. A quota wait ends the tick without applying
a change. The next snapshot can select different work.

```mermaid
sequenceDiagram
    participant C as Caller
    participant S as Scheduler
    participant G as Repository
    participant R as Selected role
    C->>S: Start tick
    S->>G: Read snapshot
    G-->>S: Issues and PRs
    alt Idle
        S->>S: Wait for poll interval
    else Green approved PR
        S->>G: Request merge
    else Role needed
        S->>R: Implement, revise or review
        alt Quota exhausted
            R-->>S: Retry delay
            S->>S: Sleep for supplied delay
        else Report returned
            R-->>S: Typed report
            S->>S: Validate and decide
            S->>G: Apply decision after validation and retries
        end
    end
    S-->>C: End tick
```

Within a tick, invalid output gets one retry. Command failures have a
separate retry count with default delays of 1, 2 and 4 seconds. Exhausting
either budget requests escalation on the original issue or PR. Repository
errors propagate to the caller. [Scheduler tests](../tests/scheduler.rs)
exercise priority and delays using synthetic snapshots and virtual time.

## Current review and revision cycle

In the [simulation](../src/simulation.rs), implementing issue 1 opens PR 2
at round zero. A blocking review increments the round. Pushing a revision
returns the PR to review. The following sequence spans several ticks.

```mermaid
sequenceDiagram
    participant S as Scheduler
    participant G as Mock GitHub
    participant R as Reviewer
    participant I as Implementer
    S->>R: Review green PR 2
    R-->>S: Revise with blocker
    S->>G: Request revision
    S->>I: Revise PR 2
    I-->>S: Implemented with passing checks
    S->>G: Push revision and await review
    S->>R: Review updated PR
    R-->>S: Quota exhausted
    S->>S: Wait 300 virtual seconds
    S->>G: Read fresh snapshot
    G-->>S: PR 2 still eligible
    S->>R: Review PR 2
    R-->>S: Approve
    S->>G: Record approval
    S->>G: Merge on next eligible tick
```

A revision request at the round limit (four by default) goes to human
review. An incomplete or blocked implementation produces a hold with its
report on the original resource. Only a valid IMPLEMENTED report can
request a PR or revision push.

After the mock merge closes issue 1, the simulation checks a scripted
planner proposal. `Snapshot::can_complete` requires a completion request
and a complete snapshot with no open issues or PRs. A positive result
grants no write authority.

## Recorded ticks

Library callers can use `Policy::tick_recorded` with a [run journal](../src/event.rs).
The offline simulation uses `tick` and creates no journal. The journal
correlates attempts, quota waits and writes in append order. Typed fields
restrict what can be stored. Prompts, credentials and raw provider errors
stay out of events and diagnostics.

If the journal cannot record dispatch, the scheduler stops before writing.
If a write may have succeeded, the default adapter classifies the outcome
as unknown. Unresolved operations block subsequent recorded ticks until
the caller reconciles them against GitHub. Losing the result during append
degrades the journal and stops further dispatch. A missing result never
authorizes replay. See [failure tests](../tests/event_journal.rs) and
[EVENT-LIVE-001](../specifications/contracts/EVENT-LIVE-001.yaml).

## Proposed live operation

The [roadmap](../ROADMAP.md) tracks sandbox delivery and deployment.
These proposals describe the intended adapters. The current CLI has no
live polling mode. The proposed paths below are design sketches.

* **Development vs. Execution:** Build and test the orchestrator repository inside an interactive IDE (e.g., Antigravity), then deploy the compiled release binary standalone via `launchd` (macOS) or `systemd` (Linux) so it survives IDE restarts.
* **Deterministic Verification:** Linting, building, and unit tests run in GitHub Actions CI. Neither agent is trusted solely on self-reported test success.
* **Subprocess-First GitHub/Git Integration:** Shell out cleanly to `gh` and `git` via `tokio::process::Command` with isolated configuration. The scheduler supplies a short-lived installation token only to the GitHub or Git operation that needs it. Keep App keys and tokens out of harnesses.

### Proposed GitHub labels

Live entities will use mutually exclusive `state:*` labels mapped to Rust `enum`s in `src/state.rs`:

| Entity | Label | Meaning |
| :--- | :--- | :--- |
| **Issue** | `state:ready` | Queued and ready for the Implementer to claim. |
| **Issue** | `state:in-progress` | Actively being implemented in a worktree / has an open PR. |
| **PR** | `state:awaiting-review` | Head commit pushed; waiting for CI green and Reviewer pass. |
| **PR** | `state:needs-revision` | Reviewer requested changes (`BLOCKER` items present). |
| **PR** | `state:approved` | Reviewer issued `APPROVE` with zero unresolved `BLOCKER`s. |
| **PR / Issue** | `state:needs-human` | Escalated (exceeded `MAX_ROUNDS`, unrecoverable error, or ambiguous spec). |

### Live execution priority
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

### Proposed harness inputs and outputs

#### Implementer

* **Inputs:** Isolated `git worktree` path, prompt Markdown (`prompts/implement.md` or `prompts/revise.md`), issue body or unresolved PR review comments, and `AGENTS.md`.
* **Execution:** Write access restricted to the assigned worktree.
* **Outputs:** `Result<ImplementerOutput, HarnessError>` for implementation and revision. Keep worktree changes separate from the report. Treat verification commands as evidence only and never execute their text.

#### Planner and reviewer
* **Inputs:** Read-only repo access, `gh pr diff` + CI logs (for review) or Milestone description + repo state (for planning), prompt Markdown (`prompts/review.md` or `prompts/plan.md`), and `AGENTS.md`.
* **Outputs:** `Result<ReviewOutput, HarnessError>` or `Result<PlannerOutput, HarnessError>`.
  * Harnesses with native schema enforcement (e.g., `codex exec --output-schema schemas/review.schema.json`) pass the generated schema file directly.
  * Adapters must extract exactly one JSON object and use `Contract::parse` even when the harness supports native schemas. Treat failures as `InvalidOutput`.

### Candidate dependencies

| Purpose | Crate | Role |
| :--- | :--- | :--- |
| **Async Runtime & Subprocesses** | `tokio` (`process`, `time`, `rt-multi-thread`, `macros`) | Async execution of `gh`, `git`, `agy`, and `codex`, plus `tokio::time::sleep` for quota backoff. |
| **Config & Serialization** | `serde`, `serde_json`, `toml` | Typed `config.toml` parsing and strict deserialization of reviewer/planner JSON outputs. |
| **Schema Generation** | `schemars` | Generates all three role contracts via `--emit-schemas`. |
| **Errors & Diagnostics** | `thiserror`, `anyhow`, `tracing`, `tracing-subscriber` | Structured logging and explicit `HarnessError::QuotaExhausted` separation. |
| **CLI Interface** | `clap` (`derive`) | Offline modes include `--emit-schemas`, `--simulate`, `--print-prompt` and `--validate-output`. Live `--dry-run` is planned for M2. |

### Proposed repository layout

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
