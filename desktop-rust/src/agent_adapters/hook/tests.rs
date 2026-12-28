use super::*;
use std::io::Cursor;

fn fixture() -> (Expected, Value, Receipt) {
    let home = std::env::temp_dir().join("qa-synthetic-hook");
    let expected = Expected {
        exe: home.join("DingDong DEV.exe"),
        profile: home.join("test profile"),
        home: home.clone(),
        default_profile: false,
    };
    let command = format!(
        "\"{}\" --profile \"{}\" --notify-stop --source \"Codex\"",
        expected.exe.display(),
        expected.profile.display()
    );
    let row = json!({"eventName":"Stop","handlerType":"command","source":"user","sourcePath":home.join(".codex/config.toml"),"command":command,"enabled":false,"key":"qa.stop","currentHash":"test-digest","trustStatus":"untrusted"});
    (
        expected,
        row,
        Receipt {
            key: "qa.stop".into(),
            hash: "test-digest".into(),
        },
    )
}
fn inventory(rows: Vec<Value>) -> Value {
    json!({"data":[{"hooks":rows}]})
}
fn exchange(
    policy: &Expected,
    replies: Vec<Value>,
    receipt: &Receipt,
    preview: bool,
) -> (Result<Status>, Vec<Value>) {
    let input = replies
        .into_iter()
        .enumerate()
        .map(|(i, value)| format!("{}\n", json!({"id":i+1,"result":value})))
        .collect::<String>();
    let mut out = Vec::new();
    let result = policy.exchange(Cursor::new(input), &mut out, Some(receipt), preview);
    let calls = String::from_utf8(out)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    (result, calls)
}
#[test]
fn hook_inspects_command_source_ownership_duplicates_policy_and_reported_hash() -> Result<()> {
    let (policy, row, _) = fixture();
    assert_eq!(policy.inspect(&inventory(vec![]))?.review, Review::Missing);
    assert!(policy.inspect(&inventory(vec![row.clone()]))?.repairable());
    assert!(
        policy
            .inspect(&inventory(vec![row.clone(), row.clone()]))
            .is_err()
    );
    for (k, v) in [
        ("source", json!("project")),
        ("sourcePath", json!(policy.home.join("other"))),
        (
            "command",
            json!(format!(
                "{} && unexpected",
                row["command"].as_str().unwrap()
            )),
        ),
    ] {
        let mut changed = row.clone();
        changed[k] = v;
        let state = policy.inspect(&inventory(vec![changed]))?;
        assert_eq!(state.review, Review::Mismatch);
        assert!(!state.repairable());
    }
    let mut managed = row.clone();
    managed["isManaged"] = json!(true);
    let managed = policy.inspect(&inventory(vec![managed]))?;
    assert_eq!(managed.review, Review::Managed);
    assert!(!managed.repairable());
    let mut missing = row;
    missing["currentHash"] = Value::Null;
    assert!(!policy.inspect(&inventory(vec![missing]))?.repairable());
    Ok(())
}
#[test]
fn writes_only_reviewed_receipt_rereads_result_and_preview_never_writes() -> Result<()> {
    let (policy, row, receipt) = fixture();
    let initial = inventory(vec![row.clone()]);
    let (preview, calls) = exchange(&policy, vec![json!({}), initial.clone()], &receipt, true);
    assert!(preview?.repairable());
    assert_eq!(calls.len(), 3);
    let mut stale = row.clone();
    stale["currentHash"] = json!("changed");
    let (stale, calls) = exchange(
        &policy,
        vec![json!({}), inventory(vec![stale])],
        &receipt,
        false,
    );
    assert_eq!(stale?.review, Review::Modified);
    assert_eq!(calls.len(), 3);
    let mut trusted = row;
    trusted["trustStatus"] = json!("trusted");
    trusted["enabled"] = json!(true);
    let (ok, calls) = exchange(
        &policy,
        vec![
            json!({}),
            initial.clone(),
            json!({}),
            inventory(vec![trusted]),
        ],
        &receipt,
        false,
    );
    assert!(ok?.operational());
    assert_eq!(
        calls
            .iter()
            .filter_map(|v| v["method"].as_str())
            .collect::<Vec<_>>(),
        [
            "initialize",
            "initialized",
            "hooks/list",
            "config/batchWrite",
            "hooks/list"
        ]
    );
    assert_eq!(
        calls[3]["params"]["edits"][0],
        json!({"keyPath":"hooks.state","value":{"qa.stop":{"enabled":true,"trusted_hash":"test-digest"}},"mergeStrategy":"upsert"})
    );
    assert!(
        exchange(
            &policy,
            vec![json!({}), initial.clone(), json!({}), initial],
            &receipt,
            false
        )
        .0
        .is_err()
    );
    Ok(())
}
