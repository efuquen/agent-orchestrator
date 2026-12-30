# Product roadmap

## Delivery order

| Milestone | Outcome | Stage | Tracker |
| --- | --- | --- | --- |
| [1.0](https://github.com/efuquen/agent-orchestrator/milestone/1) | Test scheduling and generate agent contracts | Complete | [#4](https://github.com/efuquen/agent-orchestrator/issues/4) |
| [1.5](https://github.com/efuquen/agent-orchestrator/milestone/2) | Inspect role prompts and rehearse a milestone offline | Complete | [#5](https://github.com/efuquen/agent-orchestrator/issues/5) |
| [1.6](https://github.com/efuquen/agent-orchestrator/milestone/3) | Validate planner, implementer and reviewer reports offline | Current | [#6](https://github.com/efuquen/agent-orchestrator/issues/6) |
| [2.0](https://github.com/efuquen/agent-orchestrator/milestone/4) | Connect isolated agents and GitHub in a sandbox | Planned | [#7](https://github.com/efuquen/agent-orchestrator/issues/7) |
| [3.0](https://github.com/efuquen/agent-orchestrator/milestone/5) | Recover an unattended run across a restart | Planned | [#8](https://github.com/efuquen/agent-orchestrator/issues/8) |

## Current milestone · 1.6

Check the [agent response contracts](docs/agent-contracts.md) against
[REQ-OUTPUT-001](specifications/requirements/REQ-OUTPUT-001.md) and
[OUTPUT-JSON-001](specifications/contracts/OUTPUT-JSON-001.yaml).
The [1.6 tracker](https://github.com/efuquen/agent-orchestrator/issues/6) records acceptance criteria
and links to the implementation PR. GitHub remains the source of execution state.

### Maintainer trial

From the repository root with stable Rust installed, run the planner check.

```sh
echo '{"schema_version":"1","milestone_complete":false,"new_issues":[]}' |
  cargo run --locked -- --validate-output planner
```

Expect a valid report. Remove `schema_version` and repeat. The command should
exit nonzero. Record observations and the revision in the tracker separately
from automated checks.

## Delivery notes

- [1.0 scheduler](https://github.com/efuquen/agent-orchestrator/pull/1) and
  [1.5 previews](https://github.com/efuquen/agent-orchestrator/pull/2) are merged.
- [2.0 adapter plan](README.md#m2--connect-adapters-in-a-sandbox)
- [3.0 deployment plan](README.md#m3--verify-unattended-operation)

## M1.5 maintainer trial

See [REQ-PREVIEW-001](specifications/requirements/REQ-PREVIEW-001.md) and
[PREVIEW-CLI-001](specifications/contracts/PREVIEW-CLI-001.yaml).

With the sibling checkout described in [CONTRIBUTING.md](CONTRIBUTING.md),
run `cargo run --locked -- --config dev.toml --print-prompt reviewer`.
Look for the three reviewer skill sections in profile order and the review
schema. The implementer skill body must be absent. Then run the simulation
and check that retrying the review never repeats the implementation.
Record maintainer feedback separately from automated checks. No trial recorded yet.
