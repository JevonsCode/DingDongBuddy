use super::*;
use crate::agent_hooks::request;
use std::io::Write;

fn append(path: &Path, line: &str) -> io::Result<()> {
    fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?
        .write_all(line.as_bytes())
}

#[test]
fn submitted_waits_for_new_matching_message_and_preserves_the_exact_cutoff() -> anyhow::Result<()> {
    let tmp = tempfile::tempdir()?;
    let path = tmp.path().join("thread.jsonl");
    let msg = json!({"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"private reply"}]},"metadata":{"client_authored":false,"user_input_order":3}});
    fs::write(&path, format!("{msg}\n"))?;
    let hook = json!({"hook_event_name":"UserPromptSubmit","session_id":"thread","turn_id":"next","prompt":"private reply","transcript_path":path,"cwd":"private cwd","tool_input":{"password":"private"}});
    let (route, body) = request(false, &hook, "Codex").unwrap();
    assert_eq!(route, ROUTE);
    assert_eq!(body["phase"], "submitted");
    assert_eq!(body["turnId"], "next");
    assert_eq!(body.as_object().unwrap().len(), 5);
    assert!(!body.to_string().contains("private"));
    let mut job = Watch::new(&hook, &body).unwrap();
    assert!(!serde_json::to_string(&job)?.contains("private reply"));
    let mut pending = vec![];
    assert_eq!(job.result("failed")["createdAt"], body["createdAt"]);
    assert!(job.poll(&mut pending)?.is_none());
    for record in [
        json!({"type":"event_msg","payload":{"type":"user_message","message":"different"}}),
        json!({"type":"event_msg","payload":{"type":"user_message","turn_id":"older","message":"private reply"}}),
        json!({"type":"event_msg","timestamp":"2001-01-01T00:00:00Z","payload":{"type":"user_message","message":"private reply"}}),
        json!({"type":"response_item","payload":{"type":"message","role":"assistant","content":"private reply"}}),
    ] {
        append(&path, &format!("{record}\n"))?;
        assert!(job.poll(&mut pending)?.is_none());
    }
    let serialized = msg.to_string();
    let (first, rest) = serialized.split_at(19);
    append(&path, first)?;
    assert!(job.poll(&mut pending)?.is_none());
    append(&path, rest)?;
    let continued = job.poll(&mut pending)?.unwrap();
    let mut expected = body;
    expected["phase"] = json!("continued");
    assert_eq!(continued, expected);
    Ok(())
}

#[test]
fn reject_automated_claude_messages_and_handle_cursor_conversation_identity() -> anyhow::Result<()>
{
    let tmp = tempfile::tempdir()?;
    let file = tmp.path().join("abc.jsonl");
    let hook = json!({"hook_event_name":"UserPromptSubmit","session_id":"session","prompt":"ok","transcript_path":file});
    let (_, submitted) = request(false, &hook, "Claude Code").unwrap();
    let watch = Watch::new(&hook, &submitted).unwrap();
    let user = json!({"type":"user","sessionId":"session","message":{"role":"user","content":[{"type":"text","text":"ok"}]},"origin":{"kind":"human"}});
    assert_eq!(watch.check(&user), Some("continued"));
    for key in ["isMeta", "isSidechain", "toolUseResult"] {
        let mut reject = user.clone();
        reject[key] = json!(true);
        assert!(watch.check(&reject).is_none());
    }
    assert!(watch.check(&json!({"type":"user","message":{"role":"user","content":[{"type":"tool_result"},{"type":"text","text":"ok"}]}})).is_none());
    assert!(watch.check(&json!({"type":"user","sessionId":"elsewhere","message":{"role":"user","content":"ok"}})).is_none());
    let cursor = json!({"hook_event_name":"beforeSubmitPrompt","conversation_id":"conv","session_id":"window","generation_id":"generation","prompt":"ok","transcript_path":file});
    let (_, submitted) = request(false, &cursor, "Cursor").unwrap();
    assert_eq!(submitted["conversationId"], "conv");
    assert_eq!(submitted["turnId"], "generation");
    let job = Watch::new(&cursor, &submitted).unwrap();
    assert_eq!(job.check(&json!({"role":"user","message":{"content":[{"type":"text","text":"<context>file</context>\n<user_query>\n ok \n</user_query>"}]}})),Some("continued"));
    assert!(job.check(&json!({"role":"user","message":{"content":[{"type":"text","text":"<context>ok</context>\n<user_query>new message</user_query>"}]}})).is_none());
    assert_eq!(
        job.check(&json!({"role":"user","message":{"content":[{"type":"text","text":"ok"}]}})),
        Some("continued")
    );
    Ok(())
}

#[test]
fn correlate_unique_approval_and_receipt_without_exposing_tool_arguments() -> anyhow::Result<()> {
    let tmp = tempfile::tempdir()?;
    let file = tmp.path().join("thread.jsonl");
    let start = json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"t1"}});
    let call = json!({"type":"response_item","payload":{"type":"function_call","call_id":"call-A","name":"exec_command","arguments":"{\"cmd\":\"private command\"}"}});
    fs::write(&file, format!("{start}\n{call}\n"))?;
    let approval = json!({"hook_event_name":"PermissionRequest","session_id":"thread","turn_id":"t1","tool_name":"Bash","tool_input":{"command":"private command"},"transcript_path":file});
    let (route, doc) = request(false, &approval, "Codex").unwrap();
    assert_eq!(route, "/ding");
    assert_eq!(doc["requestKind"], "approval");
    assert_eq!(doc["requestId"], "call-A");
    assert!(!doc.to_string().contains("private command"));
    let mut job = Watch::new(&approval, &doc).unwrap();
    let mut pending = vec![];
    append(&file, &format!("{call}\n"))?;
    assert!(pending_tool(&approval, "Codex", file.to_str()).is_none());
    let mut output = json!({"type":"response_item","payload":{"type":"function_call_output","call_id":"call-B","output":"private result"}});
    append(&file, &format!("{output}\n"))?;
    assert!(job.poll(&mut pending)?.is_none());
    output["payload"]["call_id"] = json!("call-A");
    append(&file, &format!("{output}\n"))?;
    let resolved = job.poll(&mut pending)?.unwrap();
    assert_eq!(resolved["phase"], "resolved");
    assert_eq!(resolved["requestId"], "call-A");
    assert!(!resolved.to_string().contains("private"));
    Ok(())
}

#[test]
fn typed_permissions_questions_and_failures_use_only_matching_ids() {
    let event = json!({"hook_event_name":"Notification","notification_type":"permission_prompt","message":"private tool arguments","session_id":"s","tool_use_id":"call"});
    let (_, p) = request(false, &event, "Claude Code").unwrap();
    assert_eq!(p["requestKind"], "approval");
    assert!(!p.to_string().contains("private"));
    let (_, q) = request(
        false,
        &json!({"hook_event_name":"AskUserQuestion","session_id":"s","tool_use_id":"ask"}),
        "Claude Code",
    )
    .unwrap();
    assert_eq!(q["requestKind"], "question");
    assert_eq!(q["requestId"], "ask");
    let result = json!({"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"call","is_error":true}]}});
    assert_eq!(receipt(&result, "call"), Some("resolved"));
    assert_eq!(receipt(&result, "other"), None);
    let failure = json!({"hook_event_name":"PostToolUseFailure","session_id":"s","tool_use_id":"call","tool_input":"private"});
    let (route, doc) = request(false, &failure, "Claude Code").unwrap();
    assert_eq!(route, ROUTE);
    assert_eq!(doc["phase"], "resolved");
    assert!(!doc.to_string().contains("private"));
    assert!(
        request(
            false,
            &json!({"hook_event_name":"PostToolUse","session_id":"s"}),
            "Codex"
        )
        .is_none()
    );
}
