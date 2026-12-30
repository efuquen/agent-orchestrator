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
    for name in ["review.schema.json", "planner.schema.json"] {
        assert_eq!(
            fs::read(dir.join("schemas").join(name)).unwrap(),
            fs::read(std::path::Path::new("schemas").join(name)).unwrap()
        );
    }
    fs::remove_dir_all(dir).unwrap();
}
