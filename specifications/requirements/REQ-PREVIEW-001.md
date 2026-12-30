---
id: REQ-PREVIEW-001
version: 1
status: draft
title: Rehearse a milestone offline
scope: Offline role prompts and a simulated milestone.
definitions:
  - A preview is a locally composed prompt or a simulated scheduler trace.
failure: Reject invalid context before printing a preview.
non_goals: [Live provider calls and GitHub mutations]
dependencies: []
obligations:
  B-01: Inspect role-specific instructions before spending quota.
  B-02: Reject invalid inputs before printing any preview.
  B-03: Exercise the scheduler through quota recovery and completion offline.
acceptance:
  - covers: [B-01]
    given: A reviewer configured with verify and an implementer with build.
    when: I print the reviewer prompt.
    then: I see rules, verify, repository guidance, task and review schema in order, without build.
  - covers: [B-02]
    given: A missing skill or a mismatched plugin version.
    when: I simulate.
    then: The process fails with a diagnostic and empty stdout.
  - covers: [B-03]
    given: No plugins, credentials or network.
    when: I simulate twice.
    then: Both traces show the same revision, virtual quota delay, approval, merge and planner completion.
open_decisions: []
---

# Rehearse a milestone offline

A maintainer can inspect the context and scheduling decisions before enabling live adapters.
