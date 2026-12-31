# agent-orchestrator

A Rust scheduler for the GitHub milestone workflow in [PRD v1.3](PRD.md).
M1.5 lets you rehearse a milestone locally with synthetic data and inspect
exactly what each role would receive. No credentials or installed AI CLIs
are required.

## Try it

```sh
cargo run --locked -- --simulate
cargo run --locked -- --print-prompt reviewer
```

The simulation runs the scheduler against in-memory GitHub and scripted
agents. Watch issue #1 become PR #2, receive a blocking review, get revised,
pause for 300 virtual seconds, then resume, merge and finish planning.
The responses are scripted. Prompt content affects the reported prompt sizes
and does not change the scripted verdicts.

## Check an agent response

Our [agent contract guide](docs/agent-contracts.md) explains each role, valid and
invalid responses, and migration from the earlier unversioned format.
Validate a single JSON object on stdin without a profile or API access.

```sh
echo '{"schema_version":"1","milestone_complete":false,"new_issues":[]}' |
  cargo run --locked -- --validate-output planner
```

This example means wait for work already in progress. Use `implementer` or
`reviewer` to check the other roles. A nonzero exit indicates invalid input.

## Use dev-plugin

With [dev-plugin](https://github.com/efuquen/dev-plugin) checked out at
`../dev-plugin`, try the [development profile](dev.toml).

```sh
cargo run --locked -- --config dev.toml --simulate
cargo run --locked -- --config dev.toml --print-prompt planner
cargo run --locked -- --config dev.toml --print-prompt implementer
cargo run --locked -- --config dev.toml --print-prompt reviewer
```

The path is relative to the TOML file. Run from the target repository root
to include its optional `AGENTS.md`. Use trusted files only. Previews print
their contents to stdout. Skill references are not followed. Harness names
are display labels and no plugin code runs.

Omit `--config` for built-in roles. Setting `enabled = false` preserves role
bindings and skips all plugin reads. A missing enabled skill or unexpected
manifest version fails the whole profile before any prompt is printed.
See [CONTRIBUTING.md](CONTRIBUTING.md) for workflow and version details.

## Local development

Use stable Rust with rustfmt and Clippy. Run from the repository root.

```sh
cargo run --locked -- --emit-schemas
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo build --locked --release
```

Edit [the Rust contracts](src/schemas.rs) and regenerate all three files in
`schemas/` together. Tests detect stale schemas. The scheduler also checks
that REVISE has blockers and APPROVE has none.

## Implementation plan

### M1 · Mocked scheduler

[Policy::tick](src/state.rs) reads one snapshot and selects one action.
Green approved PRs come first, followed by green review candidates,
revision requests, and ready issues. Ties follow snapshot order.
[Tests](tests/scheduler.rs) supply successive snapshots and inspect requested
writes. Tokio's virtual clock covers idle polling, command retries, and quota
pauses. The scheduler accepts an already calculated quota delay.
Command failures default to three retries after 1, 2, and 4 seconds.

### M2 · Connect adapters in a sandbox

1. Add TOML configuration and a read-only `--dry-run` that reports the next
   action for one milestone. Validate [two private GitHub Apps](docs/github-apps.md). Reject conflicting
   labels and treat absent or pending required checks as ineligible for merge.
2. Implement GitHub writes and worktrees. Claim issues before starting work,
   reconcile interrupted claims on restart, and persist revision rounds in
   GitHub. Recheck the reviewed head SHA before approval and merge.
3. Bind Codex and agy to separate roles. Scope credentials per subprocess,
   isolate writes, and test quota parsing, reset buffers, and fallback delays
   against captured fixtures. Verify a quota pause preserves the existing claim.
4. Add post-merge planning with replay protection and a two-ready-issue cap.
   Exercise a complete issue, revision, independent approval, squash merge,
   and planner pass in a sandbox repository.

### M3 · Verify unattended operation

Package the release binary with launchd and systemd examples. Run a multi-issue
sandbox milestone with a quota pause and a restart. Verify that GitHub alone
allows recovery without duplicate PRs, reviews, or planned issues.
