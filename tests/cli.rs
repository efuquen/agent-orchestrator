use std::{fs, process::Command};

#[test]
fn schema_export_matches_checked_in_contracts() {
    let dir = std::env::temp_dir().join(format!("schema-export-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let mut cli = Command::new(env!("CARGO_BIN_EXE_agent-orchestrator"));
    cli.current_dir(&dir);
    assert!(!cli.output().unwrap().status.success());
    assert!(!dir.join("schemas").exists());
    assert!(cli.arg("--emit-schemas").status().unwrap().success());
    for name in [
        "review.schema.json",
        "planner.schema.json",
        "implementer.schema.json",
    ] {
        assert_eq!(
            fs::read(dir.join("schemas").join(name)).unwrap(),
            fs::read(std::path::Path::new("schemas").join(name)).unwrap()
        );
    }
    fs::remove_dir_all(dir).unwrap();
}

// @verifies OUTPUT-JSON-001/POST-01 integration
#[test]
fn every_prompt_contains_the_exported_contract() {
    for (role, file) in [
        ("reviewer", "review"),
        ("planner", "planner"),
        ("implementer", "implementer"),
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_agent-orchestrator"))
            .args(["--print-prompt", role])
            .output()
            .unwrap();
        assert!(output.status.success());
        let prompt = String::from_utf8(output.stdout).unwrap();
        let (_, schema) = prompt
            .rsplit_once("JSON matching this schema\n")
            .expect("missing output schema");
        let schema: serde_json::Value = serde_json::from_str(schema).unwrap();
        assert!(
            schema["properties"]["schema_version"].is_object(),
            "{role} has no version"
        );
        for record in std::iter::once(&schema).chain(schema["$defs"].as_object().unwrap().values())
        {
            if let Some(fields) = record["properties"].as_object() {
                for (name, field) in fields {
                    assert!(
                        field["description"]
                            .as_str()
                            .is_some_and(|text| !text.is_empty()),
                        "missing description: {role}.{name}"
                    );
                }
            }
        }
        let expected: serde_json::Value = serde_json::from_str(
            &fs::read_to_string(format!("schemas/{file}.schema.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(schema, expected);
    }
}

// The headings above each example identify expected results without adding
// metadata to the JSON the maintainer copies into stdin.
// @verifies OUTPUT-JSON-001/ERR-01 integration
#[test]
fn documented_examples_match_offline_validation() {
    use std::io::Write;
    use std::process::Stdio;
    let mut count = 0;
    for role in ["Planner", "Reviewer", "Implementer"] {
        let section = include_str!("../docs/agent-contracts.md")
            .split_once(&format!("## {role}\n"))
            .unwrap()
            .1
            .split("\n## ")
            .next()
            .unwrap();
        let mut valid = 0;
        let mut invalid = 0;
        let mut rest = section;
        while let Some((intro, example)) = rest.split_once("```json\n") {
            let (json, tail) = example.split_once("\n```").unwrap();
            rest = tail;
            let mut child = Command::new(env!("CARGO_BIN_EXE_agent-orchestrator"))
                .args(["--validate-output", &role.to_lowercase()])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap();
            child
                .stdin
                .take()
                .unwrap()
                .write_all(json.as_bytes())
                .unwrap();
            let out = child.wait_with_output().unwrap();
            if intro.contains("**Invalid ") {
                assert!(
                    !out.status.success() && out.stdout.is_empty() && !out.stderr.is_empty(),
                    "{json}"
                );
                invalid += 1;
            } else {
                assert!(
                    out.status.success(),
                    "{json}: {}",
                    String::from_utf8_lossy(&out.stderr)
                );
                valid += 1;
            }
            count += 1;
        }
        assert!(valid >= 2 && invalid >= 1);
    }
    assert_eq!(count, 9);
}
