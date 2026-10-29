//! The MCP server through FlyMCPRust's in-process test client.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::PathBuf;

use dtl_mcp::{EXAMPLE, Workspace};
use flymcprust::spec::{CallToolResult, ContentBlock};
use flymcprust::testing::TestClient;
use serde_json::{Value, json};

fn temp_dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("dtl-mcp-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn client(tag: &str) -> (TestClient, PathBuf) {
    let dir = temp_dir(tag);
    let ws = Workspace::new(dir.clone(), None);
    (TestClient::new(dtl_mcp::server(ws).unwrap()), dir)
}

fn text(r: &CallToolResult) -> &str {
    match r.content.first() {
        Some(ContentBlock::TextContent(t)) => &t.text,
        other => panic!("expected text, got {other:?}"),
    }
}

fn structured(r: &CallToolResult) -> &Value {
    r.structured_content.as_ref().expect("structured content")
}

async fn call(c: &TestClient, tool: &str, args: Value) -> CallToolResult {
    c.call_tool(tool, args).await.unwrap()
}

const TNAND: &str = "chip TNAND\n  in A, B\n  out OUT\n  OUT = NEG(MIN(A, B))\nend\n";

#[tokio::test]
async fn advertises_tools_resources_and_prompt() {
    let (c, _) = client("list");
    let tools = c.list_tools().await.unwrap().tools;
    let mut names: Vec<&str> = tools.iter().map(|t| t.name.as_str()).collect();
    names.sort_unstable();
    assert_eq!(
        names,
        [
            "check_circuit",
            "create_project",
            "delete_chip",
            "get_chip",
            "list_chips",
            "list_projects",
            "save_circuit",
            "test_circuit",
            "truth_table",
            "verify_circuit"
        ]
    );
    assert!(
        tools
            .iter()
            .all(|t| t.description.as_deref().is_some_and(|d| !d.is_empty()))
    );
    let resources = c.list_resources().await.unwrap().resources;
    assert!(resources.iter().any(|r| r.uri == "dtl://docs/format"));
    assert!(resources.iter().any(|r| r.uri == "dtl://docs/t27"));
    assert!(resources.iter().any(|r| r.uri == "dtl://examples/storage"));
    let prompts = c.list_prompts().await.unwrap().prompts;
    assert!(prompts.iter().any(|p| p.name == "design_chip"));
}

#[tokio::test]
async fn format_reference_is_readable() {
    let (c, _) = client("res");
    let r = c.read_resource("dtl://docs/format").await.unwrap();
    let body = serde_json::to_string(&r).unwrap();
    assert!(body.contains("The `.dtl` circuit format"));
}

#[tokio::test]
async fn lists_builtin_chips() {
    let (c, _) = client("chips");
    let r = call(&c, "list_chips", json!({})).await;
    let chips = structured(&r)["chips"].as_array().unwrap();
    let min = chips.iter().find(|c| c["name"] == "MIN").unwrap();
    assert_eq!(min["signature"], "MIN(A, B) -> OUT");
    assert!(chips.iter().all(|c| c["kind"] == "builtin"));
}

#[tokio::test]
async fn check_reports_errors_with_lines() {
    let (c, _) = client("check");
    let ok = call(&c, "check_circuit", json!({ "source": TNAND })).await;
    assert_eq!(structured(&ok)["ok"], true);
    assert_eq!(structured(&ok)["chips"][0]["signature"], "TNAND(A, B) -> OUT");

    let bad = call(
        &c,
        "check_circuit",
        json!({ "source": "chip X\n in A\n out Y\n Y = MIN(A, Q)\nend\n" }),
    )
    .await;
    let s = structured(&bad);
    assert_eq!(s["ok"], false);
    assert_eq!(s["errors"][0]["line"], 4);
    assert!(
        s["errors"][0]["message"]
            .as_str()
            .unwrap()
            .contains("unknown signal 'Q'")
    );
}

#[tokio::test]
async fn truth_table_of_a_source() {
    let (c, _) = client("table");
    let r = call(&c, "truth_table", json!({ "source": TNAND })).await;
    assert_eq!(r.is_error, None, "{}", text(&r));
    let t = text(&r);
    assert!(t.starts_with("TNAND(A, B) -> OUT"));
    // 9 rows plus header and signature.
    assert_eq!(t.lines().count(), 11, "{t}");
}

#[tokio::test]
async fn test_circuit_checks_a_full_adder() {
    let (c, _) = client("test");
    let mut cases = Vec::new();
    for a in -1..=1 {
        for b in -1..=1 {
            for cin in -1..=1 {
                let sum: i32 = a + b + cin;
                let (s, carry) = match sum {
                    -3 => (0, -1),
                    -2 => (1, -1),
                    2 => (-1, 1),
                    3 => (0, 1),
                    v => (v, 0),
                };
                cases.push(json!({ "inputs": { "A": a, "B": b, "CIN": cin }, "expect": { "S": s, "COUT": carry } }));
            }
        }
    }
    let r = call(
        &c,
        "test_circuit",
        json!({ "source": EXAMPLE, "chip": "FULL_ADD", "cases": cases }),
    )
    .await;
    assert_eq!(r.is_error, None, "{}", text(&r));
    let s = structured(&r);
    assert_eq!(s["passed"], 27, "{s}");
    assert_eq!(s["failed"], 0);

    // A wrong expectation is reported, with trits.
    let r = call(
        &c,
        "test_circuit",
        json!({ "source": TNAND, "cases": [ { "inputs": { "A": 1, "B": 1 }, "expect": { "OUT": 1 } } ] }),
    )
    .await;
    let s = structured(&r);
    assert_eq!(s["failed"], 1);
    assert!(
        s["results"][0]["mismatches"][0]
            .as_str()
            .unwrap()
            .contains("expected 1 (+), got -1 (-)")
    );
}

#[tokio::test]
async fn sequential_test_carries_state() {
    let (c, _) = client("seq");
    let latch = "chip LATCH\n in SET, KEEP\n out Q\n q = MAX(SET, MIN(q, KEEP))\n Q = q\nend\n";
    let cases = json!([
        { "inputs": { "SET": -1, "KEEP": -1 }, "expect": { "Q": -1 } },
        { "inputs": { "SET": 1, "KEEP": 1 }, "expect": { "Q": 1 } },
        { "inputs": { "SET": -1 }, "expect": { "Q": 1 } },
        { "inputs": { "KEEP": -1 }, "expect": { "Q": -1 } }
    ]);
    let r = call(&c, "test_circuit", json!({ "source": latch, "cases": cases })).await;
    assert_eq!(structured(&r)["passed"], 4, "{}", structured(&r));
}

#[tokio::test]
async fn save_use_export_and_delete() {
    let (c, dir) = client("save");
    let r = call(&c, "create_project", json!({ "name": "Lab" })).await;
    assert_eq!(r.is_error, None, "{}", text(&r));

    let r = call(&c, "save_circuit", json!({ "source": TNAND, "project": "Lab" })).await;
    assert_eq!(r.is_error, None, "{}", text(&r));
    assert_eq!(structured(&r)["saved"][0], "TNAND");
    assert_eq!(structured(&r)["project"], "Lab");
    assert!(dir.join("Lab/Circuits/TNAND.dtl").is_file());
    assert!(dir.join("Lab/Chips/TNAND.json").is_file());

    // The saved chip can be used by later circuits.
    let uses = "chip AND2\n in A, B\n out Y\n Y = NEG(TNAND(A, B))\nend\n";
    let r = call(&c, "truth_table", json!({ "source": uses, "project": "Lab" })).await;
    assert_eq!(r.is_error, None, "{}", text(&r));

    let r = call(&c, "get_chip", json!({ "name": "tnand", "project": "Lab" })).await;
    assert!(text(&r).contains("OUT = NEG(MIN(A, B))"), "{}", text(&r));

    let r = call(&c, "list_chips", json!({ "project": "Lab" })).await;
    assert!(
        structured(&r)["chips"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["name"] == "TNAND" && c["kind"] == "custom")
    );

    let r = call(&c, "delete_chip", json!({ "name": "TNAND", "project": "Lab" })).await;
    assert_eq!(r.is_error, None, "{}", text(&r));
    assert!(!dir.join("Lab/Chips/TNAND.json").exists());
}

#[tokio::test]
async fn rejects_paths_and_unknown_projects() {
    let (c, _) = client("paths");
    for project in ["../escape", "a/b", "C:\\x", "missing"] {
        let r = call(&c, "list_chips", json!({ "project": project })).await;
        assert_eq!(r.is_error, Some(true), "{project}");
    }
    let r = call(&c, "save_circuit", json!({ "source": TNAND })).await;
    assert_eq!(r.is_error, Some(true));
    assert!(text(&r).contains("no project selected"));
    let r = call(&c, "create_project", json!({ "name": "../evil" })).await;
    assert_eq!(r.is_error, Some(true));
}

#[tokio::test]
async fn test_case_schema_is_inline() {
    // Some clients drop `$ref`, so the case schema must be spelled out in place.
    let (c, _) = client("schema");
    let tools = c.list_tools().await.unwrap().tools;
    let t = tools.iter().find(|t| t.name == "test_circuit").unwrap();
    let schema = serde_json::to_value(&t.input_schema).unwrap();
    let items = &schema["properties"]["cases"]["items"];
    assert!(items["properties"]["inputs"].is_object(), "{schema}");
    assert!(items["properties"]["expect"].is_object(), "{schema}");
    assert!(!schema.to_string().contains("$ref"), "{schema}");
}

#[tokio::test]
async fn test_report_says_what_it_left_out() {
    let (c, _) = client("omitted");
    let cases: Vec<Value> = (0..30)
        .map(|_| json!({ "inputs": { "A": 1, "B": 1 }, "expect": { "OUT": -1 } }))
        .collect();
    let r = call(&c, "test_circuit", json!({ "source": TNAND, "cases": cases })).await;
    let s = structured(&r);
    assert_eq!(s["passed"], 30);
    assert_eq!(s["results"].as_array().unwrap().len(), 20);
    assert_eq!(s["omitted_passing"], 10);
}

#[tokio::test]
async fn verify_checks_every_combination() {
    let (c, _) = client("verify");
    let r = call(
        &c,
        "verify_circuit",
        json!({ "source": EXAMPLE, "chip": "FULL_ADD", "rule": "S + 3*COUT == A + B + CIN" }),
    )
    .await;
    assert_eq!(r.is_error, None, "{}", text(&r));
    let s = structured(&r);
    assert_eq!(s["combinations"], 27);
    assert_eq!(s["passed"], 27);

    // A wrong rule names the failing combination.
    let r = call(
        &c,
        "verify_circuit",
        json!({ "source": TNAND, "rule": "OUT == -min(A, B); OUT != 0" }),
    )
    .await;
    let s = structured(&r);
    assert_eq!(s["failed"], 3, "{s}");
    assert_eq!(s["shown"], 3, "{s}");
    assert!(
        s["failures"][0]["message"]
            .as_str()
            .unwrap()
            .contains("OUT != 0 is false")
    );

    // Unknown pins are reported with the list of real ones.
    let r = call(&c, "verify_circuit", json!({ "source": TNAND, "rule": "Q == A" })).await;
    assert_eq!(r.is_error, Some(true));
    assert!(text(&r).contains("unknown pin 'Q'"), "{}", text(&r));
}

#[tokio::test]
async fn clock_option_runs_one_cycle_per_case() {
    let (c, _) = client("clock");
    let storage = include_str!("../../../examples/storage.dtl");
    let cases = json!([
        { "inputs": { "D": 1, "LOAD": 1 }, "expect": { "Q": 1 } },
        { "inputs": { "D": -1, "LOAD": -1 }, "expect": { "Q": 1 } },
        { "inputs": { "D": -1, "LOAD": 0 }, "expect": { "Q": 1 } },
        { "inputs": { "D": 0, "LOAD": 1 }, "expect": { "Q": 0 } },
        { "inputs": { "D": -1 }, "expect": { "Q": -1 } }
    ]);
    let r = call(
        &c,
        "test_circuit",
        json!({ "source": storage, "chip": "REG1", "clock": "CLK", "cases": cases }),
    )
    .await;
    assert_eq!(r.is_error, None, "{}", text(&r));
    let s = structured(&r);
    assert_eq!(s["passed"], 5, "{s}");

    // The clock is driven by the tool, not by the cases.
    let r = call(
        &c,
        "test_circuit",
        json!({ "source": storage, "chip": "REG1", "clock": "CLK", "cases": [ { "inputs": { "CLK": 1 } } ] }),
    )
    .await;
    assert_eq!(r.is_error, Some(true));
    assert!(text(&r).contains("is the clock"), "{}", text(&r));

    let r = call(
        &c,
        "test_circuit",
        json!({ "source": storage, "chip": "REG1", "clock": "TICK", "cases": [ {} ] }),
    )
    .await;
    assert_eq!(r.is_error, Some(true));
}
