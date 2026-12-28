CREATE TABLE IF NOT EXISTS scan_events(
    source TEXT NOT NULL,session BLOB NOT NULL,h BLOB NOT NULL,ts INTEGER NOT NULL,day TEXT NOT NULL,
    prior BLOB,ord INTEGER NOT NULL DEFAULT 0,ambiguous INTEGER NOT NULL DEFAULT 0,
    exact INTEGER NOT NULL,raw TEXT NOT NULL,delta TEXT,delta_day TEXT,
    PRIMARY KEY(source,h)
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS scan_sequence ON scan_events(source,session,ts,ord,h);
CREATE INDEX IF NOT EXISTS scan_exact_sequence ON scan_events(source,session,ts,ord,h) WHERE exact=1;
CREATE INDEX IF NOT EXISTS scan_inexact ON scan_events(source,session,ts) WHERE exact=0;
CREATE INDEX IF NOT EXISTS scan_ambiguous ON scan_events(source,session,ts) WHERE ambiguous=1;
CREATE INDEX IF NOT EXISTS scan_prior ON scan_events(source,session,prior);
CREATE TABLE IF NOT EXISTS scan_days(day TEXT NOT NULL,source TEXT NOT NULL,counts TEXT NOT NULL,PRIMARY KEY(day,source)) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS scan_base_days(day TEXT NOT NULL,source TEXT NOT NULL,complete INTEGER NOT NULL,stamp INTEGER NOT NULL,PRIMARY KEY(day,source)) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS scan_files(h BLOB PRIMARY KEY,checkpoint TEXT NOT NULL) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS scan_state(id INTEGER PRIMARY KEY CHECK(id=1),refreshed TEXT,coverage TEXT);
