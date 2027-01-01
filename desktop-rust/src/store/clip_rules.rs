mod model;
use super::Store;
use anyhow::Result;
use model::CompiledRules;
pub(crate) use model::{CategoryRule, KINDS, defaults};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params, types::Value};
pub(crate) const KEY: &str = "clipboard-category-rules-v1";
pub(crate) fn configured(db: &Connection) -> Result<Option<Vec<CategoryRule>>> {
    let raw: Option<String> = db
        .prepare_cached("SELECT value FROM settings WHERE key=?")?
        .query_row([KEY], |r| r.get(0))
        .optional()?;
    raw.map(|s| Ok(serde_json::from_str(&s)?)).transpose()
}
pub(crate) fn validate(rules: &[CategoryRule]) -> Result<()> {
    CompiledRules::new(rules)?;
    Ok(())
}
thread_local! {
    static LAST: std::cell::RefCell<Option<(String, std::rc::Rc<model::CompiledRules>)>> = const { std::cell::RefCell::new(None) };
}

pub(crate) fn current_matcher(
    db: &rusqlite::Connection,
) -> anyhow::Result<Option<std::rc::Rc<model::CompiledRules>>> {
    let raw: Option<String> = db
        .query_row("SELECT value FROM settings WHERE key = ?1", [KEY], |row| {
            row.get(0)
        })
        .optional()?;
    let Some(raw) = raw else {
        LAST.with(|c| c.borrow_mut().take());
        return Ok(None);
    };
    let cached = LAST.with(|c| {
        c.borrow()
            .as_ref()
            .and_then(|(saved, rules)| (saved == &raw).then(|| rules.clone()))
    });
    if let Some(rules) = cached {
        return Ok(Some(rules));
    }
    let rules: Vec<CategoryRule> = serde_json::from_str(&raw)?;
    let compiled = std::rc::Rc::new(model::CompiledRules::new(&rules)?);
    LAST.with(|c| *c.borrow_mut() = Some((raw, compiled.clone())));
    Ok(Some(compiled))
}

/// Flutter restores the four built-ins on launch when the saved array is
/// empty. Keep a deliberately empty list during the editing session, including
/// across worker connections. A nonempty array with every switch off is valid.
pub(super) fn restore_empty_on_launch(store: &Store) -> Result<()> {
    fn empty(db: &Connection) -> Result<bool> {
        let value: Option<String> = db
            .query_row("SELECT value FROM settings WHERE key=?1", [KEY], |r| {
                r.get(0)
            })
            .optional()?;
        Ok(value.is_some_and(|raw| {
            raw.trim()
                .strip_prefix('[')
                .and_then(|s| s.strip_suffix(']'))
                .is_some_and(|s| s.trim().is_empty())
        }))
    }
    if !empty(&store.db)? {
        return Ok(());
    }
    let tx = rusqlite::Transaction::new_unchecked(&store.db, TransactionBehavior::Immediate)?;
    if empty(&tx)? {
        persist_config(&tx, &defaults())?;
        tx.execute("INSERT OR IGNORE INTO imported(section,id) VALUES('clip-settings','clipboard-category-rules.json')",[])?;
    }
    tx.commit()?;
    Ok(())
}

fn persist_config(db: &Connection, rules: &[CategoryRule]) -> Result<()> {
    if rules == defaults() {
        db.execute("DELETE FROM settings WHERE key=?", [KEY])?;
    } else {
        db.execute(
            "INSERT OR REPLACE INTO settings(key,value) VALUES(?,?)",
            params![KEY, serde_json::to_string(rules)?],
        )?;
    }
    db.execute("DELETE FROM list_labels WHERE section IN ('clip','archive') AND category IN ('clip-rule','clip-rule-budget')",[])?;
    Ok(())
}
pub(crate) fn save_rules(db: &Connection, rules: &[CategoryRule]) -> Result<()> {
    if configured(db)?.unwrap_or_else(defaults) == rules {
        return Ok(());
    }
    let compiled = CompiledRules::new(rules)?;
    persist_config(db, rules)?;
    if rules != defaults() {
        project_all_into(db, db, &compiled, Projection::Live)?;
    }
    Ok(())
}
#[derive(Clone, Copy)]
enum Projection {
    Live,
    Stage,
}
fn project_all_into(
    db: &Connection,
    dest: &Connection,
    rules: &CompiledRules,
    target: Projection,
) -> Result<()> {
    let mut stmt = db.prepare_cached(
        "SELECT c.rid,i.section,i.kind,CASE WHEN i.kind!='sensitive' AND ?1>0 AND octet_length(i.body)<=?1 THEN i.body END,
              i.source,m.sources,CASE WHEN i.kind!='sensitive' AND ?1>0 THEN octet_length(i.body) ELSE 0 END
         FROM list_cards c
         JOIN items i USING(section, id)
         LEFT JOIN item_meta m USING(section, id)
         WHERE c.section IN ('clip', 'archive')",
    )?;
    let mut rows = stmt.query([rules.body_limit() as i64])?;
    while let Some(row) = rows.next()? {
        project_row(dest, rules, row, target)?;
    }
    Ok(())
}

pub(crate) fn update_one(
    db: &Connection,
    rules: &CompiledRules,
    section: &str,
    id: &str,
    rid: i64,
) -> Result<()> {
    let mut stmt = db.prepare_cached(
        "SELECT ?3,i.section,i.kind,CASE WHEN i.kind!='sensitive' AND ?4>0 AND octet_length(i.body)<=?4 THEN i.body END,
              i.source,m.sources,CASE WHEN i.kind!='sensitive' AND ?4>0 THEN octet_length(i.body) ELSE 0 END
         FROM items i
         LEFT JOIN item_meta m USING(section, id)
         WHERE i.section = ?1 AND i.id = ?2",
    )?;
    let mut rows = stmt.query(params![section, id, rid, rules.body_limit() as i64])?;
    if let Some(row) = rows.next()? {
        project_row(db, rules, row, Projection::Live)?;
    }
    Ok(())
}

fn project_row(
    db: &Connection,
    rules: &CompiledRules,
    row: &rusqlite::Row,
    target: Projection,
) -> Result<()> {
    let rid: i64 = row.get(0)?;
    let section = row.get_ref(1)?.as_str()?;
    let kind = row.get_ref(2)?.as_str()?;
    let body = row.get_ref(3)?.as_str_or_null()?;
    let bytes = usize::try_from(row.get::<_, i64>(6)?)?;
    #[cfg(test)]
    PROJECTION_BYTES.with(|count| count.set(count.get() + body.map_or(0, str::len)));

    let source = row.get_ref(4)?.as_str()?;
    let sources_json: Option<&str> = row.get_ref(5)?.as_str_or_null()?;
    let mut sources: Vec<String> = serde_json::from_str(sources_json.unwrap_or("[]"))?;
    if sources.is_empty() && !source.is_empty() {
        sources.push(source.to_owned());
    }
    let (category, label) = match rules.decide(kind, body, bytes, &sources) {
        model::Decision::Matched(id) => ("clip-rule", id),
        model::Decision::Limited(id) => ("clip-rule-budget", id),
        model::Decision::None => return Ok(()),
    };
    let sql = match target {
        Projection::Live => {
            "INSERT INTO list_labels(rid,section,category,label) VALUES(?1,?2,?3,?4)"
        }
        Projection::Stage => {
            "INSERT INTO temp.clip_rule_stage(rid,section,category,label) VALUES(?1,?2,?3,?4)"
        }
    };
    let mut stmt = db.prepare_cached(sql)?;
    stmt.execute(params![rid, section, category, label])?;
    Ok(())
}

impl Store {
    pub(crate) fn clip_rule_limited(&self) -> Result<usize> {
        Ok(self.db.prepare_cached("SELECT count(*) FROM list_labels WHERE section IN ('clip','archive') AND category='clip-rule-budget'")?.query_row([],|r|r.get::<_,i64>(0))?.try_into()?)
    }
    pub(crate) fn clip_rules(&self) -> Result<Vec<CategoryRule>> {
        Ok(configured(&self.db)?.unwrap_or_else(defaults))
    }
    fn stage_clip_rules(&self, rules: &CompiledRules) -> Result<i64> {
        let version: i64 = self
            .db
            .query_row("PRAGMA main.data_version", [], |r| r.get(0))?;
        self.db.execute_batch(
            "CREATE TEMP TABLE IF NOT EXISTS clip_rule_stage(rid INTEGER,section TEXT,category TEXT,label TEXT, PRIMARY KEY(rid,category,label)) WITHOUT ROWID;",
        )?;
        let reader = Store::reader(&self.dir)?;
        let reader_tx = reader.db.unchecked_transaction()?;
        let temp_tx = self.db.unchecked_transaction()?;
        temp_tx.execute("DELETE FROM temp.clip_rule_stage", [])?;
        project_all_into(&reader_tx, &temp_tx, rules, Projection::Stage)?;
        reader_tx.commit()?;
        temp_tx.commit()?;
        Ok(version)
    }

    fn publish_clip_rules(
        &self,
        expected: &[CategoryRule],
        new: &[CategoryRule],
        version: i64,
    ) -> Result<bool> {
        let tx = rusqlite::Transaction::new_unchecked(&self.db, TransactionBehavior::Immediate)?;
        let current = configured(&tx)?.unwrap_or_else(defaults);
        if current != expected {
            return Err(anyhow::anyhow!("分类规则已被其他窗口修改，请重新打开"));
        }
        let current_version: i64 = tx.query_row("PRAGMA main.data_version", [], |r| r.get(0))?;
        if current_version != version {
            return Ok(false);
        }
        persist_config(&tx, new)?;
        tx.execute(
            "INSERT INTO list_labels(rid,section,category,label) SELECT rid,section,category,label FROM temp.clip_rule_stage",
            [],
        )?;
        tx.execute(
            "INSERT OR IGNORE INTO imported(section,id) VALUES('clip-settings','clipboard-category-rules.json')",
            [],
        )?;
        tx.commit()?;
        Ok(true)
    }

    pub(crate) fn replace_clip_rules(
        &self,
        expected: &[CategoryRule],
        new: &[CategoryRule],
    ) -> Result<()> {
        if self.clip_rules()? != expected {
            return Err(anyhow::anyhow!("分类规则已被其他窗口修改，请重新打开"));
        }
        if new == expected {
            return Ok(());
        }
        if new == defaults() {
            let tx =
                rusqlite::Transaction::new_unchecked(&self.db, TransactionBehavior::Immediate)?;
            let current = configured(&tx)?.unwrap_or_else(defaults);
            if current != expected {
                return Err(anyhow::anyhow!("分类规则已被其他窗口修改，请重新打开"));
            }
            persist_config(&tx, new)?;
            tx.execute(
                "INSERT OR IGNORE INTO imported(section,id) VALUES('clip-settings','clipboard-category-rules.json')",
                [],
            )?;
            tx.commit()?;
            return Ok(());
        }
        let compiled = CompiledRules::new(new)?;
        let result = (|| {
            for _ in 0..2 {
                let version = self.stage_clip_rules(&compiled)?;
                if self.publish_clip_rules(expected, new, version)? {
                    return Ok(());
                }
            }
            anyhow::bail!("整理分类时数据持续变化，请再保存一次。当前规则仍然有效。")
        })();
        let cleanup = self
            .db
            .execute_batch("DROP TABLE IF EXISTS temp.clip_rule_stage");
        result?;
        cleanup?;
        Ok(())
    }
}
pub(crate) fn filter(
    db: &Connection,
    sql: &mut String,
    binds: &mut Vec<Value>,
    rule_id: &str,
) -> Result<()> {
    if rule_id.is_empty() {
        return Ok(());
    }

    let indexed: bool = db
        .prepare_cached("SELECT EXISTS(SELECT 1 FROM settings WHERE key=?)")?
        .query_row([KEY], |r| r.get(0))?;
    if !indexed {
        let default_rules = defaults();

        let rule = default_rules.iter().find(|r| r.id == rule_id);

        if rule.is_none() {
            sql.push_str(" AND 0");
            return Ok(());
        }

        let kinds = &rule.unwrap().kinds;
        let placeholders = kinds.iter().map(|_| "?").collect::<Vec<_>>().join(",");
        sql.push_str(&format!(" AND c.kind IN ({})", placeholders));

        for kind in kinds {
            binds.push(Value::Text(kind.clone()));
        }

        return Ok(());
    }

    sql.push_str(" AND c.rid IN (SELECT rid FROM list_labels WHERE section IN ('clip', 'archive') AND category = 'clip-rule' AND label = ?)");
    binds.push(Value::Text(rule_id.to_string()));

    Ok(())
}

#[cfg(test)]
mod tests;

#[cfg(test)]
thread_local! {static PROJECTION_BYTES:std::cell::Cell<usize>= const{std::cell::Cell::new(0)};}
