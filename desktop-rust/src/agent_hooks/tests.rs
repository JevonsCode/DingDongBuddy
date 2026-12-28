use super::*;
use crate::store::{Store, activity_policy};
use anyhow::Result;
#[test]
fn session_start_is_exact_and_only_acknowledges_grouped_matching_client() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let store = Store::open(temp.path(), false)?;
    let session = json!({"hook_event_name":"Session_Start","source":"resume","thread_id":"same","cwd":"C:/demo"});
    let (route, body) = request(true, &session, "Codex").unwrap();
    assert_eq!(route, "/agent/conversation/opened");
    assert!(
        request(
            true,
            &json!({"hook_event_name":"SessionStart","source":"compact","thread_id":"same"}),
            "Codex"
        )
        .is_none()
    );
    for (source, id) in [
        ("Codex", "same"),
        ("Claude Code", "same"),
        ("Codex", "other"),
    ] {
        store.notify(&json!({"source":source,"conversationId":id,"message":"done"}))?;
    }
    store.set_setting(activity_policy::GROUP, "false")?;
    assert_eq!(store.conversation_opened(&body)?.0["acknowledgedCount"], 0);
    store.set_setting(activity_policy::GROUP, "true")?;
    assert_eq!(store.conversation_opened(&body)?.0["acknowledgedCount"], 1);
    assert_eq!(store.conversation_opened(&body)?.0["status"], "unchanged");
    assert_eq!(
        store
            .db
            .query_row("SELECT count(*) FROM activity WHERE seen=0", [], |r| r
                .get::<_, i64>(0))?,
        2
    );
    Ok(())
}
#[test]
fn stop_renders_user_request_and_retries_with_same_delivery_id() {
    let (_,doc)=request(false,&json!({"session_id":"s","turn_id":"abc","last_assistant_message":"**交付说明**\n请确认下一步。","workspace_roots":["C:/work","D:/skip"]}),"Cursor").unwrap();
    assert_eq!(doc["message"], "交付说明");
    assert_eq!(doc["detail"], "交付说明\n请确认下一步。");
    assert_eq!(doc["notificationKind"], "attention");
    assert_eq!(doc["deliveryId"], "stop:abc");
    assert_eq!(doc["workspacePath"], "C:/work");
    assert!(request(false, &json!({"fullyIdle":false}), "Antigravity CLI").is_none());
    assert!(!message::attention("界面显示「请选择」。\n没有等待确认。"));
    assert!(message::attention("需要我发布吗？\nFULI · 负责人"));
}
#[test]
fn transcript_picks_final_text_and_only_this_turns_attention() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let path = tmp.path().join("history.jsonl");
    let records = [
        json!({"type":"response_item","payload":{"type":"function_call","name":"mcp__dingdong__dingdong_notify","arguments":"{}"}}),
        json!({"type":"event_msg","payload":{"type":"user_message"}}),
        json!({"type":"response_item","payload":{"type":"message","phase":"final_answer","role":"assistant","content":[{"type":"output_text","text":"finished"}]}}),
        json!({"type":"response_item","payload":{"type":"message","phase":"commentary","role":"assistant","content":"latest observation"}}),
    ];
    std::fs::write(
        &path,
        records
            .iter()
            .map(Value::to_string)
            .collect::<Vec<_>>()
            .join("\n"),
    )?;
    let (_, doc) = request(false, &json!({"transcript_path":path}), "Codex").unwrap();
    assert_eq!(doc["message"], "finished");
    assert!(doc["notificationKind"].is_null());
    let mut file = std::fs::OpenOptions::new().append(true).open(&path)?;
    use std::io::Write;
    writeln!(
        file,
        "\n{}",
        json!({"type":"assistant","message":{"content":[{"type":"tool_use","name":"mcp__dingdong__dingdong_notify","input":{"reminderId":"attention"}}]}})
    )?;
    let (_, after) = request(false, &json!({"transcript_path":path}), "Codex").unwrap();
    assert_eq!(after["notificationKind"], "attention");
    Ok(())
}

#[test]
fn text_requires_an_actual_handoff_instead_of_a_question_mark_or_polite_verb() {
    let alerts = [
        "部署已准备好。请确认要发布到哪个环境。",
        "需要您手动登录后才能继续。",
        "继续吗？",
        "需要你的确认才能继续。",
        "无需你提供文件，但现在请授权。",
        "已修复需要登录的问题。请批准上线。",
        "¿Puedo continuar?",
        "我需要你确认使用哪个账号。",
        "等待你授权。",
        "请在系统弹窗里点击允许。",
        "需要你扫码登录",
        "我卡在管理员权限，无法继续。",
        "请提供缺少的项目路径。",
        "这一步要用测试环境还是生产环境？",
        "选 A 还是 B？",
        "需要我发布吗？\nFULI · 负责人",
        "你希望我保留哪个版本？",
        "已经生成补丁。现在需要你确认后再应用。",
        "请先选择目标账号。",
        "这个决定得由你拍板。",
        "I need your approval before publishing.",
        "Can you sign in to continue?",
        "Please choose a branch.",
        "Which environment should I deploy to?",
        "Waiting for your response.",
        "Approval required: access to the project.",
        "Necesito tu confirmación para continuar.",
        "Por favor, elige una opción.",
    ];
    let quiet = [
        "我需要确认测试是否通过。",
        "只有需要你授权时才会提醒。",
        "以前需要登录的问题已经解决。",
        "完成了。还需要我做什么吗？",
        "还有什么需要帮忙吗？",
        "所有测试通过！",
        "请稍等，我还在重试。",
        "请查看变更摘要。",
        "无需确认，已自动处理。",
        "不需要您操作。",
        "如果需要，告诉我即可。",
        "如果你希望上线，请确认。",
        "明天我会请你确认。",
        "刚才没有等待确认。",
        "当前不再需要你授权。",
        "日志中显示「请批准」，已修复。",
        "更新了“需要你登录”的提示。",
        "选项名为 \x60请确认\x60。",
        "> 请在系统弹窗中批准。\n这是引用。",
        "| 请选择 | 请授权 |",
        "\x60\x60\x60sh\necho 请授权\n\x60\x60\x60",
        "~~~\nPlease approve\n~~~",
        "状态码为什么是 200？",
        "我会自动等待任务结束。",
        "已修复需要登录的问题。",
        "RPC 超时。稍后自动重试。",
        "The operation completed. Anything else?",
        "Please wait while the tests finish.",
        "No approval required.",
        "I don't need your input.",
        "If needed, please provide a screenshot.",
        "Here is a link https://example.org/query?q=1",
        "No se requiere tu aprobación.",
    ];
    let missed: Vec<_> = alerts
        .into_iter()
        .filter(|s| !message::attention(s))
        .collect();
    let unwanted: Vec<_> = quiet
        .into_iter()
        .filter(|s| message::attention(s))
        .collect();
    assert!(
        missed.is_empty() && unwanted.is_empty(),
        "missed {missed:?}, unwanted {unwanted:?}"
    );
}

#[test]
fn event_type_wins_and_weak_idle_events_require_evidence() {
    for name in [
        "PermissionRequest",
        "permission_request",
        "RequestUserInput",
        "AskUserQuestion",
    ] {
        let (_, doc) = request(false, &json!({"hook_event_name":name}), "Codex").unwrap();
        assert_eq!(doc["notificationKind"], "attention");
    }
    for kind in [
        "approval_required",
        "waiting-for-user",
        "permission_prompt",
        "needs_input",
    ] {
        let (_, doc) = request(
            false,
            &json!({"hook_event_name":"Notification","notification_type":kind}),
            "Claude Code",
        )
        .unwrap();
        assert_eq!(doc["notificationKind"], "attention");
    }
    for text in ["Agent is idle", "已完成", "等待外部服务响应"] {
        assert!(request(false, &json!({"hook_event_name":"Notification","notification_type":"idle_prompt","message":text}), "Claude Code").is_none());
    }
    let (_, doc) = request(false, &json!({"hook_event_name":"Notification","notification_type":"idle_prompt","message":"请确认分支。"}), "Claude Code").unwrap();
    assert_eq!(doc["notificationKind"], "attention");
    assert!(!needs_attention(
        &json!({"kind":"completion","message":"请确认"})
    ));
    assert!(!needs_attention(
        &json!({"kind":"progress","message":"请确认"})
    ));
    assert!(!needs_attention(
        &json!({"kind":"blocked","message":"Waiting for CI"})
    ));
    assert!(needs_attention(
        &json!({"kind":"blocked","message":"Please grant access"})
    ));
}

#[test]
fn transcript_never_reuses_the_previous_turn_or_an_explicit_completion() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let file = tmp.path().join("history.jsonl");
    let records = [
        json!({"type":"response_item","payload":{"type":"message","role":"assistant","phase":"final_answer","content":"请确认是否发布"}}),
        json!({"type":"event_msg","payload":{"type":"user_message","message":"已确认"}}),
        json!({"type":"response_item","payload":{"type":"function_call","name":"dingdong_notify","arguments":"{\"kind\":\"completion\"}"}}),
    ];
    std::fs::write(
        &file,
        records
            .iter()
            .map(Value::to_string)
            .collect::<Vec<_>>()
            .join("\n"),
    )?;
    assert_eq!(transcript::tail(&file), Some((None, false)));
    Ok(())
}

#[test]
fn approvals_are_private_and_a_new_operation_in_the_same_turn_can_ring() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let store = Store::open(tmp.path(), false)?;
    for command in ["first-private-action", "second-private-action"] {
        let input = json!({"hook_event_name":"PermissionRequest","session_id":"conv","turn_id":"turn",
            "tool_name":"Bash","tool_input":{"command":command,"description":"unpublished-argument"}});
        let (path, doc) = request(false, &input, "Codex").unwrap();
        assert_eq!(path, "/ding");
        assert!(doc.get("decision").is_none());
        assert!(
            !doc.to_string().contains(command) && !doc.to_string().contains("unpublished-argument")
        );
        assert!(store.notify(&doc)?.unwrap().alert_desktop);
        assert!(store.notify(&doc)?.is_none());
    }
    Ok(())
}

#[test]
fn untyped_help_calls_distinguish_real_handoffs_from_status_only_messages() {
    for status in [
        "已完成。",
        "所有测试通过",
        "正在自动重试",
        "请稍等",
        "等待 CI",
        "Task finished.",
        "Tarea completada",
    ] {
        assert!(!untyped_help(&json!({"message":status})), "{status}");
    }
    for action in [
        "任务已完成。请确认是否发布。",
        "还缺少目标目录。",
        "等待管理员审批。",
        "现在可以继续吗？",
    ] {
        assert!(untyped_help(&json!({"message":action})), "{action}");
    }
    assert!(untyped_help(
        &json!({"message":"Build completed","detail":"Please choose a deployment target."})
    ));
}
