BEGIN TRANSACTION;
CREATE TABLE ai_companion_usage (
      id TEXT PRIMARY KEY, occurred_at INTEGER NOT NULL, day TEXT NOT NULL,
      purpose TEXT NOT NULL, total INTEGER NOT NULL, input INTEGER, output INTEGER,
      cached INTEGER, cache_write INTEGER, reasoning INTEGER, exact INTEGER NOT NULL,
      complete INTEGER NOT NULL);
CREATE TABLE token_usage_coverage (
      source TEXT PRIMARY KEY, availability TEXT NOT NULL, files_scanned INTEGER NOT NULL,
      malformed_rows INTEGER NOT NULL, undated_rows INTEGER NOT NULL,
      pending_files INTEGER NOT NULL);
INSERT INTO "token_usage_coverage" VALUES('codex','available',1,0,0,0);
INSERT INTO "token_usage_coverage" VALUES('claude-code','available',1,0,0,0);
INSERT INTO "token_usage_coverage" VALUES('pi','available',1,0,0,0);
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
INSERT INTO "token_usage_days" VALUES('2026-02-05','codex',100,80,20,5,0,0,0,0,0,0,1,0,1,0,0);
INSERT INTO "token_usage_days" VALUES('2026-02-06','codex',50,35,15,3,0,0,0,0,0,0,1,0,1,0,0);
INSERT INTO "token_usage_days" VALUES('2026-02-05','claude-code',13,11,2,2,0,0,0,0,0,0,1,0,1,0,0);
INSERT INTO "token_usage_days" VALUES('2026-02-05','pi',10,7,3,2,0,0,0,0,0,0,1,0,1,0,0);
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
INSERT INTO "token_usage_events" VALUES('codex','fd85a44d6cc4ac5abe1396f27d7c2bd2e37f9e428a68d8f057fe53ab491d59d6','5079c48cb23027648005a24285a4f0538c7c7ce44738067a1a6aaf9177bb6149',1770285600000000,1,100,80,20,5,0,NULL,1,'2026-02-05',100,80,20,5,0,NULL,1,1,NULL,0,0);
INSERT INTO "token_usage_events" VALUES('codex','fd85a44d6cc4ac5abe1396f27d7c2bd2e37f9e428a68d8f057fe53ab491d59d6','94e67a45d265fc0c6b5d073e6ea609d15ca03788868b93f1510bb404ca8c525d',1770372000000000,1,150,115,35,8,0,NULL,1,'2026-02-06',50,35,15,3,0,NULL,1,1,'5079c48cb23027648005a24285a4f0538c7c7ce44738067a1a6aaf9177bb6149',0,0);
INSERT INTO "token_usage_events" VALUES('claude-code','a923f84e392825149722c87894ef454992e9e7caf0e1b41772ab5041ccba595d','b7875d897257e941725485d0b1535f2100a30ee7af7f38f96ddf27f64947e519',1770289200000000,0,13,11,2,2,0,NULL,1,'2026-02-05',13,11,2,2,0,NULL,1,1,NULL,0,0);
INSERT INTO "token_usage_events" VALUES('pi','1af3218500125420a0fcce5021e478afba294742b66c02b24f1074a67bf889cc','48c821f3a04ff1e6b5e4cb9ff6c852d8fa8ae7017aa77af3797f24ed78761d85',1770285600000000,0,10,7,3,2,0,NULL,1,'2026-02-05',10,7,3,2,0,NULL,1,1,NULL,0,0);
CREATE TABLE token_usage_files (
      path_hash TEXT PRIMARY KEY, source TEXT NOT NULL, byte_offset INTEGER NOT NULL,
      head_length INTEGER NOT NULL, head_hash TEXT NOT NULL, tail_hash TEXT NOT NULL,
      session_hash TEXT, malformed_rows INTEGER NOT NULL, undated_rows INTEGER NOT NULL,
      last_counter TEXT);
INSERT INTO "token_usage_files" VALUES('b8202157e38c3d6bd3a06cddc531c125378f44c7879aae54e3145cc23720960f','codex',468,468,'43577b403790ec19ab06beec0701febe31da1c0882275e263130e9aead0d943c','78e15183c080c6452492eba234111a5d81be4aa9414f5f5e136731fabb2e762e','fd85a44d6cc4ac5abe1396f27d7c2bd2e37f9e428a68d8f057fe53ab491d59d6',0,0,'94e67a45d265fc0c6b5d073e6ea609d15ca03788868b93f1510bb404ca8c525d');
INSERT INTO "token_usage_files" VALUES('1fb29c49ac1703721935b9da534dcdc76e5bac9c46afaa61be64c6855a6ce3a7','claude-code',578,578,'3b6104ec5fe2751866707e6f104420e550ba37162159a25cfb9881830aba8740','a875863272dc43943c73c3bc65c8baecab28b3e4ea57926883a3dad96b5e5a84','a923f84e392825149722c87894ef454992e9e7caf0e1b41772ab5041ccba595d',0,0,NULL);
INSERT INTO "token_usage_files" VALUES('b55f33d3e33734f86dd0a73bbeb07e48a922c4790e88b0556fd69d8163b7fa93','pi',232,232,'39c450737ead53df5c82bdb97b9d85e59bc8090e4df1393b652c5b5a930158df','39c450737ead53df5c82bdb97b9d85e59bc8090e4df1393b652c5b5a930158df','1af3218500125420a0fcce5021e478afba294742b66c02b24f1074a67bf889cc',0,0,NULL);
CREATE TABLE token_usage_meta (
      key TEXT PRIMARY KEY, value TEXT NOT NULL);
INSERT INTO "token_usage_meta" VALUES('refreshed_at','2026-02-11T00:00:00.000Z');
CREATE INDEX ai_companion_usage_day ON ai_companion_usage(day);
CREATE INDEX token_usage_counter_sequence
      ON token_usage_events(source,session_hash,cumulative,occurred_at,counter_order,event_hash);
COMMIT;
