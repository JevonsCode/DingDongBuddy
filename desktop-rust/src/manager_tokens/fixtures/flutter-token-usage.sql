BEGIN TRANSACTION;
CREATE TABLE ai_companion_usage (
      id TEXT PRIMARY KEY, occurred_at INTEGER NOT NULL, day TEXT NOT NULL,
      purpose TEXT NOT NULL, total INTEGER NOT NULL, input INTEGER, output INTEGER,
      cached INTEGER, cache_write INTEGER, reasoning INTEGER, exact INTEGER NOT NULL,
      complete INTEGER NOT NULL);
INSERT INTO "ai_companion_usage" VALUES('synthetic-internal-1',1767236400000,'2026-01-01','connectionTest',150,100,50,30,0,9,1,1);
CREATE TABLE token_usage_coverage (
      source TEXT PRIMARY KEY, availability TEXT NOT NULL, files_scanned INTEGER NOT NULL,
      malformed_rows INTEGER NOT NULL, undated_rows INTEGER NOT NULL,
      pending_files INTEGER NOT NULL);
INSERT INTO "token_usage_coverage" VALUES('codex','available',1,0,0,0);
INSERT INTO "token_usage_coverage" VALUES('claude-code','available',1,1,0,0);
INSERT INTO "token_usage_coverage" VALUES('pi','missing',0,0,0,0);
CREATE TABLE token_usage_days (
      day TEXT NOT NULL, source TEXT NOT NULL, total INTEGER NOT NULL,
      input INTEGER NOT NULL, output INTEGER NOT NULL, cached INTEGER NOT NULL,
      cache_write INTEGER NOT NULL, reasoning INTEGER NOT NULL,
      unknown_input INTEGER NOT NULL, unknown_output INTEGER NOT NULL,
      unknown_cached INTEGER NOT NULL, unknown_write INTEGER NOT NULL,
      unknown_reasoning INTEGER NOT NULL, inexact INTEGER NOT NULL,
      events INTEGER NOT NULL, partial INTEGER NOT NULL,
      attribution_gaps INTEGER NOT NULL DEFAULT 0,
      PRIMARY KEY(day,source));
INSERT INTO "token_usage_days" VALUES('2025-12-31','codex',150,100,50,30,0,9,0,0,0,0,0,0,1,0,0);
INSERT INTO "token_usage_days" VALUES('2026-01-01','claude-code',17,12,0,0,0,0,0,1,1,1,1,1,1,1,0);
CREATE TABLE token_usage_events (
      source TEXT NOT NULL, session_hash TEXT NOT NULL, event_hash TEXT NOT NULL,
      occurred_at INTEGER NOT NULL, cumulative INTEGER NOT NULL,
      raw_total INTEGER NOT NULL, raw_input INTEGER, raw_output INTEGER,
      raw_cached INTEGER, raw_write INTEGER, raw_reasoning INTEGER,
      raw_exact INTEGER NOT NULL,
      day TEXT NOT NULL, delta_total INTEGER NOT NULL DEFAULT 0,
      delta_input INTEGER, delta_output INTEGER, delta_cached INTEGER,
      delta_write INTEGER, delta_reasoning INTEGER, delta_exact INTEGER NOT NULL,
      delta_attribution INTEGER NOT NULL DEFAULT 1,
      preceding_counter TEXT, counter_order INTEGER NOT NULL DEFAULT 0,
      ambiguous_epoch INTEGER NOT NULL DEFAULT 0,
      PRIMARY KEY(source,event_hash));
INSERT INTO "token_usage_events" VALUES('codex','aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa','1111111111111111111111111111111111111111111111111111111111111111',1767200400000000,1,150,100,50,30,0,9,1,'2025-12-31',150,100,50,30,0,9,1,1,NULL,0,0);
INSERT INTO "token_usage_events" VALUES('claude-code','aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa','2222222222222222222222222222222222222222222222222222222222222222',1767236400000000,0,17,12,NULL,NULL,NULL,NULL,0,'2026-01-01',17,12,NULL,NULL,NULL,NULL,0,1,NULL,0,0);
CREATE TABLE token_usage_files (
      path_hash TEXT PRIMARY KEY, source TEXT NOT NULL, byte_offset INTEGER NOT NULL,
      head_length INTEGER NOT NULL, head_hash TEXT NOT NULL, tail_hash TEXT NOT NULL,
      session_hash TEXT, malformed_rows INTEGER NOT NULL, undated_rows INTEGER NOT NULL,
      last_counter TEXT);
INSERT INTO "token_usage_files" VALUES('1111111111111111111111111111111111111111111111111111111111111111','codex',200,12,'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa','aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa','aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa',0,0,NULL);
INSERT INTO "token_usage_files" VALUES('2222222222222222222222222222222222222222222222222222222222222222','claude-code',200,12,'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa','aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa','aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa',0,0,NULL);
CREATE TABLE token_usage_meta (
      key TEXT PRIMARY KEY, value TEXT NOT NULL);
INSERT INTO "token_usage_meta" VALUES('refreshed_at','2026-01-01T03:00:00.000Z');
CREATE INDEX ai_companion_usage_day ON ai_companion_usage(day);
CREATE INDEX token_usage_counter_sequence
      ON token_usage_events(source,session_hash,cumulative,occurred_at,counter_order,event_hash);
COMMIT;
