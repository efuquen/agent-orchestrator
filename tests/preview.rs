use std::process::Command;
fn cli() -> Command {
    Command::new(env!("CARGO_BIN_EXE_agent-orchestrator"))
}
// @verifies PREVIEW-CLI-001/POST-02 integration
#[test]
fn offline_rehearsal() {
    let fixture = Fixture::new("rehearsal");
    let run = || {
        cli()
            .current_dir(&fixture.0)
            .arg("--simulate")
            .env_clear()
            .output()
            .unwrap()
    };
    let out = run();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(out.stdout, run().stdout);
    let trace = String::from_utf8(out.stdout).unwrap();
    let mut rest = trace.as_str();
    for event in [
        "implement #1",
        "REVISE",
        "revise #2",
        "quota",
        "300s",
        "APPROVE",
        "merge #2",
        "milestone_complete=true",
    ] {
        rest = rest
            .split_once(event)
            .unwrap_or_else(|| panic!("missing {event} in {trace}"))
            .1;
    }
}

// @verifies PREVIEW-CLI-001/POST-01 integration
#[test]
fn role_contracts() {
    for (role, expected, absent) in [
        ("planner", "milestone_complete", "blockers"),
        ("reviewer", "blockers", "new_issues"),
        ("implementer", "worktree", "new_issues"),
    ] {
        let f = Fixture::new(role);
        fs::remove_file(f.0.join("AGENTS.md")).unwrap();
        let out = cli()
            .current_dir(&f.0)
            .args(["--print-prompt", role])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let s = String::from_utf8(out.stdout).unwrap();
        assert!(s.contains(expected) && !s.contains(absent), "{s}");
    }
}

use std::{fs, path::PathBuf, process::Output};

struct Fixture(PathBuf);
const PROFILE: &str = r#"
[plugins.dev]
enabled=true
path="plugin"
version="1"
[roles.implementer]
harness="build_cli-1"
skills=["coding"]
[roles.reviewer]
harness="audit"
skills=["check","report"]
"#;
impl Fixture {
    fn new(name: &str) -> Self {
        let root = std::env::temp_dir().join(format!("preview-{}-{name}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let base = root.join("profiles/plugin");
        fs::create_dir_all(base.join("rules")).unwrap();
        fs::write(base.join("plugin.json"), r#"{"version":"1"}"#).unwrap();
        fs::write(base.join("rules/AGENTS.md"), "Universal").unwrap();
        fs::write(root.join("AGENTS.md"), "Project").unwrap();
        for skill in ["coding", "check", "report"] {
            let dir = base.join("skills").join(skill);
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("SKILL.md"), format!("Body-{skill}")).unwrap();
        }
        Self(root)
    }
    fn run(&self, profile: &str, args: &[&str]) -> Output {
        fs::write(self.0.join("profiles/config.toml"), profile).unwrap();
        cli()
            .current_dir(&self.0)
            .args(["--config", "profiles/config.toml"])
            .args(args)
            .output()
            .unwrap()
    }
    fn reject(&self, profile: &str, reason: &str) {
        let out = self.run(profile, &["--simulate"]);
        let err = String::from_utf8(out.stderr).unwrap();
        assert!(
            !out.status.success() && out.stdout.is_empty() && err.contains(reason),
            "{err}"
        );
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

// @verifies PREVIEW-CLI-001/POST-01 integration
#[test]
fn scoped_context() {
    let f = Fixture::new("scope");
    let out = f.run(PROFILE, &["--print-prompt", "reviewer"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let s = String::from_utf8(out.stdout).unwrap();
    assert!(!s.contains("Body-coding"));
    let mut rest = s.as_str();
    for section in [
        "Reviewer (audit)",
        "Read only",
        "Universal",
        "Body-check",
        "Body-report",
        "Project",
        "Sample task",
        "JSON matching this schema\n",
    ] {
        rest = rest.split_once(section).unwrap().1;
    }
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(rest).unwrap(),
        serde_json::from_str::<serde_json::Value>(include_str!("../schemas/review.schema.json"))
            .unwrap()
    );
    let out = f.run(PROFILE, &["--simulate"]);
    assert!(
        String::from_utf8(out.stdout)
            .unwrap()
            .contains("Implementer (build_cli-1)")
    );
    fs::remove_dir_all(f.0.join("profiles/plugin")).unwrap();
    let out = f.run(
        &PROFILE.replace("enabled=true", "enabled=false"),
        &["--print-prompt", "reviewer"],
    );
    assert!(out.status.success());
    let s = String::from_utf8(out.stdout).unwrap();
    assert!(s.contains("Project") && !s.contains("Universal") && !s.contains("Body-"));
}

// @verifies PREVIEW-CLI-001/ERR-01 integration
#[test]
fn fails_closed() {
    let f = Fixture::new("bad");
    for (from, to, msg) in [
        ("version=\"1\"", "version=\"2\"", "expected plugin version"),
        ("plugin\"", "absent\"", "absent"),
        ("check", "missing", "SKILL.md"),
        ("check", "../escape", "invalid or duplicate"),
        ("check", "report", "invalid or duplicate"),
        ("audit", "run me", "invalid harness"),
        ("audit", "", "invalid harness"),
        ("version=\"1\"", "version=\"\"", "expected plugin version"),
        ("harness", "bad", "unknown field"),
        ("reviewer", "unknown", "unknown variant"),
    ] {
        f.reject(&PROFILE.replace(from, to), msg);
    }
    f.reject(
        "[roles.planner]\nharness='x'\nskills=['test']",
        "skills require",
    );
    f.reject("  ", "empty file");
    fs::write(f.0.join("AGENTS.md"), [0xff]).unwrap();
    f.reject(PROFILE, "AGENTS.md");
    let rules = f.0.join("profiles/plugin/rules/AGENTS.md");
    fs::write(&rules, "").unwrap();
    f.reject(PROFILE, "empty file");
    #[cfg(unix)]
    {
        fs::remove_file(&rules).unwrap();
        std::os::unix::fs::symlink(f.0.join("AGENTS.md"), rules).unwrap();
        f.reject(PROFILE, "invalid plugin file");
    }
}

#[test]
fn validate_output_rejects_conflicting_flags_before_reading_input() {
    let conflicts = Fixture::new("validation-conflicts");
    for args in [
        &["--config", "bad"][..],
        &["--simulate"],
        &["--print-prompt", "reviewer"],
        &["--emit-schemas"],
    ] {
        let output = cli()
            .current_dir(&conflicts.0)
            .args(args)
            .args(["--validate-output", "planner"])
            .output()
            .unwrap();
        // A missing config or empty stdin would also fail, but only after parsing.
        assert_eq!(output.status.code(), Some(2), "{args:?}");
        let error = String::from_utf8(output.stderr).unwrap();
        let diagnostic = error.lines().next().unwrap();
        assert!(
            diagnostic.contains(args[0]) && diagnostic.contains("--validate-output"),
            "{error}"
        );
    }
    assert!(!conflicts.0.join("schemas").exists());
}

#[test]
fn mutually_exclusive_modes_and_schema_export() {
    let f = Fixture::new("modes");
    for args in [
        &["--simulate", "--emit-schemas"][..],
        &["--print-prompt", "admin"],
        &["--config", "bad", "--emit-schemas"],
        &["--config", "missing", "--simulate"],
        &[],
    ] {
        assert!(
            !cli()
                .current_dir(&f.0)
                .args(args)
                .output()
                .unwrap()
                .status
                .success()
        );
    }
    assert!(
        cli()
            .current_dir(&f.0)
            .arg("--emit-schemas")
            .status()
            .unwrap()
            .success()
    );
    assert_eq!(
        fs::read_to_string(f.0.join("schemas/planner.schema.json")).unwrap(),
        include_str!("../schemas/planner.schema.json")
    );
}

#[test]
fn malformed_manifest_names_the_file() {
    let f = Fixture::new("manifest");
    fs::write(f.0.join("profiles/plugin/plugin.json"), "{").unwrap();
    f.reject(PROFILE, "plugin.json:");
}

// @verifies PREVIEW-CLI-001/POST-01 integration
#[test]
fn blank_repository_guidance_matches_absent_guidance() {
    let f = Fixture::new("blank");
    let path = f.0.join("AGENTS.md");
    let args = ["--print-prompt", "reviewer"];
    fs::remove_file(&path).unwrap();
    let absent = f.run(PROFILE, &args);
    assert!(absent.status.success());
    assert!(!String::from_utf8_lossy(&absent.stdout).contains("## Repository instructions"));
    for content in ["", " \n\t "] {
        fs::write(&path, content).unwrap();
        let output = f.run(PROFILE, &args);
        assert!(output.status.success());
        assert!(
            output.stdout == absent.stdout,
            "unexpected section for {content:?}"
        );
    }
}
