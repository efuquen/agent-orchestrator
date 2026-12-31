---
id: REQ-PLAN-001
version: 1
title: Replay post-merge planning safely within the ready limit
status: draft
scope: M2.0 sandbox
definitions:
- Proposal key means the deterministic tuple (repository, milestone, merge SHA, proposal index)
  used to deduplicate planned issues.
obligations:
  B-01: >-
    Record the plan and stable proposal keys by repository, milestone, merge SHA and proposal
    index in authenticated GitHub records. Reconcile each creation by key before retry.
  B-02: >-
    Count open state:ready issues in this milestone immediately before each creation. Fill available
    slots in proposal order up to two. Never declare completion with open work. Reconcile before
    replay. Defer excess work and reject false completion without closing the milestone.
acceptance:
- covers:
  - B-02
  given: one ready issue and proposals A and B
  when: the plan runs
  then: only A is created and the ready count reaches two
- covers:
  - B-01
  given: A created just before a crash
  when: the merge event replays
  then: the existing A is recognized and no duplicate appears
- covers:
  - B-02
  given: two ready issues
  when: the planner declares completion
  then: the milestone stays open and no issue is added
failure: Uncertain creation, exhausted capacity or contradictory completion.
non_goals:
- Unattended multi-host deployment
dependencies:
- REQ-REVIEW-001
- REQ-OUTPUT-001
open_decisions: []
---

# Replay post-merge planning safely within the ready limit

Maintainers receive bounded follow-up work after each merge without duplicates.
