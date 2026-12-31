---
id: REQ-SNAPSHOT-001
version: 1
title: Explain the next milestone action without writes
status: draft
scope: M2.0 sandbox
definitions:
- Actor means the authenticated GitHub principal identified by stable ID.
obligations:
  B-01: >-
    Read all pages of issues, linked PRs, labels, reviews, heads and required checks. Report
    scope, actors, selected target and reason or why idle. Apply merge, review, revise, implement
    priority in that order.
  B-02: >-
    No GitHub writes, worktrees or agent launches. Offline preview modes never load live credentials
    or contact GitHub. Return a diagnostic and no proposed action. Missing, pending or failed
    required checks exclude the PR from review and merge.
acceptance:
- covers:
  - B-01
  given: ready issue 1 and approved PR 2 with passing checks on page two
  when: dry-run reads both pages
  then: it selects merge PR 2 and records zero mutations
- covers:
  - B-02
  given: PR 2 alone with a missing or pending required check
  when: dry-run runs
  then: no merge is proposed
- covers:
  - B-02
  given: issue 1 both ready and in progress or page two unavailable
  when: dry-run runs
  then: it exits nonzero without selecting work
failure: Incomplete reads or incompatible state labels.
non_goals:
- Unattended multi-host deployment
dependencies:
- REQ-ACTOR-001
open_decisions: []
---

# Explain the next milestone action without writes

Operators can compare a proposed action with live GitHub before enabling execution.
