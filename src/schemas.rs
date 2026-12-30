#[derive(Debug, serde::Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Verdict {
    Approve,
    Revise,
}

#[derive(Debug, serde::Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReviewBlocker {
    pub file: String,
    pub line: u32,
    pub comment: String,
}

#[derive(Debug, serde::Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReviewOutput {
    pub verdict: Verdict,
    pub blockers: Vec<ReviewBlocker>,
    pub nits: Vec<String>,
}
#[derive(Debug, serde::Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PlannedIssue {
    pub title: String,
    pub body: String,
    pub acceptance_criteria: Vec<String>,
}

#[derive(Debug, serde::Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PlannerOutput {
    pub milestone_complete: bool,
    pub new_issues: Vec<PlannedIssue>,
}

pub fn emit(dir: &std::path::Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    for (file, schema) in [
        ("review.schema.json", schemars::schema_for!(ReviewOutput)),
        ("planner.schema.json", schemars::schema_for!(PlannerOutput)),
    ] {
        std::fs::write(
            dir.join(file),
            serde_json::to_string_pretty(&schema)? + "\n",
        )?;
    }
    Ok(())
}
