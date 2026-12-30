# agent-orchestrator

This Rust project coordinates GitHub milestones. See PRD.md for ownership
boundaries and CONTRIBUTING.md for the dev-plugin workflow and check commands.

- Store user outcomes in `specifications/requirements/` and behavioral
  contracts in `specifications/contracts/`. Keep generated JSON in `schemas/`.
- Keep preview commands offline and deterministic. Use synthetic fixtures.
- Keep GitHub state transitions in the scheduler and credentials out of prompts.
- Change output types in src/schemas.rs and regenerate all three schema files.
- Keep role guidance portable across harnesses. Validate prompt changes with
  tests/preview.rs and run cargo test --locked before handoff.
