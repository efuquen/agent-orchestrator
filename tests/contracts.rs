use agent_orchestrator::schemas::*;
use serde_json::{Value, json};

// @verifies OUTPUT-JSON-001/ERR-01 integration
#[test]
fn require_versioned_json_objects() {
    for invalid in [
        r#"["1",true,[],null]"#,
        r#"{"schema_version":"1","milestone_complete":false,"new_issues":[["title","body",["test"]]]}"#,
        r#"{"schema_version":{"1":null},"milestone_complete":true,"new_issues":[]}"#,
        r#"{"schema_version":"2","milestone_complete":true,"new_issues":[]}"#,
        r#"{"milestone_complete":true,"new_issues":[]}"#,
        r#"{"schema_version":"1","milestone_complete":true,"new_issues":[],"extra":1}"#,
        r#"{"schema_version":"1","milestone_complete":true,"milestone_complete":false,"new_issues":[]}"#,
    ] {
        assert!(PlannerOutput::parse(invalid).is_err(), "{invalid}");
    }
}

fn issue() -> Value {
    json!({"title":"Read issues","body":"Fetch all pages","acceptance_criteria":["Return page two"]})
}

fn plan(
    complete: bool,
    issues: Vec<Value>,
    question: Option<&str>,
) -> Result<PlannerOutput, String> {
    PlannerOutput::parse(&json!({"schema_version":"1","milestone_complete":complete,"new_issues":issues,"human_question":question}).to_string())
}

// @verifies OUTPUT-JSON-001/POST-03 integration
#[test]
fn planner_selects_exactly_one_intent() {
    assert!(matches!(
        plan(false, vec![], None).unwrap().decision(),
        Ok(Plan::Wait)
    ));
    assert!(matches!(
        plan(false, vec![issue()], None).unwrap().decision(),
        Ok(Plan::Propose([_]))
    ));
    assert!(matches!(
        plan(false, vec![], Some("Which branch?"))
            .unwrap()
            .decision(),
        Ok(Plan::AskHuman("Which branch?"))
    ));
    assert!(matches!(
        plan(true, vec![], None).unwrap().decision(),
        Ok(Plan::CheckCompletion)
    ));
    assert!(plan(false, vec![], Some(" ")).is_err());
    assert!(plan(true, vec![], Some("Who?")).is_err());
    assert!(plan(false, vec![issue()], Some("Who?")).is_err());
    assert!(plan(true, vec![issue()], None).is_err());
    for (key, value) in [
        ("title", json!(" ")),
        ("body", json!("")),
        ("acceptance_criteria", json!([])),
        ("acceptance_criteria", json!(["ok", " "])),
        ("unknown", json!(1)),
    ] {
        let mut bad = issue();
        bad[key] = value;
        assert!(plan(false, vec![bad], None).is_err());
    }
}

#[test]
fn review_feedback_has_meaningful_locations() {
    let ok = json!({"schema_version":"1","verdict":"APPROVE","summary":"No defects","blockers":[],"nits":[{"comment":"Rename"},{"comment":"Shorten","file":"a.rs"},{"comment":"Explain","file":"a.rs","line":1}]});
    assert!(ReviewOutput::parse(&ok.to_string()).is_ok());
    for (key, value) in [
        ("verdict", json!({"APPROVE":null})),
        ("summary", json!(" ")),
        ("nits", json!(["legacy"])),
        ("nits", json!([{"comment":" "}])),
        ("nits", json!([{"comment":"x","file":""}])),
        ("nits", json!([{"comment":"x","line":5}])),
        ("nits", json!([{"comment":"x","file":"a","line":0}])),
    ] {
        let mut bad = ok.clone();
        bad[key] = value;
        assert!(ReviewOutput::parse(&bad.to_string()).is_err(), "{bad}");
    }
    for (file, comment) in [(" ", "x"), ("a", "")] {
        let mut bad = ok.clone();
        bad["verdict"] = json!("REVISE");
        bad["blockers"] = json!([{"file":file,"line":1,"comment":comment}]);
        assert!(ReviewOutput::parse(&bad.to_string()).is_err());
    }
}

#[test]
fn implementation_claims_need_consistent_evidence() {
    let ok = json!({"schema_version":"1","status":"IMPLEMENTED","summary":"Patched","verification":[{"command":"cargo test","result":"PASS"}],"remaining_risks":["Mac only"],"blockers":[],"requires_human_input":false});
    assert!(ImplementerOutput::parse(&ok.to_string()).is_ok());
    for (key, value) in [
        ("summary", json!(" ")),
        ("requires_human_input", json!(true)),
        ("remaining_risks", json!([""])),
        ("blockers", json!(["unclear"])),
        ("status", json!("BLOCKED")),
        ("verification", json!([])),
        ("verification", json!([{"command":" ","result":"PASS"}])),
        (
            "verification",
            json!([{"command":"test","result":"PASS"},{"command":"lint","result":"FAIL"}]),
        ),
        (
            "verification",
            json!([{"command":"test","result":"NOT_RUN"}]),
        ),
        (
            "verification",
            json!([{"command":"test","result":{"PASS":null}}]),
        ),
    ] {
        let mut bad = ok.clone();
        bad[key] = value;
        assert!(ImplementerOutput::parse(&bad.to_string()).is_err(), "{bad}");
    }
}
