//! Wire contracts for untrusted role reports. Use [Contract::parse] at JSON
//! boundaries and [Contract::validate] for typed adapter results.
use schemars::JsonSchema;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;
use std::num::NonZeroU32;

/// Exact wire revision shared by the three roles.
#[derive(Debug, Deserialize, Serialize, JsonSchema)]
pub enum Version {
    #[serde(rename = "1")]
    V1,
}

/// A role's structural and cross-field requirements.
// @implements OUTPUT-JSON-001
pub trait Contract: DeserializeOwned + Serialize + JsonSchema {
    /// Read one JSON document. Reject unknown fields, unsupported versions
    /// and inconsistent decisions without performing any external action.
    fn parse(json: &str) -> Result<Self, String> {
        let report: Self = serde_json::from_str(json).map_err(|e| e.to_string())?;
        // Serde also accepts arrays as positional structs and {"PASS":null}
        // as a unit enum. Reject those alternative encodings at the wire boundary.
        let supplied: Value = serde_json::from_str(json).map_err(|e| e.to_string())?;
        let canonical = serde_json::to_value(&report).map_err(|e| e.to_string())?;
        if !matches_wire(&supplied, &canonical) {
            return Err("expected JSON objects for records and strings for enum values".into());
        }
        report.validate().map_err(str::to_owned)?;
        Ok(report)
    }

    /// Check the same invariants for reports constructed directly by adapters.
    fn validate(&self) -> Result<(), &'static str>;
}

// Compare supplied fields only. Serde has already checked missing, duplicate
// and unknown fields, and omitted optional properties serialize as null.
fn matches_wire(input: &Value, canonical: &Value) -> bool {
    match (input, canonical) {
        (Value::Object(fields), Value::Object(record)) => fields.iter().all(|(k, v)| {
            record
                .get(k)
                .is_some_and(|expected| matches_wire(v, expected))
        }),
        (Value::Array(items), Value::Array(expected)) => {
            items.len() == expected.len()
                && items.iter().zip(expected).all(|(v, e)| matches_wire(v, e))
        }
        _ => input == canonical,
    }
}

fn blank(s: &str) -> bool {
    s.trim().is_empty()
}

/// Decision for the supplied PR revision.
#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Verdict {
    Approve,
    Revise,
}

/// A required correction anchored to the reviewed revision.
#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReviewBlocker {
    /// Repository-relative path in the diff.
    pub file: String,
    /// One-based line in the reviewed file.
    pub line: NonZeroU32,
    /// Explain the defect and the required correction.
    pub comment: String,
}

/// An optional improvement. Omit both location fields for general feedback.
#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Nit {
    /// Optional repository-relative file.
    pub file: Option<String>,
    /// Optional one-based line. Requires a file.
    pub line: Option<NonZeroU32>,
    /// Non-blocking suggestion.
    pub comment: String,
}

/// Reviewer decision. Only REVISE may carry blockers.
#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReviewOutput {
    /// Contract revision. Send "1".
    pub schema_version: Version,
    /// APPROVE with zero blockers or REVISE with at least one.
    pub verdict: Verdict,
    /// Overall rationale for the verdict.
    pub summary: String,
    /// Corrections required before approval.
    pub blockers: Vec<ReviewBlocker>,
    /// Optional suggestions that never count as blockers.
    pub nits: Vec<Nit>,
}

impl Contract for ReviewOutput {
    fn validate(&self) -> Result<(), &'static str> {
        if matches!(self.verdict, Verdict::Approve) != self.blockers.is_empty() {
            return Err("verdict contradicts blockers");
        }
        if blank(&self.summary) {
            return Err("review summary is required");
        }
        for b in &self.blockers {
            if blank(&b.file) || blank(&b.comment) {
                return Err("blocker needs a file and comment");
            }
        }
        for nit in &self.nits {
            if blank(&nit.comment) || nit.file.as_deref().is_some_and(blank) {
                return Err("blank nit comment or file");
            }
            if nit.line.is_some() && nit.file.is_none() {
                return Err("nit line requires a file");
            }
        }
        Ok(())
    }
}

/// One independently verifiable issue proposal.
#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PlannedIssue {
    /// Short title for the proposed issue.
    pub title: String,
    /// Intended outcome and scope.
    pub body: String,
    /// At least one concrete, observable acceptance check.
    #[schemars(length(min = 1))]
    pub acceptance_criteria: Vec<String>,
}

/// Planner proposal. Only one of completion, new issues or a question may be active.
#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PlannerOutput {
    /// Contract revision. Send "1".
    pub schema_version: Version,
    /// Request an independent completion check. Requires no issues or question.
    pub milestone_complete: bool,
    /// Proposed issues, subject to the orchestrator's backlog cap.
    pub new_issues: Vec<PlannedIssue>,
    /// Ask a maintainer to resolve ambiguity. Omit or use null otherwise.
    pub human_question: Option<String>,
}

/// A single proposed action, before checking live milestone state or permissions.
#[derive(Debug)]
pub enum Plan<'a> {
    Wait,
    Propose(&'a [PlannedIssue]),
    CheckCompletion,
    AskHuman(&'a str),
}

impl PlannerOutput {
    /// Reject contradictory proposals before exposing a decision to the caller.
    pub fn decision(&self) -> Result<Plan<'_>, &'static str> {
        match (
            self.milestone_complete,
            self.new_issues.as_slice(),
            self.human_question.as_deref(),
        ) {
            (true, [], None) => Ok(Plan::CheckCompletion),
            (false, [], None) => Ok(Plan::Wait),
            (false, [], Some(q)) if !blank(q) => Ok(Plan::AskHuman(q)),
            (false, issues, None) => {
                for issue in issues {
                    if blank(&issue.title)
                        || blank(&issue.body)
                        || issue.acceptance_criteria.is_empty()
                        || issue.acceptance_criteria.iter().any(|s| blank(s))
                    {
                        return Err(
                            "each issue needs a title, body and nonblank acceptance criteria",
                        );
                    }
                }
                Ok(Plan::Propose(issues))
            }
            _ => Err("choose only completion, proposals, a nonblank human question or waiting"),
        }
    }
}
impl Contract for PlannerOutput {
    fn validate(&self) -> Result<(), &'static str> {
        self.decision().map(|_| ())
    }
}

/// Outcome of implementation or revision in the assigned worktree.
#[derive(Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ImplementationStatus {
    Implemented,
    Incomplete,
    Blocked,
}

/// A reported check result, independent of trusted CI.
#[derive(Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum CheckResult {
    Pass,
    Fail,
    NotRun,
}

/// Self-reported evidence. Never execute this text.
#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Verification {
    /// Command or check description for the audit trail.
    pub command: String,
    /// PASS, FAIL or NOT_RUN for the current revision.
    pub result: CheckResult,
}

/// Worktree handoff for either an implementation or a revision.
#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ImplementerOutput {
    /// Contract revision. Send "1".
    pub schema_version: Version,
    /// IMPLEMENTED requires passing checks. INCOMPLETE and BLOCKED stop publication.
    pub status: ImplementationStatus,
    /// Changes made or work still needed.
    pub summary: String,
    /// Reported checks. IMPLEMENTED requires at least one check and all must pass.
    pub verification: Vec<Verification>,
    /// Remaining uncertainties to flag for review.
    pub remaining_risks: Vec<String>,
    /// Reasons work cannot proceed. Required for BLOCKED and empty otherwise.
    pub blockers: Vec<String>,
    /// True exactly when BLOCKED on a human decision.
    pub requires_human_input: bool,
}

impl Contract for ImplementerOutput {
    fn validate(&self) -> Result<(), &'static str> {
        if blank(&self.summary)
            || self.verification.iter().any(|v| blank(&v.command))
            || self
                .remaining_risks
                .iter()
                .chain(&self.blockers)
                .any(|s| blank(s))
        {
            return Err("implementation summary, commands, risks and blockers must be nonblank");
        }
        let blocked = self.status == ImplementationStatus::Blocked;
        if blocked != self.requires_human_input || blocked == self.blockers.is_empty() {
            return Err("only BLOCKED requires both human input and nonempty blockers");
        }
        if self.status == ImplementationStatus::Implemented
            && (self.verification.is_empty()
                || self
                    .verification
                    .iter()
                    .any(|v| v.result != CheckResult::Pass))
        {
            return Err("IMPLEMENTED requires one or more checks, all passing");
        }
        Ok(())
    }
}

/// Regenerate all role schemas in `dir`. A filesystem error may leave partial files.
pub fn emit(dir: &std::path::Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    for (file, schema) in [
        ("review.schema.json", schemars::schema_for!(ReviewOutput)),
        ("planner.schema.json", schemars::schema_for!(PlannerOutput)),
        (
            "implementer.schema.json",
            schemars::schema_for!(ImplementerOutput),
        ),
    ] {
        std::fs::write(
            dir.join(file),
            serde_json::to_string_pretty(&schema)? + "\n",
        )?;
    }
    Ok(())
}
