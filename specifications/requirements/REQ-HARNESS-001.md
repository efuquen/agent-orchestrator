---
id: REQ-HARNESS-001
version: 1
title: Run isolated Codex and agy roles
status: draft
scope: M2.0 sandbox
definitions:
- Allowed diff means a non-empty working-tree change confined to the assigned worktree without
  modifying protected paths (such as CI workflows or scheduler configuration) or introducing
  secrets.
obligations:
  B-01: >-
    Validate one final report against OUTPUT-JSON-001. Only IMPLEMENTED plus independently passing
    checks and an allowed diff permits scheduler publication.
  B-02: >-
    Exclude GitHub credentials from child environments, prompts, files and logs. Treat reported
    commands as data. Discard late results after cancellation. Withhold publication and surface
    a sanitized human handoff for non-quota failures. Route quota signals to the pause policy.
acceptance:
- covers:
  - B-01
  given: agy implementation with passing independent checks and an allowed diff
  when: IMPLEMENTED validates
  then: the scheduler alone can publish and Codex review receives read-only inputs
- covers:
  - B-02
  given: a failed check or cancelled process
  when: a valid IMPLEMENTED arrives late
  then: no push or PR occurs
- covers:
  - B-02
  given: sentinel GitHub credentials in the parent
  when: both harnesses run against fixtures
  then: neither child nor its prompts or logs expose the sentinels
failure: Malformed output, cancellation, failed checks, forbidden diff, BLOCKED or INCOMPLETE.
non_goals:
- Unattended multi-host deployment
dependencies:
- REQ-TREE-001
- REQ-OUTPUT-001
open_decisions: []
---

# Run isolated Codex and agy roles

Operators can run either configured harness without granting agents publication authority.
