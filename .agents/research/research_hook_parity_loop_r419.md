# R-419: how Codex records and checks hook trust (rust-v0.172.0, rust-v0.173.0)

Date 2026-12-02. Method: source read of `openai/codex` at both tags, plus a **run** of the installed 0.172.0 `codex app-server` (stdio JSON-RPC `hooks/list`, scratch `CODEX_HOME`, no login) which returns `currentHash` and `trustStatus` per hook. My reimplementation matched the client byte for byte, for an explicit timeout and for the default.

## 1. Where trust lives
- `config.toml`: `[hooks.state."<key>"]` with `trusted_hash` (string), optional `enabled` (bool), `trusted_content_hash` (plugins only). `HookStateToml`, `codex-rs/config/src/hook_config.rs`.
- Read only from the **User** layer (`$CODEX_HOME/config.toml`) and **SessionFlags** (`-c hooks.state...`); project, managed and plugin layers are skipped. `hook_states_from_stack`, `codex-rs/hooks/src/config_rules.rs` (identical both tags). Later layer wins per field. Map key is `trim()`med; empty keys and records that fail to deserialise are silently ignored.

## 2. Key
`hook_key(key_source, event, group_index, handler_index)` = `"{key_source}:{event_label}:{group_index}:{handler_index}"` (`codex-rs/hooks/src/lib.rs`, identical both tags).
- `key_source` for a hooks.json hook = `source_path.display().to_string()` where `source_path = <layer config folder>/hooks.json` (`load_hooks_json`, `engine/discovery.rs`), converted with `AbsolutePathBuf::from_absolute_path` (absolute, lexically normalised; no symlink resolution at this step).
- User layer folder = parent of the User config file = `find_codex_home()`: `$CODEX_HOME` **canonicalised** (symlinks resolved, dir must exist) when set (`utils/home-dir/src/lib.rs`); default `~/.codex` otherwise. So grim must key on the canonical path of `$CODEX_HOME` when the env var is set. Run confirmed key `<abs>/hooks.json:pre_tool_use:0:0`.
- `event_label` = `hook_event_key_label`: snake_case, e.g. `pre_tool_use`, `permission_request`, `post_tool_use`, `session_start`, `session_end`, `user_prompt_submit`, `stop`, `subagent_start/stop`, `pre/post_compact`, `pre/post_model_request`, `interrupt`. Note hooks.json spells events PascalCase (`PreToolUse`); only the key and the hashed `event_name` use snake_case.
- Indices 0-based. `group_index` = position in that event's array in the file (a group with an invalid matcher is `continue`d but still consumes its index); `handler_index` = position in `group.hooks`. Skipped handlers (empty command) still consume an index. Inserting a group above shifts the key; there is no hash-based fallback lookup (exact key `HashMap::get`).

## 3. Hash (`hook_hash`, `engine/discovery.rs`; `version_for_toml`, `config/src/fingerprint.rs`)
Algorithm for a command handler:
1. Handler normalisation (`append_matcher_groups`): on non-Windows `command` is used (on Windows `commandWindows` replaces it when present); `commandWindows` set to None in the hashed form. `timeout` = `timeout.unwrap_or(600).max(1)`; for SessionEnd/Interrupt: default `SESSION_END_DEFAULT_TIMEOUT_SEC`, clamped to `1..=SESSION_END_MAX_TIMEOUT_SEC` (constants not read, unverified: grim writes no such events today). `async` = the **declared** flag (not the SessionEnd-downgraded one). `statusMessage` as declared. `additionalContextLimit` dropped if equal to the default token limit, forced None for events that cannot emit context.
2. Identity struct = `{event_name: <snake_case label>, matcher: <resolved matcher>, hooks: [<one normalised handler>]}` (single-handler synthetic group, so siblings never matter). `matcher` is `None` for events without matcher support (`PreModelRequest, PostModelRequest, UserPromptSubmit, Stop, Interrupt`; `matcher_pattern_for_event`, `events/common.rs`) even if the file has one.
3. Serialised to a `toml::Value` (None fields omitted; serde renames apply: `commandWindows`, `timeout`, `statusMessage`, `additionalContextLimit`, `type = "command"`), then to `serde_json::Value`, all object keys **sorted**, compact `serde_json::to_vec` (no spaces, non-ASCII not escaped), SHA-256, rendered `sha256:` + 64 lowercase hex.
4. Resulting JSON for grim's elements, e.g. `{"event_name":"pre_tool_use","hooks":[{"async":false,"command":"...","timeout":5,"type":"command"}],"matcher":"Bash"}`.

So `CodexHandlerIdentity` fields that matter: event (snake_case), matcher (only for matcher-capable events, absent when None), command, timeout (default 600 when grim omits it; grim's gatekeeper writes `timeout`), async (false; grim never writes it), status message (grim never writes it). Plus key source: canonical hooks.json path, group index, handler index. Not hashed: path, indices, siblings.

## 4. Trust decision (`hook_trust_status`)
Plain string equality of stored `trusted_hash` against `current_hash`: equal = trusted; present and different = **modified**; absent = **untrusted**. Managed layers (System, Mdm, enterprise, legacy managed) skip trust. `hook_enabled`: `enabled = false` in state disables. Non-user hook (plugin) hashes get `"<declaration>/<content>"` form and `trusted_content_hash`; irrelevant to user hooks.json.

**Unrecognised format**: no versioning or parsing of the stored string. Run with `trusted_hash = "v2:abc"` returned `trustStatus: "modified"` (hook not run until re-approved). Same code at both tags.

## 5. Tag differences (0.172.0 vs 0.173.0)
- `hooks/src/lib.rs`, `config_rules.rs`, `fingerprint.rs`: identical.
- 0.173.0 adds an optional `onFailure` (`continue|block`, `skip_serializing_if = Option::is_none`) to Command and McpTool handlers (`codex-protocol/src/hooks.rs`, `HookFailurePolicy`), carried into the hashed config (`discovery.rs`) and rejected for async/SessionEnd/model-request hooks. **For a handler without `onFailure` the serialised identity is unchanged, so the hash and key are identical in both tags.** A test (`failure_policy_is_preserved_in_discovery_and_trust_hashes`) shows `onFailure:block` changes the hash. 0.173.0 not run (not installed); source diff only.
- Consequence: no second fixture set needed. If grim ever writes `onFailure`, the identity gains a field from 0.173.0.

## 6. Non-interactive hash computation
No `codex hooks` subcommand. `codex app-server` (stdio) answers `hooks/list` with `currentHash`, `key`, `trustStatus` and needs no login (script: `scripts/appsrv.py`, initialize + initialized + `hooks/list {cwds:[dir]}`). Usable as a test oracle in acceptance tests when `codex` is present.

## Watchlist row draft
| Codex hook trust record | `[hooks.state."<hooks.json path>:<snake_event>:<group>:<handler>"] trusted_hash = "sha256:<hex>"`, user config.toml only; hash = sha256 of key-sorted compact JSON of `{event_name, matcher?, hooks:[normalised handler]}`; unknown hash string reads as `modified` | `rust-v0.172.0` (source read **and run** via app-server `hooks/list`), `rust-v0.173.0` (source-read, not run; only change: optional `onFailure`, hash-neutral when absent) | 2026-12-02 |

## Open doubts
- 0.173.0 not executed; conclusion rests on a full diff of `hooks/`, `config/` and `protocol/hooks.rs`.
- Windows: `commandWindows`/`cfg!(windows)` command choice and path display form (drive letter, `\\?\`) not verified; grim writes shell form via `cmd /C` on Windows so the hashed `command` is the one grim writes.
- SessionEnd/Interrupt timeout constants not read.
- `AbsolutePathBuf::from_absolute_path` normalisation for odd `CODEX_HOME` (`..` components) not tested; canonicalisation of `CODEX_HOME` is by source only.
- Codex issue openai/codex#21615 describes writing these records as an integrator workaround, not a supported API: the format may change without notice; hence the watchlist row.
