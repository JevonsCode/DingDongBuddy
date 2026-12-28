use super::{Item, Store};
use anyhow::Result;
use std::collections::BTreeMap;

#[derive(Default)]
pub(crate) struct CardDetails {
    pub name: String,
    pub summary: String,
    pub variant: String,
    pub scoped: bool,
    pub manual_template: bool,
    pub device_origin: bool,
    pub png_bytes: Option<u64>,
    pub tags: Vec<String>,
}

impl Store {
    pub(crate) fn clipboard_card_details(
        &self,
        section: super::Section,
        rows: &[Item],
    ) -> Result<BTreeMap<String, CardDetails>> {
        if rows.is_empty() {
            return Ok(BTreeMap::new());
        }
        let ids = rows.iter().map(|row| row.id.as_str()).collect::<Vec<_>>();
        let mut stmt = self.db.prepare_cached(
            "SELECT p.id, p.device, p.bytes FROM (
                SELECT k.value AS id,
                    EXISTS(SELECT 1 FROM json_each(m.tags) WHERE value GLOB 'device-origin:*') OR
                    EXISTS(SELECT 1 FROM json_each(m.sources) WHERE value GLOB '来自 *') AS device,
                    length(f.data) AS bytes
                FROM json_each(?1) k
                LEFT JOIN item_meta m ON m.section=?2 AND m.id=k.value
                LEFT JOIN clipboard_formats f ON f.section=?2 AND f.id=k.value AND f.format='PNG'
            ) p WHERE p.device OR p.bytes IS NOT NULL",
        )?;
        let entries = stmt
            .query_map(
                rusqlite::params![serde_json::to_string(&ids)?, section.key()],
                |r| {
                    let bytes = r.get::<_, Option<i64>>(2)?;
                    Ok((
                        r.get(0)?,
                        CardDetails {
                            device_origin: r.get(1)?,
                            png_bytes: bytes.map(|v| v as u64),
                            ..Default::default()
                        },
                    ))
                },
            )?
            .collect::<rusqlite::Result<_>>()?;
        Ok(entries)
    }
    pub(crate) fn resource_card_details(
        &self,
        rows: &[Item],
    ) -> Result<BTreeMap<String, CardDetails>> {
        if rows.is_empty() {
            return Ok(BTreeMap::new());
        }
        let ids = rows.iter().map(|v| v.id.as_str()).collect::<Vec<_>>();
        let mut stmt = self.db.prepare_cached(
            "SELECT i.id,i.kind,coalesce(m.tags,'[]'),
             CASE WHEN i.kind='skill' AND substr(ltrim(i.body),1,3)='---' THEN coalesce(p.skill_name,'') ELSE '' END,
             coalesce(p.skill_description,''),trim(coalesce(json_extract(m.document,'$.updateURL'),json_extract(m.document,'$.updateUrl'),''))<>'',
             EXISTS(SELECT 1 FROM resource_scope_labels s WHERE s.id=i.id AND s.dimension='project') OR coalesce(json_array_length(p.policy,'$.groups'),0)>0,
             CASE WHEN i.kind='mcp' AND length(CAST(i.body AS BLOB))<=1048576 THEN i.body ELSE '' END,coalesce(p.template,0)
             FROM json_each(?) j JOIN items i ON i.section='library' AND i.id=j.value
             LEFT JOIN item_meta m ON m.section=i.section AND m.id=i.id LEFT JOIN resource_policy p ON p.id=i.id"
        )?;
        let found = stmt
            .query_map([serde_json::to_string(&ids)?], |r| {
                let kind = r.get_ref(1)?.as_str()?;
                let mut data = CardDetails {
                    name: r.get(3)?,
                    scoped: r.get(6)?,
                    manual_template: kind == "prompt" && r.get::<_, bool>(8)?,
                    tags: serde_json::from_str(r.get_ref(2)?.as_str()?).unwrap_or_default(),
                    ..Default::default()
                };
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
        let cards = store.resource_card_details(&rows)?;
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
            assert_eq!(store.resource_card_details(&rows)?["three"].variant, "在线");
        }
        Ok(())
    }
}
