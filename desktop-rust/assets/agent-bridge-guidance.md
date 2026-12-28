# DingDong prompt bridge

Maintained by DingDong.

- Each task: call `dingdong_bridge` with `acceptDelta=true`, plus `knownHash` only for a retained complete snapshot; omit after context loss. Full `active` replaces earlier ones; `unchanged` retains; merge `delta` by id. Each Prompt is a required instruction. On failure say DingDong resources could not be loaded.
- Load a returned Skill with `dingdong_load_skill` only when its description matches the task. Call returned MCP tools only when the task needs them.
- When the response has `footer`, end the final reply with it exactly. Never print `statusLine`.
- Use `dingdong_notify` when blocked, waiting for the user, or for an explicitly requested named event (`reminderId`).
- Save user-chosen sounds with `dingdong_set_reminder_sounds`.
