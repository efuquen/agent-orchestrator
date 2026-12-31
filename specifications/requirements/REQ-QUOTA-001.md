---
id: REQ-QUOTA-001
version: 1
title: Resume the interrupted role after quota exhaustion
status: draft
scope: M2.0 sandbox
definitions:
- Quota signal means a classified provider rate-limit or quota-exhaustion error distinct from
  ordinary command failures.
obligations:
  B-01: >-
    For a future reset wait until reset plus 60 seconds. Otherwise back off 5, 15, 30 then 60
    minutes capped per consecutive quota failure. Reset the counter on success.
  B-02: >-
    Leave labels and round untouched. Refresh GitHub before resuming the interrupted role. Never
    repeat implementation for a paused review. Discard stale context and reschedule. Report
    ordinary failures without quota retries.
acceptance:
- covers:
  - B-01
  given: review round 2 at 10:00 UTC with reset 10:10
  when: the clock reaches 10:11
  then: review resumes once after refresh with round 2 and the original claim
- covers:
  - B-01
  given: five consecutive quota errors without a usable reset
  when: virtual time advances
  then: waits are 5, 15, 30, 60 and 60 minutes
- covers:
  - B-02
  given: a PR closed during sleep
  when: the timer expires
  then: no stale review is posted
failure: Stale work after wake or ordinary failure without a quota signal.
non_goals:
- Unattended multi-host deployment
dependencies:
- REQ-HARNESS-001
open_decisions: []
---

# Resume the interrupted role after quota exhaustion

Operators retain their claim and revision budget across provider pauses.
