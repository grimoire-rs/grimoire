# Design Spec: Native vendor keys

<!--
Field-level contracts for adr_native_vendor_keys.md. Decisions are cited as D1..D23.
Owner: Architect (/hex-plan xhigh). Handoff: Builder, QA Engineer.
Every contract here is meant to be testable from the outside: a source file in,
bytes, stderr text, JSON or an exit code out.
-->

## Overview

**Status:** Draft
**Designer:** Claude (/hex-plan architect), for Michael Herwig (maintainer)
**Date:** 2026-12-09
**Beads Issue:** N/A (grimoire-rs/grimoire#464)
**Related PRD:** `.agents/discussions/agent-opencode-permission.md`; ADR `.agents/adr/adr_native_vendor_keys.md`
**Approach:** CLI (no visual surface). Template sections for layout, typography, colours, animation and assets do not apply and are marked N/A.

## Design Goals

- An author passes any harness field grim does not type, for agents, skills and rules, with one key shape and one merge rule (D1, D4).
- A field that makes a harness run commands never reaches it without the flag and workspace consent (D5, D6).
- No shipped artifact changes bytes or outcome, except CD-1 if the owner authorises it (D2, D7).
- OpenCode and Kilo honour an agent's `tools` limit by default (D8).

## User Flow

```mermaid
flowchart TD
    A[Author writes metadata native.client.path] --> B[grim build / publish]
    B -->|bad grammar or YAML| X[exit 65]
    B --> C[report native_fields, stamp native-keys]
    C --> D[grim install]
    D -->|reader lacks token| Y[exit 65 update grim]
    D --> E[render: common, typed, derived, native]
    E --> F{gated field for this client?}
    F -->|no| G[write file]
    F -->|yes| H{flag on and consented?}
    H -->|yes| G
    H -->|no| I[skip client, warn, exit 0]
```

## Component Specifications

### C1. Key grammar and detection (D1, D2)

**Purpose:** decide whether a `metadata` key is a native key.

| Input key | Token present | Result |
|---|---|---|
| `native.opencode.permission` | yes | native, client `opencode`, path `[permission]` |
| `native.opencode.permission.question` | yes | native, path `[permission, question]` |
| `native.opencode.permission.*` | yes | native, path `[permission, *]` |
| `native.opencode` | yes (build) | build refuses, exit 65 (`E1`); `native.<client>` alone is not supported |
| `native.opencode..x`, `native.opencode.x.` | yes (build) | build refuses, exit 65 (`E2`) |
| `native.opencod.permission` | yes | plain metadata; build warns `W6` |
| `native.agents.x` | yes | plain metadata (`agents` reserves no namespace); build warns `W6` |
| any `native.*` key | **no** | plain metadata, today's bytes |
| `opencode.permission` | either | typed path as today (unknown own key: warn and drop) |

- Client set: every name in `KNOWN_NAMESPACES` (`src/install/render.rs:67`). A test derives the set from that static, never restates it.
- Segment: one or more characters other than `.`. No escaping, now or later (D23). A harness key with a dot (`*.env`) is written inside the parent's value.
- Reserved set: a native key cannot set `name`, `metadata` or grim's provenance comment (`E6`, D18); `description` warns (`W18`).
- Build-side residual (Principle 9): `E1` to `E4`, `E6`, `E7` make `grim build` exit 65 on a source that built before, for example `native.opencode: x`. Published artifacts are untouched. The stability entry and the changelog say so (C12).
- Render activation (D17, C14): a registry source is native-active iff the manifest lists the token. A path source or dev install is native-active iff a key matches this grammar. A locked path source whose plain `native.*` metadata predates this release activates, or fails `E1` to `E4`, `E6`, `E7`, on upgrade (T39).
- The build stamps `native-keys` when at least one key is native by this table. Install reads the token from the manifest's `com.grimoire.requires-features`.
- Install, untokened artifact: a `native.<client>` key with no path is plain metadata (never refused at install, so a published artifact keeps installing).

### C2. Second parse (D3)

| Rule | Contract |
|---|---|
| Parser | `serde_yaml::from_str::<serde_yaml::Value>` on the metadata string |
| Allowed values | mapping, sequence, string, number, bool, null |
| Empty or whitespace-only | null |
| More than one document | exit 65 (`E3`) |
| YAML tag (`!x`, `!!str`) at any depth | exit 65 (`E4`): TOML cannot hold it and no harness documents one |
| `<<` merge key at any depth | exit 65 (`E4`); no merge is applied (js-yaml, PyYAML and go-yaml apply it, so the harness would read what grim did not validate) |
| Mapping key that is not a string, at any depth | exit 65 (`E7`), for every client |
| Duplicate mapping key | exit 65 (`E3`): serde_yaml errors (`mapping.rs:812-818`, `:840-853`) |
| Serializer error on the native path | propagates: exit 65 at build, `W12` at install. `serialize_mapping` (`render.rs:738-746`) does not return `{}` for it |
| Parse error | exit 65 (`E3`) with line and column from the parser |
| Where checked | `grim build`, `grim release`, `grim publish` incl. `--dry-run`, and dev installs (same `validate_and_pack` path). Install re-parses and, on a YAML parse failure, a TOML conversion failure or a serializer error (a hand-pushed manifest), refuses the artifact for that client only, before any write, with `W12` |

No alias refusal and no size cap are needed. serde_yaml 0.9.34 stops alias expansion at 100 times the event count (`de.rs:474-482`) and caps nesting at 128 (`de.rs:112`). Anchors and aliases are expanded in the parsed value; the output holds none (T43).

Scalar quoting, as the docs and `E3` state it:

| Source | Value reaching the harness |
|---|---|
| `native.opencode.steps: "5"` | integer 5 |
| `native.opencode.color: "#ff0000"` | null: the first parse leaves `#ff0000`, which the second parse reads as a comment; write `\|` then `"#ff0000"` on the next line |
| `native.opencode.some_version: \|`<br>`  "1.10"` | string `1.10` |
| `native.opencode.some_version: "1.10"` | float 1.1 |
| `native.claude.color: blue` | string `blue` |

`W13` (build) fires when a value parses as null while the source string is
not empty (the `#` case above), naming the `|` block.

### C3. Merge algorithm (D4)

```text
input: doc (the rendered mapping for one artifact and one client: common,
       typed, then the derived block), keys (native keys of this client)
sort keys by (len(path), source_key bytes)
for key in keys:
    node = doc
    for (i, seg) in path[..last]:
        match node.get(seg):
            Mapping   -> descend
            absent    -> insert seg: {} (appended), descend
            other v   -> report W3(key, path[..=i], kind of v); replace with {}; descend
    if node has path[last]: replace value in place (position kept)
    else: append path[last]: value
return doc
```

- Mapping keys are YAML strings equal to the segment text. A non-string key never reaches C3 (`E7`).
- `W3` fires only when a non-mapping value is discarded to make room for a deeper path. Replacing a leaf is a normal replace (no warning; `W1` covers a typed-key collision at build).
- Determinism: output depends only on the set of keys, never on file order (`metadata` is a sorted map, and the sort above is total).
- The `metadata` map of the output loses only the **active** native keys: every key that matches C1 for a client grim knows, whichever client it names, as foreign typed keys are removed today. A `native.<x>.*` key with an unknown client `<x>` stays as plain metadata (C1). If the map ends empty it is omitted, as today.
- Reserved fields: a native key never reaches `name`, `metadata` or the provenance comment (`E6` at build; at install a hand-pushed key is dropped for that client with `W12`).
- A tokened artifact with at least one native key leaves the verbatim fast path on every client (`had_tool_keys` is true).

Worked example, keys `native.x.a: "1"` and `native.x.a.b: "2"`: `a` is set to 1, then `a.b` needs a mapping, `1` is discarded with `W3`, result `a: {b: 2}`.

### C4. Per-output application (D11)

| Output | Contract |
|---|---|
| Markdown with YAML frontmatter | C3 on the frontmatter mapping; serialized with the existing `serialize_mapping` on the plain path; the native path serializes with `serde_yaml::to_string` and propagates an error (C2) |
| Copilot rule | no native key: today's hand-written bytes. With one: frontmatter serialized from the merged mapping (`applyTo`, `excludeAgent`, then native keys in C3 order) |
| Codex agent | no native key: today's struct path, bytes unchanged. With one: the struct becomes a `toml_edit::DocumentMut` (already a dependency), so struct order is kept; C3 applies on it and a new key appends. YAML to TOML: string, integer, float, bool, sequence (array), mapping with string keys (table). Null, an empty-key table or an integer above `i64::MAX` is exit 65 at build (`E5`); NaN and infinity are valid TOML. A native key that collides with a typed struct field replaces it in place (D4 order, T45) |
| OpenCode rule, Junie rule | native field dropped, `W4` at build and install |
| Skill on a pool-writing client | native field dropped, `W5` at build and install; pool bytes stay equal across members. The landing comes from the render context (C14), so `W5` fires per actual layout: Antigravity writes the pool at project scope only, and an auto-joiner beside a pool writer lands in the pool |
| Other clients' native keys | removed from `metadata`, never rendered |

A dropped field (`W4`, `W5`) is never classified for the gate.

### C5. Consent class tables, day one (D5)

Classification uses the first path segment. A field in neither list is
`unknown`. A client with no table classifies every field `unknown`.
`C` = command-running; every other listed field is harmless.

**Agents** (source: `research_agent_vendor_passthrough_harness_formats_20261209.md` Part 1):

| Client | Harmless | Command-running |
|---|---|---|
| claude | name, description, model, tools, disallowedTools, permissionMode, maxTurns, autoCompactWindow, skills, memory, background, effort, isolation, color, initialPrompt, omitClaudeMd | hooks, mcpServers |
| qoder | name, description, tools, disallowedTools, model, effort, permissionMode, maxTurns, timeoutMins, temperature, color, background, isolation, kind, memory, skills, initialPrompt | hooks, mcpServers |
| opencode | name, description, model, variant, mode, temperature, top_p, steps, maxSteps, prompt, disable, hidden, color, tools, permission, system, disabled, permissions | none |
| kilo | the opencode list as amended here, up to `permission` (name … permission), plus displayName | none |
| copilot | name, description, tools, model, models, modelPolicy, model-policy, reasoningEffort, skills, include-custom-instructions, disable-model-invocation, user-invocable, target, metadata, argument-hint, infer | hooks, mcp-servers |
| codex | name, description, developer_instructions, nickname_candidates, model, model_reasoning_effort, model_reasoning_summary, model_verbosity, personality, service_tier, sandbox_mode, approval_policy, web_search | hooks, mcp_servers |
| cursor | name, description, model, readonly, is_background | none |
| gemini | kind, name, description, display_name, tools, model, temperature, max_turns, timeout_mins | mcp_servers, agent_card_url, agent_card_json, auth |
| junie | name, description, tools, disallowedTools, mcpServers (references only), model, permissionMode, reasoningLevel, effort, maxTurns, skills, allowPromptArgument | none |
| droid | name, description, model, reasoningEffort, tools, mcpServers (references only) | none |
| goose | name, description, model | none |
| antigravity | name, description, tools, mainAgent, subagent, model, skills | commandExecutionPolicy, mcpServers, plugins |

**Bounded containers.** An object-valued field is harmless only when its
whole value shape is bounded and the table says "no descendant executes".
OpenCode and Kilo `permission` (a map of allow, ask or deny strings, or of
maps of them) and `tools` (a map of booleans) are the day-one cases.

**Extensible containers** grim cannot bound classify `unknown` (gated),
whether authored whole or by sub-path (`native.codex.features.x`). Day one:

| Client | Unknown containers |
|---|---|
| claude | experimental |
| codex | features, skills, permissions, model_provider |
| opencode | options, request |
| kilo | options, request, where its key set holds them |
| copilot | handoffs |

The D14 refresh step records the descendant check for each container.

**Value-sensitive fields (D19).** The class also reads the value. These
classify `command-running` (gated); every other value stays harmless:

| Client | Field and value |
|---|---|
| claude, qoder, junie | `permissionMode: bypassPermissions`, and any value the D14 refresh marks widening |
| codex | `sandbox_mode: danger-full-access`; `approval_policy: never` |
| antigravity | `commandExecutionPolicy` (any value; it is an execution policy, listed above) |

The typed `claude.permission-mode` and `codex.sandbox-mode` keys ship
ungated today and are unchanged by this design (ADR Deferred). Claude Code's
own docs treat `permissionMode` as privileged: plugin subagents ignore
`hooks`, `mcpServers` and `permissionMode` for security reasons
(https://code.claude.com/docs/en/sub-agents).

Antigravity `hooks`, `hidden`, `inheritMcp`, `inheritCustomizations`,
`rules` (changelog-only, types unverified) and `deferred-tool-loading` on
Copilot stay `unknown` until a refresh classifies them (D14).

**Skills** (source: `research_tool_restriction_cross_client_audit_20261209.md` A2; only clients that write their own skill directory, C4):

| Client | Harmless | Command-running |
|---|---|---|
| claude | name, description, license, compatibility, metadata, allowed-tools, disallowed-tools, disable-model-invocation, user-invocable, model, effort, context, agent, argument-hint, when-to-use, arguments, shell, paths, background | hooks |
| qoder, antigravity, warp | name, description | none |
| kiro | name, description, license, compatibility, metadata | none |
| junie | name, description, skill-dependencies | none |
| openclaw | name, description, metadata, homepage, license, disable-model-invocation, user-invocable | none |
| cursor | name, description, paths, disable-model-invocation, icon, color, metadata | none |
| copilot | name, description, license, allowed-tools, metadata | none |
| opencode | name, description, license, compatibility, metadata, disable-model-invocation | none |
| droid | name, description, allowed-tools, disable-model-invocation, user-invocable | none |
| kilo | name, description, slash | none |
| cline | name, description, allowed-tools | none |

**Rules** (source: grim's rule renderers and `.claude/rules/subsystem-install-layout-skills-rules.md`; the D14 refresh re-verifies against vendor docs):

| Client | Harmless | Command-running |
|---|---|---|
| claude, qoder | paths | none |
| cursor | description, globs, alwaysApply | none |
| copilot | applyTo, excludeAgent | none |
| kiro | inclusion, fileMatchPattern, name, description | none |
| antigravity | trigger, globs, description | none |

**D7 verbatim path:** a top-level agent key kept in `extra` is classified
by the claude table when rendered for Claude and by the qoder table for
Qoder, as far as the owner's CD-1 ruling says (C13). Keys grim models (`name`, `description`, `model`, `tools`,
`metadata`) are not in `extra` and are never classified.

Code shape (planner ruling R3 in `plan_native_vendor_keys.md`, replacing
per-vendor consts): every table lives in one module,
`src/install/native_classes.rs`, as `(ClientTarget, kind) -> (harmless,
command)` const slices, with one lookup `native_class(client, kind, field)
-> NativeClass` that returns `Unknown` for a client with no table. One file
keeps the D14 upkeep in one place and keeps the class data out of the
vendor files other pipelines edit. A unit test in that module asserts no
field sits in both lists and every `KnownField.native` of a vendor's
registry is in its harmless list.

### C6. Consent gate integration (D5, D6, D7)

| Item | Contract |
|---|---|
| Gated (artifact, client) | the staged content, rendered for that client, holds at least one `command-running` or `unknown` native field (or a D7 top-level key of those classes) |
| Gated package | a skill, rule or agent package with at least one gated (artifact, client) among the selected clients |
| Record entry | `<consent_key>#native:<fields>`, where `<consent_key>` is `<binding>@<registry>/<repository>` and `<fields>` is the sorted, comma-joined list of `client.field` for every gated field of the package (value-sensitive fields as the field name). Record v2, `sources` is a plain string set, no format change. A version that adds a gated field changes the string and asks again. The lock diff shows only a digest change. Hooks keep their existing residual. A path source has no key and follows the path-source rule the hook kind already applies |
| Ladder | `hook::trust::arming` order: flag `native_keys` off, `--no-trust-workspace`, `--trust-workspace`, plain-HTTP registry, global scope, record, TTY prompt |
| Prompt | at most one per command, shared with hooks, settings and mods (`ConsentNoun` gains "native fields"); asked after staging and before the first skill, rule or agent write; lists each gated package with client, field, class |
| Verdict | per package (as settings and mods) |
| Outcome | gated and not consented: `InstallOutcome::Skipped` for that client only, exit 0, one warning per (artifact, client) (`W8`, `W9`, `W10`). The row `status` keeps its meaning (`installed` when any selected client installed; `skipped` only when every selected client is skipped). The row gains `clients_skipped: [{client, reason, fields}]`, always present, `[]` when none; `reason` is an arming-cause slug (`feature-flag-off`, `workspace-not-consented`, `consent-drifted`) or `native-value-invalid` (`W12`) |
| Withdrawal | the gate is evaluated before the `AlreadyInstalled` short-circuit (`installer.rs:~2144-2211`, early return `~1054`). When consent is withdrawn (revoke, flag off, `--no-trust-workspace`, drift to a new gated field) the next install removes the grim-managed output for that (artifact, client) if it is unmodified, as uninstall would, and keeps a locally modified one with `W19`. The client appears in `clients_skipped` |
| Record writers | the three seams only: `grim add` (target and newly reached packages whose staged content is gated), `grim consent allow` (declared packages whose stored content is gated; a package not in the store is not recorded and asks on install), an accepted prompt. `install` never writes |
| `grim consent revoke` | removes entries, native ones included; the next install skips gated clients and removes their unmodified outputs (Withdrawal) |
| `grim status` | a skill, rule or agent row whose every selected client is gated, with the content in the store, reads `gated`, the existing literal and causes (`workspace-not-consented`, `consent-drifted`, flag off); a partly gated row keeps its state and carries the gated clients in its `arming` array. A package that is not fetched, whose content decides gating, reads the existing `unknown` or `unproven` wording, never `gated` |
| Global scope | consented, the flag still applies |

### C7. Derived permission block (D8, D9)

Applies to OpenCode and Kilo agents when: the common `tools` field holds at
least one non-empty entry, no native key's path is exactly `[permission]`
for that client, and `options.vendors.<client>.derive_permission` is not
`false`. The block is set at field `permission`, after the lifted typed
keys, before the provenance comment.

Parsing `tools`: split on `,`, trim, drop empty pieces; names are
case-sensitive; `Name(spec)` is a specifier entry.

| Claude name | OpenCode / Kilo key | Note |
|---|---|---|
| Read | read | written as the guarded map below |
| Edit | edit | |
| Write, NotebookEdit, MultiEdit | edit | `W14` when the list does not name all of Edit, Write, NotebookEdit, MultiEdit |
| Glob | glob | |
| Grep | grep | |
| LS | list | legacy Claude name |
| Bash, PowerShell | bash | `W14` when only one of the two is listed |
| WebFetch | webfetch | |
| WebSearch | websearch | |
| Agent, Task | task | `Agent(…)`/`Task(…)` map to `task: allow`; Claude ignores the type list in a subagent |
| TodoWrite | todowrite | always allowed anyway |
| Skill | skill | |
| AskUserQuestion | question | always allowed anyway |
| LSP | lsp | |
| `mcp__<s>__<t>` | `<s>_<t>` | chars outside `[A-Za-z0-9_-]` become `_` |
| `mcp__<s>__*`, `mcp__<s>` | `<s>_*` | |
| any other name | none | left out, `W15` at build and install |
| `Name(spec)` other than Agent/Task | none | tool stays denied, `W16` names the entry and `native.opencode.permission.<key>` |

Emitted block, in this order (last match wins in OpenCode, so `*` is first):

1. `"*": deny`
2. each allowed key in `OPENCODE_V1_PERMISSION_KEYS` order: read, edit, glob, grep, list, bash, task, todowrite, skill, lsp, question, webfetch, websearch, external_directory, doom_loop; MCP keys after, sorted by byte order
3. always present: `todowrite: allow`, `question: allow`, `external_directory: ask` (OpenCode only; the Kilo block omits it), `doom_loop: ask`; `list: allow` when read, grep or glob is allowed. `external_directory: ask` is V1's default for unlisted paths; without it `"*": deny` denies skill resources and paths outside the project, which a Claude subagent with `Read` can read. `question: allow` stays: Claude grants its equivalent unlisted (Q1); it widens V1's default `question: deny` for a primary-run agent, and the docs say so
4. `read`, when allowed, is the map `{"*": allow, "*.env": ask, "*.env.*": ask, "*.env.example": allow}`; every other allowed key is the string `allow`

The gap check read OpenCode tag v1.19.6 (`agent.ts`, `permission/index.ts`): the `.env` map and `doom_loop: ask` match V1's defaults, last matching rule wins, and agent permission is appended after defaults and global config. P0's R5 read both clients at source; evidence in `.agents/research/research_native_vendor_keys_proofs_20261209.md`. Corrections:

- **Key set.** OpenCode v1.19.6's 15 V1 keys (`packages/core/src/v1/config/permission.ts:17-36`) equal the `OPENCODE_V1_PERMISSION_KEYS` list above. The order differs; the emitted order stays this spec's const order. The upstream set is open (a rest record admits any other string key), so the const is grim-owned, not an upstream enum.
- **`list: allow`.** It stays emitted. It is inert in v1.19.6: no tool asks the `list` permission and the registry has no list tool (`tool/registry.ts:209-249`). It is harmless and forward-compatible.
- **`external_directory: ask`.** OpenCode appends `external_directory: {Truncate.GLOB: allow}` after the agent's rules unless an explicit deny exists (`agent.ts:296-310`). The tool-output truncation directory therefore stays allowed after the derived `ask`; the other whitelisted directories lose their allow.
- **`todowrite: allow`.** It keeps todo available in task-spawned child sessions. OpenCode appends `todowrite: deny` to a child session unless the agent's own ruleset names a `todowrite` rule (`agent/subagent-permissions.ts:14-27`).
- **Kilo.** Kilo 7.8.44's `ConfigPermissionV1` (`packages/core/src/v1/config/permission.ts:18-44`) contains the 15 keys plus `markdown_source`, `agent_manager`, `notebook_read`, `notebook_edit`, `notebook_execute`. R5's condition holds, so Kilo derives from `OPENCODE_V1_PERMISSION_KEYS`. One difference: the Kilo block omits `external_directory`. Kilo drops the catch-all `"*": deny` when it evaluates `external_directory` (`kilocode/permission/external-directory.ts:4-14`, `kilocode/permission/rule.ts:15-17`), so the base never denies external directories there. A derived `ask` would only narrow Kilo's own allow-list (`agent.ts:122-129`).
- **`question: allow` on Kilo.** It stays. Kilo re-denies `question` in task-spawned subagent sessions (`kilocode/tool/task.ts:195-203`), so it takes effect only for a primary-run agent.
- **Docs drift upstream.** OpenCode's `permissions.mdx:168-187` shows the `.env` read patterns as `deny`; the code has `ask` (`agent.ts:130-135`). Grim docs cite the source, not the page.

Absent, empty or all-blank `tools`: no block, and `W17` at build when the field is present but empty.

### C8. Configuration keys (D6, D9)

| Key | File | Type | Default | Errors |
|---|---|---|---|---|
| `options.experimental.native_keys` | `grimoire.toml`, project or global | bool | unset (off) | none new; no environment form |
| `options.vendors.<name>.derive_permission` | `grimoire.toml`, project or global | `Option<bool>` | unset (derive) | `config set` on a name other than `opencode`, `kilo` exits 65; a hand-written config naming it for another vendor exits 78 |

Both rows are appended to `ConfigKey::ALL` (append-only), listed by
`grim config list --all` (`default: null` for the vendor row, `false` for
the flag), present in the published config schema (regenerated by
`task schema`), and documented in `configuration.md`. No cross-scope merge.

### C9. Feature token (D2)

| Item | Contract |
|---|---|
| Token | `native-keys` (grammar `[a-z0-9]+(-[a-z0-9]+)*`) |
| Appended to | `KNOWN_FEATURES` (append-only) |
| Stamped by | `annotations_for_skill`, `annotations_for_rule`, `annotations_for_agent` via `add_feature`, merged with other tokens, never overwriting |
| Not stamped | an artifact with no C1 native key (bytes and manifest identical to today) |
| Reader without it | exit 65 at fetch, resolve and install seams with the existing "update grim" text |
| Revision policy | a semantic change ships `native-keys-2`; the token is never redefined (D23) |
| Render use | `native_active` in the render context (C14) |

### C10. Build and publish report (D10)

- One stderr line per native field, plain text, printed whatever the log level and only in plain output: `native field <client> '<path>' (<class>) in <kind> '<name>'`, with `: consumers need [options.experimental] native_keys and workspace consent` appended for `command-running` and `unknown`. Under `--format json` the lines are not printed; `native_fields` carries them.
- JSON: an always-present array `native_fields` on the build report, the release report and each publish report item. Element: `{"client": str, "kind": "skill"|"rule"|"agent", "key": str, "field": str, "class": str}`, sorted by `key`. `key` is the raw metadata key (`native.claude.hooks`); `field` is the harness field path (`hooks`, `permission.question`). The `class` set is open: today `harmless`, `command-running`, `unknown`, and a consumer must accept new values. `class` reflects the building grim's tables (D23). `[]` when none. A dropped field (`W4`, `W5`) is listed with its class as classified and also warned.
- Warnings fire through `tracing::warn!` as today's build warnings do.

### C11. Messages

`<k>` is the kind word (`skill`, `rule`, `agent`), `<n>` the artifact name,
`<c>` the client name. Exit codes are those of the command; warnings never
change one.

| ID | Text | Trigger | Where | Exit |
|---|---|---|---|---|
| E1 | `metadata key 'native.<c>' names no field; 'native.<c>' alone is not supported, write 'native.<c>.<field>'` | C1 | build, release, publish | 65 |
| E2 | `metadata key '<key>' has an empty path segment` | C1 | build, release, publish | 65 |
| E3 | `metadata key '<key>' is not valid YAML: <parser message>; write the value in a '\|' block exactly as the harness file holds it` | C2 | build, release, publish | 65 |
| E4 | `metadata key '<key>' uses a YAML tag or a '<<' merge key at '<where>', which native values do not support` | C2, any depth, `!!` shorthand included | build, release, publish | 65 |
| E5 | `metadata key '<key>' has a value TOML cannot hold (<reason>)`; reasons: null, empty-key table, integer above i64::MAX | C4 Codex | build, release, publish | 65 |
| E6 | `metadata key '<key>' sets '<field>', which a native key cannot set; name, metadata and the provenance comment are reserved` | C1, D18; skills, agents, rules and Codex | build, release, publish | 65 |
| E7 | `metadata key '<key>' has a mapping key that is not a string at '<where>'` | C2, any depth, every client | build, release, publish | 65 |
| E8 | `metadata key '<key>' has a ',' in a path segment, which native keys do not support` | C1 | build, release, publish | 65 |
| W1 | `metadata key '<key>' sets a field grim also types; prefer '<c>.<typed>'` | native path[0] equals a `KnownField.native` | build | 0 |
| W2 | `metadata key '<key>' names an OpenCode 2.x field; OpenCode 2.x reads the file as V2 and ignores <list of V1 fields grim writes for this agent>` | path[0] in permissions, request, system, disabled for opencode | build | 0 |
| W3 | `metadata key '<key>' replaces the <kind of value> at '<prefix>'; that value is discarded` | C3 | build, install | 0 |
| W4 | `<k> '<n>' for <c>: native field '<path>' dropped, <c> writes no frontmatter for rules` | C4 | build, install | 0 |
| W5 | install: `skill '<n>' for <c>: native field '<path>' dropped, <c> writes the shared .agents/skills file`; build: `skill '<n>': native field '<path>' dropped wherever <c> writes the shared .agents/skills file`; for auto-joiners both end `; set options.vendors.<c>.shared_skills = false to apply it` | C4; install reads the landing from the render context | build, install | 0 |
| W7 | unused; the id stays reserved so no later id shifts | — | — | — |
| W6 | `metadata key '<key>' names no client grim knows; kept as plain metadata` | C1 | build | 0 |
| W8 | `<k> '<n>' not installed for <c>: native field '<field>' (a value-sensitive field names its value, `permissionMode: bypassPermissions`) makes <c> run commands and needs workspace consent; run 'grim consent allow', or pass --trust-workspace for this run` | C6 command-running | install, update, add | 0 |
| W9 | `<k> '<n>' not installed for <c>: native field '<field>' is not classified by this grim and needs workspace consent; run 'grim consent allow', and file an issue at https://github.com/grimoire-rs/grimoire/issues so the field gets classified` | C6 unknown | install, update, add | 0 |
| W10 | `<k> '<n>' not installed for <c>: native field '<field>' (<class>) needs [options.experimental] native_keys; set it with 'grim config set options.experimental.native_keys true'` | C6 flag off | install, update, add | 0 |
| W11 | `agent '<n>' for <c>: cannot limit tools; installed with every tool` | D12, `tools` set, c in codex, cursor, goose. P3 ran no other harness, so no branch B or C client joins (a branch C text would end `; the agent may not load`) | build, install | 0 |
| W11u | `agent '<n>' for <c>: tool names are passed as written; <c> may not limit them` | D12, `tools` set, c in copilot, gemini, droid, antigravity (P3 ran none of them, 2026-12-09); the shipped text for them | build, install | 0 |
| W11s | `skill '<n>' for <c>: 'claude.disallowed-tools' has no equivalent; installed without the limit` | D12, skill with `claude.disallowed-tools`, c not claude | build (once per client set, listing clients), install (per client) | 0 |
| W12 | `<k> '<n>' not installed for <c>: native key '<key>' is not valid YAML, not representable in <c>'s format, or cannot be serialized` | C2 at install: YAML parse failure, TOML conversion failure, serializer error; refused for that client only, before any write | install | 0 |
| W13 | `metadata key '<key>' parses as null; a value starting with '#' needs a '\|' block` | C2 | build | 0 |
| W14 | `agent '<n>': tool '<name>' becomes <c> '<key>', which also allows <other Claude names>` | C7 | build, install | 0 |
| W15 | `agent '<n>': tool '<name>' has no <c> permission key; left out` | C7 | build, install | 0 |
| W16 | `agent '<n>': tool entry '<entry>' is not translated; '<key>' stays denied for <c>, set 'native.<c>.permission.<key>' to allow it`; an MCP tool whose key collides with a guard (`doom_loop`, `external_directory`) reads `... is not translated; '<key>' is a permission guard and is not widened for <c>, set 'native.<c>.permission.<key>' to allow it`; under the OpenCode V2 format both end `set 'native.<c>.permissions' to write the rule list yourself` | C7 | build, install | 0 |
| W17 | `agent '<n>': 'tools' is empty; no permission block is derived` | C7 | build | 0 |
| W18 | `metadata key '<key>' sets 'description'; search and describe read the artifact's own description, so the two now differ` | C1, D18 | build | 0 |
| W19 | `<k> '<n>' for <c>: consent for native field '<field>' ended; the installed file was changed locally and is kept, remove it by hand` | C6 Withdrawal, output modified | install, update | 0 |
| W20 | `<k> '<n>' for <c>: native field '<field>' (<class>) is included in the export; <c>'s plugin trust applies` | C15 | export | 0 |
| W21 | `agent '<n>' not installed for <c>: top-level key '<key>' (<class>) needs [options.experimental] native_keys and workspace consent; run 'grim consent allow', or pass --trust-workspace for this run` | C13 option A (command-running and unknown), option B (command-running) | install, update, add | 0 |
| W22 | `agent '<n>' for <c>: top-level key '<key>' is not classified by this grim; installed as written` | C13 option B | build, install | 0 |
| W23 | `agent '<n>' for <c>: top-level key '<key>' (<class>) is written as authored and is outside the consent gate` | C13 option C | build, install | 0 |

Build-side warnings for D11 and D12 are computed over every client grim
renders the kind for, since build has no selected client set.

### C12. Changelog and docs (D13)

- Changelog: names the derived block, the native lane, the flag, the opt-out, and the forcing route. There is no single command to re-materialize an intact output; the route is "remove the installed file, then `grim install`", or `grim update` on a new version (ADR D13). It names the two Principle 9 residuals: `grim build` now exits 65 (E1 to E4, E6, E7) on a source that built before, for example `native.opencode: x`, and a locked path or dev source with plain `native.*` metadata activates on upgrade. After the CD-1 ruling it names the verbatim-path outcome (option A or B as a security tightening with its fix; option C as a documented gap). Nothing about the verbatim path is written before the ruling.
- Docs, CI line: pipelines assert zero skipped rows, or an empty `clients_skipped` on every row, in `grim install --format json` (pnpm `strictDepBuilds` precedent). The lock diff shows only a digest change when a version adds a gated field.
- Docs, quoting line: quote YAML 1.1 booleans (`yes`, `no`, `on`, `off`, `y`, `n`) in a native value; grim writes them plain and a YAML 1.1 parser reads them as booleans. `native.<client>` alone is not supported.
- `stability.md` Unstable entry: the `native.*` authoring surface, the class tables, the `native_keys` flag and its consent behaviour, until 1.0, and the two residuals above. The basis for changing file contents is `adr_render_layout_stability.md`, the self-heal proof and the owner's ratification; `stability.md:644-658` covers paths and layout only.
- `agents.md` "Limitations" is rewritten: object-valued fields are authorable through native keys.

### C13. Verbatim path per CD-1 option (D7)

Pre-shipment owner gate: none of this ships, and no doc or record mentions
it, before the ruling. Top-level agent keys in `extra` for Claude and Qoder,
classified by the claude and qoder tables (C5):

| Option | Behaviour | Messages |
|---|---|---|
| A | `command-running` and `unknown` keys are gated (flag, consent); known harmless keys pass | `W21` at install, update, add; build lists them in `native_fields`-style stderr lines |
| B | `command-running` keys gated; an `unknown` key keeps installing | `W21` for gated keys; `W22` at build and install for unknown keys |
| C | nothing is gated; every non-harmless key warns with its class | `W23` at build and install |

Under C the D15 amendment says plainly that the Claude and Qoder verbatim
path stays outside the gate, and drops the fail-closed sentence for that
path.

### C14. Render context (D17)

| Field | Source |
|---|---|
| `native_active` | registry source: the manifest lists `native-keys`. Path source or dev install: a metadata key matches the C1 grammar |
| resolved vendor options | `options.vendors.<client>`, including `derive_permission` |
| landing | per client and scope, own directory or shared pool; Antigravity writes the pool at project scope only |

It travels on `MaterializeRequest` and on `skill_index`, `agent_index` and
`rule_index`, and stays with the bytes through staging (`StagedArtifact`).
Same use at every site: install and its re-render sites (`installer.rs:~1326`,
`~1498`), adoption (`adoption.rs:212`, `:733`), `grim export plugin`
(`src/export/stage.rs:~1639`), `src/mcp/render.rs:~200`, `grim fetch
--vendor` (`src/fetch.rs:~1131-1150`) and expected-output hashing
(`expected_outputs.rs`). Same bytes in two manifests that differ only in the
token render differently (T37), including a warm cache and offline.

### C15. Export (D22)

`grim export plugin` renders native fields as install does and prints the
native field classes, one line per field like C10. `command-running` and
`unknown` fields are included with `W20`: export is the package owner's own
act, and the receiving harness's plugin trust applies (Claude Code plugin
subagents ignore `hooks`, `mcpServers` and `permissionMode`). Threat-model
note (T1): export gives a malicious author no reach that publishing did not
already give.

## Layout

N/A (CLI).

## Typography

N/A.

## Colors

N/A.

## Spacing

N/A.

## Animations

N/A.

## Accessibility

Messages are plain text with no colour-only meaning. Every skip names the artifact, client, field, class and the command that fixes it.

## Test catalogue (T), keyed to the discussion's `## Verification`

Unit tests sit in `src/install/render.rs` unless noted; acceptance tests in
`test/tests/`, new file `test_native_keys.py` unless noted.

| ID | Verification item | Test | Level |
|---|---|---|---|
| T1 | Proof run P1: top-level `hooks:` reaches `.claude/agents/` today (P1) | install an agent with a top-level `hooks:` mapping for claude and qoder on the current tree before any change; assert the key is in the file | acceptance, first pipeline |
| T2 | Persistent test: `AlreadyInstalled` after a renderer change | `old_grim.py` installs an agent with `tools` for opencode; current grim `install` on the shared `GRIM_HOME`; assert row `unchanged` and no `permission` in the file; then the D13 route (remove the file, `grim install`) writes it. P0's one-off run of the same steps is "proof run P2", not T2 | acceptance, pipeline RN |
| T3 | Proof run P3 (Q9) | one agent per Copilot, Gemini, Droid, Antigravity with a Claude-named `tools`; record the harness behaviour by hand or by CLI where scriptable; outcome selects the D12 branch | manual, recorded in the plan |
| T4 | Merge: typed kept when no native names the field | `opencode.temperature` with `native.opencode.hidden` keeps `temperature` | unit |
| T5 | Merge: native wins over typed and common | `claude.model` and `native.claude.model` both set; native value written | unit |
| T6 | Merge: sub-path changes one node | derived block plus `native.opencode.permission.question: deny`; only `question` changes, position kept. Golden bytes include `"*.env": ask` quoted and a `no` string (G4) | unit |
| T7 | Merge: deterministic | same keys in two source orders give identical bytes; property test over permutations | unit |
| T8 | Merge: discard warns | `native.x.a` scalar then `native.x.a.b`; `W3`, result `a: {b: …}` | unit |
| T9 | Native reaches file, agents | per markdown agent client and Codex: one harmless native key appears in the output | acceptance |
| T10 | Native reaches file, skills | claude and a non-pool client get the key; a pool client gets `W5` and pool bytes equal across members. Cases added: Antigravity at project scope (pool, `W5`) and at global scope (own directory, key applies); an auto-joiner beside a pool writer (`W5` with the `shared_skills = false` hint) | acceptance (`test_shared_skills.py` pattern) |
| T11 | Native reaches file, rules | claude, cursor, copilot (non-string value survives), kiro, antigravity; opencode and junie get `W4` | acceptance |
| T12 | Invalid YAML fails build | `E3` text and exit 65 for each kind; `grim publish --dry-run` the same | acceptance |
| T13 | Grammar errors | `E1`, `E2`, `E4`; Codex `E5` for a null | acceptance |
| T14 | Old grim refuses | `GRIM_OLD_BIN` 0.17.0 installs a tokened artifact: exit 65, update text (`test_old_grim_mods.py:352-367` pattern) | acceptance |
| T15 | Untokened artifact unchanged | a manifest pushed without the token carrying `native.opencode.permission`: installed bytes equal today's (golden) | acceptance |
| T16 | Derived block present | agent with `tools` only, opencode and kilo (Kilo per R5); exact block of C7, including `external_directory: ask` and `question: allow` for OpenCode; the Kilo block has no `external_directory`; golden bytes for `"*.env": ask` quoted and a `no` string (G4) | acceptance + unit for the table |
| T17 | Derived block absent with native | `native.opencode.permission` set; file holds exactly that value, nothing derived | acceptance |
| T18 | Derived block absent with opt-out | `derive_permission = false` (helper `write_config(vendors=)`); no block | acceptance |
| T19 | Opt-out key errors | `config set options.vendors.claude.derive_permission false` exits 65; hand-written 78; `config list --all` row | acceptance |
| T20 | Table edge cases | Write without Edit (`W14`), Monitor (`W15`), `Bash(git *)` (`W16`), `mcp__gh.x__y` to `gh_x_y`, `Agent(a)` to task | unit |
| T21 | Tool-limit warnings, agents | agent with `tools`: build and install name codex, cursor, goose (`W11`); a harness P3 could not run gets `W11u` | acceptance |
| T22 | Tool-limit warnings, skills | skill with `claude.disallowed-tools`: build lists, install warns per non-Claude client (`W11s`) | acceptance |
| T23 | Consent: harmless passes | harmless native field, flag off, no record: installed | acceptance (`consent_driver.py`) |
| T24 | Consent: command-running | `native.claude.hooks`: skipped for claude with `W8`, flag on and no record; `W10` with flag off; other clients installed; JSON `skipped` | acceptance |
| T25 | Consent: unknown | `native.claude.frobnicate`: `W9` | acceptance |
| T26 | Consent: after consent | `grim consent allow` then install writes both; `--trust-workspace` writes without a record; `--no-trust-workspace` skips | acceptance |
| T27 | Consent: one prompt | TTY driver: one prompt lists hook and native packages together | acceptance |
| T28 | Consent: drift | v2 of a consented package adds a gated field: prompt (the entry changed); v2 with an unchanged gated set: no prompt; a new gated package: prompt; a hook package keeps its own residual | acceptance |
| T29 | D7 verbatim path (per CD-1 ruling) | top-level `hooks:` agent: skipped for claude and qoder without consent (`W21`, options A and B); an unknown top-level key: skipped under A (`W21`), installed with `W22` under B, installed with `W23` under C; under C `hooks:` installs with `W23`. Written after the ruling | acceptance |
| T30 | Build report | `native_fields` array content and order, `[]` when none; plain lines; release and publish items | acceptance |
| T31 | Self-heal | artifact installed by the old grim, re-materialized by this grim, `grim status` not-modified (`test_render_clients.py:205` pattern) | acceptance |
| T32 | Plain artifact unchanged | agent and skill with no native key and no `tools`: golden bytes for every client (`test/data/golden/pre_*`) | acceptance |
| T33 | Class tables sane | no field in both lists; every registry native is harmless; table set covers every client that renders the kind or is documented as "no table" | unit (`native_classes.rs`) |
| T34 | Key-set owner | settings `/permission/<tool>` keys are a subset of `OPENCODE_V1_PERMISSION_KEYS` | unit (`vendor_opencode.rs`) |
| T35 | Token stamping | annotations for each kind carry `native-keys` iff a native key exists; merged with `dependencies` | unit (`annotations.rs`) |
| T36 | Gates | `task verify`, `task catalog:verify`, `task docs:check`, `task claude:tests` (upstream-refresh step, D14) | gate |
| T37 | Render context: token alone decides | the same bytes in two manifests that differ only in the `native-keys` token render differently; with a warm cache and with `--offline` | acceptance |
| T38 | Render sites agree | install, adoption (`adoption.rs:212`, `:733`), `grim export plugin`, `src/mcp/render.rs`, `grim fetch --vendor`, the installer re-render sites and expected-output hashing give identical bytes and hashes for one input | acceptance + unit |
| T39 | Path-source residual | upgrade fixture: a locked path or dev source with plain `native.*` metadata, built by the previous grim, activates (or fails `E1` to `E4`) under this grim; named in docs | acceptance (`old_grim.py`) |
| T40 | Build-side residual | a source with `native.opencode: x` that built before now exits 65 with `E1`; the published artifact is untouched | acceptance |
| T41 | Reserved set | native `name` is `E6` (exit 65) for skill, agent, rule and Codex; so are `metadata` and the provenance comment; `description` gives `W18` and builds; rebind: an artifact installed under a rebound binding name keeps the rebound name when a hand-pushed manifest carries a native `name` (dropped, `W12`) | acceptance + unit |
| T42 | Strip only active keys | mixed recognized and unknown namespaces: `native.opencode.x` and `native.nope.y` together; the output `metadata` loses the first and keeps the second | unit |
| T43 | Parse hardening | tag at depth 3 and `!!str` shorthand: `E4`; `<<` merge key anywhere: `E4`, none applied; non-string key at any depth: `E7` for every client; duplicate key: `E3`; anchors expanded, none in output; an alias-heavy value stays inside serde_yaml's limit | unit + acceptance |
| T44 | Serializer errors propagate | an unserializable native value: exit 65 at build, `W12` at install; never a `{}` frontmatter | unit |
| T45 | Codex via `toml_edit` | struct order kept, native keys append; a native key that collides with a typed field replaces it in place; integer above `i64::MAX` is `E5` | unit |
| T46 | Hand-pushed invalid value | a manifest with the token and a native value that fails YAML parse or TOML conversion: refused for that client only, before any write, `W12`; other clients install | acceptance |
| T47 | Value-sensitive classes | `permissionMode: bypassPermissions` (claude, qoder, junie), `sandbox_mode: danger-full-access`, `approval_policy: never`: gated; other values of those fields: harmless; `commandExecutionPolicy`: command-running | unit + acceptance |
| T48 | Extensible containers | `native.claude.experimental`, `native.codex.features.x`, `options`, `request`, `handoffs`: `unknown`, whole and by sub-path; `permission` and `tools` maps: harmless; every harmless object field carries the "no descendant executes" note | unit (`native_classes.rs`) |
| T49 | Consent entry format | the entry is `<key>#native:<sorted client.field list>`; two gated fields give one sorted string; the hook entry for the same package stays separate | unit |
| T50 | Withdrawal converges | after a successful gated install: revoke, flag off, explicit `--no-trust-workspace` and drift to a new gated field each remove the unmodified output on the next install (unchanged pin included); a locally modified output stays with `W19` | acceptance |
| T51 | Partial skip reporting | mixed: row `installed` with `clients_skipped` listing the skipped client, reason and fields; all clients skipped: row `skipped`; no skip: `clients_skipped` is `[]` | acceptance |
| T52 | Status wording | `grim status` for an unfetched package whose content decides gating reads `unknown` or `unproven`, never `gated` | acceptance |
| T53 | Export | `grim export plugin` renders native fields like install, prints the classes, and includes a `command-running` and an `unknown` field with `W20` | acceptance |
| T54 | Loader-level check | the `opencode` binary on this host loads an agent with the derived block; allowed and denied tools behave as written, including `external_directory` and `question`. Kilo: `not run` unless installed | manual, recorded in the plan |
| T55 | `W11u` shipped text | an agent with `tools` on a harness P3 could not run gets `W11u`, build and install | acceptance |
| T56 | Build-side `W5` text | a skill with a native key: build says "dropped wherever <c> writes the shared .agents/skills file"; install says it per actual layout | acceptance |
| T57 | Contract-wave names | golden: token `native-keys`; `native_fields` element fields `client`, `kind`, `key` (raw key), `field` (path), `class`; a consumer test accepts an unknown `class`; a dotted segment has no escape | acceptance |

Floors: new tests raise `test/SUITE_FLOOR`; no new skip or xfail.

---

## Approval

| Role | Name | Date | Status |
|------|------|------|--------|
| Maintainer | Michael Herwig | | Pending (CD-1 ruling required) |
| Engineering | /hex-plan review | | Pending |
