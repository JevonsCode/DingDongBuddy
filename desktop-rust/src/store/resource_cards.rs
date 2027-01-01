use super::{Item, Store};
use anyhow::Result;
use std::collections::BTreeMap;

// Only the wide resource manager needs the usage columns. Keep localization
// on the UI thread so switching languages does not invalidate page data.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct ManagerStats {
    pub scope: &'static str,
    pub usage: super::usage::Usage,
}
impl std::ops::Deref for ManagerStats {
    type Target = super::usage::Usage;
    fn deref(&self) -> &Self::Target {
        &self.usage
    }
}

#[derive(Default)]
pub(crate) struct CardDetails {
    pub name: String,
    pub summary: String,
    pub variant: String,
    pub scoped: bool,
    pub manual_template: bool,
    pub tags: Vec<String>,
    pub stats: Option<Box<ManagerStats>>,
}

// Avoid storing resource strings, tags and usage columns for clipboard rows.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct ClipboardCardDetails {
    pub device_origin: bool,
    pub computer_origin: bool,
    pub png_bytes: Option<u64>,
    pub rule_id: Option<Box<str>>,
    pub archive_groups: Option<Box<str>>,
}

// Keep the small page of identifiers on the outside of the join. With a
// constant section SQLite otherwise walks every library row for every page.
const RESOURCE_CARDS: &str = "SELECT i.id,i.kind,coalesce(m.tags,'[]'),
             CASE WHEN i.kind='skill' AND substr(ltrim(i.body),1,3)='---' THEN coalesce(p.skill_name,'') ELSE '' END,
             coalesce(p.skill_description,''),trim(coalesce(json_extract(m.document,'$.updateURL'),json_extract(m.document,'$.updateUrl'),''))<>'',
             CASE WHEN coalesce(json_array_length(p.policy,'$.groups'),0)>0 THEN 'group'
                  WHEN EXISTS(SELECT 1 FROM resource_scope_labels s WHERE s.id=i.id AND s.dimension='project')
                       OR coalesce(json_array_length(p.policy,'$.clients'),0)>0 THEN 'local'
                  ELSE '' END,
             CASE WHEN i.kind='mcp' AND length(CAST(i.body AS BLOB))<=1048576 THEN i.body ELSE '' END,coalesce(p.template,0),
             CASE WHEN ?2 THEN p.activation END
             FROM json_each(?1) j CROSS JOIN items i ON i.section='library' AND i.id=j.value
             LEFT JOIN item_meta m ON m.section=i.section AND m.id=i.id LEFT JOIN resource_policy p ON p.id=i.id";

impl Store {
    // Group searches can return clip and archive rows sharing the same ID.
    // Query each actual section and address results by position within the page.
    pub(crate) fn clipboard_card_details(
        &self,
        rows: &[Item],
        manager: bool,
    ) -> Result<BTreeMap<usize, ClipboardCardDetails>> {
        if rows.is_empty() {
            return Ok(BTreeMap::new());
        }
        let keys = rows
            .iter()
            .map(|row| (row.section.key(), &row.id))
            .collect::<Vec<_>>();
        let paired = if self.has_computer_profiles()? {
            " OR EXISTS(SELECT 1 FROM computer_devices d WHERE d.id=l.label)"
        } else {
            ""
        };
        // Match editable_groups in the same snapshot as the page. Resolve via
        // archive_source, never by coincidental equality of clip/archive IDs.
        // Keep projected item.groups intact for subsequent edit checks.
        let (manager_columns, join, matched) = if manager {
            (
                "rule.label, linked.groups",
                "LEFT JOIN list_labels rule ON rule.rid=c.rid AND rule.category='clip-rule'
                 LEFT JOIN items linked ON linked.rowid=CASE WHEN c.section='clip' THEN (
                    SELECT a.rowid FROM item_meta m JOIN items a USING(section,id)
                    WHERE m.section='archive' AND m.origin=c.id
                    ORDER BY a.updated DESC,a.id LIMIT 1
                 ) END",
                " OR rule.label IS NOT NULL OR linked.groups IS NOT NULL",
            )
        } else {
            ("NULL, NULL", "", "")
        };
        let mut stmt = self.db.prepare_cached(&format!(
            "SELECT k.key, length(f.data),
                EXISTS(SELECT 1 FROM list_labels l WHERE l.rid=c.rid
                    AND l.category IN ('origin-device','origin-computer')
                    AND (l.category='origin-computer' OR l.label GLOB 'desktop-*'{paired})
                    AND NOT EXISTS (SELECT 1 FROM phone_devices p WHERE p.id=l.label)) AS computer,
                EXISTS(SELECT 1 FROM list_labels l WHERE l.rid=c.rid AND l.category IN ('origin-device','origin-computer'))
                    OR EXISTS(SELECT 1 FROM list_labels l WHERE l.rid=c.rid AND l.category='source' AND l.label GLOB '来自 *') AS device, {manager_columns}
             FROM json_each(?1) k
             JOIN list_cards c ON c.section=json_extract(k.value,'$[0]') AND c.id=json_extract(k.value,'$[1]')
             LEFT JOIN clipboard_formats f ON f.section=c.section AND f.id=c.id AND f.format='PNG'
             {join}
             WHERE device OR f.data IS NOT NULL{matched}"
        ))?;
        let entries = stmt
            .query_map([serde_json::to_string(&keys)?], |r| {
                Ok((
                    r.get::<_, i64>(0)? as usize,
                    ClipboardCardDetails {
                        device_origin: r.get(3)?,
                        computer_origin: r.get(2)?,
                        png_bytes: r.get::<_, Option<i64>>(1)?.map(|n| n as u64),
                        rule_id: r.get::<_, Option<String>>(4)?.map(String::into_boxed_str),
                        archive_groups: r
                            .get::<_, Option<String>>(5)?
                            .and_then(|json| serde_json::from_str::<Vec<String>>(&json).ok())
                            .map(|groups| groups.join(" · ").into_boxed_str()),
                    },
                ))
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(entries)
    }
    pub(crate) fn resource_card_details(
        &self,
        rows: &[Item],
        manager: bool,
    ) -> Result<BTreeMap<String, CardDetails>> {
        if rows.is_empty() {
            return Ok(BTreeMap::new());
        }
        // Repeated IDs must not multiply usage when joined to the receipts.
        let ids = rows
            .iter()
            .map(|v| v.id.as_str())
            .collect::<std::collections::BTreeSet<_>>();
        let ids = serde_json::to_string(&ids)?;
        let usage = if manager {
            super::usage::read(&self.db, &ids)?
        } else {
            BTreeMap::new()
        };
        let mut stmt = self.db.prepare_cached(RESOURCE_CARDS)?;
        let found = stmt
            .query_map((ids, manager), |r| {
                let kind = r.get_ref(1)?.as_str()?;
                let restriction = r.get_ref(6)?.as_str()?;
                let mut data = CardDetails {
                    name: r.get(3)?,
                    scoped: !restriction.is_empty(),
                    manual_template: kind == "prompt" && r.get::<_, bool>(8)?,
                    tags: serde_json::from_str(r.get_ref(2)?.as_str()?).unwrap_or_default(),
                    ..Default::default()
                };
                if let Some(activation) = r.get_ref(9)?.as_str_or_null()? {
                    let scope = match activation {
                        _ if kind == "skill" && restriction == "group" => "触发组",
                        _ if kind == "skill" && data.scoped => "限定范围",
                        "always" => "始终",
                        "manual" => "手动",
                        _ => "按任务",
                    };
                    if let Some(&usage) = usage.get(r.get_ref(0)?.as_str()?) {
                        data.stats = Some(Box::new(ManagerStats { scope, usage }));
                    }
                }
                match kind {
                    "skill" => {
                        data.summary = r.get(4)?;
                        data.variant = if r.get::<_, bool>(5)? {
                            "在线"
                        } else {
                            "本地"
                        }
                        .into();
                    }
                    "mcp" => {
                        let info = crate::mcp::Server::parse(r.get_ref(7)?.as_str()?, "mcp");
                        if let Ok(server) = info {
                            use crate::mcp::Transport;
                            let (transport, detail) = match server.transport {
                                Transport::Stdio => (
                                    "STDIO",
                                    server
                                        .command
                                        .rsplit(['/', '\\'])
                                        .next()
                                        .unwrap_or("")
                                        .to_owned(),
                                ),
                                transport => (
                                    if matches!(transport, Transport::Http) {
                                        "HTTP"
                                    } else {
                                        "SSE"
                                    },
                                    url::Url::parse(&server.url)
                                        .ok()
                                        .and_then(|u| u.host_str().map(str::to_owned))
                                        .unwrap_or_default(),
                                ),
                            };
                            data.variant = transport.into();
                            data.summary = if detail.is_empty() {
                                transport.into()
                            } else {
                                format!("{transport} · {detail}")
                            };
                        } else {
                            data.variant = "Config".into();
                        }
                    }
                    _ => {}
                }
                Ok((r.get::<_, String>(0)?, data))
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(found)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Section;
    #[test]
    fn resource_card_lookup_work_depends_on_the_page_not_the_library() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let store = Store::open(dir.path(), false)?;
        let populate = |start: i64, end: i64| {
            store.db.execute(
                "WITH RECURSIVE seq(i) AS (VALUES(?1) UNION ALL SELECT i+1 FROM seq WHERE i<?2)
             INSERT INTO items(section,id,kind,title,body,groups,source,updated)
             SELECT 'library',printf('p%d',i),'prompt','title','body','[]','test',i FROM seq",
                (start, end),
            )
        };
        let steps = || -> Result<i32> {
            let mut stmt = store.db.prepare(RESOURCE_CARDS)?;
            let mut rows = stmt.query((r#"["p1","p2","p3"]"#, true))?;
            let mut count = 0;
            while rows.next()?.is_some() {
                count += 1;
            }
            drop(rows);
            assert_eq!(count, 3);
            Ok(stmt.get_status(rusqlite::StatementStatus::VmStep))
        };
        populate(1, 10)?;
        let small = steps()?;
        populate(11, 5010)?;
        let large = steps()?;
        assert!(
            small > 0 && large < small * 3,
            "VM steps: {small} -> {large}"
        );
        Ok(())
    }

    #[test]
    fn cards_use_front_matter_and_public_transport_details() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let store = Store::open(dir.path(), false)?;
        let mut rows = Vec::new();
        for (id, kind, body) in [
            (
                "one",
                "mcp",
                r#"{"command":"C:\\tools\\synthetic.exe","args":["--token","private-value"]}"#,
            ),
            (
                "two",
                "mcp",
                r#"{"url":"https://fixture.example/mcp?token=private-value","headers":{"Authorization":"private-value"}}"#,
            ),
            (
                "three",
                "skill",
                "---\nname: copy-check\ndescription: Review UI copy\n---\n\nInstructions",
            ),
        ] {
            let item = Item {
                section: Section::Library,
                id: id.into(),
                kind: kind.into(),
                title: "Display".into(),
                body: body.into(),
                groups: vec![],
                source: String::new(),
                updated: 1,
                pinned: false,
                enabled: true,
                copies: 0,
            };
            store.put(Section::Library, &item)?;
            rows.push(item);
        }
        let cards = store.resource_card_details(&rows, false)?;
        assert_eq!(cards["one"].summary, "STDIO · synthetic.exe");
        assert_eq!(cards["two"].summary, "HTTP · fixture.example");
        assert_eq!(cards["three"].name, "copy-check");
        assert_eq!(cards["three"].summary, "Review UI copy");
        assert_eq!(cards["three"].variant, "本地");
        for field in ["updateURL", "updateUrl"] {
            let doc = serde_json::json!({(field): "https://example.com/review"});
            store.db.execute(
                "INSERT OR REPLACE INTO item_meta(section,id,document) VALUES('library','three',?)",
                [doc.to_string()],
            )?;
            assert_eq!(
                store.resource_card_details(&rows, false)?["three"].variant,
                "在线"
            );
        }
        Ok(())
    }
}
