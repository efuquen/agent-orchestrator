# Product roadmap

## Delivery order

| Milestone | Outcome | Stage | Tracker |
| --- | --- | --- | --- |
| M1 | Test scheduling and generate contracts | Complete | [PR #1](https://github.com/efuquen/agent-orchestrator/pull/1) |
| M1.5 | Inspect role prompts and rehearse one milestone offline | Current | [Preview acceptance](specifications/requirements/REQ-PREVIEW-001.md) |
| M1.6 | Validate versioned agent responses offline | Planned | [Contract acceptance](specifications/requirements/REQ-OUTPUT-001.md) |
| M2 | Connect isolated agents and GitHub in a sandbox | Planned | [Adapter plan](README.md#m2--connect-adapters-in-a-sandbox) |
| M3 | Recover an unattended run across a restart | Planned | [Deployment plan](README.md#m3--verify-unattended-operation) |

Before M2, verify the [agent response contracts](docs/agent-contracts.md)
against the [acceptance examples](specifications/requirements/REQ-OUTPUT-001.md).

This table records product intent. GitHub remains the source of runtime state.

## M1.5 maintainer trial

With the sibling checkout described in [CONTRIBUTING.md](CONTRIBUTING.md),
run `cargo run --locked -- --config dev.toml --print-prompt reviewer`.
Look for the three reviewer skill sections in profile order and the review
schema. The implementer skill body must be absent. Then run the simulation
and check that retrying the review never repeats the implementation.
Record maintainer feedback separately from automated checks. No trial recorded yet.
