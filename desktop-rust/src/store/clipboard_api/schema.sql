CREATE TABLE IF NOT EXISTS clip_api_meta(
    rid INTEGER PRIMARY KEY REFERENCES list_cards(rid) ON DELETE CASCADE,
    characters INTEGER NOT NULL,
    created INTEGER NOT NULL,
    activation TEXT NOT NULL,
    pin_selected INTEGER NOT NULL DEFAULT 0,
    tags TEXT NOT NULL,
    sources TEXT NOT NULL,
    classification TEXT NOT NULL,
    sensitive INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS clip_api_tags(rid INTEGER NOT NULL REFERENCES list_cards(rid) ON DELETE CASCADE,label TEXT NOT NULL,PRIMARY KEY(rid,label)) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS clip_api_tag_lookup ON clip_api_tags(label,rid);
CREATE INDEX IF NOT EXISTS clip_api_private ON clip_api_meta(sensitive,rid);
CREATE TABLE IF NOT EXISTS clip_api_groups(folded TEXT NOT NULL,rid INTEGER NOT NULL REFERENCES list_cards(rid) ON DELETE CASCADE,PRIMARY KEY(folded,rid)) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS clip_api_groups_record ON clip_api_groups(rid);

CREATE TRIGGER IF NOT EXISTS clip_api_pin AFTER UPDATE OF pinned ON items WHEN new.section IN ('clip','archive') AND old.pinned<>new.pinned
BEGIN
    UPDATE clip_api_meta SET activation=CASE WHEN new.pinned<>0 THEN 'always' ELSE 'taskMatch' END,
        pin_selected=1
    WHERE rid=(SELECT rid FROM list_cards WHERE section=new.section AND id=new.id);
END;
