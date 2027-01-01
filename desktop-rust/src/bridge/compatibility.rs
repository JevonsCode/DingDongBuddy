use super::*;
const FEATURES: &[&str] = &[
    "systemStatus",
    "agentDiscoveryManifest",
    "resourceLibrary",
    "resourceLibraryExport",
    "triggerGroupConfiguration",
    "clipboardCapture",
    "clipboardMonitoring",
    "clipboardInsights",
    "clipboardDigest",
    "clipboardSnippets",
    "clipboardPromotion",
    "knowledgeIndexing",
    "agentMinimalBridge",
    "mcpWriteConfiguration",
    "strictProjectSkillScope",
    "perAgentSkillDelivery",
    "nativeSkillDeployments",
    "skillDeploymentReconciliation",
    "dynamicSkillCatalog",
    "scopedSkillLoading",
    "mcpUseConfirmation",
];
const ROUTES: &[(&str, &str)] = &[
    ("GET", "/health"),
    ("GET", "/system/status"),
    ("POST", "/ding"),
    ("GET", "/agent/manifest"),
    ("GET", "/agent/capabilities"),
    ("POST", "/agent/bridge"),
    ("GET", "/agent/skills/load"),
    ("GET", "/agent/skills/file"),
    ("GET", "/agent/mcps/confirm-use"),
    ("GET", "/library"),
    ("POST", "/library"),
    ("POST", "/library/skills/install"),
    ("PUT", "/library/skills/{id}/delivery"),
    ("GET", "/library/skills/{id}/deployments"),
    ("POST", "/library/skills/{id}/reconcile"),
    ("GET", "/library/trigger-groups"),
    ("POST", "/library/trigger-groups"),
    ("POST", "/library/trigger-groups/upsert"),
    ("PATCH", "/library/trigger-groups/{id}"),
    ("DELETE", "/library/trigger-groups/{id}"),
    ("POST", "/library/{id}/scope"),
    ("GET", "/clipboard/history"),
    ("GET", "/clipboard/insights"),
    ("GET", "/clipboard/digest"),
    ("GET", "/clipboard/snippets"),
    ("POST", "/clipboard/capture"),
    ("POST", "/clipboard/promote/{id}"),
    ("GET", "/knowledge/index"),
    ("POST", "/ui/show"),
];
const KINDS: [&str; 5] = ["prompt", "skill", "mcp", "knowledge", "clipboard"];
pub(super) fn discovery(db: &Store, path: &str, port: u16) -> Result<Value> {
    let snapshot = db.db.unchecked_transaction()?;
    let modules = Modules::read(&snapshot)?;
    let origin = format!("http://127.0.0.1:{port}");
    let mut response = json!({"status":"ok","service":"DingDong"});
    let fields = match path {
        "/system/status" => {
            let mut types = json!({"prompt":0,"skill":0,"mcp":0,"knowledge":0,"clipboard":0});
            let mut total = 0;
            let mut pinned = 0;
            if modules.library {
                let mut query=db.db.prepare_cached("SELECT kind,count(*),sum(pinned!=0) FROM items WHERE section='library' AND kind IN ('prompt','skill','mcp','knowledge') GROUP BY kind")?;
                for row in query.query_map([], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, i64>(1)?,
                        r.get::<_, i64>(2)?,
                    ))
                })? {
                    let (kind, n, p) = row?;
                    types[kind] = json!(n);
                    total += n;
                    pinned += p;
                }
            }
            let clipboard = if modules.clipboard {
                db.count(Section::Clipboard)?
            } else {
                0
            };
            json!({"generatedAt":chrono::Utc::now().to_rfc3339(),"runtime":{"host":"127.0.0.1","transport":"loopback-http"},
            "counts":{"resources":total,"pinnedResources":pinned,"clipboard":clipboard,"byType":types},
            "performance":{"status":"lightweight","resourceRead":"local SQLite aggregate","knowledgeIndexing":"on-demand only","network":"loopback only"}})
        }
        _ => {
            let kinds: Vec<_> = KINDS
                .into_iter()
                .filter(|kind| {
                    if *kind == "clipboard" {
                        modules.clipboard
                    } else {
                        modules.library
                    }
                })
                .collect();
            let features: Vec<_> = FEATURES
                .iter()
                .copied()
                .filter(|feature| match *feature {
                    "systemStatus" | "agentDiscoveryManifest" => true,
                    "clipboardPromotion" => modules.library && modules.clipboard,
                    name if name.starts_with("clipboard") => modules.clipboard,
                    _ => modules.library,
                })
                .collect();
            let endpoints = ROUTES
                .iter()
                .filter(|(method, path)| match *path {
                    "/ding" => modules.notifications,
                    "/agent/bridge" => modules.library,
                    _ => modules.response(method, path).is_none(),
                })
                .map(|(method, path)| json!({"method":method,"path":path}))
                .collect::<Vec<_>>();
            if path == "/agent/capabilities" {
                json!({"baseURL":origin,"transport":"loopback-http","resourceTypes":kinds,"features":features,"endpoints":endpoints,"limits":{"clipboardHistory":5000,"clipboardRetentionDays":730,"resourceContentCharacters":100000,"clipboardContentCharacters":20000,"knowledgeIndexFiles":40,"libraryImportItems":50}})
            } else {
                let mut entries = json!({"health":"/health","status":"/system/status","capabilities":"/agent/capabilities"});
                if modules.library {
                    entries["bridge"] = json!("/agent/bridge?source=AGENT&task=TASK");
                }
                if modules.notifications {
                    entries["ding"] = json!("/ding");
                }
                json!({"schemaVersion":"1.0","description":"Local cross-platform AI companion for reminders, clipboard context, and shared agent resources.","baseURL":origin,
                    "transport":{"type":"loopback-http","host":"127.0.0.1"},
                    "entrypoints":entries,
                    "privacyDefaults":{"clipboardContentIncluded":false,"sensitiveClipboardIncluded":false,"clipboardContentPermission":"Disabled in DingDong Settings by default.","networkRule":"Loopback only; browser cross-origin requests are rejected.","knowledgeIndexing":"On-demand and bounded."},
                    "features":features,"endpointCount":endpoints.len(),"endpoints":endpoints})
            }
        }
    };
    response
        .as_object_mut()
        .unwrap()
        .extend(fields.as_object().unwrap().clone());
    Ok(response)
}
pub(super) fn bridge_query(raw: &Value) -> Value {
    let first = |keys: &[&str]| {
        keys.iter()
            .find_map(|k| raw.get(k).and_then(Value::as_str))
            .unwrap_or("")
    };
    json!({"task":first(&["task","q"]),"taskContext":first(&["taskContext"]),"source":raw["source"].as_str().unwrap_or("Agent"),"expand":raw["expand"].as_str().unwrap_or("none"),"knownHash":first(&["knownHash"]),"acceptDelta":first(&["acceptDelta"])=="true","workspacePath":first(&["workspacePath","projectPath","cwd"]),"repositoryUrl":first(&["repositoryUrl","repository"]),"conversationId":first(&["conversationId","sessionId","threadId"])})
}
