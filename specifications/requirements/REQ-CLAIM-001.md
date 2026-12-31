---
id: REQ-CLAIM-001
version: 1
title: Recover claimed issues without duplicating work
status: draft
scope: M2.0 sandbox
definitions:
- Authenticated claim history means GitHub issue label transitions and linked PR records verified
  as authored by the pinned automation identities.
obligations:
  B-01: >-
    Replace state:ready with state:in-progress before launch. Reconcile authenticated claim
    history, deterministic issue branch and linked PR before replaying any uncertain write.
  B-02: >-
    GitHub is the durable record. Reuse one branch and at most one open PR per issue. Persist
    the revision round with the PR. Concurrent hosts are outside M2. Exit on lock contention.
    Re-read uncertain results before retry. Escalate ambiguity to a human without starting more
    work.
acceptance:
- covers:
  - B-01
  given: issue 12 claimed before a crash with no branch
  when: the scheduler restarts
  then: it resumes 12 once without another claim
- covers:
  - B-02
  given: a successful PR creation whose response was lost
  when: the scheduler retries
  then: it reuses the linked PR and its round
- covers:
  - B-02
  given: one scheduler holding the repository lock
  when: another starts on the same host
  then: the second exits without claiming
failure: Lock held, ambiguous ownership, conflicting links or unknown mutation outcome.
non_goals:
- Unattended multi-host deployment
dependencies:
- REQ-SNAPSHOT-001
open_decisions: []
---

# Recover claimed issues without duplicating work

Operators can interrupt a run and resume the same issue safely.
