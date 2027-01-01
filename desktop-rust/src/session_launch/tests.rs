use super::codex::{openable_thread, protocol_check};
use super::*;
use anyhow::Result;
use tempfile::TempDir;
fn pick(row: &Value) -> Option<Destination> {
    options(&from_row(
        &row.to_string(),
        "",
        "",
        row["workspace"].as_str().unwrap_or(""),
        row["source"].as_str().unwrap_or(""),
    ))
    .target
}

#[test]
fn genuine_typed_old_target_yields_destination() {
    let row = serde_json::json!({
        "conversationTarget": {
            "client": "codex",
            "conversationId": "00000000-0000-4000-8000-000000000001"
        }
    });
    let dest = pick(&row);
    let Some(Destination::Uri { url, codex_id, .. }) = dest else {
        panic!("expected URI")
    };
    assert_eq!(
        Some(url.as_str()),
        Some("codex://threads/00000000-0000-4000-8000-000000000001")
    );
    assert_eq!(
        codex_id.as_deref(),
        Some("00000000-0000-4000-8000-000000000001")
    );

    let opaque = serde_json::json!({"source":"Codex",
        "conversationTarget": {

            "conversationId": "00000000-0000-4000-8000-000000000001"
        }
    });
    assert_eq!(pick(&opaque), None);
}

#[test]
fn valid_claude_desktop_uses_host_session_id() {
    let row = serde_json::json!({
        "conversationTarget": {
            "client": "claude-desktop",
            "hostSessionId": "local_abc-123"
        }
    });
    let dest = pick(&row);
    let Some(Destination::Uri { url, .. }) = dest else {
        panic!("expected URI")
    };
    assert_eq!(
        Some(url.as_str()),
        Some("claude://code/continue?session=local_abc-123")
    );

    let malformed = serde_json::json!({
        "conversationTarget": {
            "client": "claude-desktop",
            "hostSessionId": "local abc"
        }
    });
    assert_eq!(pick(&malformed), None);
}

#[test]
fn existing_temp_workspace_for_cli_yields_args_and_invalid_rejects() {
    let tmp = TempDir::new().unwrap();
    let workspace = tmp.path().to_path_buf();
    let row = serde_json::json!({
        "conversationTarget": {
            "client": "kiro-cli",
            "conversationId": "abc"
        },
        "workspace": workspace.to_str()
    });
    let dest = pick(&row);
    let Some(Destination::Cli {
        program,
        args,
        directory,
        ..
    }) = dest
    else {
        panic!("expected CLI")
    };
    assert_eq!(program, "kiro-cli");
    assert_eq!(directory, workspace);
    assert_eq!(
        args,
        vec![
            "chat".to_string(),
            "--resume-id".to_string(),
            "abc".to_string()
        ]
    );

    let invalid = serde_json::json!({
        "conversationTarget": {
            "client": "kiro-cli",
            "conversationId": "../wrong"
        },
        "workspace": workspace.to_str()
    });
    let dest = pick(&invalid);
    assert_eq!(dest, None);

    let leading_dash = serde_json::json!({
        "conversationTarget": {
            "client": "kiro-cli",
            "conversationId": "-bad"
        },
        "workspace": workspace.to_str()
    });
    assert_eq!(pick(&leading_dash), None);

    let unknown = serde_json::json!({
        "conversationTarget": {
            "client": "unknown-cli",
            "conversationId": "abc"
        },
        "workspace": workspace.to_str()
    });
    assert_eq!(pick(&unknown), None);
}
#[test]
fn stable_thread_metadata_requires_matching_root_id() {
    assert!(openable_thread(
        "example-id",
        &serde_json::json!({"thread": {"id": "example-id"}})
    ));

    assert!(!openable_thread(
        "example-id",
        &serde_json::json!({"thread": {"id": "other-id"}})
    ));

    assert!(!openable_thread(
        "example-id",
        &serde_json::json!({"thread": {"id": "example-id", "parentThreadId": "parent-id"}})
    ));

    assert!(!openable_thread(
        "example-id",
        &serde_json::json!({"thread": {"id": "example-id", "ephemeral": true}})
    ));

    assert!(!openable_thread(
        "example-id",
        &serde_json::json!({"thread": {"id": "example-id", "agentRole": "worker"}})
    ));
}
#[test]
fn codex_preflight_requests_only_the_exact_id_without_turns() -> Result<()> {
    let replies = "{\"id\":1,\"result\":{}}\n{\"id\":2,\"result\":{\"thread\":{\"id\":\"qa\",\"ephemeral\":false}}}\n";
    let mut sent = Vec::new();
    assert!(protocol_check(
        std::io::Cursor::new(replies),
        &mut sent,
        "qa"
    )?);

    let sent_lines: Vec<serde_json::Value> = sent
        .split(|b| *b == b'\n')
        .filter(|b| !b.is_empty())
        .map(|b| serde_json::from_slice(b).unwrap())
        .collect();
    assert_eq!(sent_lines.len(), 3);
    assert_eq!(sent_lines[0]["method"], "initialize");
    assert_eq!(sent_lines[1]["method"], "initialized");
    assert_eq!(sent_lines[2]["method"], "thread/read");
    assert_eq!(
        sent_lines[2]["params"],
        serde_json::json!({"threadId": "qa", "includeTurns": false})
    );

    let replies2 = "{\"id\":1,\"result\":{}}\n{\"id\":2,\"result\":{\"thread\":{\"id\":\"qa\",\"parentThreadId\":\"child\",\"ephemeral\":false}}}\n";
    let mut sent2 = Vec::new();
    assert!(!protocol_check(
        std::io::Cursor::new(replies2),
        &mut sent2,
        "qa"
    )?);

    Ok(())
}

#[test]
fn codex_desktop_uses_native_uri_and_stops_on_missing_capability() -> anyhow::Result<()> {
    let tmp = tempfile::tempdir()?;
    let id = "00000000-0000-4000-8000-000000000001";

    for client in ["codex", "codex-app", "codex-desktop"] {
        let t = from_row(
            &serde_json::json!({
                "conversationTarget": {
                    "client": client,
                    "conversationId": id,
                    "workspacePath": tmp.path()
                }
            })
            .to_string(),
            "",
            "",
            "",
            "",
        );
        let opts = options(&t);
        assert_eq!(opts.project.as_deref(), Some(tmp.path()));

        let Some(Destination::Uri {
            scheme,
            url,
            codex_id,
        }) = opts.target
        else {
            panic!("Codex desktop was not a URI");
        };
        assert_eq!(scheme, "codex");
        assert_eq!(url, format!("codex://threads/{id}"));
        assert_eq!(codex_id.as_deref(), Some(id));

        super::native::open_uri_with(
            scheme,
            &url,
            Some(id),
            |_| true,
            |tid| Ok(tid == id),
            |addr| {
                assert_eq!(addr, std::ffi::OsStr::new(&url));
                Ok(())
            },
        )?;

        let miss = super::native::open_uri_with(
            scheme,
            &url,
            Some(id),
            |_| false,
            |_| panic!("no thread check allowed"),
            |_| panic!("no launch allowed"),
        );
        assert_eq!(
            miss.unwrap_err().to_string(),
            crate::locale::ui("本机未注册此客户端协议，可打开项目目录")
        );

        let err = super::native::open_uri_with(
            scheme,
            &url,
            Some(id),
            |_| true,
            |_| Ok(false),
            |_| panic!("no launch or CLI fallback allowed"),
        );
        assert!(err.is_err());
    }

    let plain = from_row("{}", "", id, tmp.path().to_str().unwrap(), "Codex");
    assert!(options(&plain).target.is_none());

    let cli = from_row("{}", "codex-cli", id, tmp.path().to_str().unwrap(), "");
    assert!(matches!(
        options(&cli).target,
        Some(Destination::Cli {
            program: "codex",
            ..
        })
    ));

    Ok(())
}

#[test]
fn source_inspection_never_treats_an_unavailable_client_as_launchable() {
    let mut t = ReturnTarget {
        client: "codex-desktop".into(),
        conversation: "00000000-0000-4000-8000-000000000001".into(),
        ..ReturnTarget::default()
    };
    assert!(checked_options(&t, |_| true).target.is_some());
    let missing = checked_options(&t, |_| false);
    assert!(missing.target.is_none());
    assert!(missing.reason.contains("客户端"));
    t.background = true;
    assert!(
        checked_options(&t, |_| panic!("must skip the client check"))
            .target
            .is_none()
    );
    t.background = false;
    t.conversation.clear();
    assert!(
        checked_options(&t, |_| panic!("must skip a missing id"))
            .target
            .is_none()
    );
}

#[test]
fn missing_program_keeps_the_project_fallback() -> Result<()> {
    let dir = TempDir::new()?;
    let t = ReturnTarget {
        client: "codex-cli".into(),
        conversation: "00000000-0000-4000-8000-000000000001".into(),
        workspace: dir.path().to_string_lossy().into_owned(),
        ..ReturnTarget::default()
    };
    let options = checked_options(&t, |_| false);
    assert_eq!(options.project.as_deref(), Some(dir.path()));
    assert!(options.target.is_none());
    Ok(())
}
#[test]
fn local_project_opens_even_when_client_is_missing() -> Result<()> {
    let dir = TempDir::new()?;
    let path = dir.path().join("中文 项目 # % &");
    std::fs::create_dir(&path)?;
    let source = ReturnTarget {
        client: "claude-desktop".into(),
        host_session: "local_abc-123".into(),
        workspace: path.to_str().unwrap().into(),
        ..ReturnTarget::default()
    };
    let choice = checked_options(&source, |_| false);
    assert!(choice.target.is_none());
    let directory = choice.project.unwrap();
    native::open_project_with(&directory, |value| value == path)?;
    let failure = native::open_project_with(&directory, |_| false)
        .unwrap_err()
        .to_string();
    assert!(!failure.contains("Windows"));
    std::fs::remove_dir(&path)?;
    for invalid in [
        &path,
        Path::new("relative"),
        Path::new("https://example.invalid/"),
    ] {
        let err = native::open_project_with(invalid, |_| panic!("must not launch")).unwrap_err();
        assert_eq!(err.to_string(), crate::locale::ui("项目目录不存在"));
        assert_ne!(err.to_string(), failure);
    }
    Ok(())
}

#[test]
fn dispatch_requires_a_verified_client_scheme_and_a_single_matching_url() -> Result<()> {
    for (scheme, url) in [
        ("claude", "file:///tmp/test"),
        ("anything", "anything://app"),
        ("cursor", "cursor://app\0hidden"),
    ] {
        assert!(
            native::open_uri_with(
                scheme,
                url,
                None,
                |_| panic!("untrusted scheme"),
                |_| panic!("unexpected lookup"),
                |_| panic!("must not open")
            )
            .is_err()
        );
    }
    for (scheme, url) in [
        ("claude", "claude://code/continue?session=local_abc"),
        (
            "cursor",
            "cursor://anysphere.cursor-deeplink/background-agent?bcId=bc-abcd",
        ),
    ] {
        native::open_uri_with(
            scheme,
            url,
            None,
            |s| s == scheme,
            |_| panic!("not Codex"),
            |value| {
                assert_eq!(value, url);
                Ok(())
            },
        )?;
    }
    Ok(())
}
