use super::Store;
use anyhow::Result;

#[derive(Default)]
pub(crate) struct LibraryOverview {
    pub total: i64,
    pub enabled: i64,
    pub pinned: i64,
    pub groups: Vec<(String, i64)>,
}

impl Store {
    pub(crate) fn configurable_count(&self) -> Result<i64> {
        Ok(self.db.prepare_cached(
            "SELECT count(*) FROM list_cards WHERE section='library' AND kind IN ('prompt','skill','mcp')"
        )?.query_row([], |row| row.get(0))?)
    }

    // Snapshot of the whole library, independent of search text and page size.
    // Built-ins and default labels do not introduce groups. If another kind
    // uses the same label explicitly, count every matching resource once.
    pub(crate) fn library_overview(&self) -> Result<LibraryOverview> {
        let (total, enabled, pinned) = self
            .db
            .prepare_cached(
                "SELECT count(*),count(*) FILTER(WHERE enabled=1),count(*) FILTER(WHERE pin_key=-1)
             FROM list_cards WHERE section='library' AND kind IN ('prompt','skill','mcp')",
            )?
            .query_row([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?;
        let groups = self.db.prepare_cached(
            "SELECT trim(l.label) AS name, count(DISTINCT l.rid),
                    min(CASE c.kind WHEN 'prompt' THEN 0 WHEN 'skill' THEN 1 ELSE 2 END)
                    FILTER (WHERE c.id NOT GLOB 'dingdong.builtin.*' AND trim(l.label) <>
                      CASE c.kind WHEN 'prompt' THEN 'Prompts' WHEN 'skill' THEN 'Skills' ELSE 'MCP' END) AS first_kind
             FROM list_labels l JOIN list_cards c ON c.rid=l.rid
             WHERE l.section='library' AND l.category='group' AND trim(l.label)<>''
               AND c.kind IN ('prompt','skill','mcp')
             GROUP BY name HAVING first_kind IS NOT NULL
             ORDER BY first_kind,case_fold(name),name"
        )?.query_map([], |r| Ok((r.get(0)?,r.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
        Ok(LibraryOverview {
            total,
            enabled,
            pinned,
            groups,
        })
    }
}
