# Research: Vendor-specific configuration in vendor-neutral formats, and how each design has fared

## Metadata

**Date:** 2026-12-09
**Domain:** packaging
**Triggered by:** Shape of a general escape hatch for vendor-specific fields in canonical skill, rule and subagent files. Options (none preferred): typed known keys only; untyped pass-through block per vendor; companion native file; agnostic field rendered per vendor with a vendor override.
**Expires:** 2027-03-09 (re-verify in 3 months: Agent Skills spec, APM spec (draft 0.3), Claude Code and OpenCode 2.x all change monthly)

## Direct Answer

No recommendation, by request. Evidence per option is under "Evidence by option". Facts that shape every option:

1. Every comparable that carries vendor fields uses one of three shapes: a per-vendor section keyed by vendor name (rulesync, supagents, Ruler's `targets.opencode`, devcontainer `customizations.<tool>`, Terraform `provider_meta`, pyproject `[tool.<name>]`); a prefixed key (OpenAPI/Compose/APM `x-`, MCP `_meta` reverse-DNS prefix, ClawHub `metadata.openclaw`, OpenCode `metadata.opencode/autoinvoke`); or no escape hatch plus drop-with-warning (ai-rulez, `aam convert`, Ruler's unknown keys). No tool found uses a companion native file as its primary design.
2. Pass-through blocks are validated nowhere at the neutral layer in the tools read; the target decides. The only validated pass-through found is Terraform `provider_meta`, where the vendor declares a schema.
3. The one neutral-spec field that touches tool permissions, Agent Skills `allowed-tools`, is marked experimental, and its meaning diverged across implementations (restrict versus pre-approve). No standard or draft from a vendor or foundation defines a cross-harness allow/ask/deny with patterns (see "Permissions standards").
4. Strict versus lenient receivers differ per surface of the same vendor: Claude Code ignores an unknown skill or subagent key silently, claude.ai upload and the Skills API reject it. A tool that emits extra keys is safe in one place and breaks in another.

## Technology Landscape

### AI-config tools: per-tool answers

Columns: (1) authoring, (2) validated or blind, (3) precedence common vs vendor, (4) unknown field, (5) user-reported problems.

| Tool | (1) Authoring | (2) Validation | (3) Precedence | (4) Unknown field | (5) Reported problems |
|---|---|---|---|---|---|
| rulesync (dyoshikawa) | Per-tool section named for the target (`cursor:`, `copilot:`, `cline:`, `kiro:`, `claudecode:`, `opencode:`, `opencodev1:`) in rule, command, subagent and skill frontmatter; `targets` selects tools; tool-native hook keys pass through verbatim in `<tool>.hooks`. | Rules: schema-checked top level. Subagents: `z.looseObject()` keeps unknown keys under the tool section (DeepWiki, third-party; sibling artifact read the OpenCode code). Hooks: unknown top-level event names rejected at parse time; tool-specific blocks accept native keys verbatim. | Mixed, per key: canonical `paths`, `alwaysApply`, `description` "always win over same-named keys" in `cline:` (ignored with warning); `copilot` `description`/`applyTo` overwritten by canonical; Trae `alwaysApply` overrides derived value; explicit Cursor `globs: []` overrides canonical and is "one-way and silent"; omitting the key means "no Cursor-specific opinion". | Inside a tool section: kept. Copilot: "Any other frontmatter key found in a hand-written `*.instructions.md` is imported into this section and written back out." Top-level unknown keys: not stated in the part read. | None found in issue tracker (no searchable issue; gap, not clearance). Docs themselves call the empty-Cursor-globs override silent. `opencodev1` is excluded from `targets: ["*"]`: the dual-dialect cost surfaces as a second section name. |
| Ruler (intellectronica) | `ruler.toml` `[agents.X]` for output paths and enable; subagents (experimental, off by default) in `.ruler/agents/`; OpenCode overrides under `targets.opencode`; per-agent MCP `[agents.<a>.mcp_servers.<n>]` carries vendor fields (Cursor `auth`, Claude `oauth`). | Config file validated; subagent frontmatter not validated for unknown keys. | Per-agent MCP server overrides global server of the same name. "Target overrides are consumed only by OpenCode and are not emitted to Claude, Cursor, Codex, or Copilot." | Subagents: "Unknown frontmatter keys are dropped (not errored)." Silent for Copilot unmapped tools unless `--verbose`; OpenCode unmapped tools omitted with a warning. | No issue found. |
| ai-rulez (Goldziher) | No pass-through. One source tree, a preset per harness; "Frontmatter tool names are translated to each harness's own names"; bare Claude model aliases dropped where the harness has no such model. | `validate` lints content, links, security with stable `AR` codes; schema command exists (content not read). | n/a (no vendor field). | Not addressed for fields. Per harness: "ai-rulez does not approximate a format the harness does not document"; unsupported kinds skipped and named in one warning. Merged settings files: "ai-rulez owns only the keys, array elements and map members it writes". | None found. |
| supagents (PyPI, fmind) | Per-target block keyed by uppercase target (`CLAUDE:`, `CODEX:`) in one source file; shared fields top level. "Only declared target blocks produce outputs." | `build --strict` fails on warnings; `check --strict` fails on drift. No translation: "does not translate tool names, permissions, or model IDs", so each block must already use the vendor's names. | Target block overrides shared values (`merges shared metadata with each target's overrides`). | Not stated on the page. | None found. |
| `aam convert` (agent-package-manager) | Converts files between native formats; no neutral source. | Warns. | n/a | Lists drops: Cursor subagent to Claude drops `readonly`, `is_background`, `model`; Copilot `.agent.md` to Cursor/Claude drops `tools`, `handoffs`, `model`; Cursor `alwaysApply` dropped. Warnings do not change exit code 0. Pass-through of unknown fields "undocumented". | None found. |
| Microsoft APM | `apm.yml` manifest has `x-` extensions (kept, not validated, recorded in `apm.lock.yaml` under `extensions`); `targets` selects harnesses; skills copied "byte-for-byte". MCP "passthrough keys are written uniformly into the generated config for" all installed harnesses; "Per-harness scoping is tracked as a future enhancement." OpenCode MCP `enabled` is OpenCode-only. Agent frontmatter rule found: OpenCode agent without `mode:` gets `mode: all`; "an authored `mode:` and APM-package agents are copied as written." | Unknown top-level non-`x-` keys: warned and ignored; "Unknown object-form fields are rejected"; unknown marketplace-entry keys rejected; unknown `targets` values are a parse error. Spec 0.3 working draft, 2026-05-20. | Not stated for agents. | Top-level unknown keys "MUST be preserved by writers" and a warning names each. Primitive-frontmatter unknown-key rule: not found. | None found; the MCP uniform-passthrough with per-harness scoping deferred is an acknowledged gap in the spec itself. |
| Vercel `skills` / skills.sh | Installs SKILL.md folders into per-agent directories; `--agent` flag. README documents no vendor-field mechanism. | Not documented in README. | n/a | Not addressed in README (docs/creating-skills.md and docs/agents.md not read). | None found. |
| openskills | Installs SKILL.md in Anthropic's format; `--universal` writes `.agent/skills/`; `sync` writes AGENTS.md. | Not found. | n/a | Not found. | Search returned only mirrors/forks; unverified. |
| Tessl | `tile.json` with `docs`, `steering` (rules), `skills`; moving to `.tessl-plugin/plugin.json`, which takes precedence for name, version, description when both exist. | Validation rules require at least one content key. | Plugin manifest wins over tile.json for three fields. | Not found. | None found; Cursor/Claude rendering not documented in the pages read. |
| ClawHub / OpenClaw | Vendor requirements in `metadata.openclaw` (aliases `metadata.clawdbot`, `metadata.clawdis`; top-level `clawdis` also works); YAML. | Security scan flags undeclared env vars used by code as a "metadata mismatch"; field validation of unknown keys not stated. | n/a | Not stated. | Three accepted namespace spellings; docs-site copies inconsistent between YAML and inline JSON (search summary). |
| skillctl | Name collides with at least four unrelated projects (PyPI, npm `@harness.farm/skillctl`, Rust crate, redhat-et/skillimage). The OCI/Sigstore one was not identified. | - | - | - | Dead end, see Negatives. |
| Claude Code plugins and marketplaces | `plugin.json`; `metadata` is a "free-form object for your own data... Claude Code doesn't read it". Plugin subagents ignore `hooks`, `mcpServers`, `permissionMode` "for security reasons"; ship those in `hooks/hooks.json` and `.mcp.json`. | `claude plugin validate`; `--strict` turns warnings into failures. | Marketplace entry `defaultEnabled` and display fields override the manifest; manifest `version` overrides the entry. | Top-level unknown key in `plugin.json` is "stripped and the plugin loads" (warning in validate); unknown key inside `userConfig`, `channels`, `lspServers`, `monitors` is an error. `engines` added in v2.1.323; older versions "reject the manifest with an `Unrecognized key` error". Skill and subagent frontmatter: "Claude Code ignores a field it doesn't recognize without reporting an error", debug log search for `does not recognize or apply` (v2.1.296+). | Silent-ignore of a misspelled agent key: claudeissues.com #93109 (search title only, page unreachable). A new manifest key breaks older versions (the `engines` note). |
| OpenCode import | Reads `.claude/skills` and `~/.claude/skills`; `.claude` listed first in precedence, later sources override. Skills: `metadata.opencode/autoinvoke` (a vendor key inside the spec's `metadata` map) and Claude's `disable-model-invocation`; if both set, `opencode/autoinvoke` wins. Unknown skill keys: page silent; V2 "accepts portability fields such as `license` and `compatibility` but does not interpret them". No documented read of `.claude/agents`. | - | `opencode/autoinvoke` beats `disable-model-invocation`. | See sibling artifact for agent files (Claude `tools` string rejected by V1 schema). | See sibling artifact: caveman #386, eser/stack #129. |
| Cursor import | Loads `.claude/agents`, `.claude/skills`, `.codex/skills`, `CLAUDE.md`, `.claude/commands`, hooks from `.claude/settings*.json`; flag `requiresThirdParty` true for those paths. | - | - | Docs on unknown frontmatter: not found. | Cursor forum, 2026-07-24: no opt-out in `cursor-agent`; "Subagent definitions written for Claude Code reference tools and models that do not exist in Cursor"; duplicate rules via `AGENTS.md` plus `CLAUDE.md` symlink; hooks from another tool's config run without opt-in. Staff confirmed the gap 2026-07-29, no timeline. |
| Qwen Code | Docs page on "Declarative Agent Definitions - Port from Claude Code 2.1.168" appeared in search; fetch returned 404. | - | - | - | Unverified lead. |

### Agent Skills specification (agentskills.io/specification, fetched 2026-12-09, no version shown)

Quoted:

- Frontmatter table: `name`, `description`, `license`, `compatibility` (max 500 chars), `metadata`, `allowed-tools`.
- `metadata`: "Arbitrary key-value mapping for additional metadata (a map from string keys to string values)." Then: "Clients can use this to store additional properties not defined by the Agent Skills spec" and "We recommend making your key names reasonably unique to avoid accidental conflicts".
- `allowed-tools`: "Space-separated string of pre-approved tools the skill may use. (Experimental)". Detail: "A space-separated string of tools that are pre-approved to run" and "Experimental. Support for this field may vary between agent implementations". Example `allowed-tools: Bash(git:*) Bash(jq:*) Read`.
- Unknown top-level keys: the spec text says nothing. The reference validator does: `skills-ref` `validator.py` has `ALLOWED_FIELDS = name, description, license, allowed-tools, metadata, compatibility` and reports "Unexpected fields in frontmatter: ... Only [...] are allowed." (fetched from raw GitHub, 2026-12-09). Its `parser.py` silently drops unknown keys when reading properties and coerces `metadata` values with `str()`.
- Tool permissions: nothing beyond `allowed-tools`. No allow/ask/deny, no deny list.

Claude Code docs on the same fields (code.claude.com/docs/en/skills, fetched 2026-12-09):

- "Claude Code skills follow the Agent Skills open standard... Claude Code extends the standard with additional features". Claude-only fields include `when_to_use`, `argument-hint`, `arguments`, `disable-model-invocation`, `user-invocable`, `disallowed-tools`, `model`, `effort`, `context`, `agent`, `hooks`, `paths`, `shell`.
- `metadata`: "Free-form YAML map for your own key-value data... Claude Code doesn't act on its contents." `license`, `compatibility`: "accepts it but doesn't act on it".
- Unknown field: "Claude Code ignores a field it doesn't recognize without reporting an error."
- Spec-only paths: "claude.ai uploads, the Skills API, and `package_skill.py`" accept `name`, `description`, `license`, `compatibility`, `metadata`, `allowed-tools`; an extra key is a hard error: `Unexpected key(s) in SKILL.md frontmatter: argument-hint. Allowed properties are: allowed-tools, compatibility, description, license, metadata, name`.
- `allowed-tools` accepts "a space- or comma-separated string, or a YAML list" (wider than the spec's string). Semantics now documented as pre-approve, not restrict: "Claude can still call tools that aren't listed, under your permission settings". Restriction is a separate Claude field, `disallowed-tools`.

Divergence history for `allowed-tools`: [claude-code#34419](https://github.com/anthropics/claude-code/issues/34419) (opened 2026-03-14, closed as not planned by stale bot 2026-05-01) reports that `allowed-tools` "only restricts... does not auto-approve"; other search-listed reports claim it restricts nothing (claudeissues.com #89195, #18737; titles only, pages unreachable). Current docs say pre-approve. So within 9 months the same field was described three ways, in one vendor's docs and tracker.

Third-party validators exist for the gap: oxlint-plugin-agent-skills rule `no-unknown-frontmatter-fields` "Rejects `SKILL.md` frontmatter fields outside the Agent Skills specification" plus a list of Claude extensions, with `additionalFields` to extend (README fetched 2026-12-09).

### Structural prior art outside AI config

| System | (1) Authoring | (2) Validated? | (3) Precedence | (4) Unknown field | How the neutral core was protected / erosion |
|---|---|---|---|---|---|
| OpenAPI `x-` (v3.1.1, 2024-10-24, over 18 months old) | "always prefixed by `x-`"; "The value can be any valid JSON value". | No; "Support for any one extension is OPTIONAL, and support for one extension does not imply support for others." | n/a | Ignored by tools lacking support. | `x-oai-` and `x-oas-` "reserved for uses defined by the OpenAPI Initiative": a reserved lane so promoted extensions get a first-party name. |
| Docker Compose `x-` | "Use the prefix `x-` as a top-level element"; also "within any structure in a Compose file where user-defined keys are not expected". | No. | n/a | "Compose ignores any fields that start with `x-`"; it is the only case where Compose silently ignores unrecognized fields (everything else errors). Doc says Compose uses them for experimental features "similar to how browsers support custom CSS features" and names `docker` and `kubernetes` as known vendor prefixes, not reserved. | Strictness everywhere else keeps the typed core from eroding: typos error, extensions are a marked lane. |
| Kubernetes Ingress annotations to Gateway API | Controller-specific `key: value` string annotations (e.g. `nginx.ingress.kubernetes.io/*`). | No schema; strings. | n/a | Other controllers ignore. | Erosion case. Gateway API guide: "switching between Ingress controllers becomes difficult or even impossible"; "annotations are key-value strings"; "the Ingress API can become awkward to use"; the answer was typed first-class fields (`HTTPRoute`) plus "consult the Gateway implementation documentation to see which extension point to use" (policy attachment / extension refs). Ingress NGINX retirement announced 2025-11-11, best-effort to March 2026 (kubernetes.io blog); Google Open Source Blog 2026-02 says most `nginx.ingress.kubernetes.io` annotations will not work on new controllers; Giant Swarm (2022-09-14) counts over 100 NGINX annotations. Ingress itself frozen, not removed. |
| devcontainer.json `customizations.<tool>` | "Visual Studio Code specific properties go under `vscode` inside `customizations`"; Codespaces under `codespaces`. | Per tool. | Merged via image labels for 🏷️ properties (general rule; `customizations` merge not stated explicitly). | The page "does not say" how unknown entries are treated. | Neutral keys stay at the top level ("most dev container properties apply to any... supporting tool"); only product-specific properties are namespaced. No `jetbrains` namespace documented on the page read. |
| Terraform `provider_meta` | Block named after the provider, nested in the module's `terraform` block. | Strict: provider "must strictly define the data it can accept" via `ProviderMeta` schema; cannot receive data until then. | Module-scoped, not shared. | Provider without schema cannot be targeted. | Experimental and "mainly intended for official modules built by the same vendor". Resource arguments themselves are typed by the provider schema (the typed-keys-only end of the spectrum); this block is the narrow exception. |
| `package.json` per-tool top-level keys | Tools read their own top-level key (`eslintConfig`, `browserslist` etc., from memory, not fetched). npm docs name only `config` and `publishConfig` as npm's own persistent/publish settings. | npm docs state nothing on unknown or custom top-level fields. | n/a | Not stated by npm docs. | Not verified from a primary source: gap. |
| pyproject `[tool.<name>]` (PEP 518, 2016, over 18 months old; packaging.python.org current) | "as long as they use a sub-table within `[tool]`"; "a project can use the subtable `tool.$NAME` if, and only if, they own the entry for `$NAME`" on PyPI. | No central validation; spec says nothing on unknown tool tables. | n/a | Spec silent; "Other tables are reserved for future use". | Erosion and repair: before Poetry 2.0 project metadata sat in `[tool.poetry]`, "unreadable by other build tools without Poetry installed" (secondary: pydevtools handbook, Poetry 2.0 announcement). PEP 621 reserved `[project]`: "no tools may add fields to this table which are not defined by this PEP or subsequent PEPs". Poetry 2.0 keeps `[tool.poetry]` for features beyond PEP 621. Namespace ownership by registry name is the collision control. |
| CSS vendor prefixes (MDN; WebKit policy post, 2016, over 18 months old) | `-webkit-`, `-moz-` prefixed properties. | No. | Cascade order. | Ignored. | Failure case. MDN: "Web developers included prefixed features on production websites, despite their experimental nature. This made it more difficult for browser vendors to ensure compatibility... Including prefixed features also harmed smaller browser vendors who ended up having to add other browsers' prefixes". Current practice: "put behind a flag". WebKit "Updating Our Prefixing Policy": ships unprefixed behind a runtime flag. Search snippet: Mozilla added non-standard `-webkit-` support; CSSWG co-chair urged authors to add other prefixes (2012). |
| Markdown frontmatter | No standard; YAML, TOML, JSON by tool. | Per tool. | n/a | Per tool; no source found on cross-tool unknown-key rule. | Search-level only: "that only tells you the standard syntax, and not the standard data it supports"; Obsidian reserves a few keys. Weak evidence, treat as gap. |
| MCP `_meta` (spec 2025-11-25) | Reserved general `_meta` property; keys "an optional prefix, and a name"; prefix is dot-separated labels plus `/`, reverse DNS recommended (`com.example/`); prefixes whose second label is `modelcontextprotocol` or `mcp` reserved. | No schema for third-party keys. | n/a | Spec requires that implementations "MUST NOT make assumptions about values at these keys" (reserved ones); nothing on dropping third-party keys. | Reserved-prefix lane for core, reverse-DNS namespace for everyone else. MCP tool `annotations` are a separate typed field; "clients MUST consider tool annotations to be untrusted unless they come from trusted servers". |

## Permissions standards: is there a harness-neutral per-agent allow/ask/deny?

Finding: none found at any foundation or vendor level. Evidence:

- Agent Skills: only `allowed-tools`, "Space-separated string of pre-approved tools" and "(Experimental)". No deny, no ask, no patterns beyond the example `Bash(git:*)`, whose syntax is not specified by the spec. https://agentskills.io/specification (2026-12-09).
- AGENTS.md (stewarded "by the Agentic AI Foundation under the Linux Foundation"): "AGENTS.md is just standard Markdown"; no frontmatter, no permissions model on the page. https://agents.md (2026-12-09, no version).
- Agent Client Protocol: runtime request, not declarative policy. "The Agent MAY request permission from the user before executing a tool call by calling the session/request_permission method"; option kinds `allow_once`, `allow_always`, `reject_once`, `reject_always`; `kind` is a UI hint; "The Agent owns remembered decisions"; "Clients MAY automatically allow or reject permission requests according to the user settings." No pattern config. https://agentclientprotocol.com/protocol/tool-calls (2026-12-09).
- MCP tool annotations: hints, not policy. "clients MUST consider tool annotations to be untrusted unless they come from trusted servers." https://modelcontextprotocol.io/specification/2025-11-25/server/tools. The four hint names (`readOnlyHint` etc.) were not visible in the fetched page; not quoted.
- Draft agent-definition specs: Agent Definition Language (github.com/agent-definition-language/specification) calls itself vendor-neutral, covering "identity, permissions, lifecycle, and compliance"; latest 0.3.0, draft in `core/_next/`; "until a standards body publishes an official standard"; patent application filed 2026-02-18 by Ironstead Group, LLC (non-assertion covenant offered). Permission syntax not read (spec files not fetched). Standard Agent Specification (standardagentspec.org) v0.2.0: no allow/deny or pattern model on the page; sandbox "explicitly bridged capabilities". A NOVA-Openclaw/specs issue #1 proposes a JSON permissions block (filesystem scope, network, side-effect class); search snippet only, early draft. None has vendor adoption evidence in the pages read.
- Vendor-level: [microsoft/vscode#328237](https://github.com/microsoft/vscode/pull/328237) (opened 2026-07-30, closed unmerged 2026-08-10) tried a `skills:` agent field and closed because Claude Code's `skills:` means preload and the Copilot SDK follows that; the author planned to suggest a `permissions` field "modeled on OpenCode's permissions". Shows a field name already carrying two meanings across vendors.

## Design Patterns Worth Considering

- **Per-vendor named section**: rulesync, supagents, Ruler `targets.opencode`, devcontainer `customizations`, pyproject `[tool.x]`, Terraform `provider_meta`. Section key equals harness id. Used with an unvalidated body at the neutral layer in all AI-config cases read.
- **Prefixed key in a neutral map**: spec `metadata` with unique key names (agentskills recommendation), ClawHub `metadata.openclaw`, OpenCode `metadata.opencode/autoinvoke`, APM `x-`, MCP reverse-DNS `_meta`.
- **Reserved first-party lane**: OpenAPI `x-oai-`/`x-oas-`, MCP `modelcontextprotocol`/`mcp` prefix, PEP 621 `[project]` closed to tools. Lets a field be promoted from vendor lane to core without a collision.
- **Strict everywhere except one marked lane**: Compose.
- **Drop and warn, never pass**: ai-rulez, `aam convert`, Ruler unknown keys.
- **Import offer instead of live load**: Junie (sibling artifact).
- **Registry-owned namespace**: PyPI name ownership for `tool.$NAME`.

## Evidence by option

**A. Typed known keys only**
- For: Compose strictness, ai-rulez ("does not approximate a format the harness does not document"), Terraform provider schemas, Gateway API's move to typed fields; validated output; Claude's strict receivers (claude.ai, Skills API) reject extras, so typed emission avoids breaking them.
- Against: every upstream field waits for a release (the premise); Ingress annotations arose where typed fields lagged; `aam convert` and Ruler show drop-with-warning loses data and Ruler drops silently; Claude plugin `engines` shows even first-party schema additions break older versions.

**B. Untyped pass-through block per vendor**
- For: rulesync (loose object, tool section survives), supagents, Ruler `targets.opencode`, devcontainer, pyproject; Claude Code silently ignores unknown frontmatter, so extra keys in the Claude output are harmless; lossless for new upstream fields.
- Against: validation deferred to the target, which is lenient in one surface (Claude Code, no error) and strict in another (claude.ai, `skills-ref`, Claude plugin `userConfig`); rulesync precedence is per key and documented as "silent" in places; OpenCode V1 versus V2 dialects need `opencodev1:` (second section); ClawHub accepts three spellings of one namespace; CSS prefixes and Ingress annotations show authors rely on vendor lanes until the core cannot move; sibling artifact: superdev #379 inversion when a derived block precedes native rules.

**C. Companion native file**
- For: ai-rulez merged-settings model ("owns only the keys... it writes") shows native files can coexist; APM copies skills "byte-for-byte"; Claude plugins ship hooks and MCP in their own native files (`hooks/hooks.json`, `.mcp.json`) because plugin subagents ignore the inline fields.
- Against: no AI-config tool found uses it as the primary vendor-field carrier (not proven absent); rulesync/APM/ai-rulez keep one source tree; extra files per harness defeat single-file review; Cursor loading `.claude/*` shows companion files get read by the wrong harness (third-party import with no opt-out).

**D. Agnostic field rendered per vendor with a vendor override**
- For: rulesync `globs` canonical with optional per-tool override (omitting means "no Cursor-specific opinion"); supagents shared-plus-target merge; ai-rulez translates tool names and model aliases; Copilot ignores unrecognized tool names "which allows product-specific tools to be specified".
- Against: translation tables are private (sibling artifact: no vendor documents the mapping); `allowed-tools` shows one neutral field with three meanings in nine months; the vscode `skills:` PR was closed because the same name meant two things; supagents "does not translate tool names, permissions, or model IDs" (a tool chose not to); ai-rulez drops model aliases where the harness lacks them; `aam` drops fields with exit 0.

## Key Findings

1. Agent Skills spec names exactly one extension point, `metadata`, a string-to-string map, with a recommendation to use reasonably unique key names. https://agentskills.io/specification (2026-12-09)
2. The spec text is silent on unknown top-level keys; the reference validator `skills-ref` rejects them. https://raw.githubusercontent.com/agentskills/agentskills/main/skills-ref/src/skills_ref/validator.py (2026-12-09)
3. Claude Code ignores unknown skill and subagent keys without error, while claude.ai upload and the Skills API reject them. https://code.claude.com/docs/en/skills (2026-12-09)
4. `allowed-tools` is spec-marked Experimental, takes a space-separated string in the spec but also comma strings and YAML lists in Claude Code, and its semantics were reported as restrict-only in March 2026 and documented as pre-approve now. https://github.com/anthropics/claude-code/issues/34419
5. rulesync keeps per-tool sections and resolves conflicts per key, in both directions (canonical wins for Cline, tool section wins for Cursor `globs: []`, "one-way and silent"). https://raw.githubusercontent.com/dyoshikawa/rulesync/refs/heads/main/docs/reference/file-formats.md (2026-12-09)
6. Ruler drops unknown subagent frontmatter keys silently and consumes `targets.opencode` only for OpenCode. https://raw.githubusercontent.com/intellectronica/ruler/main/README.md (2026-12-09)
7. APM spec 0.3 draft (2026-05-20): `x-` keys preserved and not validated, unknown top-level keys warned and ignored, MCP vendor keys passed uniformly with per-harness scoping "tracked as a future enhancement". https://microsoft.github.io/apm/reference/manifest-schema/
8. OpenCode V2 already uses a vendor key inside the spec's `metadata` map (`opencode/autoinvoke`) and lets it beat `disable-model-invocation`. https://opencode.ai/docs/skills (2026-12-09)
9. Gateway API's replacement of Ingress annotations is the clearest documented erosion-then-typed-fields case, with Ingress NGINX retired from March 2026. https://gateway-api.sigs.k8s.io/guides/getting-started/migrating-from-ingress/ and https://www.kubernetes.io/blog/2025/11/11/ingress-nginx-retirement/
10. No standard or draft defines per-agent allow/ask/deny with patterns; ACP is runtime-only and MCP annotations are untrusted hints. https://agentclientprotocol.com/protocol/tool-calls and https://modelcontextprotocol.io/specification/2025-11-25/server/tools

## Recommendation

None, by request. See "Evidence by option".

## Sources

| Source | Type | Date | Relevance |
|--------|------|------|-----------|
| https://agentskills.io/specification | Spec | fetched 2026-12-09, no version | `metadata`, `allowed-tools` quotes |
| https://raw.githubusercontent.com/agentskills/agentskills/main/skills-ref/src/skills_ref/validator.py | Code | 2026-12-09 | unknown-field error |
| https://raw.githubusercontent.com/agentskills/agentskills/main/skills-ref/src/skills_ref/parser.py | Code | 2026-12-09 | silent drop, metadata coercion |
| https://code.claude.com/docs/en/skills | Docs | 2026-12-09 | frontmatter table, strict vs lenient surfaces |
| https://code.claude.com/docs/en/sub-agents | Docs | 2026-12-09 | unknown key ignored, plugin subagent ignored fields |
| https://code.claude.com/docs/en/plugins-reference | Docs | 2026-12-09 | unrecognized fields, `metadata`, `engines` |
| https://github.com/anthropics/claude-code/issues/34419 | Issue | 2026-03-14 | `allowed-tools` semantics |
| https://github.com/microsoft/vscode/pull/328237 | PR | 2026-07-30 | `skills:` name collision, permissions idea |
| https://raw.githubusercontent.com/ryoppippi/oxlint-plugin-agent-skills/HEAD/src/rules/no-unknown-frontmatter-fields/README.md | README | 2026-12-09 | third-party unknown-key lint |
| https://raw.githubusercontent.com/dyoshikawa/rulesync/refs/heads/main/docs/reference/file-formats.md | Docs | 2026-12-09 | rulesync sections, precedence (first 200k of 1.2M chars read) |
| https://deepwiki.com/dyoshikawa/rulesync/6.3-subagents-format (via search) | Third-party wiki | 2026 | `z.looseObject`, search snippet only |
| https://raw.githubusercontent.com/intellectronica/ruler/main/README.md | README | 2026-12-09 | Ruler subagents, targets.opencode |
| https://goldziher.github.io/ai-rulez/harnesses/ | Docs | 2026-12-09 | ai-rulez translate, skip |
| https://pypi.org/project/supagents/ | Docs | 2026-12-09 | per-target blocks |
| https://spazycz.github.io/agent-package-manager/cli/convert.html | Docs | 2026-12-09 | `aam convert` drops |
| https://microsoft.github.io/apm/reference/manifest-schema/ | Spec draft 0.3 | 2026-05-20 | `x-`, unknown keys, targets |
| https://microsoft.github.io/apm/reference/package-types/ | Docs | 2026-12-09 | byte-for-byte skills |
| https://microsoft.github.io/apm/reference/targets-matrix/ | Docs | 2026-12-09 | OpenCode `mode:` default |
| https://raw.githubusercontent.com/vercel-labs/skills/HEAD/README.md | README | 2026-12-09 | no vendor-field doc |
| https://docs.openclaw.ai/clawhub/skill-format.md | Docs | 2026-12-09 | `metadata.openclaw` and aliases |
| https://tessl.io/registry/tessl-labs/tile-creator/files/references/tile-json.md and https://docs.tessl.io/use/tile-to-plugin-migration | Docs | via search, 2026-12-09 | tile.json, plugin precedence |
| https://opencode.ai/docs/skills | Docs | 2026-12-09 | `opencode/autoinvoke`, `.claude/skills` |
| https://forum.cursor.com/t/no-way-to-opt-out-of-third-party-claude-code-codex-config-loading-the-flag-is-hardcoded/166558 | Forum | 2026-07-24 | Cursor third-party load |
| https://docs.github.com/en/copilot/reference/custom-agents-configuration | Docs | 2026-12-09 | unrecognized tool names ignored, `target` |
| https://geminicli.com/docs/core/subagents/ | Docs | 2026-12-09 | field list; unknown-key rule absent |
| https://agents.md | Site | 2026-12-09 | no frontmatter, no permissions |
| https://agentclientprotocol.com/protocol/tool-calls | Spec | 2026-12-09 | runtime permission requests |
| https://modelcontextprotocol.io/specification/2025-11-25/basic/index and .../server/tools | Spec | 2025-11-25 | `_meta` prefixes, untrusted annotations |
| https://github.com/agent-definition-language/specification | Draft spec | 0.3.0, 2026 | vendor-neutral permissions claim, patent filing |
| https://standardagentspec.org/ | Draft spec | 0.2.0 | no permission model on page |
| https://spec.openapis.org/oas/v3.1.1.html | Spec | 2024-10-24 (over 18 months) | `x-` rules |
| https://docs.docker.com/reference/compose-file/extension/ | Docs | undated | `x-` rules |
| https://gateway-api.sigs.k8s.io/guides/getting-started/migrating-from-ingress/ | Docs | 2026-12-09 | annotation problems |
| https://www.kubernetes.io/blog/2025/11/11/ingress-nginx-retirement/ and https://opensource.googleblog.com/2026/02/the-end-of-an-era-transitioning-away-from-ingress-nginx.html | Blog | 2025-11-11, 2026-02 | retirement, annotation non-portability (search summaries) |
| https://containers.dev/supporting | Spec site | undated | `customizations.vscode` |
| https://developer.hashicorp.com/terraform/internals/provider-meta | Docs | 2026-12-09 | schema-declared meta block |
| https://peps.python.org/pep-0518/ | PEP | 2016 (over 18 months) | `[tool]` namespace rule |
| https://packaging.python.org/en/latest/specifications/pyproject-toml/ | Spec | current | `[tool]`, reserved tables |
| https://python-poetry.org/blog/announcing-poetry-2.0.0/ | Blog | 2025 | `[tool.poetry]` to `[project]` (search summary) |
| https://developer.mozilla.org/en-US/docs/Glossary/Vendor_Prefix | Docs | 2026-12-09 | prefix failure |
| https://webkit.org/blog/6131/updating-our-prefixing-policy/ | Blog | 2016 (over 18 months) | flags replace prefixes (search summary) |
| Sibling: .agents/research/research_agent_opencode_permission_prior_art_20261209.md | Internal | 2026-12-09 | OpenCode permission formats, rulesync OpenCode code |

## Negatives and gaps

- skillctl: the name matches at least four unrelated projects; the OCI/Sigstore one named in the brief was not identified. No data.
- openskills, Vercel `skills`, Tessl, ClawHub: no vendor-field validation or unknown-key behavior found in primary docs. Vercel `docs/creating-skills.md` and `docs/agents.md` not read.
- ai-rulez: JSON schema and unknown-field handling not read; only the harnesses page.
- rulesync: only the first 200,000 of 1,218,797 characters of `file-formats.md` read; subagent and skill sections not reached; no issue-tracker evidence found by search. rulesync unknown top-level key behavior not established.
- APM: unknown keys in agent/skill frontmatter not found; primitives page is a legacy note.
- No GitHub issue with design complaints was found for rulesync, Ruler, ai-rulez or APM by search. Absence is unverified (search engine, not tracker queries; the GitHub MCP server failed to connect).
- claudeissues.com is unreachable from the fetch tool (DNS failure); issue #93109 (unrecognized agent keys silently ignored), #89195 and #18737 are known by search title only.
- Qwen Code's "Port from Claude Code 2.1.168" page returned 404.
- Markdown frontmatter and `package.json` per-tool keys: no primary source; the package.json row is from memory and marked so.
- Conflict: Claude Code docs now say `allowed-tools` pre-approves and never restricts; issue #34419 (2026-03-14) and search titles say it restricts. Not reconcilable from the pages read; versions differ.
- Conflict: skills.sh/openskills "Anthropic's exact format" claim versus Claude's own extensions: no tool found states which Claude-only keys it passes.
- ADL permission syntax unread; its claim of vendor neutrality has no adoption evidence.
- Sources over 18 months: OpenAPI 3.1.1 (2024-10-24), PEP 518 (2016), WebKit prefix post (2016), Gateway API motivation post (2021, not read). Compose and devcontainer pages undated.
- Docs fetch summaries come from a small-model pass; spot-check quotes before they gate code.

## Leads

- rulesync source (`src/features/{rules,skills,subagents}`) and its issue tracker: read the unknown-top-level-key rule and any precedence complaints directly.
- Ruler `docs` and issues on subagents: confirm unknown-key drop and whether anyone asked for a pass-through block.
- `skills-ref` and agentskills/agentskills issues: find any proposal to loosen unknown keys or to specify `allowed-tools` syntax.
- Claude Code changelog for `allowed-tools` semantics: pin the version where pre-approve became documented.
- ADL `core/_next/spec.md`: read its permission grammar and check for harness adoption.
- APM target emitters (source): see how agent frontmatter and `x-` pass through to `.claude`, `.opencode`, `.codex`.
- Gateway API policy attachment and `ExtensionRef`: the typed-escape-hatch design that replaced annotations.
- Cursor and Copilot custom-agent schemas: strictness on unknown keys when a Claude-format file is imported.

## Durable search terms

agent skills specification metadata allowed-tools; agentskills skills-ref validate unexpected fields; "Claude Code ignores a field it doesn't recognize"; claude skills frontmatter "Unexpected key(s) in SKILL.md frontmatter"; allowed-tools restrict vs pre-approve claude code issue; rulesync tool-specific section frontmatter claudecode opencode; rulesync opencodev1; ruler subagents targets.opencode unknown frontmatter dropped; ai-rulez harnesses skipped features; supagents target blocks; aam convert dropped fields; apm manifest schema x- extensions; apm targets matrix; openclaw clawhub metadata.openclaw; opencode metadata opencode/autoinvoke; cursor requiresThirdParty .claude/agents; copilot custom agents unrecognized tool names ignored; MCP _meta reverse DNS prefix; MCP tool annotations untrusted; ACP session/request_permission allow_always; agent definition language specification permissions; standard agent spec; AGENTS.md Agentic AI Foundation; OpenAPI specification extensions x-oai; compose extension x- fields; ingress annotations portability gateway API; ingress-nginx retirement March 2026; devcontainer customizations vscode namespace; terraform provider_meta; PEP 518 tool.$NAME PyPI; PEP 621 project table reserved; poetry 2.0 tool.poetry to project; webkit updating our prefixing policy; MDN vendor prefix flag.
