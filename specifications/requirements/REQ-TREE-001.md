---
id: REQ-TREE-001
version: 1
title: Isolate implementation and revision worktrees
status: draft
scope: M2.0 sandbox
definitions:
- Scheduler-owned worktree means an isolated Git worktree created under the scheduler's managed
  directory for a single claimed issue.
obligations:
  B-01: >-
    Create a dedicated issue worktree from the recorded revision. Reuse the PR branch for revisions.
    Remove only clean scheduler-owned worktrees after publication or completion.
  B-02: >-
    Restrict implementation writes to its workspace and review to read-only inputs. Keep personal
    git configuration, credential helpers and other workspaces inaccessible. Preserve files
    and stop for inspection without reset, push or deletion.
acceptance:
- covers:
  - B-01
  given: issue 12 and a dirty main checkout
  when: implementation starts
  then: only the isolated issue 12 tree changes
- covers:
  - B-01
  given: PR 9 at H2
  when: revision starts with no local tree
  then: the new tree starts at H2 on the existing branch
- covers:
  - B-02
  given: unpublished edits in a recovered tree
  when: cleanup runs
  then: edits survive and the operator sees a hold
failure: Dirty, foreign or divergent worktree, or isolation unavailable.
non_goals:
- Unattended multi-host deployment
dependencies:
- REQ-CLAIM-001
open_decisions: []
---

# Isolate implementation and revision worktrees

Contributors keep their checkout intact while the scheduler prepares or resumes work.
