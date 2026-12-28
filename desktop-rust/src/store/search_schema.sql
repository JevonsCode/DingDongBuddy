CREATE TABLE IF NOT EXISTS list_cards (
    rid INTEGER PRIMARY KEY,
    section TEXT NOT NULL, id TEXT NOT NULL, kind TEXT NOT NULL, title TEXT NOT NULL,
    preview TEXT NOT NULL, groups_text TEXT NOT NULL, source TEXT NOT NULL,
    updated INTEGER NOT NULL, pinned INTEGER NOT NULL, enabled INTEGER NOT NULL, copies INTEGER NOT NULL,
    fingerprint BLOB,
    sort_key INTEGER NOT NULL, pin_key INTEGER NOT NULL, copies_key INTEGER NOT NULL, time_key INTEGER NOT NULL,
    UNIQUE(section,id), FOREIGN KEY(section,id) REFERENCES items(section,id) ON DELETE CASCADE
);
CREATE INDEX IF NOT EXISTS cards_duplicate ON list_cards(fingerprint,kind,time_key,id) WHERE section='clip';
CREATE INDEX IF NOT EXISTS cards_time ON list_cards(section,pin_key,time_key,id);
CREATE INDEX IF NOT EXISTS cards_type_time ON list_cards(section,kind,pin_key,time_key,id);
CREATE INDEX IF NOT EXISTS cards_copies ON list_cards(section,pin_key,copies_key,time_key,id);
CREATE INDEX IF NOT EXISTS cards_resource ON list_cards(section,sort_key,pin_key,time_key,id);
CREATE INDEX IF NOT EXISTS cards_resource_type ON list_cards(section,kind,sort_key,pin_key,time_key,id);

CREATE TABLE IF NOT EXISTS list_labels(
    rid INTEGER NOT NULL REFERENCES list_cards(rid) ON DELETE CASCADE,
    section TEXT NOT NULL, category TEXT NOT NULL, label TEXT NOT NULL,
    PRIMARY KEY(rid,category,label)
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS labels_by_name ON list_labels(section,category,label,rid);
CREATE VIRTUAL TABLE IF NOT EXISTS search_long USING fts5(body, tokenize='trigram case_sensitive 1', content='',contentless_delete=1);
CREATE VIRTUAL TABLE IF NOT EXISTS search_short USING fts5(terms, tokenize='ascii',content='',contentless_delete=1,detail=none);

CREATE TABLE IF NOT EXISTS list_pending(section TEXT NOT NULL,id TEXT NOT NULL,
    full INTEGER NOT NULL,PRIMARY KEY(section,id)) WITHOUT ROWID;
CREATE TRIGGER IF NOT EXISTS list_insert AFTER INSERT ON items BEGIN
  INSERT INTO list_pending VALUES(new.section,new.id,1) ON CONFLICT(section,id) DO UPDATE SET full=1;
END;
CREATE TRIGGER IF NOT EXISTS list_content AFTER UPDATE OF kind,title,body,groups,source ON items
WHEN old.kind IS NOT new.kind OR old.title IS NOT new.title OR old.body IS NOT new.body OR old.groups IS NOT new.groups OR old.source IS NOT new.source BEGIN
  INSERT INTO list_pending VALUES(new.section,new.id,1) ON CONFLICT(section,id) DO UPDATE SET full=1;
END;
CREATE TRIGGER IF NOT EXISTS list_state AFTER UPDATE OF updated,pinned,enabled,copies ON items BEGIN
  UPDATE list_cards SET updated=new.updated,time_key=-new.updated,pinned=new.pinned,pin_key=-new.pinned,
         copies=new.copies,copies_key=-new.copies,enabled=new.enabled WHERE section=new.section AND id=new.id;
END;
CREATE TRIGGER IF NOT EXISTS list_meta_insert AFTER INSERT ON item_meta BEGIN
  INSERT INTO list_pending VALUES(new.section,new.id,1) ON CONFLICT(section,id) DO UPDATE SET full=1;
END;
CREATE TRIGGER IF NOT EXISTS list_meta_update AFTER UPDATE OF tags,sources,document ON item_meta
WHEN old.tags IS NOT new.tags OR old.sources IS NOT new.sources OR old.document IS NOT new.document BEGIN
  INSERT INTO list_pending VALUES(new.section,new.id,1) ON CONFLICT(section,id) DO UPDATE SET full=1;
END;
CREATE TRIGGER IF NOT EXISTS list_drop AFTER DELETE ON list_cards BEGIN
  DELETE FROM search_long WHERE rowid=old.rid;
  DELETE FROM search_short WHERE rowid=old.rid;
END;
CREATE TRIGGER IF NOT EXISTS list_cancel AFTER DELETE ON items BEGIN
  DELETE FROM list_pending WHERE section=old.section AND id=old.id;
END;
INSERT OR IGNORE INTO list_pending SELECT section,id,1 FROM items;
