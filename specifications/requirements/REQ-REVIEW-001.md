---
id: REQ-REVIEW-001
version: 1
title: Gate revisions and squash merges on the reviewed head
status: draft
scope: M2.0 sandbox
definitions:
- Independent approval means a non-dismissed GitHub approval by the pinned reviewer identity on
  the current PR head SHA, distinct from the PR author.
obligations:
  B-01: >-
    Persist each blocker-driven revision once per reviewed head. Nits alone never require revision.
    Squash merge only after independent approval on the same head, then reconcile linked issue
    closure.
  B-02: >-
    Recheck head and passing required checks immediately before approval and merge. Bind both
    requests to the reviewed SHA. Require zero unresolved blockers and enforce branch protection.
    Withhold merge. Refresh changed work for review. At the limit set state:needs-human instead
    of starting another revision.
acceptance:
- covers:
  - B-01
  given: round 3 of 4 and a blocker on H1
  when: the same review is observed twice
  then: round 4 starts once and another blocker on H2 triggers human intervention
- covers:
  - B-02
  given: approved H1
  when: H2 replaces H1 before merge
  then: neither H2 nor a stale approval authorizes merge
- covers:
  - B-02
  given: independent approval on H2 with only nits and green required checks
  when: the scheduler refreshes unchanged H2
  then: one squash merge occurs and the linked issue closes
failure: >-
  Head changed, self-review, stale approval, incomplete checks or another revision requested
  at the round limit.
non_goals:
- Unattended multi-host deployment
dependencies:
- REQ-HARNESS-001
- REQ-QUOTA-001
- REQ-OUTPUT-001
open_decisions: []
---

# Gate revisions and squash merges on the reviewed head

Maintainers can trust that only independently approved code reaches the sandbox base branch.
