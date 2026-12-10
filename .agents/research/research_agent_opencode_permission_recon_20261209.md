# Research: Agent artifact vendor fields, object-valued values and `tools` for OpenCode (recon for #464)

## Metadata

**Date:** 2026-12-09
**Domain:** cli
**Triggered by:** [grimoire-rs/grimoire#464](https://github.com/grimoire-rs/grimoire/issues/464): an agent artifact cannot carry OpenCode's per-agent `permission` block, and the OpenCode render drops the common `tools` field. Discussion: `.agents/discussions/agent-opencode-permission.md` (untracked, `State: active`).
**Expires:** 2027-06-09 (re-verify code line numbers on any change to `src/install/render.rs` or `src/install/vendor_opencode.rs`; upstream OpenCode claims need a fresh check, see `.agents/upstream-watchlist.md:20`)

Scope: evidence only, no recommendation. Read-only recon; nothing was built or run (shared host), so every behaviour below is read from source and marked `unverified-by-run` where it rests on a dependency's behaviour.

## Direct Answer

Candidate shapes, evidence per axis. Sections 1 to 11 carry the line references.

| Axis | (a) string in `metadata["opencode.permission"]`, grim parses to YAML | (b) companion native file named from the agent | (c) non-string values under vendor keys in `metadata` | (d) no change |
|---|---|---|---|---|
| Already designed | Yes: `.agents/adr/adr_structured_vendor_metadata.md` (Proposed 2026-07-17) chose exactly this as `FieldType::Json`, allowlisted to one key, and was never accepted or implemented (section 8) | No ADR; mod `[claude] manifest` is the only precedent (section 5) | Rejected in spirit by the same ADR (option b there, a `vendor:` block) on spec-purity grounds | Current state; watchlist rows carry the gap as "gated on ADR acceptance" |
| Wire contract | `metadata` stays string to string; no manifest or lock change | Breaks the one-file rule (section 3); needs a layout change, a feature token and a new pack rule | Breaks `BTreeMap<String,String>` at parse (`src/skill/agent_frontmatter.rs:59`); a map value errors at parse (exit 65), old grim refuses the whole agent | None |
| Old grim reading a new artifact | Installs the agent and warns `unknown metadata key 'opencode.permission' ... dropped (typo?)` (`src/install/render.rs:304`). Permission silently lost, agent unrestricted. A feature token would turn this into "update grim" | Old grim ignores an extra tar entry (install reads only `<name>.md`, `src/install/client_target.rs:542`) unless a feature token is stamped | Old grim fails parse of the whole agent (FrontmatterParse, 65) on every client | n/a |
| Feature token available | Yes, agents can carry one (generic check, section 4), but no agent code path stamps one today | Yes, same | Yes | n/a |
| Validation at `grim build` | Reuses `validate_agent_metadata` (`src/install/render.rs:832`, called `src/command/build.rs:599`): bad literal is `RenderError::InvalidValue`, exit 65. Shape (map of action) is checkable in the convert arm | New file needs its own parse and refusal rules (mod precedent refuses `hooks`, requires one JSON object) | New parse path | Nothing new |
| Determinism and self-heal | Re-emit via `serde_yaml`; ADR demands a byte-identical test and a status-not-modified test (section 7) | Byte copy of a native file is trivially deterministic | Same as (a) once parsed | n/a |
| Authoring cost | A YAML or JSON string inside YAML; multi-line block scalar likely works (section 2, `unverified-by-run`) | Native YAML/JSON authored as its own file; opposite of the "one canonical file" model | Native nested YAML | Post-process outside grim (the reporter's workaround) |
| Reaches other vendors | Same mechanism serves Kilo `permission` (blocked on the same ADR, `src/install/vendor_kilo.rs:46,104`) | Per-vendor files multiply | Generic | none |

## Findings

### 1. Agent parse, validate, render path

- Canonical parse: `AgentFrontmatter::parse_doc` (`src/skill/agent_frontmatter.rs:88`) splits frontmatter and deserializes with `serde_yaml`. `metadata: BTreeMap<String, String>` is `:59`; unknown top-level keys land in `extra: BTreeMap<String, serde_yaml::Value>` (`:63`), so top-level values of any YAML type already round-trip through the parser. `extra` is never rendered for OpenCode (only `description`, `model` and lifted keys are emitted, `src/install/vendor_opencode.rs:420-428`).
- Registry lookup and lifting: `partition_metadata` (`src/install/render.rs:266`). Own-namespace key found in the vendor registry converts via `convert` (`:172`, `:293`); an unknown own-namespace key warns `unknown metadata key '...' for client '...': dropped (typo?)` (`:304`); a foreign namespace drops silently (`:312`). `append_lifted` (`:716`) merges, with a documented-override allowlist per vendor.
- Publish gate: `validate_agent_metadata` (`:832`) projects for every `ClientTarget::ALL`; `src/command/build.rs:599` maps `RenderError` to `metadata_invalid`. Only `project_agent` warnings surface at build. The OpenCode `tools`-drop warning is produced in `agent_index`, not in `project_agent`, so it appears at install (tracing `warn`), not at `grim build`.
- OpenCode render: `OpenCodeVendor::agent_index` (`src/install/vendor_opencode.rs:383-436`). Registry `OPENCODE_AGENT_FIELDS` (`:48-103`). Current `opencode.*` keys and types: `model` String, `mode` Enum(primary, subagent, all), `temperature` Float, `top-p` Float (native `top_p`), `steps` Integer, `prompt` String, `disable` Bool, `hidden` Bool, `color` String. `OPENCODE_AGENT_OVERRIDES = ["model"]` (`:98`). Post-lift validation `drop_invalid_opencode_values` (`:486`) drops a bad `color` or non-positive or unsafe `steps` with a warning.
- Kilo: `KILO_AGENT_FIELDS` (`src/install/vendor_kilo.rs:104-143`) is the same nine minus `prompt`: `model`, `mode`, `temperature`, `top-p`, `steps`, `disable`, `hidden`, `color`. Doc comment `:100-103` says "Object `permission` is left out until `FieldType::Json` exists".
- `FieldType` (`src/install/vendor.rs:52-66`) has six variants: `Bool`, `String`, `Enum`, `Integer`, `Float`, `CommaList`. No `Json`.
- `tools` per client (all drop with a warning unless noted):
  - OpenCode: dropped, warning `agent field 'tools' has no OpenCode equivalent (deprecated upstream in favor of 'permission'); dropped for agent '<name>'` (`vendor_opencode.rs:394-399`), a `tracing::warn` at install (`client_target.rs:564-566`). Stated reason: upstream deprecation in favour of the object-valued `permission`.
  - Kilo: dropped, same wording with "Kilo" (`vendor_kilo.rs:274-279`).
  - Codex: dropped, "no Codex equivalent" (`vendor_codex.rs:577-582`).
  - Cursor: dropped, "no Cursor equivalent" (`vendor_cursor.rs:385-390`).
  - Goose: dropped (`vendor_goose.rs:150-155`).
  - Emitted instead: Claude (string passthrough, `claude.tools` override, `vendor_claude.rs:132`), Copilot (YAML list, `copilot.tools` is `CommaList`, `vendor_copilot.rs:58`), Junie, Droid, Antigravity (lists, per `docs/src/content/docs/agents.md:110-115`). Kiro agents are declined entirely (`src/install/vendor_kiro.rs:17-20`, upstream bug kirodotdev/Kiro#8040), so the issue's Kiro gap is a declined kind, not a dropped field.
- Name-space mismatch to note: the common `tools` string carries Claude-style names (`Read,Grep,Bash`, `src/skill/agent_frontmatter.rs:107`); OpenCode permission keys are lowercase ids (`read`, `edit`, `grep`, `bash`, ... `src/install/vendor_opencode.rs:124-137`). Deriving `permission` from `tools` is a name translation grim has declined elsewhere (section 8, `model`).

### 2. The metadata contract

- Typed as string to string in three parsers: skill `src/skill/skill_frontmatter.rs:69`, rule `src/skill/rule_frontmatter.rs:36`, agent `src/skill/agent_frontmatter.rs:59`. No `grim schema` kind covers agent frontmatter (kinds are config, publish, lock, mcp, hook, settings, mod; `src/command/schema.rs`), so there is no JSON Schema to extend and no schema-drift test for it.
- Docs that state the contract: `docs/src/content/docs/agents.md:217-221` (Limitations: "the `metadata` map is string-valued by the agentskills contract ... not projectable"); `docs/src/content/docs/vendor-metadata.md:12,21,279-280`; `catalog/skills/grim-authoring/references/agent-spec.md:111` and `vendor-metadata.md:89`; source doc comments `vendor_opencode.rs:45-47`, `vendor_claude.rs:122-124`, `vendor_codex.rs:68-70`. The reason given everywhere is the agentskills string-map contract, not a grim limitation of YAML.
- Non-string value today: a mapping or sequence value fails serde at parse, `SkillErrorKind::FrontmatterParse`, classified `ExitCode::DataError` (65) (`src/error.rs:764`). Scalars: `serde_yaml` is 0.9.34 (`Cargo.lock:3067`); my reading is that its string deserializer accepts an unquoted number or bool as its text, but that is `unverified-by-run`. Tests always quote numerics (`agent_frontmatter.rs:127`).
- String values parsed into structure before writing: yes, per `FieldType` in `convert` (`render.rs:172-214`): `Bool` ("true"/"false" only), `Integer` (i64), `Float` (finite f64), `CommaList` (split on comma, trim, drop empties, `comma_list_value` `:218`), `Enum` (closed set). No JSON or YAML parse exists for any key. `CommaList` is the closest precedent for "string in, structure out".
- Multi-line YAML block scalar: parse yields a `String` with newlines (standard YAML). A `FieldType::String` key writes it through as `Value::String`; whether `serde_yaml` emits it as a block or an escaped quoted scalar is `unverified-by-run`. A parse arm for a Json type would receive the full text either way.

### 3. The one-file rule for agents

- Enforced at pack and publish time only: `refuse_stray_stem_files` (`src/skill/skill_package.rs:428`), `pack_agent_file` (`:466`, packs `<name>.md` alone via `pack_index_only` `:473`), called per entry by `grim publish` before the first push (`src/command/publish.rs:1176-1180`). Error `SkillErrorKind::AgentStrayFiles` (`src/skill/skill_error.rs:132`) maps to `DataError` 65 (`src/error.rs:772`). Allowed companions (not packed): `README.md`, `logo.png`, `logo.svg`. Record: `.agents/adr/adr_rule_support_dir_removal.md` (Accepted; "owner-authorised exception to Principle 9", `.claude/rules/arch-principles.md` ADR index).
- Layer layout: one content layer plus at most one requires layer (`src/oci/manifest.rs:104-127`); any other shape is `UnsupportedLayout`, "update grim". An agent artifact is a tar holding `<name>.md`.
- Install side: no stray-file refusal found for an agent. `locate_canonical` takes `<name>.md` (`src/install/installer.rs:3893`) and `materialize_agent` reads that one file (`src/install/client_target.rs:542`); a second tar entry is not read. Before 0.16.0 an agent packed an allowlist of README and logo (`adr_rule_support_dir_removal.md:29`), so installers have met extra agent entries before. What an older grim does with a second packed data file: ignores it (same code path); `unverified-by-run`.

### 4. Feature tokens

- Defined in `src/oci/features.rs`: annotation `com.grimoire.requires-features` (`:16`), `KNOWN_FEATURES = ["dependencies", "mods", "mod-claude-manifest"]` (`:18`), token grammar `is_feature_name`, caps 1024 bytes and 32 names. `check_required_features` returns `UnknownFeatures` ("update grim (this is grim X)") for a name not in the reader's list.
- Enforced for every kind at the three read seams: resolve (`src/resolve/graph.rs:728`), install (`src/install/installer.rs:3087`), fetch (`src/fetch.rs:361`). Error document reason `unsupported-artifact-feature`, exit 65.
- Stamped by: `stamp_mods_feature` on releases with a mod edge (`src/command/release.rs:391,515,610,705`) and the mod annotation builder for `[claude] manifest` (`src/oci/annotations.rs:993-995`). `annotations_for_agent` (`:616`) stamps none, but nothing in the checker is kind-specific, so an agent annotation builder could call `add_feature`. A new token is only understood by grim releases that list it; before that release it must not be stamped.

### 5. Mod `[claude] manifest` passthrough (#451, closed)

- Issue text: `mod.toml` `[claude] manifest = "plugin.json"` names one JSON file at the top of `claude/`; grim copies every top-level key into the generated `plugin.json`; `name` and `types` replaced by grim, `hooks` refused; content of copied keys not validated; the named file is the only non-code file a harness dir may hold; a feature token guards older grim.
- Code: `ClaudeTable.manifest` (`src/oci/mod_manifest.rs:158-167`), name check `check_manifest_name` (`:389`, one `.json` file name, no separator), `parse_claude_manifest` (`:414`: valid JSON, one object, no `hooks` key). Packing treats the file as the sidecar (`src/install/mod_validate.rs:332`, `read_sidecar` `:383`); render merges it first, then `types` removed and re-set and `name` overwritten (`src/install/mod_render.rs:83-90`). Token `mod-claude-manifest` (`features.rs:22`).
- Posture: structural validation only (object, no `hooks`), no schema check of copied keys; the harness is the validator. The file is a layer entry beside code, not a sibling of the package.
- Difference from agents: a mod is already a directory tree with per-harness subdirectories, so a native sidecar is one more entry; an agent is exactly `<name>.md` and the one-file rule was a deliberate 0.16.0 refusal.

### 6. Settings kind, OpenCode `/permission/<tool>`

- `src/install/vendor_opencode.rs:122` `/permission` (Enum allow|ask|deny, scalar, global only); `:123-152` `/permission/<tool>` (map-merge, global only), value either an action or a glob to action object (`Ty::OneOf(Enum, EnumMap)`), key set: `read, edit, glob, grep, bash, task, todowrite, skill, lsp, question, webfetch, websearch, external_directory, doom_loop`. `list` is absent (named in #289).
- #289 (open): "OpenCode permission schema drift: V2 permissions vs the 1.19.5 binary". The published schema deprecates `permission` for a V2 `permissions` shape that the 1.19.5 binary rejects; grim ships what the binary accepts. Done-when: rows follow V2 once a release accepts it, old rows keep working or migrate, `list` added.
- Watchlist `.agents/upstream-watchlist.md:20` "Agent `permission` map" (OpenCode): dropped (scalar-only metadata); verified 2026-09-27 against OpenCode 1.18.32; gated on `adr_structured_vendor_metadata.md` acceptance. Row `:129` is the Kilo twin. Row `:49` is the V1/V2 split: grim writes V1 shapes, V2 "still accepts" the keys, verified 2026-11-16, re-verify when the installer default moves to V2.

### 7. Stability constraints

- `AGENTS.md` Principle 9: "Stabilization freeze on the road to 1.0.0: breaking changes are prohibited ... Schema evolution is additive-only (new fields optional + default; enum literals added, never removed). ... renderer changes prove self-heal (re-materialize leaves `status` not-modified)."
- `docs/src/content/docs/stability.md:644-654` (Unstable section, "Vendor render layout"): the exact files grim writes under a client root "are not a contract"; free to move between minors. `:797-822` (The compatibility promise): artifacts stay discoverable by the client; "status, update, and uninstall keep working across upgrades"; migration is "re-materializes the artifact at its new path, re-anchors the install record, and reaps the unmodified old output"; a locally modified old file is never deleted.
- `.agents/adr/adr_render_layout_stability.md` Decision 1 (`:100-123`): render layout is outside the 1.0 contract provided artifacts remain discoverable, `status`/`update`/`uninstall` keep working, and `grim status --format json` `outputs` is the discovery channel; risk mitigation `:212`: the promise is testable by an upgrade fixture (install with old layout, upgrade, `status`/`uninstall` must work). The repo already pins "agent_index is a pure function" for OpenCode (`vendor_opencode.rs:787-807`).
- What this means for a renderer change to already-published agents: the content of a rendered agent file is render output, not a frozen surface (stability.md:644), but the self-heal obligation applies. Adding `permission` from a new key does not alter agents lacking the key. Deriving `permission` from existing `tools` would change the rendered output of every already-published OpenCode agent that has `tools` on its next render. How an unchanged pin behaves when only the renderer changes is governed by `.agents/adr/adr_output_ownership_without_state.md` (record trusted while files match it; when files differ and the lock names another digest, compare with a render of that pin) and the `AlreadyInstalled` short-circuit (`installer.rs:4519-4568` test); I did not trace whether an unchanged-pin `grim install` re-renders (see leads).
- Schema additivity: `metadata` values and keys are additive under (a); (c) changes the value type (non-additive for old readers); (b) adds a pack layout.
- Docs parity: `docs/src/content/docs/vendor-metadata.md` registry tables have a parity test for Claude skill keys only; the structured-metadata ADR notes none covers `OPENCODE_AGENT_FIELDS` (`adr_structured_vendor_metadata.md` plan item 4). `docs/src/content/docs/agents.md` emit matrix carries a row-presence invariant (`.claude/rules/docs-style.md`).

### 8. Prior decisions

- `.agents/adr/adr_agent_artifact_kind.md`: Considered and decision item 6 (`:79-84`): "object-valued vendor fields (Claude `mcpServers`/`hooks`, OpenCode `permission`, Copilot `mcp-servers`) are not projectable (the metadata map is string-valued)"; drivers `:35-36` "KISS/YAGNI: no model-alias translation tables, no object-valued metadata, no support directories until a real need appears"; item 2 (`:44-56`) common `model`/`tools` with a silent `<vendor>.<field>` override.
- `.agents/adr/adr_structured_vendor_metadata.md` (Status **Proposed**, 2026-07-17, deciders: maintainer; never accepted, `tools` and `permission` untouched since): chose `FieldType::Json` (inline-parsed string, YAML superset of JSON, canonical re-serialization), allowlisted to exactly `opencode.permission`; rejected a top-level `vendor:` block (spec impurity) and deferral; accepted risks: only syntactic validation of the shape, ergonomics of YAML-in-a-string. Its plan items 1-8 are unchecked; it requires a determinism test and a self-heal test. It leaves Claude `hooks` to the hook kind and `mcpServers`/`mcp-servers` to the MCP kind. Listed in the frozen "Proposed ADRs referenced by plans" allowlist, `.claude/tests/test_ai_config.py:1908`. Mentioned as unlocking OpenCode `permission` and Codex `nickname_candidates` in `.agents/adr/adr_vendor_wave_expansion.md:265-267`; deferred by `.agents/plans/plan_upstream_followups_2.md:49` and `.agents/plans/meta-plan_execute_review_fixes_vendor_capability_unlock.md:85` ("No FieldType::Json work").
- `tools` dropped for OpenCode: `vendor_opencode.rs:388-390` ("deprecated upstream in favor of the object-valued `permission` - see the vendor capability watchlist"); `adr_codex_vendor.md:64` for Codex ("`tools` has no Codex equivalent and is dropped with a warning").
- "No translation between vendors" (`model` precedent): `docs/src/content/docs/agents.md:230-232` ("No model translation. The common `model` passes through verbatim; use `opencode.model` when the OpenCode side needs a `provider/model-id` value"); `src/skill/agent_frontmatter.rs:45-46`; ADR item 2 and drivers above. No ADR text found that rules on deriving one vendor's field from a common field generally; the closest is the agent ADR's "no model-alias translation tables".
- `adr_vendor_support_tiers.md` (class 2 compensating render, Tier 1 clients include OpenCode): relevant to whether a derived `permission` is a compensating render of a documented static artifact; the ADR does not discuss agent `tools`.

### 9. Threat model

`.claude/rules/arch-threat-model.md` does not mention an agent's tool restriction. `.agents/adr/adr_artifact_trust_model.md:165` lists out of scope: "Anything the *harness* owns: which tools an agent may run, sandboxing, approval prompts at execution time. grim installs config; it is not the execution policy layer", with the 2026-11-04 amendment: "grim delivers harness-owned config, and the harness stays the execution policy layer. grim promises a value was delivered, never that it is enforced." So a tool restriction is not a boundary grim promises; dropping it is not a security defect under T1-T5, but delivering an unrestricted agent where a restricted one was authored is a fidelity gap the issue calls out. The settings kind carries a stronger posture for permission writes (consent, change list, fence, I5 evidence) than a package-authored per-agent block would.

### 10. Consumers

- `.claude/rules/subsystem-artifact-kinds.md:15-24`: indexer reads `grim describe` JSON fields only (`kind`, `summary`, `keywords`, `deprecated`, `replaced_by`, `requires`), never agent frontmatter; the VS Code extension reads `grim --format json` of search, fetch (`--path`, `--vendor`), describe, status. I grepped `/home/mherwig/dev/grimoire-rs/indexer/src` and `vscode/src`: no read of agent `metadata` or `opencode.*` keys found. A new metadata key or value type does not touch either, except: `grim fetch --vendor opencode` returns the projected per-vendor content (`src/fetch.rs`, vscode `src/grim.ts:1030` sends `--vendor`), so an extension preview would show a `permission` block in the OpenCode projection; text only.
- No agent JSON Schema exists, so no schema consumer.

### 11. Related issues and PRs

`gh issue list --search` results: [#464](https://github.com/grimoire-rs/grimoire/issues/464) (open, the request; no comments), [#289](https://github.com/grimoire-rs/grimoire/issues/289) (open, V2 `permissions` drift), [#451](https://github.com/grimoire-rs/grimoire/issues/451) (closed, mod manifest), [#149](https://github.com/grimoire-rs/grimoire/issues/149) (closed, Kilo upstream refresh; `permission` waits on `FieldType::Json`), [#144](https://github.com/grimoire-rs/grimoire/issues/144) (closed, Copilot refresh; its body is the only issue text mentioning `FieldType::Json`), [#143](https://github.com/grimoire-rs/grimoire/issues/143) (closed, Codex refresh), [#430](https://github.com/grimoire-rs/grimoire/issues/430) (closed, hook "vendor-specific response fields passthrough", a native-passthrough precedent for another kind). No existing issue or PR proposes `FieldType::Json` or a structured-metadata implementation. Searches for "agent tools" and "codex tools" found nothing specific to dropped `tools`; the Kiro agent gap has no dedicated issue (declined in `vendor_kiro.rs:17-20`, watchlisted).

## negative

- The brief assumes the object-valued exclusion is only a docs statement. It is also an open Proposed ADR that already picked option (a); candidate (a) is not new, and the unresolved question is why it stayed Proposed.
- The brief assumes the agent file is checked by a schema from `grim schema`. There is no agent schema kind.
- The brief assumes the older-grim behaviour on a second file is a refusal. Nothing on the install side refuses it (refusal is pack-time only); older grim would ignore it, not refuse it, unless a feature token is stamped.
- The OpenCode `tools` drop warning is not shown by `grim build`; only at install. Nothing proves publishers see it.
- `grim-authoring` skill and `docs/.../agents.md` both state the limitation as a contract of agentskills. The agentskills constraint is on skills (`SKILL.md`); agents are a grim kind with grim's own frontmatter, so the "spec purity" reason applies to agents only by analogy (not verified against the agentskills spec).
- Two-layer lookup via mod `[claude] manifest` was the issue's cited shape; mods and agents differ in layout, so the mod precedent does not transfer directly (section 5).
- Dead end: no ADR or plan decides "derive one vendor's field from a common field".

## leads

- Why `adr_structured_vendor_metadata.md` stayed Proposed since 2026-07-17: ask the owner; it may hold a reason not in the file, and acceptance is its own gate.
- Re-verify upstream OpenCode agent `permission` and `tools` semantics against the current release (watchlist row is from 1.18.32, 2026-09-27; 1.19.5 and V2 have since shipped): the issue's example key set (`external_directory`, `skill`, MCP glob `my-mcp-server_*`) should be checked against the V1 and V2 agent schemas.
- Unchanged-pin re-render behaviour: does an already-installed OpenCode agent get re-rendered by a newer grim without a pin change (matters for any derived `permission` and the Principle 9 self-heal claim); trace `installer.rs` `AlreadyInstalled` and `adoption.rs`.
- Codex `tools` and Kiro agents (the issue's two "related gaps"): Codex has `sandbox_mode` and Kiro agents are declined on an upstream bug; each is its own decision.
- Settings-kind alignment: the shape of `/permission/<tool>` (action or glob-to-action map, `src/install/vendor_opencode.rs:123-152`) is a candidate validator for an agent-level block, and #289 will move both; a design should name which one leads.
- Claude-style `tools` to OpenCode permission key name table: if derivation is ever considered, someone must own the mapping (Read to read, Bash to bash, MCP globs) and its upkeep; no table exists today.
