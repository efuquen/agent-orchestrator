---
id: REQ-OUTPUT-001
version: 1
status: draft
title: Check role decisions before acting
scope: Offline validation of role reports and scheduler handoffs.
definitions:
  - A report is one versioned JSON object for a single role.
failure: Reject invalid reports before acting on the proposed decision.
non_goals: [Live provider integration and GitHub writes]
dependencies: []
obligations:
  B-01: Expose the same versioned contract in role prompts and exported schemas.
  B-02: Reject malformed, incompatible or contradictory decisions before acting.
  B-03: Preserve implementation evidence and route unfinished work to a human.
  B-04: Separate planner escalation, waiting, proposals and completion.
acceptance:
  - covers: [B-01]
    given: Three role previews.
    when: I compare each schema to its exported file.
    then: All agree and include field descriptions and a version.
  - covers: [B-02]
    given: An approval with a blocker or an unsupported version.
    when: I validate it offline.
    then: The command fails without changing GitHub or the working tree.
  - covers: [B-03]
    given: A blocked revision for PR 7 with a recorded check.
    when: The scheduler processes the report.
    then: It requests human attention for PR 7 with the report and no push.
  - covers: [B-04]
    given: A planner asks for a decision.
    when: It also proposes an issue or declares completion.
    then: Validation rejects the conflicting actions.
open_decisions: []
---

# Check role decisions before acting

A maintainer can verify agent reports locally before connecting providers.
