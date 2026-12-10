# Research: Cross-client audit of an author's tool restriction or grant (skills and agents)

## Metadata

**Date:** 2026-12-09
**Domain:** cli
**Triggered by:** ADR input on the OpenCode agent `permission` gap: is the loss of an author's tool limits specific to OpenCode agents, or a wider pattern, and does each client have a native target to render into. Siblings (not repeated): `research_agent_vendor_passthrough_harness_formats_20261209.md` (agent field tables), `research_agent_opencode_permission_recon_20261209.md`, `research_agent_opencode_permission_prior_art_20261209.md`. Discussion: `.agents/discussions/agent-opencode-permission.md`.
**Expires:** 2027-03-09. Upstream churn is high (see sibling); local line numbers expire on any edit to `src/install/vendor_*.rs`, `src/install/render.rs`, `src/skill/skill_frontmatter.rs`.

No recommendation, by request. Nothing was built or run: every grim behaviour is read from source. Upstream rows were fetched 2026-12-09 from the vendor's own doc page or from a shallow clone of the vendor's repository at the commit named; a row resting on anything weaker is marked `unconfirmed`. Local clones used: `anthropics` docs page only for Claude Code; `sst/opencode` `c02dec9e` (V2 dev) plus tag `v1.19.6`; `openai/codex` `b6ca75f`; `google-gemini/gemini-cli` `47337ee`; `Kilo-Org/kilocode` `26a3c1c` (package 7.8.44); `aaif-goose/goose` `f50f81c`; `cline/cline` `271201e`; `zed-industries/zed` `d68056d`; `openclaw/openclaw` `1c16e7bd8`; `warpdotdev/warp` `9807340` (no skill loader read; docs only).

## Direct Answer

1. **Skills: nothing is lost by grim; the loss is upstream.** The top-level `allowed-tools` string reaches the installed `SKILL.md` for every client that gets skills (all 19 targets). The only thing grim ever removes is a `<vendor>.*` metadata key. Of the 18 harnesses, 4 act on `allowed-tools` at all (Claude Code, Copilot: grant; Droid: records only, not enforced; Cline SDK and Zed: parse and do not apply). No harness documents or implements `allowed-tools` as a *restriction* except Claude Code's separate `disallowed-tools` (a restriction, grim-lifted for Claude only).
2. **Agents: the loss is wider than OpenCode.** grim drops the common `tools` in 5 of 12 agent-installing clients (OpenCode, Kilo, Codex, Cursor, Goose), each with an install-time warning and no build-time warning. Of those 5, 2 have a native per-agent tool/permission field (OpenCode `permission`, Kilo `permission`), 1 a partial switch (Cursor `readonly`), 1 a partial feature toggle (Codex `features.*`), and 1 nothing (Goose). The other 7 render `tools` into a native list.
3. **A second, subtler loss**: for the 7 clients that render `tools`, the list is passed as authored. Tool vocabularies differ (Claude `Read, Grep`, Gemini `read_file`, Copilot aliases `read`, Droid case-sensitive ids), so "limited as written" does not mean "limited as intended" (Part B, finding 5).

## Part A: Skills

### A1. Local: what reaches the installed `SKILL.md`

Parsing: `SkillFrontmatter` models `name`, `description`, `license`, `compatibility`, `allowed-tools` (`Option<String>`, `src/skill/skill_frontmatter.rs:61-63`), `metadata: BTreeMap<String,String>` and a `#[serde(flatten)] extra` bag for every other top-level key (`:74-75`). A YAML list under `allowed-tools` fails the `Option<String>` parse; `render_skill_doc` then returns `None` (`src/install/render.rs:568-575`) and the file installs verbatim.

Verbatim or re-rendered:
- A skill with **no** tool-namespaced `metadata` key (no key whose prefix is a known vendor, `has_tool_namespaced_metadata`, `render.rs:149`) installs byte-identical for every client (`render_skill_doc` `:581-583`, `render_universal_skill_doc` returns `None` at `:624-629`).
- A skill **with** one is re-serialized (`serde_yaml`): struct fields in declaration order (including `allowed-tools`), then `extra` keys, then lifted native keys (`project_skill`, `render.rs:334-350`). Top-level `allowed-tools` survives this path (it serializes from the typed field; `to_mapping`, `render.rs:703`). The `extra` bag also survives, for every client, so a top-level `disable-model-invocation:` or `disallowed-tools:` reaches every client verbatim.

Per client:
- **Claude** (`vendor_claude.rs:343`, registry `:44-123`) is the only client with a skill registry. `claude.allowed-tools` (`:90`) and `claude.disallowed-tools` (`:95`) lift to top-level `allowed-tools` / `disallowed-tools`, String, verbatim (comma or space, Claude accepts both; doc `vendor-metadata.md:202-203`). If the file also has a top-level `allowed-tools`, the lifted value wins and a warning fires at install: "metadata key 'claude.allowed-tools' overrides the top-level 'allowed-tools' frontmatter key" (`append_lifted`, `render.rs:716-731`; skill call `:346`, empty `expected_overrides`).
- **Every other client** routes `skill_index` through `render_skill_doc` with an empty registry (cursor `:330`, amp `:239`, warp `:349`, goose `:119`, kilo `:253`, copilot `:561`, junie `:274`, antigravity `:412`; the same shape for codex, gemini, droid, kiro, opencode, qoder, cline, openclaw, zed per `grep "fn skill_index"`), or the universal renderer (`agents`, `vendor_agents.rs:111`). `claude.allowed-tools` and `claude.disallowed-tools` hit the **foreign-namespace** arm of `partition_metadata` and are **dropped silently** (`render.rs:311-313`, comment "Foreign tool namespace: not for this vendor, drop silently"). No warning at publish (`validate_namespaced_metadata`, `render.rs:760-768`, runs `project_skill` per target and only collects own-namespace typo warnings) and none at install.
- Pool clients (`agents`, Codex, Amp, Warp, Goose, Antigravity, Kilo and others) write one shared `.agents/skills/<name>/SKILL.md`; byte equality across members is enforced (`vendor.rs:589-625`, `pool_capable` requires an empty `skill_fields`). Consequence: a client cannot be given its own `allowed-tools` without leaving the pool.
- Publish-time nudge (`render.rs:801-817`): a top-level key in `extra` equal to a Claude registry `field` or `native` (for example `disallowed-tools`, `disable-model-invocation`, `paths`, `context`) warns "top-level frontmatter key '<k>' is not an agentskills field; author it as metadata 'claude.<field>' instead". Following that nudge moves the key out of the top level, where non-Claude harnesses that read it (OpenCode V2, Zed, Droid, Cursor, OpenClaw read `disable-model-invocation`; see A2) would have seen it. `allowed-tools` is a typed field, not in `extra`, so it is never nudged.
- Docs: `docs/src/content/docs/artifacts.md:191` describes `allowed-tools` as "Space-separated list of pre-approved tools; experimental in the spec, and support varies by client".

### A2. Upstream: does the harness read `allowed-tools` from `SKILL.md`

Spec text (`agentskills/agentskills` `docs/specification.mdx` on `main`, fetched 2026-12-09, same as sibling commit `217be54`): table row "`allowed-tools` | No | Space-separated string of pre-approved tools the skill may use. (Experimental)"; section "A space-separated string of tools that are pre-approved to run", "Experimental. Support for this field may vary between agent implementations"; example `Bash(git:*) Bash(jq:*) Read`. So the spec meaning is a **grant** (pre-approval), not a restriction.

| Harness (version / date) | Reads `allowed-tools`? | Meaning | Syntax | Native skill-level deny / permission field | Source |
|---|---|---|---|---|---|
| Claude Code (docs 2026-12-09) | yes | **grant**: "Tools Claude can temporarily use without asking permission once this skill is invoked"; "Unlisted tools: Claude can still call tools that aren't listed, under your permission settings"; clears when the user sends the next message; ignored for MCP-sourced skills; not applied under `allowManagedPermissionRulesOnly`; bare-repo folders ignore it for `git` Bash commands | space- or comma-separated string, or YAML list; `Bash(git add *)` patterns (spec's `Bash(git:*)` form not shown on the page) | yes: `disallowed-tools` ("Tools removed from Claude's available pool while this skill is active"; same string/list forms; cannot remove `EndConversation`); also `disable-model-invocation`, `user-invocable`, `context: fork` | https://code.claude.com/docs/en/skills (frontmatter table, "Pre-approve tools for a skill") |
| OpenCode 1.x (v1.19.6) | no | n/a: "Only these fields are recognized ... Unknown frontmatter fields are ignored." | n/a | none per skill; agent-level `permission.skill` allow/deny/ask by skill name (not a per-skill tool limit) | `sst/opencode` tag v1.19.6 `packages/web/src/content/docs/skills.mdx` lines 34-45 |
| OpenCode 2.x (c02dec9e, docs 2026-12-09) | no (schema reads only `name`, `description`, `metadata`, `disable-model-invocation`; docs: "accepts portability fields such as `license` and `compatibility` but does not interpret them") | n/a | n/a | `disable-model-invocation`, `metadata.opencode/autoinvoke`; selected agent's `skill` permission is checked at load | `packages/core/src/config/plugin/skill-file.ts:10-16`; https://opencode.ai/docs/skills/ |
| GitHub Copilot CLI / coding agent (docs.github.com, 2026-12-09) | yes | **grant**: "list the tools Copilot may use without asking for confirmation each time. If a tool is not listed ... Copilot will prompt you ... except in Copilot CLI, where existing permission settings or approvals can allow the tool without a prompt" | docs example `allowed-tools: shell`; format not stated; unconfirmed whether Claude-style `Bash(...)` is understood | none found on the page | https://docs.github.com/en/copilot/how-tos/use-copilot-agents/coding-agent/create-skills (article body fetched 2026-12-09) |
| Codex (b6ca75f) | no | frontmatter struct is `name`, `description`, `metadata.short-description` only; unknown keys ignored by serde | n/a | `agents/openai.yaml` `policy.allow_implicit_invocation`, `policy.products` (invocation gate, not a tool limit) | `codex-rs/skills/src/parser.rs:7-22`, `codex-rs/skills/src/model.rs:64-67` |
| Cursor (docs 2026-12-09, now served under Grok Build) | no | table lists `name`, `description`, `paths`, `disable-model-invocation`, `icon`, `color`, `metadata` | n/a | `disable-model-invocation`, `paths` | https://cursor.com/docs/skills |
| Gemini CLI (v0.73.0 docs; source 47337ee) | no | loader reads `name`, `description` (+ body); no `allowed` in `packages/core/src/skills/` | n/a | none; skill dir is added to allowed file paths on activation (a grant of file reads) | `packages/core/src/skills/skillLoader.ts:18-33,195-215`; https://geminicli.com/docs/cli/skills/ |
| Kilo (7.8.44) | no | `Frontmatter` schema is `name`, `description`, `slash`; docs table lists spec fields without `allowed-tools` | n/a | agent `skill` permission (by skill name) | `packages/core/src/skill.ts:33-38`; https://kilo.ai/docs/customize/skills |
| Kiro (page updated 2026-12-09) | no | table: `name`, `description`, `license`, `compatibility`, `metadata` | n/a | none on the page; custom agents carry `permissions.rules` (see sibling) | https://kiro.dev/docs/skills/ |
| Junie CLI (page 2026-12-09) | no | fields: `name`, `description`, `skill-dependencies` | n/a | none | https://junie.jetbrains.com/docs/agent-skills.html |
| Factory Droid (CLI 1.30.0 per sibling; docs 2026-12-09) | yes, **metadata only** | "records the tools the skill is designed to use. Droid stores it as skill metadata and shows it in skill surfaces, but standard skill invocation is not a runtime sandbox. A skill cannot add tools that are unavailable in the current session ... Do not rely on `allowed-tools` as a security boundary" | YAML list in the example (`- Read`); older `tools` deprecated | `disable-model-invocation`, `user-invocable`; "use a custom droid with a tool policy" for enforcement | https://docs.factory.com/harness/skills |
| Goose (f50f81c) | no | `SkillFrontmatter` is `name`, `description`, `metadata` (free map) | n/a | none | `crates/goose/src/skills/mod.rs:30-41` |
| Antigravity (docs 2026-12-09) | no | frontmatter table lists `name`, `description` only | n/a | none | https://antigravity.google/docs/skills |
| Qoder CLI (docs 2026-12-09) | no | table lists `name`, `description` only | n/a | none | https://docs.qoder.com/cli/Skills (the lowercase `/skills` URL returns 404) |
| Cline (SDK 271201e; docs 2026-12-09) | parsed, no consumer found | `agent-skill.ts` validates `allowed-tools` as a string and exposes it in `metadata`; a grep of the repository finds no other use; docs list only `name`, `description` | n/a | none | `sdk/packages/core/src/extensions/agent-plugin/agent-skill.ts:5-24,179-189`; https://docs.cline.bot/customization/skills |
| Amp | `unconfirmed` | the manual and the 2025-12-10 news page (fetched) name no frontmatter field list and no `allowed-tools`; the manual page is JS-rendered (3.7 KB of text) | n/a | n/a | https://ampcode.com/news/agent-skills ; https://ampcode.com/manual |
| Zed (d68056d) | no (README says parsed, struct does not declare it) | `SkillMetadata` is `name`, `description`, `disable-model-invocation`; the README says "`allowed-tools` enforcement: ... We parse the field but don't honor it" | n/a | `disable-model-invocation` | `crates/agent_skills/agent_skills.rs:267-276`; `crates/agent_skills/README.md:264` (README and struct disagree on "parse") |
| Warp (docs 2026-12-09) | no | docs: `name`, `description`; both optional | n/a | none found | https://docs.warp.dev/agent-platform/capabilities/skills (source skill loader not read: `unconfirmed` for code) |
| OpenClaw (docs main) | `unconfirmed` | its own `skill-creator` SKILL.md line 42 says "OpenClaw also supports `metadata`, `homepage`, `license`, `allowed-tools`, `user-invocable`, ..."; the docs page's "Optional frontmatter keys" list (`docs/tools/skills.md:500-534`) has no `allowed-tools`; no consumer in `src/skills` | n/a | `disable-model-invocation`, `user-invocable`, `command-dispatch: tool` | `openclaw/skills/skill-creator/SKILL.md:42` vs `docs/tools/skills.md:500-534` (contradiction) |

### A3. What the author's `allowed-tools` does today, compared with Claude Code

Claude Code is the reference: it treats the string as a grant (pre-approval) of the listed tools for the turn, never a restriction.

| Client | What the author's top-level `allowed-tools` does there | vs Claude Code |
|---|---|---|
| Claude | grant, per turn; `claude.allowed-tools` lifts and overrides the top-level value (warns); `claude.disallowed-tools` is a real restriction | reference |
| Copilot | grant ("without asking for confirmation"), docs example uses `shell` | equal in meaning; vocabulary differs (`Bash(git:*)` handling `unconfirmed`) |
| Droid | stored and shown, not enforced; docs say it is not a security boundary | narrower (no effect) |
| Cline | parsed by the SDK, no consumer found | narrower (no effect, `unconfirmed` for the shipped extension) |
| Zed | not read (README says parsed, not honoured) | narrower (no effect) |
| OpenCode 1.x / 2.x, Codex, Cursor, Gemini, Kilo, Kiro, Junie, Goose, Antigravity, Qoder, Warp | file installed with the key; harness ignores it | narrower (no effect) |
| OpenClaw, Amp | `unconfirmed` (contradicting or no evidence) | `unconfirmed` |
| agents (pool) | file carries the key; effect is that of whichever client reads the pool | n/a |

Wider than Claude Code: none. Restriction semantics: only Claude's separate `disallowed-tools`; no other harness documents a skill-level tool restriction.

## Part B: Agents

Canonical agent: common `tools` comma string (`src/skill/agent_frontmatter.rs`, doc `agents.md:61`). Drop warnings are produced inside each vendor's `agent_index` (install). `validate_agent_metadata` (`render.rs:832-854`, called from `src/command/build.rs:599` and `src/skill/local_pack.rs:95`) runs `project_agent` per target and collects only `partition_metadata` warnings (unknown own-namespace keys) plus the top-level-namespaced-key nudge, so **no `tools`-drop warning fires at build or publish**. Read from source; not run.

### B1. Local: what grim writes for `tools`

| Client | Outcome | Evidence |
|---|---|---|
| Claude | verbatim (plain agent installs byte-identical; `claude.tools` replaces the common field silently, `CLAUDE_AGENT_OVERRIDES`) | `vendor_claude.rs:607-615` |
| Qoder | verbatim, Claude-shaped (registry empty, `render_agent_canonical(parsed, self, &[])`) | `vendor_qoder.rs:289-292` |
| Copilot | rendered: YAML list under `tools`; `copilot.tools` (CommaList) overrides silently | `vendor_copilot.rs:597-640`, registry `:58` |
| Gemini | rendered: YAML list | `vendor_gemini.rs:405-436` (list at `:429-430`) |
| Junie | rendered: YAML list | `vendor_junie.rs:342-343` |
| Droid | rendered: YAML list of ids | `vendor_droid.rs:440-441` |
| Antigravity | rendered: YAML list (`string[]` upstream) | `vendor_antigravity.rs:464-490` |
| OpenCode | **dropped with warning** at install: "agent field 'tools' has no OpenCode equivalent (deprecated upstream in favor of 'permission'); dropped for agent '<name>'" | `vendor_opencode.rs:394-399` |
| Kilo | **dropped with warning** at install: "agent field 'tools' has no Kilo equivalent (deprecated upstream in favor of 'permission'); dropped for agent '<name>'" | `vendor_kilo.rs:274-279` |
| Codex | **dropped with warning** at install: "agent field 'tools' has no Codex equivalent; dropped for agent '<name>'" | `vendor_codex.rs:577-582`; `agents.md:236-240` |
| Cursor | **dropped with warning** at install: "agent field 'tools' has no Cursor equivalent; dropped for agent '<name>'" | `vendor_cursor.rs:385-390` |
| Goose | **dropped with warning** at install: "agent field 'tools' has no Goose equivalent; dropped for agent '<name>'" | `vendor_goose.rs:148-155` |
| Kiro, Zed, Amp, Cline, Warp, OpenClaw, agents (pool) | agent **declined** (warn, skip, zero files): `kind_support` Declined; the `tools` value is moot | `clients.md:51-70` matrix; `vendor_kiro.rs:17-20` (Kiro reason: open bug kirodotdev/Kiro#8040, contradicted by current Kiro docs per sibling) |

No client drops `tools` silently. Silent drops are the *namespaced restriction keys* (Part C).

### B2. Upstream: native target where grim drops `tools`

Agent field tables are in the sibling (1.2-1.6, 1.10); only the restriction-relevant rows and the four claims to confirm are repeated.

| Client | Native field that could carry a per-agent tool limit | How close to an allowlist |
|---|---|---|
| OpenCode V1 (1.19.6) | `permission` (action, or tool-to-action, or tool-to-`{pattern: action}`, last match wins); `tools` map string-to-bool (deprecated, merged into `permission`) | functionally yes (default-allow base, so an allowlist needs a leading `*` deny); `tools` bool map is the nearest to a list |
| OpenCode V2 (2.5.0) | `permissions` list of `{action, resource, effect}`; no `tools` or `permission` | same, different shape; a V2-only key flips the whole file to V2 (sibling Part 5) |
| Kilo (7.8.44) | `permission` (`ConfigPermissionV1`), `tools` bool map (deprecated "Use 'permission' field instead") | same as OpenCode V1 |
| Codex (rust-v0.175.0) | none for a tool list. Partial: `features.{shell_tool,apps,plugins,memories,request_permissions_tool}` (false has effect), `skills.*` disables | a few feature kill-switches, not a list |
| Cursor (docs 2026-12-07) | `readonly: true` ("no file edits, no state-changing shell commands") | one boolean; no allowlist |
| Goose (v1.62.0) | none: frontmatter is `name`, `description`, `model` | none |

Confirm or correct the four claims:
- **Codex custom agents have no per-agent tool list: confirmed** (field table in sibling 1.5, role struct from `agent_role_config.rs`; `features.*` are feature toggles, correction: "no per-agent tool list" holds but a partial kill-switch set exists).
- **Codex ignores `sandbox_mode` in a role file: confirmed** by the vendor's page, fetched 2026-12-09: "Other session settings, including `sandbox_mode`, `approval_policy`, `model_provider`, and `mcp_servers`, don't override the parent configuration when placed in a custom agent file." https://developers.openai.com/codex/subagents . grim still writes it (`codex.sandbox-mode`, `vendor_codex.rs:92`).
- **Cursor has only `readonly`: confirmed** for the documented fields: `name`, `description`, `model`, `readonly`, `is_background` (https://docs.grok.com/build/agents-window/subagents, fetched 2026-12-09; page is the successor of `cursor.com/docs/context/subagents`).
- **Goose has none: confirmed** for the agent file (https://goose-docs.ai/docs/guides/context-engineering/custom-agents: "The frontmatter supports: name, description, model"). Goose recipes are a separate format with `extensions`; not an agent file.
- **Kilo takes OpenCode's V1 `permission`: confirmed** from source: `packages/core/src/v1/config/agent.ts:54` `permission: ConfigPermissionV1.Info`, `:23` `tools` deprecated; `packages/opencode/src/config/agent.ts:87-100` merges `tools` into `permission`. Kilo ignores V2 `permissions` (sibling 1.3).

### B3. Author's `tools` outcome and native target

| Client | Author's `tools` today | Native target available |
|---|---|---|
| Claude | limited as written | n/a (rendered) |
| Qoder | limited as written | n/a (rendered) |
| Copilot | limited as written (vocabulary caveat) | n/a (rendered) |
| Gemini | limited as written (vocabulary caveat) | n/a (rendered) |
| Junie | limited as written (vocabulary caveat) | n/a (rendered) |
| Droid | limited as written (vocabulary caveat; category strings unverified) | n/a (rendered) |
| Antigravity | limited as written (vocabulary caveat) | n/a (rendered) |
| OpenCode | unrestricted (dropped, warns at install) | yes: `permission` (V1), `permissions` (V2) |
| Kilo | unrestricted (dropped, warns at install) | yes: `permission` (V1 shape) |
| Codex | unrestricted (dropped, warns at install) | partial: `features.*` switches; no tool list |
| Cursor | unrestricted (dropped, warns at install) | partial: `readonly` boolean |
| Goose | unrestricted (dropped, warns at install) | none |
| Kiro, Zed, Amp, Cline, Warp, OpenClaw, agents | agent not installed | Kiro: `tools`/`excludedTools`/`permissions.rules` exist (sibling 1.13, declined by grim); the others have no agent file in grim |

## Part C: Other restriction fields dropped for some clients

Dropping happens in three ways: (a) own-namespace key on a vendor with no row: warn at build and install; (b) foreign-namespace key: silent; (c) key lifted to a native field the harness ignores: written, inert, no warning.

| Field (kind) | Where a registry row exists | Clients that drop it | Warning |
|---|---|---|---|
| `claude.allowed-tools` (skill) | Claude `vendor_claude.rs:90` | all 18 others | none (foreign, `render.rs:311`) |
| `claude.disallowed-tools` (skill; a restriction) | Claude `:95` | all 18 others | none |
| `claude.disable-model-invocation`, `claude.user-invocable`, `claude.context`, `claude.paths` (skill) | Claude `:43,48,63,105` | all 18 others, although OpenCode V2, Zed, Cursor, Droid, OpenClaw read a top-level `disable-model-invocation` and Cursor a `paths` | none; the publish nudge (`render.rs:801`) steers authors from the top-level key to the Claude-only metadata key |
| `claude.disallowed-tools`, `claude.permission-mode`, `claude.max-turns`, `claude.isolation`, `claude.omit-claude-md` (agent) | Claude `vendor_claude.rs:137,142,155,180,202` | every other agent client, including Qoder (same upstream field names, registry empty, sibling 1.12) and Junie (own `junie.permission-mode`, `junie.max-turns` exist; no `disallowedTools` row) | none (foreign namespace) |
| `opencode.steps`, `opencode.disable` / `kilo.steps`, `kilo.disable` (agent; turn cap, off-switch) | `vendor_opencode.rs:70,80`; `vendor_kilo.rs:126,131` | each is read by its own vendor only | invalid values warn and drop (`vendor_opencode.rs:486`) |
| `cursor.readonly` (agent) | `vendor_cursor.rs:57` | read by Cursor only | none |
| `junie.permission-mode`, `junie.max-turns` (agent) | `vendor_junie.rs:81,91` | Junie only | non-positive `max-turns` dropped with warning |
| `gemini.max-turns`, `gemini.timeout-mins` (agent) | `vendor_gemini.rs:77,82` | Gemini only | none |
| `codex.sandbox-mode` (agent) | `vendor_codex.rs:92` | **Codex itself ignores it** in a role file | none: written to the TOML, upstream does not apply it (case c) |
| `copilot.disable-model-invocation`, `copilot.user-invocable`, `copilot.model-policy` (agent) | `vendor_copilot.rs:68,73,99` | Copilot only | none |
| Object-valued restrictions: OpenCode/Kilo `permission`, Claude `mcpServers`/`hooks`, Kiro `permissions.rules`, OpenCode V2 `permissions` | no row (`FieldType` has no object kind; `agents.md:217-221`) | all | build/install: none for a `permission` key (it is not a namespaced key; authored as `opencode.permission` it warns "unknown metadata key ... dropped (typo?)", `render.rs:304-309`) |

## Key Findings

1. grim never removes a top-level `allowed-tools` from a skill; the drop is `claude.allowed-tools` / `claude.disallowed-tools` on 18 of 19 clients, silently (`src/install/render.rs:311-313`).
2. Only Claude Code and Copilot are documented to act on `allowed-tools`, and as a grant. https://code.claude.com/docs/en/skills ; https://docs.github.com/en/copilot/how-tos/use-copilot-agents/coding-agent/create-skills
3. Droid documents `allowed-tools` as recorded-not-enforced and says not to rely on it as a boundary. https://docs.factory.com/harness/skills
4. `tools` is dropped on 5 of 12 agent-installing clients, each with an install-time warning and none at build (`render.rs:832-854`; vendor lines in B1). The skill gap and the agent gap are different shapes: skills lose a Claude-only extension silently, agents lose the common field loudly.
5. Tool vocabularies are unmapped: the 7 rendering clients receive the author's names unchanged. Documented name sets: Claude `Read`, `Bash(...)`; Copilot aliases `execute, read, edit, search, agent, web, todo` (unknown ignored, `[]` = none); Gemini `read_file`-style names with wildcards; Droid case-sensitive ids or categories; Antigravity warns a misspelt name "may cause the subagent process to hang" (sibling 1.4, 1.7, 1.9, 1.11). Whether a Claude-style list limits anything on Copilot, Gemini or Droid is not verified here.
6. `codex.sandbox-mode` is a registry row for a key Codex ignores in a role file (quoted above): the one case where grim writes a restriction a harness does not apply.
7. Zed's README and struct disagree on whether `allowed-tools` is parsed (`crates/agent_skills/README.md:264` vs `agent_skills.rs:267-276`); OpenClaw's skill-creator text and docs page disagree on whether it is supported.

## Gaps and contradictions

- Amp: no frontmatter field list reachable (manual JS-rendered; news page silent). `allowed-tools` support unconfirmed.
- OpenClaw: skill-creator says `allowed-tools` is supported, docs list omits it, no consumer found in `src/skills`. Unconfirmed.
- Warp: docs only; loader source not read.
- Copilot: syntax of `allowed-tools` beyond the single `shell` example not documented on the page; Copilot CLI's differing behaviour is documented (existing approvals can allow the tool).
- Claude Code: the docs show `Bash(git add *)`; the spec shows `Bash(git:*)`. Equivalence on the Claude side not tested.
- Claude Code version: the docs page carries no single version; sibling read 2.1.340 for agents. Skill-page claims are dated by fetch (2026-12-09) only.
- Codex `features.*` effect rests on the sibling's source read (`agent_role_config.rs`), not re-read here.
- Cline: the SDK repository was read; whether the shipped VS Code extension uses the same loader is unconfirmed.
- Zed README says "parse", struct omits the key (serde ignores unknown keys by default, so no parse in practice).
- Not covered: Copilot and Cursor IDE (VS Code) skill and agent schemas; OpenCode V1 agent `permission` semantic details (sibling prior-art artifact).

## Sources

| Source | Type | Date | Relevance |
|---|---|---|---|
| https://code.claude.com/docs/en/skills | Docs | 2026-12-09 | Claude `allowed-tools`, `disallowed-tools` |
| https://github.com/agentskills/agentskills `docs/specification.mdx` | Spec | main, 2026-12-09 | `allowed-tools` meaning |
| https://docs.github.com/en/copilot/how-tos/use-copilot-agents/coding-agent/create-skills | Docs | 2026-12-09 | Copilot grant |
| `sst/opencode` v1.19.6 `packages/web/src/content/docs/skills.mdx`; `c02dec9e` `packages/core/src/config/plugin/skill-file.ts`; https://opencode.ai/docs/skills/ | Docs/source | 2026-12-09 | OpenCode 1.x and 2.x |
| `openai/codex` `b6ca75f` `codex-rs/skills/src/{parser,model}.rs`; https://developers.openai.com/codex/subagents | Source/docs | 2026-12-09 | Codex skills, sandbox_mode quote |
| https://cursor.com/docs/skills ; https://docs.grok.com/build/agents-window/subagents | Docs | 2026-12-09 | Cursor skill fields, `readonly` |
| `google-gemini/gemini-cli` `47337ee` `packages/core/src/skills/skillLoader.ts` | Source | 2026-12-08 | Gemini |
| `Kilo-Org/kilocode` `26a3c1c` `packages/core/src/skill.ts`, `packages/core/src/v1/config/agent.ts` | Source | 2026-12-09 | Kilo skills and `permission` |
| https://kiro.dev/docs/skills/ ; https://junie.jetbrains.com/docs/agent-skills.html ; https://antigravity.google/docs/skills ; https://docs.qoder.com/cli/Skills ; https://docs.cline.bot/customization/skills ; https://docs.warp.dev/agent-platform/capabilities/skills | Docs | 2026-12-09 | field lists |
| https://docs.factory.com/harness/skills | Docs | 2026-12-09 | Droid `allowed-tools` |
| `aaif-goose/goose` `f50f81c` `crates/goose/src/skills/mod.rs`; https://goose-docs.ai/docs/guides/context-engineering/custom-agents | Source/docs | 2026-12-09 | Goose |
| `cline/cline` `271201e` `sdk/packages/core/src/extensions/agent-plugin/agent-skill.ts` | Source | 2026-12-09 | Cline SDK |
| `zed-industries/zed` `d68056d` `crates/agent_skills/` | Source | 2026-12-09 | Zed |
| `openclaw/openclaw` `1c16e7bd8` `skills/skill-creator/SKILL.md`, `docs/tools/skills.md` | Source/docs | 2026-12-09 | OpenClaw |
| https://ampcode.com/news/agent-skills | Docs | 2025-12-10 page | Amp (no field list) |
| Local: `src/install/render.rs`, `src/install/vendor_*.rs`, `src/skill/skill_frontmatter.rs`, `docs/src/content/docs/{artifacts,agents,clients,vendor-metadata}.md` | Code | 2026-12-09 | A1, B1, C |

## Durable search terms

agent skills specification allowed-tools experimental pre-approved; claude code skill allowed-tools disallowed-tools frontmatter; claude code skill pre-approve tools for a skill; copilot agent skills allowed-tools pre-approve; opencode skills frontmatter recognized fields unknown ignored; opencode v2 skill-file disable-model-invocation; codex skill SKILL.md frontmatter openai.yaml allow_implicit_invocation; gemini cli skillLoader frontmatter; kilo skills frontmatter slash; droid skills allowed-tools not a security boundary; zed agent_skills allowed-tools; openclaw skill frontmatter allowed-tools user-invocable; cline sdk agent-skill allowed-tools; codex custom agent file does not override sandbox_mode; cursor subagents readonly; goose custom agents frontmatter name description model; kilo agent permission ConfigPermissionV1; subagent tools allowlist per client; skills metadata namespaced key dropped foreign namespace.
