# Product roadmap

## Delivery order

| Milestone | Outcome | Stage | Tracker |
| --- | --- | --- | --- |
| [1.0](https://github.com/efuquen/agent-orchestrator/milestone/1) | Test scheduling and generate agent contracts | Complete | [#4](https://github.com/efuquen/agent-orchestrator/issues/4) |
| [1.5](https://github.com/efuquen/agent-orchestrator/milestone/2) | Inspect role prompts and rehearse a milestone offline | Complete | [#5](https://github.com/efuquen/agent-orchestrator/issues/5) |
| [1.6](https://github.com/efuquen/agent-orchestrator/milestone/3) | Validate planner, implementer and reviewer reports offline | Complete | [#6](https://github.com/efuquen/agent-orchestrator/issues/6) |
| [2.0](https://github.com/efuquen/agent-orchestrator/milestone/4) | Connect isolated agents and GitHub in a sandbox | Current | [#7](https://github.com/efuquen/agent-orchestrator/issues/7) |
| [3.0](https://github.com/efuquen/agent-orchestrator/milestone/5) | Recover an unattended run across a restart | Planned | [#8](https://github.com/efuquen/agent-orchestrator/issues/8) |

## Current milestone · 2.0

The [sandbox tracker](https://github.com/efuquen/agent-orchestrator/issues/7)
starts with read-only scheduling. Verify identity and role routing against
fixtures in #11, then compare a live recommendation with GitHub in #12.
Reserve proof of actual write attribution for #19.

[Decision #10](https://github.com/efuquen/agent-orchestrator/issues/10) selected
[two private GitHub Apps](docs/github-apps.md). Start with #11 to verify
the implementer and reviewer/planner identities independently of the
maintainer. Role annotations explain comments but cannot authenticate them.

| Delivery issue | Draft requirement | Draft contract |
| --- | --- | --- |
| [#11](https://github.com/efuquen/agent-orchestrator/issues/11) Distinguish agent activity from maintainer activity | [REQ-ACTOR-001](specifications/requirements/REQ-ACTOR-001.md) | [ACTOR-LIVE-001](specifications/contracts/ACTOR-LIVE-001.yaml) |
| [#12](https://github.com/efuquen/agent-orchestrator/issues/12) Explain the next milestone action without writes | [REQ-SNAPSHOT-001](specifications/requirements/REQ-SNAPSHOT-001.md) | [SNAPSHOT-LIVE-001](specifications/contracts/SNAPSHOT-LIVE-001.yaml) |
| [#13](https://github.com/efuquen/agent-orchestrator/issues/13) Recover claimed issues without duplicating work | [REQ-CLAIM-001](specifications/requirements/REQ-CLAIM-001.md) | [CLAIM-LIVE-001](specifications/contracts/CLAIM-LIVE-001.yaml) |
| [#14](https://github.com/efuquen/agent-orchestrator/issues/14) Isolate implementation and revision worktrees | [REQ-TREE-001](specifications/requirements/REQ-TREE-001.md) | [TREE-LIVE-001](specifications/contracts/TREE-LIVE-001.yaml) |
| [#15](https://github.com/efuquen/agent-orchestrator/issues/15) Run isolated Codex and agy roles | [REQ-HARNESS-001](specifications/requirements/REQ-HARNESS-001.md) | [HARNESS-LIVE-001](specifications/contracts/HARNESS-LIVE-001.yaml) |
| [#16](https://github.com/efuquen/agent-orchestrator/issues/16) Resume the interrupted role after quota exhaustion | [REQ-QUOTA-001](specifications/requirements/REQ-QUOTA-001.md) | [QUOTA-LIVE-001](specifications/contracts/QUOTA-LIVE-001.yaml) |
| [#17](https://github.com/efuquen/agent-orchestrator/issues/17) Gate revisions and squash merges on the reviewed head | [REQ-REVIEW-001](specifications/requirements/REQ-REVIEW-001.md) | [REVIEW-LIVE-001](specifications/contracts/REVIEW-LIVE-001.yaml) |
| [#18](https://github.com/efuquen/agent-orchestrator/issues/18) Replay post-merge planning safely within the ready limit | [REQ-PLAN-001](specifications/requirements/REQ-PLAN-001.md) | [PLAN-LIVE-001](specifications/contracts/PLAN-LIVE-001.yaml) |
| [#19](https://github.com/efuquen/agent-orchestrator/issues/19) Demonstrate the complete sandbox lifecycle | [REQ-TRIAL-001](specifications/requirements/REQ-TRIAL-001.md) | [TRIAL-LIVE-001](specifications/contracts/TRIAL-LIVE-001.yaml) |

### First maintainer trial after #12

Use a disposable repository with one ready issue, a trusted TOML configuration
and two provisioned automation identities. Use the [draft live profile](docs/github-apps.md#draft-live-profile) and grant read access to branch protection. Run the planned
`cargo run --locked -- --config /trusted/sandbox.toml --dry-run` and
compare both reported actors and the selected issue with GitHub. Expect no
writes or agent launches. Repeat with the same App in both roles,
then with a personal credential in place of a key. Both attempts must fail before scheduling.
Record the revision, observed results, real and simulated inputs, and feedback
in #12 separately from automated checks. Reserve the full write trial for #19.

## Delivery notes

- [1.0 scheduler](https://github.com/efuquen/agent-orchestrator/pull/1) and
  [1.5 previews](https://github.com/efuquen/agent-orchestrator/pull/2) are merged.
- [1.6 agent contracts](https://github.com/efuquen/agent-orchestrator/pull/3) merged.
  [Tracker #6](https://github.com/efuquen/agent-orchestrator/issues/6) records verification of
  [REQ-OUTPUT-001](specifications/requirements/REQ-OUTPUT-001.md) and
  [OUTPUT-JSON-001](specifications/contracts/OUTPUT-JSON-001.yaml).
- [2.0 adapter plan](README.md#m2--connect-adapters-in-a-sandbox)
- [3.0 deployment plan](README.md#m3--verify-unattended-operation)

## M1.6 maintainer trial

See the [agent response contracts](docs/agent-contracts.md).

From the repository root with stable Rust installed, run the planner check.

```sh
echo '{"schema_version":"1","milestone_complete":false,"new_issues":[]}' |
  cargo run --locked -- --validate-output planner
```

Expect a valid report. Remove `schema_version` and repeat. The command should
exit nonzero. Record observations and the revision in the tracker separately
from automated checks.

## M1.5 maintainer trial

See [REQ-PREVIEW-001](specifications/requirements/REQ-PREVIEW-001.md) and
[PREVIEW-CLI-001](specifications/contracts/PREVIEW-CLI-001.yaml).

With the sibling checkout described in [CONTRIBUTING.md](CONTRIBUTING.md),
run `cargo run --locked -- --config dev.toml --print-prompt reviewer`.
Look for the three reviewer skill sections in profile order and the review
schema. The implementer skill body must be absent. Then run the simulation
and check that retrying the review never repeats the implementation.
Record maintainer feedback separately from automated checks. No trial recorded yet.
