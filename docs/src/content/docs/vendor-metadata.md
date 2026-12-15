---
title: "Vendor-Specific Metadata"
description: "Each AI client tool adds its own capability fields on top of the shared skill spec, namespaced under a metadata map."
---
<!-- doc_type: reference -->

## Why tool keys live in metadata {#why-metadata}

A canonical `SKILL.md` obeys the [agentskills specification][agentskills-spec].
That format defines a fixed set of top-level fields — `name`, `description`,
`license`, `compatibility`, `allowed-tools` — and a `metadata` map of
string-valued key/value pairs for everything else.

Each client tool adds its own capability fields on top of those. [Claude
Code][claude-skills-docs] reads `user-invocable`, `effort`, `context`, and
others. [OpenCode][opencode-skills-docs] and [GitHub Copilot][copilot-instructions-docs]
read neither of those. If every client's fields lived at the top level,
the canonical artifact would violate the specification and become
unreadable to any other agentskills tooling.

The solution is to author capabilities as string-valued keys inside the
`metadata` map, namespaced by the target client. At install time grim
reads the registry for the target and converts each matching key to its
native YAML type, lifting it into the top-level frontmatter of the file
written to disk. The published artifact stays spec-compliant. Authors
maintain one `SKILL.md`.

## Common vs. vendor-unique capabilities {#common-vs-unique}

Not all capabilities need the `<vendor>.<field>` pattern. The authoring
convention follows one rule: a capability **common to several vendors** is
authored once as a canonical top-level frontmatter field and projected per
vendor; a capability **unique to one vendor** is authored as a
`<vendor>.<field>` string key inside the `metadata` map.

`paths` is the clearest example of a common capability: it is a scoping
concept every client understands, even if each client stores it differently
on disk. A rule author writes `paths:` once in canonical frontmatter.
[Claude Code][claude-memory-docs] receives it verbatim; [GitHub
Copilot][copilot-instructions-docs] receives it joined as a single
`applyTo:` string. The author does not repeat themselves.

`copilot.exclude-agent`, by contrast, is a Copilot-only concept. There is
no parallel field for other clients. It belongs in `metadata` under its
vendor namespace.

`keywords` and `summary` stay top-level in every kind that carries them,
which is every kind but hooks. They are catalog fields shared by all clients and by
grim's own `grim search` display, and they are not vendor-specific.

The experimental [settings][settings-format] kind, new in grim 0.16.0 and
[unstable][stability-unstable] until 1.0, is vendor-keyed by table instead.
Each harness gets a table named after its grim client name. Each value in
it is a typed piece, not a metadata string, and the
[field table][settings-fields] lists every field a harness takes.

## Authoring example — skill {#authoring-example}

A skill intended for [Claude Code][claude-skills-docs] with a specific
effort and invocation mode looks like this:

```yaml
---
name: deep-review
description: A thorough security and correctness review.
metadata:
  keywords: review,security
  claude.user-invocable: "true"
  claude.effort: "high"
  claude.when-to-use: "when you want a thorough review of a pull request"
---
# Deep Review
…
```

The `metadata` map values are always strings — that is the agentskills
contract. grim converts them to native types at install time.

When grim installs this skill for [Claude Code][claude-code-docs], it
writes a `SKILL.md` whose frontmatter contains `user-invocable: true`
(a YAML bool), `effort: high`, and `when_to_use: "when you want a
thorough review of a pull request"` — native fields Claude reads.

When grim installs the same artifact for [OpenCode][opencode-skills-docs]
or [GitHub Copilot][copilot-instructions-docs], those tool-namespaced
keys are dropped and neither client receives them.

## Authoring example — rule {#rule-authoring-example}

A rule with [Copilot][copilot-instructions-docs]-specific behavior authored
alongside canonical `paths` scoping looks like this:

```yaml
---
paths: ["**/*.rs"]
keywords: rust,style
metadata:
  copilot.exclude-agent: code-review
---
```

`paths` is top-level (common capability). `copilot.exclude-agent` is
inside `metadata` (vendor-unique capability). A vendor-namespaced key
authored at the top level is **not projected** — publish emits a migration
warning:

```
top-level rule frontmatter key 'copilot.exclude-agent' is not projected;
author it inside 'metadata' instead
```

`keywords` and `summary` stay top-level even in rule frontmatter — they
are not vendor-specific.

## Projection semantics {#projection-semantics}

The projection rules are implemented in `src/install/render.rs` and apply
at both install time and publish-time validation.

| Input key | Outcome |
|---|---|
| Known `<target>.<field>` key — valid literal | Converted to native type, lifted to top-level frontmatter |
| Known `<target>.<field>` key — invalid literal | Hard error: publish fails (exit 65 DataError), install fails with MaterializeFailed |
| Unknown `<target>.<field>` key | Warning emitted, key dropped (typo guard) |
| Foreign-namespace key (e.g. `opencode.*` when rendering Claude) | Dropped silently |
| Plain metadata key (non-tool prefix, e.g. `vendor.x`) | Passes through unchanged |
| No tool-namespaced keys at all | Fast path: verbatim install, byte-identical to canonical |

The eighteen recognized tool namespaces are `claude`, `opencode`, `copilot`,
`codex`, `cursor`, `kiro`, `junie`, `gemini`, `zed`, `amp`, `antigravity`,
`cline`, `droid`, `goose`, `warp`, `openclaw`, `kilo`, and `qoder`. Any key whose prefix
is not one of these eighteen is plain metadata and is never treated as a tool
key. (The vendor-neutral `agents` target is deliberately excluded — it owns no
namespace of its own.)

The set is derived from the client list, so **every new client reserves its
namespace automatically**. `qoder` is the most recent name to join; `cline`,
`droid`, `goose`, `warp`, `openclaw` and `kilo` joined before it,
`antigravity` before them, and
`codex` when Codex client support landed. The consequence is the same every
time, and is worth stating once: a `codex.*` — or now a `goose.*` —
metadata key that was plain data under earlier grim
versions is now a tool-namespaced key: consumed by Codex when Codex is a target
(unknown fields warn and are dropped, the typo guard), and dropped for
other vendors per the projection table above. `grim build`/`grim
publish` surface an affected key through the same unknown-key warning.

`cursor`, `kiro`, `junie`, `gemini`, `zed`, and `amp` joined the
reserved set together when wave-1 vendor support landed. A `<vendor>.*`
metadata key using one of these six prefixes that was plain data under
earlier grim versions is now a tool-namespaced key: consumed by
[Cursor][cursor-subagents-docs], [Gemini][gemini-subagents-docs] or
[Junie][junie-subagents-docs] against their agent registries when one is a target (unknown fields
warn and are dropped); for skills, all six carry an empty registry, so
every skill key using one of these prefixes warns and drops regardless
of vendor (see [Empty skill registries](#empty-registries)) — and
dropped for other vendors per the projection table above. `grim
build`/`grim publish` surface an affected key through the same
unknown-key warning.

`cline`, `droid`, `goose`, `warp`, `openclaw` and `kilo` joined together when
the skills-only batch landed, and their case is the simplest of the three: all
six carried **empty registries for every kind**, because none of them
documented a `<vendor>.*` frontmatter field grim could lift. So a metadata key
using one of these prefixes warns and drops for *every* target, including its
own client, because there is nothing for it to lift into. Two agent registries
are the exception, both added later and additively: Kilo's
([`kilo.*`](#kilo-agent-registry)) and [Droid][droid-subagents-docs]'s
([`droid.*`](#droid-agent-registry), holding `droid.reasoning-effort`). A
`kilo.*` or `droid.*` agent key that used to warn and drop now lifts for its
own client. Goose installs agents too, with an empty `goose.*` registry.

`qoder` joined alone, with **empty registries for every kind** as well — but
unlike the skills-only batch, [Qoder][qoder-docs] installs rules and agents,
and its agent frontmatter is Claude Code's. The common fields `model` and
`tools` therefore project as-is; a `qoder.*` key warns and drops until a field
is added to the registry, which is additive.

When a namespaced key collides with a top-level key of the same name,
the namespaced key wins and a warning is emitted. This situation arises
when a legacy `SKILL.md` carries both a top-level field and the
namespaced form — the namespaced form is the authoritative value after
migration.

## The claude.* skill registry {#claude-registry}

The table below is the authoritative list of fields grim recognizes for
[Claude Code][claude-skills-docs]. Every row is a direct mapping from
the `CLAUDE_SKILL_FIELDS` constant in `src/install/vendor_claude.rs`.

| Key | Native field | Type | Notes |
|---|---|---|---|
| `claude.disable-model-invocation` | `disable-model-invocation` | bool | `"true"` or `"false"` only; other literals are a hard error |
| `claude.user-invocable` | `user-invocable` | bool | `"true"` or `"false"` |
| `claude.model` | `model` | string | |
| `claude.effort` | `effort` | enum | Accepted values: `low`, `medium`, `high`, `xhigh`, `max` |
| `claude.context` | `context` | enum | Accepted values: `fork` |
| `claude.agent` | `agent` | string | |
| `claude.argument-hint` | `argument-hint` | string | |
| `claude.when-to-use` | `when_to_use` | string | Note: the native key uses an underscore, not a hyphen |
| `claude.arguments` | `arguments` | string | |
| `claude.allowed-tools` | `allowed-tools` | string | Space- or comma-separated tool list (Claude accepts both), passed through verbatim |
| `claude.disallowed-tools` | `disallowed-tools` | string | |
| `claude.shell` | `shell` | enum | Accepted values: `bash`, `powershell` |
| `claude.paths` | `paths` | string | Comma-separated glob patterns |
| `claude.background` | `background` | bool | `"true"` or `"false"`. Only takes effect with `claude.context: fork`, in Claude Code 2.1.218 and later |

`hooks` is not in this registry. It is an object-valued field that
cannot be expressed as a single string metadata value. Author it as a
[native key](#native-keys), `native.claude.hooks`, whose value is YAML. On
Claude it runs commands, so the consumer needs [consent](#native-gate).

## Agent common fields and override precedence {#agent-overrides}

Agents follow the same common-vs-unique rule with one addition. The
canonical agent frontmatter models four common fields — `name`,
`description`, `model`, `tools` — which grim projects per vendor (see
[Agent Artifacts][agents-doc] for the full emit matrix). Everything else
is a `<vendor>.<field>` metadata key.

Two of those vendor keys deliberately shadow a common field: when a
vendor's registry lifts a key to the same native name a projected common
field uses, the vendor key **overrides** the common value for that vendor
— silently, with no warning, because the collision is the documented
escape hatch. Example: `model: sonnet` plus `claude.model: opus` installs
`model: opus` for [Claude Code][claude-subagents-docs] while
[OpenCode][opencode-agents-docs] still receives the common `sonnet`.

## The claude.* agent registry {#claude-agent-registry}

The table below is the authoritative list of agent fields grim recognizes
for [Claude Code][claude-subagents-docs] subagents. Every row is a direct
mapping from the `CLAUDE_AGENT_FIELDS` constant in
`src/install/vendor_claude.rs`.

| Key | Native field | Type | Notes |
|---|---|---|---|
| `claude.model` | `model` | string | **Overrides** the common `model` field for Claude |
| `claude.tools` | `tools` | string | **Overrides** the common `tools` field for Claude (comma-separated string, Claude's native shape) |
| `claude.disallowed-tools` | `disallowedTools` | string | |
| `claude.permission-mode` | `permissionMode` | enum | Accepted values: `default`, `acceptEdits`, `auto`, `dontAsk`, `bypassPermissions`, `plan`, `manual` |
| `claude.max-turns` | `maxTurns` | integer | |
| `claude.skills` | `skills` | comma list | Comma-separated string → YAML list |
| `claude.memory` | `memory` | enum | Accepted values: `user`, `project`, `local` |
| `claude.background` | `background` | bool | `"true"` or `"false"` |
| `claude.effort` | `effort` | enum | Accepted values: `low`, `medium`, `high`, `xhigh`, `max` |
| `claude.isolation` | `isolation` | enum | Accepted values: `worktree` |
| `claude.color` | `color` | enum | Accepted values: `red`, `blue`, `green`, `yellow`, `purple`, `orange`, `pink`, `cyan` |
| `claude.initial-prompt` | `initialPrompt` | string | |
| `claude.omit-claude-md` | `omitClaudeMd` | bool | `"true"` or `"false"`. Starts the subagent without the user, project and local `CLAUDE.md` files, in Claude Code 2.1.271 and later |
| `claude.auto-compact-window` | `autoCompactWindow` | integer | Sets a token count for when this subagent compacts, from `100000` to `1000000`, in Claude Code 2.1.296 and later. Write a plain integer such as `200000` |

`mcpServers` and `hooks` are not in this registry — both are object-valued
fields that cannot be expressed as a single string metadata value. Author
either as a [native key](#native-keys); both run commands, so they are
[gated](#native-gate). To distribute an MCP server on its own, publish it as
its own artifact kind instead — see
[MCP Server Artifacts](./mcp-servers.md). Claude's agent-frontmatter
`hooks` key is unrelated to grim's experimental [hook](./hooks.md) kind,
which is its own artifact, installed and armed independently of any
agent.

## The opencode.* agent registry {#opencode-agent-registry}

Unlike its empty skill registry, [OpenCode][opencode-agents-docs] has a
rich native agent frontmatter. Every row maps from the
`OPENCODE_AGENT_FIELDS` constant in `src/install/vendor_opencode.rs`.

| Key | Native field | Type | Notes |
|---|---|---|---|
| `opencode.model` | `model` | string | **Overrides** the common `model` field for OpenCode — the escape hatch when the common value is not `provider/model-id`-shaped |
| `opencode.mode` | `mode` | enum | Accepted values: `primary`, `subagent`, `all` |
| `opencode.temperature` | `temperature` | float | |
| `opencode.top-p` | `top_p` | float | Note: the native key uses an underscore |
| `opencode.steps` | `steps` | integer | Maximum agentic iterations. OpenCode accepts only a positive safe integer (≤ 2^53−1); grim drops a value outside that range at install time with a warning instead of writing a config OpenCode would reject in its entirety |
| `opencode.prompt` | `prompt` | string | Custom system prompt reference |
| `opencode.disable` | `disable` | bool | |
| `opencode.hidden` | `hidden` | bool | |
| `opencode.color` | `color` | string | A six-digit hex color such as `#FF5733`, or a theme color: `primary`, `secondary`, `accent`, `success`, `warning`, `error`, `info`. grim validates the value at install time and drops it with a warning instead of writing a config OpenCode would reject in its entirety |

`permission` (an object) and the deprecated object-valued `tools` map are
not in this registry. grim derives the `permissions` list (or, under
`options.vendors.opencode.format = "v1"`, the `permission` block) from the
common `tools` field instead, see [Derived OpenCode and Kilo
permissions][derived-permission]. `native.opencode.permissions` replaces the
list, and `native.opencode.permission.<key>` edits the V1 block.

In the default V2 format, `opencode.disable` is written as `disabled`,
`opencode.temperature`, `opencode.top-p` and `opencode.prompt` are left out
with a warning, and an `opencode.color` that is not `#RRGGBB` is dropped with a
warning. `options.vendors.opencode.format = "v1"` keeps all four as listed
above.

## The copilot.* agent registry {#copilot-agent-registry}

[GitHub Copilot CLI][copilot-agents-docs] custom agents recognize nine
projectable vendor keys, mapped from `COPILOT_AGENT_FIELDS` in
`src/install/vendor_copilot.rs`.

| Key | Native field | Type | Notes |
|---|---|---|---|
| `copilot.tools` | `tools` | comma list | **Overrides** the common `tools` field for Copilot; comma-separated string → YAML list |
| `copilot.model` | `model` | string | **Overrides** the common `model` field for Copilot — the escape hatch when the common value is not Copilot-shaped |
| `copilot.disable-model-invocation` | `disable-model-invocation` | bool | Stops Copilot's cloud agent from auto-selecting this agent by task context; supersedes the retired `infer: false` |
| `copilot.user-invocable` | `user-invocable` | bool | `false` hides the agent from manual selection — programmatic access only; supersedes the retired `infer` |
| `copilot.target` | `target` | enum | `vscode` or `github-copilot`; unset targets both environments |
| `copilot.include-custom-instructions` | `include-custom-instructions` | bool | `"true"` lets the agent read the repository instruction files when it runs as a subagent; the default is `false` |
| `copilot.reasoning-effort` | `reasoningEffort` | string | Default reasoning effort for the agent, such as `low`, `medium` or `high`; passed through as written |
| `copilot.models` | `models` | comma list | Models in priority order; Copilot uses the first one the plan can access and it overrides `model` |
| `copilot.model-policy` | `modelPolicy` | enum | `preferred` (default) or `required`; `required` locks dispatch to the authored models |

`infer` (retired upstream in favor of `disable-model-invocation` and
`user-invocable`) is not in this registry. The object-valued `skills`,
`metadata` and `mcp-servers` fields are not typed keys either. Author them as
[native keys](#native-keys); `mcp-servers` runs commands, like Claude's
`mcpServers` above, so it is [gated](#native-gate).

## The codex.* agent registry {#codex-agent-registry}

[Codex][codex-subagents-docs] subagents are TOML files, not Markdown — Codex
is the only vendor that emits TOML. The canonical agent body becomes the
`developer_instructions` TOML key; `name` and `description` project verbatim.
The common `model` field projects to the `model` TOML key. The common `tools`
field has no Codex equivalent and is **dropped** (grim emits a warning).

Three vendor keys are projectable, mapped from `CODEX_AGENT_FIELDS` in
`src/install/vendor_codex.rs`:

| Key | Native TOML field | Type | Notes |
|---|---|---|---|
| `codex.model` | `model` | string | **Overrides** the common `model` field for Codex |
| `codex.reasoning-effort` | `model_reasoning_effort` | enum | Accepted values: `ultra`, `max`, `xhigh`, `high`, `medium`, `low`, `minimal`, `none`, `persistent`. Codex before 0.138 skips an agent file carrying `max`, `ultra` or `persistent`; `persistent` is a named value from 0.151 |
| `codex.sandbox-mode` | `sandbox_mode` | enum | Accepted values: `read-only`, `workspace-write`, `danger-full-access` |

A `codex.model` key overrides the projected common `model` field silently,
following the same override semantics as `claude.model` and `opencode.model`.

## The cursor.* agent registry {#cursor-agent-registry}

[Cursor][cursor-subagents-docs] subagents render to native
`.cursor/agents/<name>.md` frontmatter. Three vendor keys are projectable,
mapped from `CURSOR_AGENT_FIELDS` in `src/install/vendor_cursor.rs`.

| Key | Native field | Type | Notes |
|---|---|---|---|
| `cursor.model` | `model` | string | **Overrides** the common `model` field for Cursor |
| `cursor.readonly` | `readonly` | bool | Restricts the subagent to read-only tools |
| `cursor.is-background` | `is_background` | bool | The native key uses an underscore |

The common `tools` field has no Cursor equivalent and is dropped with a
warning.

## The gemini.* agent registry {#gemini-agent-registry}

[Gemini CLI][gemini-subagents-docs] subagents render to native
`.gemini/agents/<name>.md` frontmatter. Agent loading is gated by the
`experimental.enableAgents` setting, which defaults on. Five vendor keys are
projectable, mapped from `GEMINI_AGENT_FIELDS` in
`src/install/vendor_gemini.rs`.

| Key | Native field | Type | Notes |
|---|---|---|---|
| `gemini.model` | `model` | string | **Overrides** the common `model` field for Gemini |
| `gemini.temperature` | `temperature` | float | |
| `gemini.max-turns` | `max_turns` | integer | The native key uses an underscore |
| `gemini.timeout-mins` | `timeout_mins` | integer | The native key uses an underscore |
| `gemini.kind` | `kind` | string | Subagent kind selector |

## The kilo.* agent registry {#kilo-agent-registry}

[Kilo][kilo-agents-docs] agents use OpenCode's agent format, so they render
the same way. The file name is the agent name, so the `name` field is
dropped. Kilo derives a `permission` block from the common `tools` field, as
OpenCode does under `format = "v1"` but without `external_directory`. The
`format` key does not apply to Kilo. Set
`options.vendors.kilo.derive_permission = false` to opt out. See
[Derived OpenCode and Kilo permissions][derived-permission].

Eight vendor keys
are projectable, mapped from `KILO_AGENT_FIELDS` in
`src/install/vendor_kilo.rs`.

| Key | Native field | Type | Notes |
|---|---|---|---|
| `kilo.model` | `model` | string | **Overrides** the common `model` field for Kilo, which expects `provider/model-id` |
| `kilo.mode` | `mode` | enum | Accepted values: `primary`, `subagent`, `all`. Kilo defaults a custom agent to `all` |
| `kilo.temperature` | `temperature` | float | |
| `kilo.top-p` | `top_p` | float | The native key uses an underscore |
| `kilo.steps` | `steps` | integer | Maximum agentic iterations. Kilo accepts only a positive safe integer (≤ 2^53−1); grim drops any other value with a warning |
| `kilo.disable` | `disable` | bool | |
| `kilo.hidden` | `hidden` | bool | Hides a `subagent` from the `@` menu |
| `kilo.color` | `color` | string | A six-digit hex color such as `#FF5733`, or a theme color: `primary`, `secondary`, `accent`, `success`, `warning`, `error`, `info`. grim drops any other value with a warning |

Kilo skips an agent whose `steps` or `color` it rejects, so grim checks
both at install time. An invalid value is dropped with a warning, and the
agent installs without it.
The registry has no prompt key: the agent body is the prompt, and Kilo lets
it override a frontmatter `prompt`. `permission` (an object) is not in this
registry; grim derives it from `tools` as it does for OpenCode, without
`external_directory`, see [Derived OpenCode and Kilo
permissions][derived-permission].

## The junie.* agent registry {#junie-agent-registry}

[Junie][junie-subagents-docs] subagents render to native
`.junie/agents/<name>.md` frontmatter, with the common `tools` field emitted
as a YAML list. Three vendor keys are projectable, mapped from
`JUNIE_AGENT_FIELDS` in `src/install/vendor_junie.rs`. None of them overrides
a common field.

| Key | Native field | Type | Notes |
|---|---|---|---|
| `junie.permission-mode` | `permissionMode` | enum | One of `default`, `acceptEdits`, `dontAsk`, `bypassPermissions`, `plan` |
| `junie.reasoning-level` | `reasoningLevel` | enum | One of `low`, `medium`, `high`. Upstream support varies by model |
| `junie.max-turns` | `maxTurns` | integer | Step limit for the subagent |

[Junie][junie-subagents-docs] accepts only agent names matching
`[a-z][a-z0-9_-]*`. An agent whose name starts with a digit or contains a
`.` is skipped for Junie with a warning. Every other client still receives
it. When only the agent's own frontmatter `name` fails that check, for
example after `grim add --name`, grim omits `name:` and Junie names the agent
after its file. A non-positive `junie.max-turns` is dropped with a warning.

## The droid.* agent registry {#droid-agent-registry}

[Droid][droid-subagents-docs] custom droids render to native
`.factory/droids/<name>.md` frontmatter. The common `model` passes through
verbatim, `inherit` included, and the common `tools` becomes a YAML list of
Droid tool ids. One vendor key is projectable, mapped from
`DROID_AGENT_FIELDS` in `src/install/vendor_droid.rs`.

| Key | Native field | Type | Notes |
|---|---|---|---|
| `droid.reasoning-effort` | `reasoningEffort` | enum: `low`, `medium`, `high` | Droid ignores it when `model` is `inherit` |

Droid only accepts agent names matching `[a-z0-9_-]+`. An agent whose name
contains a `.` is skipped for Droid with a warning; grim never renames it.

## Empty skill registries for every non-Claude client {#empty-registries}

Only [Claude Code][claude-code-docs] carries a client-specific *skill*
registry. Every other client reads only the universal agentskills fields from
a `SKILL.md`, so their skill registries are intentionally empty — a skill grim
installs for Claude is discovered byte-identically by all of them (the
*unified universal render*), with the lifted `claude.*` fields ignored as
unknown keys.

Those other clients split into two groups by whether they carry *any*
vendor namespace at all:

- **Non-skill namespaces** — [Codex][codex-subagents-docs],
  [Cursor][cursor-subagents-docs], [Gemini][gemini-subagents-docs],
  [Junie][junie-subagents-docs], [OpenCode][opencode-agents-docs],
  [GitHub Copilot][copilot-agents-docs], [Kilo][kilo-agents-docs], and [Droid][droid-subagents-docs]
  each project *agent* frontmatter through their own `<vendor>.*` agent
  registry (the agent-registry sections above), but define no skill
  namespace.
- **No namespace at all** — Kiro, Zed, Amp, and Qoder carry no vendor
  registry for any kind; they read the universal fields only.

Any key prefixed with a client namespace (e.g. `opencode.`, `copilot.`, or
`codex.`) in the `metadata` map of a **skill** is therefore always unknown.
grim emits a warning and drops it when it encounters one. This behavior is
the typo guard: an accidental unknown `<vendor>.*` skill key surfaces at
publish time rather than as silent data loss.

Because every non-Claude skill registry is empty, all of those clients
produce byte-identical rendered skill files. A skill installed by grim for
[Claude Code][claude-code-docs] is discovered by all of them, which ignore
the lifted Claude fields as unknown keys — so installing for Claude
effectively covers every client for skill discovery, with no extra work for
authors.

## Skill discovery locations {#discovery-locations}

grim installs skills into the directories each client scans for
`SKILL.md` files.

**Project scope** (per-workspace, discovered by every client):

| Client | Directory |
|---|---|
| [Claude Code][claude-code-docs] | `.claude/skills/<name>/` |
| [GitHub Copilot][copilot-skills-docs] | `.github/skills/<name>/`, `.claude/skills/<name>/`, `.agents/skills/<name>/` |
| [OpenCode][opencode-skills-docs] | `.opencode/skills/<name>/`, `.claude/skills/<name>/`, `.agents/skills/<name>/` |
| [Cursor][cursor-subagents-docs] | `.cursor/skills/<name>/` |
| [Kiro][kiro-docs] | `.kiro/skills/<name>/` |
| [Junie][junie-docs] | `.junie/skills/<name>/` |
| [Codex][codex-skills-docs], [Gemini][gemini-subagents-docs], [Zed][zed-docs], [Amp][amp-docs], [Antigravity][antigravity-skills-docs], [Goose][goose-docs] | `.agents/skills/<name>/` (shared pool) |
| [Cline][cline-docs] | `.cline/skills/<name>/` — Cline's source scan lists `.clinerules/skills` before `.cline/skills`; native by default; pool-capable via `[options.vendors.cline].shared_skills` |
| [Droid][droid-docs] | `.factory/skills/<name>/` — the client is `droid`, the directory is `.factory`; native by default; pool-capable via `[options.vendors.droid].shared_skills` |
| [Warp][warp-docs] | `.warp/skills/<name>/` — native by default; pool-capable via `[options.vendors.warp].shared_skills` |
| [Kilo][kilo-docs] | `.kilo/skills/<name>/` — never the legacy `.kilocode/`; native by default; pool-capable via `[options.vendors.kilo].shared_skills` |
| [Qoder][qoder-docs] | `.qoder/skills/<name>/` |
| [OpenClaw][openclaw-docs] | *(none — no project scope; see the global table)* |
| `agents` (vendor-neutral) | `.agents/skills/<name>/` (shared pool — its only surface; never auto-detected, only selected) |

A client whose `[options.vendors.<name>].shared_skills` is set writes to
`.agents/skills/<name>/` instead of the directory above.

**Global scope** (user-level; grim installs directly into each client's
native discovery directory, honoring the client's own directory-override
environment variable):

| Client | Directory | Env override |
|---|---|---|
| [Claude Code][claude-code-docs] | `~/.claude/skills/<name>/` | `$CLAUDE_CONFIG_DIR/skills/<name>/` — the variable replaces the entire `~/.claude` tree ([claude-directory reference][claude-dir-docs]). grim also reads it from the `env` block of Claude's managed and user settings, which win over the shell export as they do in Claude |
| [GitHub Copilot][copilot-skills-docs] | `~/.copilot/skills/<name>/` | `$COPILOT_HOME/skills/<name>/` — the variable replaces the entire `~/.copilot` path ([Copilot CLI config-dir reference][copilot-config-dir-docs]) |
| [OpenCode][opencode-skills-docs] | `~/.config/opencode/skills/<name>/` (or `$XDG_CONFIG_HOME/opencode/skills/<name>/`) | `$OPENCODE_CONFIG_DIR/skills/<name>/` — OpenCode's *additive* scan directory ([OpenCode config docs][opencode-config-docs]): the XDG default stays scanned either way; grim prefers the override as install target when set. OpenCode V2 replaces its global config directory with the variable instead ([source][opencode-v2-global]). `$OPENCODE_CONFIG` (a config *file* path) does not affect skill discovery and plays no role here |
| [Cursor][cursor-subagents-docs] | `~/.cursor/skills/<name>/` | None — `CURSOR_CONFIG_DIR` is not honored (possibly CLI-only; watchlisted) |
| [Kiro][kiro-docs] | `~/.kiro/skills/<name>/` | `$KIRO_HOME/skills/<name>/` — the variable replaces the entire `~/.kiro` tree, with **no** `.kiro` segment appended ([Kiro CLI configuration reference][kiro-cli-config-docs]). A filesystem root, `$HOME` or an ancestor of it falls back to `~/.kiro`. grim follows the **CLI**. The Kiro **IDE** still hardcodes `~/.kiro` and ignores the variable ([kiro #9148]), so a user who sets `KIRO_HOME` and also uses the IDE gets grim's output where the CLI reads it, not the IDE |
| [Junie][junie-docs] | `~/.junie/skills/<name>/` | `$JUNIE_HOME/skills/<name>/` — the variable replaces the entire `~/.junie` tree, with **no** `.junie` segment appended. The per-kind `JUNIE_*_LOCATIONS` family only adds search paths, so it is not needed |
| [Codex][codex-skills-docs] | `$HOME/.agents/skills/<name>/` (shared pool) | None — `$CODEX_HOME` does not relocate skills; they are always keyed on `$HOME` |
| [Gemini][gemini-subagents-docs] | `$HOME/.agents/skills/<name>/` (shared pool) | None **for skills** — they always key on `$HOME`. `GEMINI_CONFIG_DIR` does not exist upstream, but `$GEMINI_CLI_HOME` **does**, and grim honors it: it replaces the *home directory*, so Gemini's config root (agents, `settings.json`) becomes `$GEMINI_CLI_HOME/.gemini` — the `.gemini` segment is still appended, the opposite shape to `$CODEX_HOME`/`$KIRO_HOME`. The shared pool deliberately does not follow it: one physical tree serves every pool client under a single refcount, so it stays keyed on the real `$HOME` |
| [Zed][zed-docs] | `$HOME/.agents/skills/<name>/` (shared pool) | None — skills always key on `$HOME`, independent of Zed's settings root. That settings root is `$XDG_CONFIG_HOME`-rooted on **Linux and FreeBSD only**; macOS is a hardcoded `~/.config/zed` and Windows is `%APPDATA%\Zed` |
| [Amp][amp-docs] | `$HOME/.agents/skills/<name>/` (shared pool) | None — skills always key on `$HOME`. (`$AMP_SETTINGS_FILE` is not honored either; its existence is contested rather than disproven, and no source documents its precedence — see the vendor capability watchlist) |
| [Antigravity][antigravity-skills-docs] | `~/.gemini/config/skills/<name>/` — **not** the shared pool: Antigravity pools only at project scope, and globally reads its own root | None found in current docs (`ANTIGRAVITY_API_KEY` / `ANTIGRAVITY_TOKEN` are auth credentials and relocate nothing) |
| [Cline][cline-docs] | `~/.cline/skills/<name>/` (`%USERPROFILE%\.cline\skills\` on Windows) | None — `CLINE_DATA_DIR` only relocates Cline's settings/session data (`resolveClineDataDir()`), never skills, so it was never a candidate here. `CLINE_DIR` genuinely relocates the CLI's skills root, but the IDE extension hardcodes `os.homedir()/.cline` and ignores it, so grim does not honor either variable for skills |
| [Droid][droid-docs] | `~/.factory/skills/<name>/` | None — no `FACTORY_HOME` or `DROID_HOME` appears in current docs |
| [Goose][goose-docs] | `$HOME/.agents/skills/<name>/` (shared pool) — Goose's own `.goose/skills/` is labelled backward-compatibility upstream, and `.agents/skills` the recommended location | None — skills always key on `$HOME`. `$GOOSE_PATH_ROOT` relocates Goose's *config* root, which grim only reads for detection |
| [Warp][warp-docs] | `~/.warp/skills/<name>/` — the same path on macOS, Linux and Windows | None found in current docs |
| [OpenClaw][openclaw-docs] | `~/.openclaw/skills/<name>/` — **global scope only**; OpenClaw has no per-repository scope | `$OPENCLAW_STATE_DIR/skills/<name>/` when set; else `$OPENCLAW_HOME/.openclaw/skills/<name>/` — `$OPENCLAW_HOME` replaces the home directory, so the `.openclaw` segment is still appended |
| [Kilo][kilo-docs] | `~/.kilo/skills/<name>/` | None found in current docs |
| [Qoder][qoder-docs] | `~/.qoder/skills/<name>/` | `$QODER_CONFIG_DIR/skills/<name>/` — the variable replaces the entire `~/.qoder` tree, with **no** `.qoder` segment appended ([Qoder config scope reference][qoder-config-docs]) |
| `agents` (vendor-neutral) | `$HOME/.agents/skills/<name>/` (shared pool — its only surface) | None — the pool is never relocated by any vendor variable |

When neither the override variable nor `$HOME` can be resolved (rare CI
environments), grim falls back to the workspace layout under `$GRIM_HOME`
for the affected client.

A client whose `[options.vendors.<name>].shared_skills` is set writes to
`$HOME/.agents/skills/<name>/` instead of the directory above. Flipping the
key in either direction is a layout move: the skill is re-materialized at
the new destination and the old copy reaped, unless a surviving pool
sibling still records it.

[GitHub Copilot][copilot-skills-docs] skills install natively to
`~/.copilot/skills` per the [Copilot CLI add-skills][copilot-skills-docs]
documentation. Global **rules** for [GitHub Copilot][copilot-skills-docs]
have no documented user-level instructions path; grim writes them under
the workspace layout and emits a warning at install time.

[Codex][codex-skills-docs] **agent** paths follow a separate layout from
skills. At project scope, agents land in `.codex/agents/<name>.toml`. At
global scope, agents land in `$CODEX_HOME/agents/<name>.toml`, falling back
to `~/.codex/agents/<name>.toml` when `$CODEX_HOME` is unset. Note that
`$CODEX_HOME` relocates only the agents root — skill discovery remains tied
to `$HOME/.agents/skills` regardless of `$CODEX_HOME`.

## Rule-level vendor keys {#rule-keys}

Rule frontmatter is distinct from the agentskills `metadata` map. The
canonical structure follows the common-vs-unique principle: the `paths`
field is top-level (common across multiple clients), and any
vendor-unique capability is authored inside a `metadata:` map under its
`<vendor>.<field>` namespace.

The mapping table for rules:

| Client | Field | Source | Output field | Notes |
|---|---|---|---|---|
| [Claude Code][claude-memory-docs] | `paths` | top-level | `paths` | Verbatim — no transform; Claude reads it directly |
| [GitHub Copilot][copilot-instructions-docs] | `paths` | top-level | `applyTo` | Comma-joined into a single string (Copilot does not accept a list) |
| [GitHub Copilot][copilot-instructions-docs] | `copilot.exclude-agent` | `metadata` | `excludeAgent` | Enum: `code-review` or `cloud-agent` (registry in `src/install/vendor_copilot.rs`) |
| [Cursor][cursor-subagents-docs] | `paths` | top-level | `globs` | Comma-joined into a single string, plus a computed `alwaysApply: false`; unscoped (no `paths`) emits no `globs` and `alwaysApply: true` instead (`src/install/vendor_cursor.rs`) |
| [Qoder][qoder-rules-docs] | `paths` | top-level | `paths` | Verbatim, as for Claude Code. Qoder loads `rules/` recursively and documents no usable exclude setting, so a support directory of a rule published before grim 0.16.0 loads as unscoped rules — a [known gap][ref-clients-md-gap-qoder] |
| [Kiro][kiro-docs] | `paths` | top-level | `fileMatchPattern` | YAML array (not comma-joined), plus a computed `inclusion: fileMatch`; unscoped emits `inclusion: always` instead, no `fileMatchPattern` (`src/install/vendor_kiro.rs`) |
| [Antigravity][antigravity-rules-docs] | `paths` | top-level | `globs` | Comma-joined into a single string, plus a computed `trigger: glob`; unscoped emits `trigger: always_on` instead, no `globs`. A `description` is written from the rule's first heading or line, when the body has one (`src/install/vendor_antigravity.rs`). The `antigravity.*` rule registry is empty |
| [OpenCode][opencode-rules-docs] | — | — | — | No per-file rule frontmatter; loading is registered via the OpenCode config file |
| [Junie][junie-docs] | `paths` | top-level | — | **Dropped with a warning.** `.junie/rules/*.md` is ownable, but every file in the directory is concatenated automatically with no per-file activation key, so the rule loads unconditionally. Project scope only — no `~/.junie/rules/` exists, and a global rule is skipped with zero outputs (`src/install/vendor_junie.rs`) |
| [Codex][codex-subagents-docs] | — | — | — | **Rules are unsupported.** Codex uses an always-on, directory-granular `AGENTS.md` with no path-glob or `applyTo` mechanism. Installing a rule with `--client codex` emits a warning and writes no file. |

A rule's `paths` list is native [Claude Code][claude-memory-docs]
frontmatter and passes through verbatim. For [GitHub
Copilot][copilot-instructions-docs], grim transforms the rule into a
`.instructions.md` file whose frontmatter maps `paths` to a single
comma-joined `applyTo:` string, then writes the body with a provenance
comment.

The optional `copilot.exclude-agent` key is authored inside the `metadata`
map (not top-level) and may take the values `code-review` or
`cloud-agent`. Any other value is a hard error at install and publish
time.

[OpenCode][opencode-rules-docs] has no per-file rule frontmatter. grim
writes the rule body (stripping the frontmatter) with a provenance comment,
and registers a managed glob in the OpenCode config file so OpenCode loads it.

A rule with neither `paths` nor `copilot.exclude-agent` gets no frontmatter
block in its [Copilot][copilot-instructions-docs] transform.

## Claude rule install behavior {#claude-rule-install}

[Claude Code][claude-memory-docs] reads `paths:` natively in rule
frontmatter, so most rules install verbatim — the file written to disk
is byte-identical to the canonical source, and is recorded as
`generated: false`.

The exception is a rule that carries **tool-namespaced metadata keys**.
When grim detects any `<vendor>.<field>` entry inside the rule's
`metadata` map, it re-renders the rule for [Claude Code][claude-memory-docs]:

- Own-namespace keys (`claude.*`) are looked up in the [Claude Code][claude-code-docs]
  rule registry. That registry is empty today — unknown own-namespace keys
  warn and drop.
- Foreign-vendor keys (e.g. `copilot.exclude-agent`) drop silently.
- Plain metadata keys, `paths`, `keywords`, `summary`, and any
  forward-compat extras survive unchanged.

The written file carries `generated: true`. If the cleaned frontmatter
would be empty after this process, the frontmatter block is omitted
entirely. This behavior mirrors how rendered skills are handled and keeps
the installed file as clean as possible.

## OpenCode instructions registration {#opencode-registration}

[OpenCode][opencode-config-docs] loads instruction files through its
`instructions` config array. grim manages exactly one entry in that array —
a glob pointing at the directory where it writes rules — and keeps it in
sync with the install state.

The entry is added when the first OpenCode rule installs, and removed
when the last one uninstalls — together with the then-empty
`.opencode/rules/` directory itself (a directory still holding files is
left alone). Install, update, uninstall, and the TUI all converge through
the same sync call.

For a **project-scope** install, grim edits `<workspace>/opencode.jsonc`
when it exists, otherwise `<workspace>/opencode.json`, and writes the
workspace-relative glob `.opencode/rules/*.md`.

For a **global-scope** install, grim edits the file at `$OPENCODE_CONFIG`
when that variable is set — an explicit path, used as given — otherwise the
[XDG Base Directory][xdg-spec] default
`$XDG_CONFIG_HOME/opencode/opencode.jsonc` when that file exists, else
`$XDG_CONFIG_HOME/opencode/opencode.json` (falling back to
`~/.config/opencode/`), the same both-spellings rule as the project scope.
The glob in a global config is an absolute path rooted at `$GRIM_HOME`.

Config editing is conservative. A config file that does not parse — even
after stripping JSONC comments and trailing commas — is never rewritten.
grim returns a sync error instead. A file that *does* parse is edited
through the span-preserving splice engine: only the bytes of the one
managed element change, so key order, formatting, and JSONC comments all
survive.

## Claude support-directory exclusion {#claude-md-excludes}

This section concerns only a rule published before grim 0.16.0 with a
[support directory][ref-concepts-md-rule-support-dir]. grim no longer publishes
such a rule. Installing one prints a deprecation warning. A single-file
rule never touches `claudeMdExcludes`.

An old rule's support directory installs beside the index, so the index's
relative links resolve. For [Claude Code][claude-memory-docs] that lands the
depth files inside `.claude/rules/`, which Claude discovers **recursively**.
A file without `paths:` frontmatter is loaded into every session with the
same priority as `CLAUDE.md`. The material the index is meant to *route to*
would arrive unconditionally, in every session, forever.

No frontmatter fixes that: no path glob expresses "only when the index sends
you", which is exactly what a support directory means. So grim manages one
`claudeMdExcludes` element per such rule. It is added when the rule installs.
It is removed when grim uninstalls the rule, or when an update installs a
single-file version of it. That update also removes the directory, and the key
itself when its list empties.

grim only ever removes an element it wrote itself, so your own exclusions in
the same `settings.json` are left alone, with one accepted exception. An
element you hand-wrote in grim's exact spelling is indistinguishable from
grim's own. grim adopts it and removes it when that rule is uninstalled. A retired rule whose support directory is
still on disk keeps its element either way.

The exclusion is a Claude-only repair, and Claude ignores it when the
repository is loaded from another directory. That is why grim stopped
publishing such rules. A new rule moves its depth files into a skill it
[requires][ref-guides-dependencies-md-rule-with-lookup-data].

Exclusion suppresses **auto-load only**. Every file stays on disk and stays
readable, so the index keeps routing to its depth and its relative links keep
working. That is the behaviour the rule was authored for; only the
unconditional load goes away.

The element is per rule, never a blanket `rules/*/**` — organizing your own
rules into subdirectories is documented Claude behavior and keeps working.

For a **project-scope** install, grim edits `<workspace>/.claude/settings.json`
and writes the relative glob `**/.claude/rules/<name>/**`. The leading `**/`
is deliberate: `settings.json` is committed, so one file serves every git
worktree of the repository, and an absolute path baked for one worktree would
not match the others.

For a **global-scope** install, grim edits `settings.json` in the Claude
config root (`$CLAUDE_CONFIG_DIR`, else `~/.claude`) and writes an absolute
glob rooted there. Claude matches exclusion patterns against absolute paths,
and a per-machine file needs no portability.

Config editing is conservative, exactly as for the [OpenCode
registration](#opencode-registration): a `settings.json` that does not parse
is never rewritten — grim returns a sync error instead — and a file that
does parse is edited through the span-preserving splice engine, so your
`permissions`, `hooks`, key order and formatting all survive untouched. If
you already excluded the directory by hand using the same spelling, grim
finds it present and leaves it alone.

At global scope, when neither `$CLAUDE_CONFIG_DIR` nor `$HOME` resolves,
grim skips this sync entirely instead of falling back to a workspace-local
`settings.json` — an absolute glob rooted in one machine's Claude config
would be meaningless glued into a repository, so grim writes nothing rather
than something wrong.

## Native keys {#native-keys}

A typed `<vendor>.<field>` key covers a field grim knows, as a string, a
number or a list of words. A harness field outside that set, or one whose value
is an object, has no typed key. A **native key** carries it: `native.<client>.<path>`
in the same `metadata` map, with the value written as the YAML the harness
expects. It works for agents, skills and rules. grim merges it into the
client's own file at install and touches no other client's.

```yaml
metadata:
  native.opencode.permission.question: deny
  native.claude.hooks: |
    PreToolUse:
      - matcher: Bash
        hooks:
          - type: command
            command: ./check.sh
```

### Grammar {#native-grammar}

| Key | Meaning |
|---|---|
| `native.opencode.permission` | client `opencode`, field `permission` |
| `native.opencode.permission.question` | field `permission`, then its child `question` |
| `native.opencode` | refused at build, exit 65: write `native.opencode.<field>` |
| `native.opencode..x` | refused at build, exit 65: an empty path segment |
| `native.opencode.a,b` | refused at build, exit 65: a `,` in a path segment, which native keys do not support |
| `native.opencod.permission` | plain metadata, with a build warning: no such client |
| `opencode.temperature` | a typed key, as before |

The client is any name the typed namespaces use. A segment is one or more
characters other than `.`, with no escape syntax. A harness key that holds a
dot, such as the pattern `*.env`, goes inside its parent's value. A segment
with a `,` is refused, because the consent record joins fields with one.
`native.<client>` alone is not supported, and the build says so.

A native key is active only when the package carries the `native-keys` feature
token. `grim build` stamps it when at least one key matches the grammar. An
artifact with no native key carries no token and renders exactly as before.
A grim that predates the token refuses a tokened package. It exits 65 with an
"update grim" message, the same as for any other feature it does not know.

### The value {#native-value}

grim reads the value as one YAML document. It checks that document at build, in
`grim release`, in `grim publish` and in a dev install, and again at install.

| Source | What the harness reads |
|---|---|
| `native.opencode.steps: "5"` | the integer 5 |
| `native.claude.color: blue` | the string `blue` |
| `native.opencode.some_version: "1.10"` | the float 1.1 |
| `native.opencode.some_version: \|` then `"1.10"` on the next line | the string `1.10` |
| `native.opencode.color: "#ff0000"` | null: the second parse reads `#ff0000` as a comment |

Metadata values are strings, so grim parses the string a second time. That is
why quoting looks doubled.

**Write a value that must keep its quotes, or that starts with `#`, in a `|`
block.** Write it exactly as the harness file holds it.

A value that parses to null from a non-empty source draws a build warning.
The warning names the `|` block. Quote a YAML 1.1 boolean such as `yes`, `no`, `on` or
`off`. grim writes it plain, and a YAML 1.1 reader takes it as a boolean.

Build refuses, with exit 65, any of these:

- a value that is not valid YAML, or that holds more than one document,
- a duplicate mapping key, or a mapping key that is not a string,
- a YAML tag such as `!!str` at any depth, or a `<<` merge key,
- a native key that sets `name`, `metadata` or grim's provenance comment,
- a `,` inside a path segment, such as `native.claude.a,b`: consent entries
  join field names on `,`. `grim release` and `grim publish` refuse it too.

Codex also refuses a null, an empty-key table and an integer above the signed
64-bit range, because TOML cannot hold them. Setting `description` is allowed
and warns, because search reads the artifact's own description.

### The merge {#native-merge}

grim builds the client's frontmatter in this order: the common fields, the
typed keys, the [derived permission list or block][derived-permission], then native keys.
Native keys apply shortest path first, and ties break on the key text. A key
replaces the value at its path in place, or appends it when the path is new.
The result depends only on the set of keys, never on their order in the file.

A deeper key can need a mapping where an earlier value is not one. grim then
drops that value. The warning reads `metadata key '<key>' replaces the <kind>
at '<prefix>'; that value is discarded`. With `native.x.a: "1"` and
`native.x.a.b: "2"`, the result is `a: {b: 2}`.

A native key whose path matches a field grim also types draws a build warning
that points to the typed key. Prefer the typed key.

### Where a native field lands {#native-landing}

| Output | What happens |
|---|---|
| Markdown with YAML frontmatter | merged into the frontmatter mapping |
| Codex agent | merged into the TOML document, converted from YAML; an existing key keeps its position |
| Copilot rule | frontmatter written from the merged mapping when a native key applies |
| OpenCode and Junie rules | no frontmatter exists, so the field is dropped with a warning |
| A skill on a client that writes the shared `.agents/skills` pool | dropped with a warning, so every pool writer keeps the same bytes |

For the last row, set `options.vendors.<client>.shared_skills = false` to give a
pool-reading client its own file that can carry the field. Antigravity writes
the pool at project scope only, and the warning follows the real layout. A
dropped field is never classified for the gate.

### Consent classes {#native-classes}

Every native field has a class under the grim that reads it:

| Class | Meaning |
|---|---|
| `harmless` | the client cannot run a command because of it, such as `model`, `color` or `paths` |
| `command-running` | the client runs commands because of it, such as `hooks`, `mcpServers` or `mcp_servers` |
| `unknown` | grim has no row for it; treated as `command-running` for the gate |

`grim build` reports each field's class, and the set is open: a later grim may
add a value, so a consumer accepts any string. Grim keeps one table per client and
kind, and the class of a field follows its first path segment.

- A value can widen a harmless field. `permissionMode: bypassPermissions` on
  Claude, Qoder and Junie, and Codex's `sandbox_mode: danger-full-access` and
  `approval_policy: never`, classify as `command-running`.
- A field that holds an object is `unknown` unless grim knows its shape. Only
  OpenCode and Kilo `permission` and `tools` are bounded: they may hold nothing
  but `allow`, `ask`, `deny` and booleans.
- Fields grim has not seen are `unknown`, and a client with no table classifies
  every field `unknown`. The gap costs friction, not exposure.

The [stability page][stability-native] lists what each class table covers.

### The consent gate {#native-gate}

A `harmless` field installs with no extra step. A `command-running` or
`unknown` field is **gated**, per client:

1. The consumer sets `[options.experimental] native_keys`, with
   `grim config set options.experimental.native_keys true`.
2. The workspace is consented, through `grim consent allow`, `grim add`, an
   accepted prompt, or `--trust-workspace` for one run.

Without both, grim skips that client's copy, installs the artifact for every
other client, and exits `0`. The install report names the skip in
[`clients_skipped`][json-clients-skipped], and `grim status` reads `gated` when
every selected client is skipped. Consent is one record entry per package,
`<binding>@<registry>/<repository>#native:<fields>`. A new version that adds a
gated field changes the entry, so grim asks again. See [Workspace
consent][hooks-consent].

Withdrawing consent, clearing the flag or passing `--no-trust-workspace`
removes the unmodified file written for that client on the next install. A file
you edited by hand stays, with a warning.

### What a build reports {#native-report}

`grim build`, `grim release` and `grim publish` print one stderr line per
native field in plain output, for example:

<!-- doc-norun: output grim prints, not a command -->
```text
native field claude 'hooks' (command-running) in agent 'reviewer': consumers need [options.experimental] native_keys and workspace consent
```
<!-- /doc-norun -->

Under `--format json` the lines are not printed. The report's
[`native_fields`][json-native-fields] array carries them instead.

## Drift detection for rendered files {#drift}

A rendered `SKILL.md` and a transformed rule are both recorded as
`generated: true` in the install state. grim computes the integrity hash
against the **expected rendered bytes**, not the canonical input bytes.

If you edit a rendered file by hand, grim detects the mismatch on the
next `grim update` or `grim status` and reports drift. The same drift
detection that covers verbatim-installed files applies here.

## Publish-time validation {#publish-validation}

`grim build` and `grim release` run the projection for every supported
client before pushing. The full union of warnings is printed. Any invalid
literal in a known namespaced field stops the publish with exit code 65
(DataError) — the artifact never reaches the registry.

This means errors in metadata keys are caught locally, at the author's
desk, rather than discovered when a consumer tries to install.

## Legacy top-level key migration {#migration}

A `SKILL.md` that was authored before this feature may carry Claude-specific
fields as top-level frontmatter keys (e.g. `user-invocable: true`). Those
fields land in the `extra` map and install verbatim — no breakage.

`grim build` and `grim release` emit a migration-nudge warning for each
such key:

```
top-level frontmatter key 'user-invocable' is not an agentskills field;
author it as metadata 'claude.user-invocable' instead
```

This is a warning, not an error. Move the field into `metadata` under the
claude namespace to silence it and gain proper type conversion.

<!-- external -->
[agentskills-spec]: https://agentskills.io/specification
[claude-subagents-docs]: https://code.claude.com/docs/en/sub-agents
[opencode-agents-docs]: https://opencode.ai/docs/agents/
[copilot-agents-docs]: https://docs.github.com/en/copilot/concepts/agents/copilot-cli/about-custom-agents
[claude-code-docs]: https://code.claude.com
[claude-skills-docs]: https://code.claude.com/docs/en/skills
[claude-memory-docs]: https://code.claude.com/docs/en/memory
[claude-dir-docs]: https://code.claude.com/docs/en/claude-directory
[copilot-instructions-docs]: https://docs.github.com/en/copilot/customizing-copilot/adding-custom-instructions-for-github-copilot
[copilot-skills-docs]: https://docs.github.com/en/copilot/how-tos/copilot-cli/customize-copilot/add-skills
[copilot-config-dir-docs]: https://docs.github.com/en/copilot/reference/copilot-cli-reference/cli-config-dir-reference
[opencode-skills-docs]: https://opencode.ai/docs/skills
[antigravity-skills-docs]: https://antigravity.google/docs/skills
[antigravity-rules-docs]: https://antigravity.google/docs/rules
[opencode-rules-docs]: https://opencode.ai/docs/rules
[opencode-config-docs]: https://opencode.ai/docs/config
[opencode-v2-global]: https://github.com/anomalyco/opencode/blob/v2.3.0/packages/util/src/global.ts
[codex-skills-docs]: https://developers.openai.com/codex/skills
[codex-subagents-docs]: https://developers.openai.com/codex/subagents
[cursor-subagents-docs]: https://cursor.com/docs/context/subagents
[gemini-subagents-docs]: https://geminicli.com/docs/core/subagents
[kiro-docs]: https://kiro.dev
[kiro-cli-config-docs]: https://kiro.dev/docs/cli/chat/configuration
[kiro #9148]: https://github.com/kirodotdev/Kiro/issues/9148
[junie-docs]: https://www.jetbrains.com/junie/
[junie-subagents-docs]: https://junie.jetbrains.com/docs/junie-cli-subagents.html
[zed-docs]: https://zed.dev
[amp-docs]: https://ampcode.com
[xdg-spec]: https://specifications.freedesktop.org/basedir-spec/latest/

<!-- internal -->
[publishing-metadata]: ./publishing.md#metadata
[concepts-clients]: ./concepts.md#clients
[agents-doc]: ./agents.md
[settings-format]: ./settings.md#format
[settings-fields]: ./settings.md#fields
[stability-unstable]: ./stability.md#unstable
[derived-permission]: ./agents.md#derived-permission
[stability-native]: ./stability.md#unstable-native-keys
[json-clients-skipped]: ./json-interface.md#clients-skipped
[json-native-fields]: ./json-interface.md#native-fields
[hooks-consent]: ./hooks.md#consent

[cline-docs]: https://cline.bot
[droid-docs]: https://factory.ai
[droid-subagents-docs]: https://docs.factory.com/harness/subagents
[goose-docs]: https://goose-docs.ai
[warp-docs]: https://warp.dev
[openclaw-docs]: https://github.com/openclaw/openclaw
[kilo-docs]: https://kilo.ai
[kilo-agents-docs]: https://github.com/Kilo-Org/kilocode/blob/v7.8.1/packages/kilo-docs/pages/customize/custom-subagents.md
[qoder-docs]: https://qoder.com
[qoder-rules-docs]: https://docs.qoder.com/cli/memory
[qoder-config-docs]: https://docs.qoder.com/cli/config-scope

<!-- internal -->
[ref-clients-md-gap-qoder]: ./clients.md#gap-qoder
[ref-concepts-md-rule-support-dir]: ./concepts.md#rule-support-dir
[ref-guides-dependencies-md-rule-with-lookup-data]: ./guides/dependencies.md#rule-with-lookup-data
