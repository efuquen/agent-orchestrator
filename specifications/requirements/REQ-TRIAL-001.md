---
id: REQ-TRIAL-001
version: 1
title: Demonstrate the complete sandbox lifecycle
status: draft
scope: M2.0 sandbox
definitions:
- Actor means the authenticated GitHub principal identified by stable ID.
obligations:
  B-01: >-
    Capture links and observed actors for dry run, claim, PR, requested revision, new head,
    approval, squash merge, closure and bounded planning.
  B-02: >-
    Keep the trial separate from automated checks. Label simulated failures and real operations
    explicitly. Redact credentials and private inputs. Stop the trial, record the discrepancy
    and leave acceptance open.
acceptance:
- covers:
  - B-01
  given: a disposable issue and two verified bots
  when: a real revision cycle completes
  then: the evidence shows distinct PR and review authors, one merge and at most two ready issues
- covers:
  - B-02
  given: a simulated quota pause during review and a changed head
  when: the run resumes
  then: the claim survives and fresh approval precedes merge
- covers:
  - B-02
  given: a write attributed to the maintainer
  when: the trial is evaluated
  then: acceptance remains open
failure: Unexpected actor, duplicate effect, stale approval or missing evidence.
non_goals:
- Unattended multi-host deployment
dependencies:
- REQ-PLAN-001
open_decisions: []
---

# Demonstrate the complete sandbox lifecycle

Maintainers can inspect evidence of an end-to-end run before considering unattended deployment.
