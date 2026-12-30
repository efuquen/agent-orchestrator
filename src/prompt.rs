//! Read trusted local instructions once per invocation. No plugin code is executed.
use agent_orchestrator::schemas::{Contract, ImplementerOutput, PlannerOutput, ReviewOutput};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, HashSet},
    fs,
    path::{Path, PathBuf},
};

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Ord, PartialOrd, Deserialize, clap::ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Planner,
    Implementer,
    Reviewer,
}

impl Role {
    /// Validate a single response locally without loading any plugin or invoking a harness.
    pub fn validate(self, json: &str) -> Result<()> {
        match self {
            Self::Planner => {
                PlannerOutput::parse(json)?;
            }
            Self::Implementer => {
                ImplementerOutput::parse(json)?;
            }
            Self::Reviewer => {
                ReviewOutput::parse(json)?;
            }
        }
        Ok(())
    }

    pub fn example(self) -> &'static str {
        match self {
            Self::Planner => "Audit the greeting milestone after #2 merged. No issues remain.",
            Self::Implementer => "Implement #1: greet an empty name with Hello, world!",
            Self::Reviewer => {
                "Review #2 for #1. CI is green. The diff returns Hello, ! for an empty name."
            }
        }
    }
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Profile {
    #[serde(default)]
    plugins: Plugins,
    #[serde(default)]
    roles: BTreeMap<Role, Binding>,
}
#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Plugins {
    dev: Option<Plugin>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Plugin {
    enabled: bool,
    path: PathBuf,
    version: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Binding {
    harness: String,
    #[serde(default)]
    skills: Vec<String>,
}

struct Context {
    harness: String,
    skills: String,
}
pub struct Workflow {
    rules: String,
    repo: String,
    roles: BTreeMap<Role, Context>,
}

fn read(path: &Path) -> Result<String> {
    let value = fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if value.trim().is_empty() {
        return Err(format!("empty file: {}", path.display()).into());
    }
    Ok(value)
}

// Reject even a valid-looking skill name when its symlink escapes the plugin.
fn resource(root: &Path, relative: &str) -> Result<String> {
    let path = root
        .join(relative)
        .canonicalize()
        .map_err(|e| format!("{relative}: {e}"))?;
    if !path.starts_with(root) || !path.is_file() {
        return Err(format!("invalid plugin file: {relative}").into());
    }
    read(&path)
}

fn identifier(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
}

// @implements PREVIEW-CLI-001
impl Workflow {
    /// Resolve plugin paths beside the profile and project instructions in the working directory.
    /// Validate every binding before exposing any output.
    pub fn load(config: Option<&Path>) -> Result<Self> {
        let mut profile: Profile = match config {
            Some(path) => toml::from_str(&read(path)?)
                .map_err(|e: toml::de::Error| format!("{}: {}", path.display(), e.message()))?,
            None => Profile::default(),
        };
        let mut rules = String::new();
        let mut root = None;
        if let Some(plugin) = &profile.plugins.dev
            && plugin.enabled
        {
            let dir = config
                .and_then(Path::parent)
                .unwrap_or(Path::new("."))
                .join(&plugin.path);
            let dir = dir
                .canonicalize()
                .map_err(|e| format!("{}: {e}", dir.display()))?;
            let manifest: serde_json::Value = serde_json::from_str(&resource(&dir, "plugin.json")?)
                .map_err(|e| format!("plugin.json: {e}"))?;
            if plugin.version.is_empty() || manifest["version"] != plugin.version {
                return Err(format!(
                    "expected plugin version {}, found {}",
                    plugin.version, manifest["version"]
                )
                .into());
            }
            rules = format!("## Plugin rules\n{}\n", resource(&dir, "rules/AGENTS.md")?);
            root = Some(dir);
        }
        let mut roles = BTreeMap::new();
        for role in [Role::Planner, Role::Implementer, Role::Reviewer] {
            let mut ctx = Context {
                harness: "mock".into(),
                skills: String::new(),
            };
            if let Some(binding) = profile.roles.remove(&role) {
                if !identifier(&binding.harness) {
                    return Err(format!("invalid harness for {role:?}").into());
                }
                ctx.harness = binding.harness;
                let mut seen = HashSet::new();
                for name in binding.skills {
                    if !identifier(&name) || !seen.insert(name.clone()) {
                        return Err(format!("invalid or duplicate skill: {name}").into());
                    }
                    if profile.plugins.dev.is_none() {
                        return Err("skills require [plugins.dev]".into());
                    }
                    if let Some(dir) = &root {
                        let body = resource(dir, &format!("skills/{name}/SKILL.md"))?;
                        ctx.skills.push_str(&format!("## Skill: {name}\n{body}\n"));
                    }
                }
            }
            roles.insert(role, ctx);
        }
        let repo = match fs::read_to_string("AGENTS.md") {
            Ok(s) if s.trim().is_empty() => String::new(),
            Ok(s) => format!("## Repository instructions\n{s}\n"),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(e) => return Err(format!("AGENTS.md: {e}").into()),
        };
        Ok(Self { rules, repo, roles })
    }

    pub fn harness(&self, role: Role) -> &str {
        &self.roles[&role].harness
    }

    /// Render a synthetic task without granting authority through included Markdown.
    pub fn compose(&self, role: Role, task: &str) -> Result<String> {
        let ctx = &self.roles[&role];
        let (scope, schema) = match role {
            Role::Planner => (
                "Read only. Propose issues, request completion, ask a human, or wait. To wait, return false for milestone_complete, no issues and no question.",
                schemars::schema_for!(PlannerOutput),
            ),
            Role::Implementer => (
                "Edit only the assigned worktree. Report checks and gaps. Use INCOMPLETE for unfinished work or BLOCKED for a human decision.",
                schemars::schema_for!(ImplementerOutput),
            ),
            Role::Reviewer => (
                "Read only. REVISE requires blockers. APPROVE requires none.",
                schemars::schema_for!(ReviewOutput),
            ),
        };
        let mut text = format!(
            "# {role:?} ({})\n{scope}\nOnly the orchestrator may commit, push, change GitHub state or merge. No external actions. Use only supplied skills within these limits.\n\n{}{}{}## Sample task\n{task}",
            ctx.harness, self.rules, ctx.skills, self.repo
        );
        text.push_str(&format!(
            "\n## Return only JSON matching this schema\n{}",
            serde_json::to_string_pretty(&schema)?
        ));
        Ok(text)
    }
}
