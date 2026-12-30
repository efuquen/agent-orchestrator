# agent-orchestrator

A Rust scheduler for the GitHub milestone workflow in [PRD v1.1](PRD.md).
M1 runs the scheduler against test doubles. The executable only generates
schemas. It needs no credentials and makes no GitHub or AI calls.

## Local development

Use stable Rust with rustfmt and Clippy. Run from the repository root.

```sh
cargo run --locked -- --emit-schemas
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo build --locked --release
```

Edit [the Rust contracts](src/schemas.rs) and regenerate both files in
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
   action for one milestone. Validate distinct bot identities. Reject conflicting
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
