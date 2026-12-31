---
id: REQ-ACTOR-001
version: 3
title: Distinguish agent activity from maintainer activity
status: draft
scope: M2.0 sandbox
definitions:
- Actor means the authenticated GitHub principal identified by stable ID.
obligations:
  B-01: >-
    Attribute branches, commits, pushes, PRs and implementation replies to the implementer.
    Attribute reviews, planning issues, scheduler labels and merges to the reviewer/planner
    account. Include role, harness (or scheduler), run ID and work reference in authored text.
  B-02: >-
    Only the scheduler performs remote writes. Verify actor ID and expected role for inbound
    records. Treat human input separately. Never infer authority from text, commit metadata
    or login alone. On preflight failure stop before writes or agent launch. Identify the affected role without printing
    secrets.
  B-03: Use two distinct private GitHub Apps, one for implementation and one for review and planning. Only the scheduler may obtain installation tokens. Keep keys and tokens inaccessible to agents. Renew expired tokens for the same verified installation or stop without falling back to another identity.
  B-04: >-
    Accept the documented live TOML profile only from trusted storage. Verify both
    role bindings and permissions before scheduling. Reject unsafe paths and
    identify the failing role and cause without exposing key material.
acceptance:
- covers: [B-04, B-03]
  given: App 101 owns installation 201 for example/sandbox and bot 20, App 102 owns 202 and bot 30
  when: both keys and all requested grants match the live profile
  then: return implementer 20 and reviewer/planner 30 with zero repository writes or launches
- covers: [B-04]
  given: reviewer key resolves inside the checkout via a symlink or installation 202 lacks repository access
  when: preflight runs
  then: report a sanitized reviewer configuration or grant error and select no work
- covers: [B-03]
  given: two installation tokens issued by the same App or a personal token
  when: preflight runs
  then: reject the configuration before launching agents or writing to the repository
- covers: [B-03]
  given: the reviewer token expired during a quota pause
  when: renewal for the pinned reviewer installation fails
  then: report a reviewer authentication error without posting or using the implementer token
- covers:
  - B-01
  given: maintainer 10 and bots 20 and 30
  when: the issue 11 recording adapter simulates run R1 publishing PR 8, a reply, a review and a label change
  then: >-
    the adapter records 20 on the PR and reply and 30 on the review and label change. The review identifies
    reviewer, Codex, R1 and PR 8
- covers:
  - B-02
  given: two different credentials resolving to 20, or one resolving to 10
  when: preflight runs with a valid personal gh session
  then: the command fails with zero writes and zero launches
- covers:
  - B-02
  given: a review marker copied by 10 and a legacy comment from 10
  when: the scheduler reconstructs PR 8
  then: neither record counts as a bot review or claim
failure: >-
  Missing, human, shared, unexpected or unverifiable actor, including credential fallback to
  the local CLI session. Reject invalid profiles, unsafe key paths, missing repository
  grants, insufficient permissions and failed installation token renewal.
non_goals:
- Unattended multi-host deployment
dependencies: [REQ-EVENT-001]
open_decisions: []
---

# Distinguish agent activity from maintainer activity

Maintainers can tell who acted directly in GitHub, including on actions without a message.

[Decision #10](https://github.com/efuquen/agent-orchestrator/issues/10) fixes the [identity model](../../docs/github-apps.md).

Use the [live profile](../../docs/github-apps.md#draft-live-profile). Issue #11 verifies
role routing with a recording adapter. Issue #19 verifies attribution on GitHub.
