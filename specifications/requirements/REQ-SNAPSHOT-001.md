---
id: REQ-SNAPSHOT-001
version: 3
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
    or contact GitHub. On incomplete reads or conflicting states return a diagnostic and no proposed action. Missing, pending or failed
    required checks exclude the PR from review and merge.
  B-03: Select the lowest eligible number within the highest priority action across all pages.
  B-04: >-
    Discover required checks for each PR base. Require passing results on the current
    head for review and merge. Distinguish an unknown policy from a known unmet check.
  B-05: Emit one JSON decision on success, including idle. On error leave stdout empty.
  B-06: >-
    Reject the entire snapshot before ranking if any state:approved PR lacks
    a valid independent approval on its current head. Never fall back to idle
    or other work, even if checks would also exclude that PR.
acceptance:
- covers: [B-02, B-05, B-06]
  given: ready issue 2 and state:approved PR 8 with passing checks on head B
  when: dry-run finds no review
  then: exit nonzero with empty stdout and a sanitized stderr diagnostic identifying PR 8 and the missing approval
- covers: [B-02, B-05, B-06]
  given: ready issue 2 and state:approved PR 8 with passing checks on head B
  when: dry-run finds only a dismissed approval for B
  then: exit nonzero with empty stdout and a sanitized stderr diagnostic identifying PR 8 and the dismissal
- covers: [B-02, B-05, B-06]
  given: ready issue 2 and state:approved PR 8 with passing checks on head B
  when: dry-run finds only the PR author approving B
  then: exit nonzero with empty stdout and a sanitized stderr diagnostic identifying PR 8 and the lack of independence
- covers: [B-02, B-05, B-06]
  given: ready issue 2 and state:approved PR 8 with passing checks on head B
  when: dry-run finds the pinned reviewer approved only head A
  then: exit nonzero with empty stdout and a sanitized stderr diagnostic identifying PR 8 and the stale approval
- covers: [B-03, B-05]
  given: ready issues 9 and 2 in either page order and no PRs
  when: dry-run completes
  then: exit 0 with action implement, target 2 and reason ready
- covers: [B-04, B-05]
  given: only PR 8 with valid approval for B and required build passing on old head A and pending on current head B
  when: dry-run completes
  then: exit 0 with action idle, null target and reason checks_blocked
- covers: [B-04, B-05]
  given: ready issue 2 and PR 8 whose base protection cannot be read
  when: dry-run attempts policy discovery
  then: exit nonzero with empty stdout and a policy diagnostic on stderr
- covers: [B-01, B-04]
  given: approved PR 8 has a failed required build and issue 2 is ready
  when: all pages and policies are readable
  then: select implement issue 2 without mutations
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
failure: >-
  Incomplete reads, conflicting labels, invalid approval on a state:approved PR,
  unreadable, empty or unsupported protection policy, or a head change during collection.
non_goals:
- Unattended multi-host deployment
dependencies:
- REQ-ACTOR-001
open_decisions: []
---

# Explain the next milestone action without writes

Operators can compare a proposed action with live GitHub before enabling execution.
