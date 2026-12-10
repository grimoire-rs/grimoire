# Research: Community evidence on carrying per-agent tool and permission restrictions across harnesses (pass-through vs derive)

## Metadata

**Date:** 2026-12-09
**Domain:** packaging
**Triggered by:** Decision whether a tool that distributes one subagent definition to many coding harnesses should pass a harness-native block through untouched, derive it from a common tool list, do both with the explicit block winning, or neither. Lane: community threads (issue trackers, forums, blogs). Sibling artifact `research_agent_opencode_permission_prior_art_20261209.md` holds the OpenCode format facts and is not repeated here.
**Expires:** 2027-03-09 (OpenCode 2.x ships about weekly; issue states below were read on 2026-12-09)

## Direct Answer

No recommendation, by request. The community record, read on 2026-12-09:

1. Users who restrict one OpenCode agent write V1 `permission` objects (still honoured by 2.x), V2 `permissions` lists, or the deprecated `tools` map. The recurring mistakes are mixing dialects in one file, a stray V1 key, and expecting last-match-wins ordering to behave like specificity. At least five OpenCode issues in Sep-Oct 2026 report a V2 `permissions` list silently doing nothing (see Finding 2).
2. Both major lines are in active use. npm `opencode-ai` (dist-tag `latest` = 1.19.6, published 2026-11-17) took 15.3M downloads in the 30 days to 2026-12-08; `@opencode/cli` (`latest` = 2.5.0) took 4.3M. No published V1 end date was found.
3. The cross-harness tools that emit tool/permission restrictions all report the same two failure classes: a restriction dropped without a message, or a restriction widened by translation. Two projects (agentsync, opencode-rosetta) wrote down "never widen" as a design rule; one (kfg) filed the silent drop as a bug.
4. The vendors' own pages describe a subagent `tools` list as a convenience layer for some paths (Claude Code: "The subagent can still change files through Bash") and the practitioner who found it holding is the one who removed the tools rather than telling the model not to use them.
5. Demand for a neutral permission vocabulary exists (agents.md, agentskills, ACP, ECC) but none of the threads found has been accepted into a spec; the objections raised are narrower than "no".

## Technology Landscape

Evidence is organised by the seven questions. Source dates are 2026 unless stated; nothing here is older than 18 months (oldest: agentsmd/agents.md #105, 2025-11-24, about 12.5 months). Items marked **[bot]** were written or triaged by an automated agent, so their counts say little about human demand; **[snippet]** means a search snippet only, not fetched.

### Q1. OpenCode users restricting individual agents

| What users write | Evidence |
|---|---|
| V2 list in agent frontmatter, `permissions: [{action, resource, effect}]` | Repro blocks in [opencode#50598](https://github.com/anomalyco/opencode/issues/50598) (opened 2026-09-22) and [#57819](https://github.com/anomalyco/opencode/issues/57819) (2026-10-21) |
| V1 object, `permission: {bash: {"*": deny, "git diff*": allow}}` | Converter issue [kfg#51](https://github.com/seregatte/kfg/issues/51) (2026-07-27) expects exactly this shape, "Broad deny rules must be emitted before narrow allow rules because the last matching rule wins" |
| V1 `tools: {"sqlite_*": true}` boolean map | Reported as a trigger in #50598 comment by Kirytho (2026-09-27): "`tools:` is another trigger, and it's a documented v1 key that the migration path tells people to keep" |
| Blanket deny then allows (allowlist) | opencode-rosetta design: `permission = { "*": "deny", read: allow, ... }`, "identical to native `explore`" ([willem445/opencode-rosetta#1](https://github.com/willem445/opencode-rosetta/issues/1), 2026-08-24, plan comment; **[bot]** planner output) |

Recurring mistakes, each with an issue:

- **Stray V1 key swallows the V2 list.** On 2.0.18, any unrecognised top-level key (`name:`, `tools:`, `version:`) moved the whole frontmatter, `permissions` included, into `request.body`; a read-only agent that declared `edit: deny` could write ([#57819](https://github.com/anomalyco/opencode/issues/57819), closed 2026-10-21; also [#51669](https://github.com/anomalyco/opencode/pull/51669) "v2 `permissions:` silently discarded when frontmatter has a stray v1 key", 2026-09-27). Maintainer answer in #50598 (rekram1-node, 2026-10-22): fixed by [#58218](https://github.com/anomalyco/opencode/pull/58218); "Agent files will be read as one format"; a file with any V2 field ignores V1 fields "with a warning in the log".
- **V2 list parsed but never applied** on 2.0.12 ([#50598](https://github.com/anomalyco/opencode/issues/50598), open 2026-09-22 to closed 2026-10-22, about 30 days). A user in that thread: "I had to revert my migration to the V1 format" (martin-braun, 2026-09-23). Sibling case: agent-level skill allows lost to a global deny ([#50149](https://github.com/anomalyco/opencode/issues/50149), 2026-09-20 to 2026-10-29).
- **Session-level allow appended after agent deny.** A frontmatter `browser` deny held in `opencode debug agents` but a session `allow` was appended after it and won ([#54044](https://github.com/anomalyco/opencode/issues/54044), open since 2026-10-09, confirmations through 2026-11-19 on 2.0.22, 2.0.27, 2.3.0 and 2.3.2).
- **Derived `tools` map defeated user rules** (superdev #379/#419, see sibling artifact; not repeated).
- **Wrong key name silently ignored.** rulesync emitted an `agent` permission key OpenCode does not have; the right key is `task`, "so the rule is silently ignored" ([dyoshikawa/rulesync#2230](https://github.com/dyoshikawa/rulesync/issues/2230), 2026-07-14, **[bot]**).

Which binary users run (adoption signal, all read 2026-12-09):

| Signal | V1 (1.x) | V2 (2.x) | Caveat |
|---|---|---|---|
| npm package, last 30 days to 2026-12-08 | `opencode-ai` 15,344,089 | `@opencode/cli` 4,337,470 | npm counts include CI and mirrors |
| npm package, last 7 days | 3,287,124 | 1,139,846 | same |
| npm `latest` dist-tag | 1.19.6 (2026-11-17) | 2.5.0 | `opencode-ai@latest` still resolves to 1.x, so a default `npm i opencode-ai` yields V1 |
| GitHub release assets | v1.19.5 (2026-10-28) 6.74M; v1.19.6 (2026-11-17) 3.87M | v2.4.5 (2026-12-04) 135k; v2.3.2 250k; v2.5.0 (2026-12-09) 31k | different channel from npm; no 1.x tag after v1.19.6 in the latest 100 releases |
| User pins | "stay on V1 on purpose" ([CtrlCarlitos/dotfiles#395](https://github.com/CtrlCarlitos/dotfiles/issues/395), 2026-10-12; later per-machine "Model A": `opencode_major`, default 1) | Installer replaces V1 in place; V2 installer adds an `opencode2` wrapper | V2 install script URL differs from V1's |
| Distro | brew `anomalyco/tap/opencode-v2`; AUR `opencode-beta`; winget/choco/scoop had no V2 package as of 2026-10-12 | same | read from dotfiles#395, 2026-10-12; may have changed |

The npm and GitHub numbers sources: `https://api.npmjs.org/downloads/point/last-month/opencode-ai`, `https://api.npmjs.org/downloads/point/last-month/@opencode/cli`, `https://registry.npmjs.org/opencode-ai`, `https://api.github.com/repos/anomalyco/opencode/releases`. Ratio on npm is roughly 3.5 to 1 for V1 over V2 on the 30-day window; the GitHub asset counts mean nothing as a ratio because they cover different release cadences.

### Q2. The V1-to-V2 migration as users lived it

- **Official stance.** [migrate-v1](https://opencode.ai/docs/migrate-v1.md) (read 2026-12-09): "Existing supported server config fields, agent definitions, command definitions, skills, and other files in `.opencode/` should continue to work without changes"; "The V1 config format remains supported"; V1 agent frontmatter "is deprecated but still translated automatically". No sunset date or support window appears on the page (grep for sunset, end of life, maintenance found none).
- **V1 cannot read V2.** "The compatibility is asymmetric: V2 reads the V1 format, V1 cannot read the native V2 format", so a shared checked-in `.opencode/` is pinned to V1 while anyone on the team uses V1 ([opencode#46757](https://github.com/anomalyco/opencode/issues/46757), 2026-09-02, open; requests separate config roots and strict validation).
- **Silently dead.** A guardrail kit verified against 1.18.35: on 2.0.26 "the `permission` block is ignored (no hard denies enforced)... Nothing errors at apply time" ([Be1l-ai/agent-setup#5](https://github.com/Be1l-ai/agent-setup/issues/5), 2026-10-11, open). The reporter's root cause list is plugin API, `plugin` to `plugins`, `permission` to `permissions`, `bash` to `shell`. Note this is a file-level top-level config report; the agent-frontmatter V1 `permission` block was still applied in the #54044 reproduction on 2.0.22, so the two reports disagree on whether V1 permission blocks survive. Not reconciled.
- **Fields silently ignored, by design.** Mixed files drop V1 keys with a log-only warning (maintainer, #50598). A third-party guide lists "mixing V1 and V2" as a cause of rules not taking effect ([codepick, 2026-11-18](https://codepick.dev/en/guides/opencode-2-permission-rules/); author did not run OpenCode, per the sibling artifact).
- **Blog accounts.** Stephan Miller: conversion worked on first try for a small global config but "nearly every config key got renamed" ([post](https://www.stephanmiller.com/opencode-2-renamed-almost-every-key-in-my-config-heres-what-changed-from-version-1/), 2026). DEV post "I migrated my Claude Code workflow to OpenCode, here's what broke" ([buildloops](https://dev.to/buildloops/i-migrated-my-claude-code-workflow-to-opencode-heres-what-broke-5ajc)) **[snippet]**. A Hacker News commenter objected that an agent should not be able to modify plugins and have them reloaded, quoted in a Towards AI article ([link](https://pub.towardsai.net/opencode-2-0-turned-your-coding-agent-into-a-daemon-4663135862c4)) **[snippet]**; that is a plugin-security complaint, not a permissions report. No Hacker News or Reddit thread on V2 agent permissions was found by search.
- **Beta framing.** A search snippet of the V2 docs says 2.0 "is in beta" and asks users to run `/report` if V1 functionality fails; the 2026-12-09 migrate page was not re-read for the word "beta" **[snippet]**.
- **What generators emit.**

| Generator | Emits | Evidence |
|---|---|---|
| rulesync | V2 for the `opencode` target; keeps a V1 section (`opencodev1:`, per sibling artifact); follows OpenCode releases within a day or two | [#4049](https://github.com/dyoshikawa/rulesync/issues/4049) V2 `name` field filed and closed 2026-12-02 (v2.4.3 was 2026-11-29); [#2230](https://github.com/dyoshikawa/rulesync/issues/2230) **[bot]** |
| compound-engineering | both, after a request | [#1557](https://github.com/EveryInc/compound-engineering-plugin/issues/1557) "Expand support for both OpenCode v1 and v2", 2026-08-27 to 2026-08-31; [#1752](https://github.com/EveryInc/compound-engineering-plugin/issues/1752) "OpenCode V2: skills and /commands don't appear on package installs", 2026-09-20 to 09-21 |
| kfg converter | V1 singular `permission` shape (requested, not shipped) | [kfg#51](https://github.com/seregatte/kfg/issues/51), open |
| ai-rulez | default `mode: all` for generated OpenCode agents, after "not spawnable as subagent" | [#196](https://github.com/Goldziher/ai-rulez/issues/196), fixed in v4.17.0 same day (2026-09-30) |
| gsd-core | undecided; ADR proposes "version-gated target" plus a sunset of 1.x support | [#5331](https://github.com/open-gsd/gsd-core/issues/5331), ADR PR [#5341](https://github.com/open-gsd/gsd-core/pull/5341); issue went stale 2026-11-16 |
| dotfiles | per-machine major (`opencodeMajor`), never side by side | [dotfiles#395](https://github.com/CtrlCarlitos/dotfiles/issues/395) |

### Q3. Requests for a harness-specific field a tool did not support yet

| Request | Tool | Field or surface | Opened | Outcome | Wait |
|---|---|---|---|---|---|
| [ruler#678](https://github.com/intellectronica/ruler/issues/678) | ruler | generic `custom: {codex: {...}}` frontmatter block for per-harness subagent settings; requester had a PoC (PR #635) | 2026-07-11 | open, no maintainer reply | 5 months and counting |
| [ruler#790](https://github.com/intellectronica/ruler/issues/790) | ruler | `model` copied verbatim; per-target overrides suggested | 2026-09-26 | closed | 31 days |
| [rulesync#1878](https://github.com/dyoshikawa/rulesync/issues/1878) | rulesync | Claude subagent fields `disallowedTools`, `maxTurns`, `memory`, `effort`, `isolation`... (schema was `z.looseObject`, so they already survived round trip but were "undocumented and unvalidated") | 2026-06-16 | closed same day **[bot]** | 0 days |
| [rulesync#2230](https://github.com/dyoshikawa/rulesync/issues/2230) | rulesync | OpenCode `task` key, deprecated `tools`, `color`/`steps`/`hidden` | 2026-07-14 | closed same day **[bot]** | 0 days |
| [rulesync#4049](https://github.com/dyoshikawa/rulesync/issues/4049) | rulesync | OpenCode V2 `name` field | 2026-12-02 | closed same day **[bot]** | 0 days |
| [rulesync#2496](https://github.com/dyoshikawa/rulesync/issues/2496) | rulesync | Codex `[agents]`, `[[skills.config]]` top-level keys "no authoring path" | 2026-07-30 | open; maintainer: "design decisions: gateway ownership" | 4+ months |
| [vercel-labs/skills#1929](https://github.com/vercel-labs/skills/issues/1929) and [#2026](https://github.com/vercel-labs/skills/issues/2026) | Vercel `skills` | install an `agents/` directory (subagents), not only skills | 2026-08-12, 2026-08-22 | both open; no maintainer reply seen in #1929 comments | 3.5+ months |
| [vercel-labs/skills#2496](https://github.com/vercel-labs/skills/issues/2496) | Vercel `skills` | `disable-model-invocation` frontmatter | 2026-10-14 | open | 2 months |
| [kfg#51](https://github.com/seregatte/kfg/issues/51) | kfg | OpenCode `tools` and `permission` dropped by converter | 2026-07-27 | open | 4+ months |
| [dallay/agentsync#693](https://github.com/dallay/agentsync/issues/693) | agentsync | "typed cross-agent capability adapters with loss reporting" | 2026-10-22 | open (story in a backlog of Linear-linked stories) | 1.5 months |

Maintainer answers by shape: typed field added (rulesync, ruler for `model` partly, ai-rulez); a pass-through proposed but unanswered (ruler#678); "design decision pending" (rulesync#2496); no reply (vercel skills). The rulesync rows come from an automated upstream-watch process whose follow-up issues are filed and closed by the maintainer's agent, so "0 days" measures that process, not human demand. Frequency: the fields users ask for are `model`, subagent-level permission/tool keys, and agent installation itself; no request in this sample asked for agent-level hooks or `mcpServers` to be carried through.

### Q4. Complaints about pass-through or "extra fields" hatches

- **Non-mapping section spread into the output.** rulesync's per-tool frontmatter section is spread into generated frontmatter; `opencode: fast` yields "keys `"0": "f", "1": "a"...`, or schema validation fails". Four adapters were guarded, about twenty were not, as of the issue ([rulesync#4164](https://github.com/dyoshikawa/rulesync/issues/4164), 2026-12-09, open, **[bot]**). Direct evidence of a rejected generated file from an unvalidated pass-through.
- **Pass-through lands under the wrong name.** Codex MCP keys: "every other canonical field falls through the generic passthrough and lands in `config.toml` under the canonical name rather than the name Codex reads"; the canonical `tools` array written verbatim was "a hard serde failure" ([rulesync#2496 comments](https://github.com/dyoshikawa/rulesync/issues/2496), 2026-08-06/07, **[bot]**). Zed: rulesync "emit[s] config Zed silently ignores" ([#2415](https://github.com/dyoshikawa/rulesync/issues/2415), 2026-07-27).
- **Silent no-op from a typo.** ruler accepted `outpt_path` and `[agents.claudee]` without warning until [ruler#592](https://github.com/intellectronica/ruler/issues/592) (2026-06-19, fixed same day).
- **Unknown keys can disable the whole block downstream.** OpenCode's own parser did this with one unknown key (Q1).
- **Upstream rename or removal.** OpenCode `tools` deprecated (v1.1.1) then ignored in V2; rulesync kept emitting it until #2230. Codex 0.140.0 "warned on unsupported fields" and 0.143.0 "relaxed top-level `hooks.json` metadata validation" (listed in rulesync#2496), so harness strictness itself moves between releases.
- **Truthful capability reporting requested.** The rulesync author's own follow-up: "Do not promote unknown passthrough frontmatter to a verified guarantee. Surface constraints that are dropped or weakened" ([rulesync#4105](https://github.com/dyoshikawa/rulesync/issues/4105), 2026-12-06; two slices shipped by 2026-12-08: `permissions/conversion-warning` and `hooks/conversion-warning` diagnostics that fail `doctor --strict`). Key sentence: "successful generation does not establish semantic parity between targets".
- **Security of unreviewed fields that run commands.** Claude Code: "For security reasons, plugin subagents don't support the `hooks`, `mcpServers`, or `permissionMode` frontmatter fields. These fields are ignored when loading agents from a plugin" ([sub-agents docs](https://code.claude.com/docs/en/sub-agents.md), read 2026-12-09), so a pass-through of those fields into a plugin-delivered agent is a no-op on Claude Code by design. The rosetta plan drops `hooks`, `mcpServers`, `skills`, `memory` for OpenCode and records "inline `mcpServers` -> follow-up" (willem445/opencode-rosetta#1, **[bot]**). agentsync#693 non-goal text: "no arbitrary hooks/scripts execution or unsupported permissions synthesis". A Red Hat article describes `SessionStart` hooks as shell that runs every session ([link](https://developers.redhat.com/articles/2026/08/18/securing-claude-code-plug-ins-best-practices-repository-security), 2026-08-18) **[snippet]**; a CVE-2025-59536 claim about malicious MCP hooks comes from a DEV post **[snippet, unverified]**. No complaint specifically about a package-manager pass-through of agent-level hooks or MCP servers was found; the concern exists for plugins in general.

### Q5. Complaints about automatic translation of tool lists or permissions

- **Narrower than intended, then wider.** Claude `model: sonnet` copied to Codex made the agent fail to start; "nothing warns that the Codex output is not [correct]" ([ruler#790](https://github.com/intellectronica/ruler/issues/790)). The same issue shows ruler's source vocabulary is Claude's (`tools: [Read, Grep, Glob]`, `readonly: true`) and `readonly: true` became `sandbox_mode = "read-only"` in Codex.
- **Converter dropped the restriction.** kfg's OpenCode converter "materializes only name, mode, description, model, prompt"; the subagent "inherits broader defaults, contrary to the asset" ([kfg#51](https://github.com/seregatte/kfg/issues/51)).
- **A restriction withheld or reordered.** rulesync reordered all-tools `*` rules for last-match targets (OpenCode, Kilo): "Carve-outs in the `*` key are silently nullified"; `{"*": {"*": "deny", "src/**": "allow"}}` now yields deny for `src/**` ([#3876](https://github.com/dyoshikawa/rulesync/issues/3876), 2026-11-18). The change was labelled "the stricter direction" and still got a release-note request. The remaining permission-withholding gaps list has twelve items; five needed "a maintainer decision on the intended semantics" ([#3822](https://github.com/dyoshikawa/rulesync/issues/3822), 2026-11-09 to 2026-11-26). All **[bot]** authored, but the semantics at stake are real.
- **Wrong name mapping.** rulesync `agent` vs OpenCode `task` (above). Zed `write` "maps to a tool name Zed does not recognize" (#2415). Copilot-to-OpenCode alias lists in rosetta (`search` maps to grep+glob+list; `Write/Edit/MultiEdit/NotebookEdit` all map to `edit`).
- **Design rule written to prevent widening.** rosetta: "'Only translate denies' silently widens access; rejected" and "do **not** map `bypassPermissions` to `\"*\": \"allow\"`"; agentsync#693: "Treat permission weakening as hard error unless explicitly acknowledged"; "No output grants broader tool access than canonical policy". LNAI (Show HN): "Cursor has no 'ask' permission level," LNAI "warns but doesn't fail"; "some tools might not support fine-grained permissions (e.g. Codex)" ([HN item 46868318](https://hn.svelte.dev/item/46868318), about Feb 2026; the page gives only "about 10 months ago").
- **Skill-level view from a practitioner.** "A faithful translation of a tool allowlist isn't always possible; Codex has no per-agent tool restriction at all. If an agent can't be installed with its restrictions intact, it would be safer to say so than to install it silently without them" ([vercel-labs/skills#1929 comment](https://github.com/vercel-labs/skills/issues/1929), Ovid, 2026-10-22; **AI-posted, disclaimed by the author**).
- **Sync-tool authors admit unmapped vocabulary.** "Vocabulary mismatches that can't be translated automatically require paraphrase overrides" ([OpenAI community thread, ai-config-sync-manager](https://community.openai.com/t/sync-codex-and-claude-code-configs-skills-agents-mcp-permissions/1380517), 2026-05-08 to 07-25). A single-source permissions generator post names allow/ask/deny categories mapped to Codex `prefix_rule` and Claude `Bash(git status:*)`, with no lossy cases stated ([DEV, 2026-05-18](https://dev.to/nlsmdn/a-single-source-of-truth-for-ai-agent-permissions-claude-codex-gemini-opencode-1khl)); no comments.
- **No Reddit thread** on mistranslated agent tool lists surfaced in search; the nearest were the sources above.

### Q6. Security control or convenience

| Harness or voice | Statement | Source |
|---|---|---|
| Claude Code docs | "Enforce constraints by limiting which tools a subagent can use"; but a `tools: Read, Grep, Glob, Bash` agent "can still change files through Bash"; `disallowedTools: Write, Edit` agent "keeps Bash, MCP tools" | [sub-agents.md](https://code.claude.com/docs/en/sub-agents.md), read 2026-12-09 |
| Claude Code docs | "Permission rules are enforced by Claude Code, not by the model"; Bash deny rule "doesn't match the same program by path or inside `sh -c`, so pair it with the sandbox network allowlist when the restriction must hold"; Read deny on Grep/Glob is a "best-effort attempt" | [permissions.md](https://code.claude.com/docs/en/permissions.md) |
| Claude Code bug history (frontmatter `tools`/`disallowedTools` not holding) | #25061 `--agent` (closed 2026-02-11); #27099 `allowed-tools:` ignored, "subagent inherits all parent tools, leading to creden[tial]..." (closed 2026-02-20); #58645 plugin agents (closed 2026-05-14); #78063 parent `disallowedTools` not inherited, still open (2026-07-16); #94202 frontmatter `disallowedTools` not enforced for Bash/WebSearch/MCP (2026-09-14 to 2026-11-20) | [#78063](https://github.com/anthropics/claude-code/issues/78063), [#94202](https://github.com/anthropics/claude-code/issues/94202), [#58645](https://github.com/anthropics/claude-code/issues/58645), [#25061](https://github.com/anthropics/claude-code/issues/25061), [#27099](https://github.com/anthropics/claude-code/issues/27099) |
| Practitioner (blog) | DEV post titled "Beware: Claude Code's disallowedTools don't reach subagents - your deny list is a parent-only guard"; the search summary says the post calls the permission system a convenience; page returned 404 to direct fetch on 2026-12-09 | [dev.to/terminalblog](https://dev.to/terminalblog/beware-claude-codes-disallowedtools-dont-reach-subagents-your-deny-list-is-a-parent-only-guard-319j) **[snippet]** |
| Practitioner (issue) | "Removing the tools is the control that actually holds; telling the model not to write in the prompt did not" | [skills#1929](https://github.com/vercel-labs/skills/issues/1929) (AI-posted) |
| OpenCode docs | "A custom subagent uses its own permissions, not a subset of its parent's"; "configured `deny` rules always remain enforced"; separate `policies` "only ever tighten what permissions and providers would otherwise allow"; on `hidden`: "This controls visibility, not security. Use permissions to restrict behavior" | [permissions.md](https://opencode.ai/docs/permissions.md), [policies.md](https://opencode.ai/docs/policies.md), [agents.md](https://opencode.ai/docs/agents.md), all 2026-12-09 |
| OpenCode bug history | #6396 (SDK without directory; sibling artifact), #54044 browser deny overridden, #57819, #50598 | see Q1 |
| Other harnesses | Codex has no per-agent tool list (sibling artifact); rulesync#4105 distinguishes "natively enforced, best-effort / advisory, unsupported, runtime-unverified" per target | [rulesync#4105](https://github.com/dyoshikawa/rulesync/issues/4105) |
| Operators | "A guarantee enforced only by a provider hook does not hold for providers that have no hook binding"; enforce in a layer every provider passes through (launch, sandbox, broker) | [tompassarelli/north#1041](https://github.com/tompassarelli/north/issues/1041), 2026-11-10 |
| Research papers | Prompt-level controls vs architectural filtering; search summaries quote an MCP study with 48.5-68.5% unauthorized invocation under prompt-only control versus 0% under filtering | arXiv 2607.02389, 2610.33753 **[snippet, not read]** |

Reading: vendors present tool lists both as an enforcement mechanism (Claude Code intro line) and, in their own examples, as incomplete (Bash). Practitioners who describe real use treat the list as a working control but file bugs when it fails to hold, and operators who need a hard guarantee move it outside the agent file.

### Q7. Demand for a harness-neutral permission vocabulary

| Thread | Ask | State | Objection or response |
|---|---|---|---|
| [agentsmd/agents.md#105](https://github.com/agentsmd/agents.md/issues/105) "Proposal: Structured Tool Permissions" (2025-11-24) | YAML frontmatter `permissions: {files, shell, browser}` with allow/ask/deny | open, 12.5 months, no maintainer reply; one supporter suggested tri-state, another a spam comment | none recorded; no maintainer engagement |
| [agentskills#249](https://github.com/agentskills/agentskills/issues/249) `required_permissions` (2026-03-16) | least-privilege at install; types `command`, `tool`, `filesystem`, `network` | closed same day | no reason on thread |
| [agentskills#170/#171](https://github.com/agentskills/agentskills/pull/171) `capabilities` field (2026-02-18) | security declaration, cited Snyk "13.4% ... critical-level security issue" | PR closed 2026-02-22 "in favor of" [discussion #181](https://github.com/agentskills/agentskills/discussions/181) | policy: proposals "hashed out in GitHub Discussions"; discussion has supporters (an OpenClaw maintainer said they would ship it for OpenClaw in 48 hours), no spec acceptance found |
| [agentskills#330](https://github.com/agentskills/agentskills/issues/330) `required-tools` (2026-04-21) | platform-agnostic tool dependencies | closed 2026-05-19 | reason not read |
| [agentskills#485](https://github.com/agentskills/agentskills/issues/485) machine-evaluable `dependencies` (2026-08-07), [#690](https://github.com/agentskills/agentskills/issues/690) "allowed-tools is not clear" (2026-11-28), [#144](https://github.com/agentskills/agentskills/issues/144), [#520](https://github.com/agentskills/agentskills/issues/520), [#573](https://github.com/agentskills/agentskills/issues/573) (`allowed-tools` string vs list) | the existing experimental field is ambiguous: space-separated string or YAML list, whether MCP tools are included | all open | spec field is "experimental" and parsers differ (docs.rs `agent-skills` crate accepts either form) |
| [affaan-m/ECC#2389](https://github.com/affaan-m/ECC/issues/2389) "semantic verb system" (2026-06-29) | 10 verbs (`{read}`, `{write}`, `{execute}`...) plus `requires:` frontmatter, mapping table Claude to Codex to Cursor | open; contributor measured 0 of 285 skills declare `requires` and a naive grep flags 123 to 138 skills, mostly the English verb "Read" rather than the tool | discriminating tool call from prose is "the hard part, not the check" |
| [agentclientprotocol#3003](https://github.com/agentclientprotocol/agent-client-protocol/pull/3003) RFD `permission` config-option category (2026-11-27) | give clients a standard slot for approval posture instead of reading each agent's `mode` | open RFD | an implementer (Looptender, 2026-12-09) endorsed it; scope is runtime approval setting, not per-agent tool lists |
| Show HN LNAI, OpenAI-forum sync tool, rulesync, agentsync | each ships its own canonical vocabulary (Claude-style, allow/ask/deny, or typed capability model) | live | tools disagree on vocabulary; rulesync canonical "stricter rule wins" vs ruler's Claude-name source |

MCP: no spec issue on per-agent tool vocabulary was found in this pass (searched agentskills, agents.md, ACP only). Treat as a gap.

## Design Patterns Worth Considering

- **Loss report next to the output.** rulesync `doctor --strict` warns on dropped or weakened constraints using the converter's own warning text, "so there is no separate capability table" ([#4105](https://github.com/dyoshikawa/rulesync/issues/4105)). agentsync#693 proposes translated / dropped / incompatible / defaulted / required-human-review fields and a hard error on weakening.
- **Per-harness section with a type guard.** rulesync spreads `frontmatter[<tool>]` after a guard that rejects non-mapping values with a warning ([#4164](https://github.com/dyoshikawa/rulesync/issues/4164)).
- **Allowlist as deny-first.** rosetta's rule: allowlist becomes `"*": deny` plus allows; absent list emits no rule; unknown names drop with a warning.
- **Per-target overrides of a shared field.** Requested for `model` in ruler#790 (`model: {claude: sonnet, codex: gpt-x}`) and as `custom: {codex: {...}}` in ruler#678.
- **Install refusal over silent install.** Ovid's request on vercel skills: say so when restrictions cannot be carried.
- **Per-machine major choice** for dual-dialect targets (dotfiles#395), instead of side-by-side.

## Key Findings

1. At least five OpenCode issues in Sep-Oct 2026 describe a V2 per-agent `permissions` list not taking effect, each with a different trigger (stray key, parse path, global deny ordering, session allow appended last): [#50598](https://github.com/anomalyco/opencode/issues/50598), [#57819](https://github.com/anomalyco/opencode/issues/57819), [#51669](https://github.com/anomalyco/opencode/pull/51669), [#50149](https://github.com/anomalyco/opencode/issues/50149), [#54044](https://github.com/anomalyco/opencode/issues/54044) (still open 2026-12-09).
2. OpenCode now reads each agent file as one dialect, a file with any V2 field ignores V1 fields with a log-only warning ([#50598 maintainer comment](https://github.com/anomalyco/opencode/issues/50598), 2026-10-22; [migrate-v1](https://opencode.ai/docs/migrate-v1.md)).
3. V1 is not retired: 15.3M vs 4.3M npm downloads in 30 days, `opencode-ai@latest` = 1.19.6, no published end date ([npm](https://registry.npmjs.org/opencode-ai), [migrate-v1](https://opencode.ai/docs/migrate-v1.md)).
4. V2 reads V1 but V1 cannot read V2, so a shared checked-in config is pinned to V1 while any teammate runs 1.x ([opencode#46757](https://github.com/anomalyco/opencode/issues/46757)).
5. A converter that dropped agent `tools`/`permission` left the subagent on broader defaults and was filed as a bug ([kfg#51](https://github.com/seregatte/kfg/issues/51)); another project's stated rule is "'Only translate denies' silently widens access; rejected" ([rosetta](https://github.com/willem445/opencode-rosetta/issues/1)).
6. A generic pass-through produced a rejected or ignored file in rulesync for Codex MCP keys and for a non-mapping section value ([#2496](https://github.com/dyoshikawa/rulesync/issues/2496), [#4164](https://github.com/dyoshikawa/rulesync/issues/4164)); the same maintainer asked that unknown pass-through never be reported as a verified guarantee ([#4105](https://github.com/dyoshikawa/rulesync/issues/4105)).
7. A pass-through-style request (`custom:` per-harness frontmatter) sat open five months without a reply while typed-field requests to the other tool closed in days ([ruler#678](https://github.com/intellectronica/ruler/issues/678), [rulesync#4049](https://github.com/dyoshikawa/rulesync/issues/4049)); the rulesync closures are bot-driven.
8. The vendor's own Claude Code page says a `tools: Read, Grep, Glob, Bash` subagent "can still change files through Bash", and a `disallowedTools` entry with a specifier "still removes the whole tool" ([sub-agents](https://code.claude.com/docs/en/sub-agents.md)); frontmatter tool restriction bugs span Feb-Nov 2026 ([#78063](https://github.com/anthropics/claude-code/issues/78063) still open).
9. Plugin-delivered Claude subagents ignore `hooks`, `mcpServers`, `permissionMode` "for security reasons" ([sub-agents](https://code.claude.com/docs/en/sub-agents.md)), so a pass-through of those fields cannot take effect for plugin-installed Claude agents.
10. Neutral-vocabulary proposals exist in agents.md, agentskills, ACP and ECC but none is accepted; the visible problems are field ambiguity (`allowed-tools` string vs list) and telling a tool name from an English verb ([agents.md#105](https://github.com/agentsmd/agents.md/issues/105), [agentskills#690](https://github.com/agentskills/agentskills/issues/690), [ECC#2389](https://github.com/affaan-m/ECC/issues/2389)).

## Evidence by option

**A. Pass a harness-native block through untouched**
- For: rulesync's loose section survived upstream field growth with no code change (#1878 noted unknown keys "survive round-trips"); ruler#678 requester built a Codex PoC this way; rosetta and agentsync both avoid inventing vocabulary for fields they cannot map; it is lossless for harness-only keys with no counterpart (`external_directory`, `doom_loop`, Codex keys).
- Against: nothing validates the block against the harness version: rulesync#4164 (non-mapping value breaks generation), #2496 (wrong key name, hard serde failure), #2415 (silently ignored); OpenCode's own parser lets one unknown key discard the entire permissions list (#57819); a V2 list is unreadable by 1.x while 1.x is the majority npm line; Claude ignores `hooks`/`mcpServers`/`permissionMode` for plugin subagents; rulesync#4105 states pass-through cannot be reported as a verified guarantee; the pass-through route runs commands if the field is agent-level `hooks` or `mcpServers` and the harness honours it.

**B. Derive the block from a common tool list**
- For: kfg#51 users expect the list to produce enforcement; rosetta and agentsync both specify deny-first translation with a loss report; Copilot, Junie and Droid already accept Claude-style names; Ovid (skills#1929) wants the allowlist carried or the install to say it cannot.
- Against: many-to-one name maps widen grants (`Write` and `NotebookEdit` to OpenCode `edit`); no vendor publishes the mapping; `Bash(cmd *)` and `Agent(a, b)` specifiers have no list-level form (rosetta needs special cases); Codex has no per-agent tool restriction at all; rulesync's reordering of `*` rules nullified carve-outs (#3876) and left twelve open gaps needing "a maintainer decision on the intended semantics" (#3822); ruler#790 shows a vocabulary borrowed from Claude breaks on the other vendor (model aliases); the Claude list itself is incomplete as a control (Bash).

**C. Both, explicit native block wins**
- For: matches the request shape in ruler#678 (a shared schema plus a per-harness section) and rulesync's section-over-common-field model; lets the author override a mistranslation.
- Against: no thread was found that evaluates this combination head to head; it inherits both sets of failures; OpenCode's order-dependent evaluation makes "wins" ambiguous (session allow appended after agent deny in #54044; derived `tools` entries appended after user rules in superdev #379, per sibling artifact); the loss-report problem remains for the derived half.

**D. Neither**
- For: nothing to mistranslate; rosetta and compound-engineering both chose to drop agent `tools`/permission for some targets with a documented limitation; matches the "plugin subagents ignore these fields for security" posture.
- Against: the kfg#51 outcome, a subagent running on broader defaults than the author intended; Ovid's case where the tool list is "the control that actually holds"; silent absence is the failure the loss-report requests (rulesync#4105, agentsync#693) want to eliminate.

## Recommendation

None, by request. See "Evidence by option".

## Sources

| Source | Type | Date | Relevance |
|--------|------|------|-----------|
| https://github.com/anomalyco/opencode/issues/50598 | Issue | 2026-09-22 | V2 permissions list not applied; maintainer one-format rule |
| https://github.com/anomalyco/opencode/issues/57819 | Issue | 2026-10-21 | unknown key drops permissions |
| https://github.com/anomalyco/opencode/pull/51669 | PR | 2026-09-27 | stray V1 key discards V2 list |
| https://github.com/anomalyco/opencode/issues/50149 | Issue | 2026-09-20 | agent allow lost to global deny |
| https://github.com/anomalyco/opencode/issues/54044 | Issue | 2026-10-09 | browser deny overridden by session allow |
| https://github.com/anomalyco/opencode/issues/46757 | Issue | 2026-09-02 | V1 cannot read V2; asymmetry |
| https://opencode.ai/docs/migrate-v1.md | Docs | read 2026-12-09 | V1 still supported, no end date |
| https://opencode.ai/docs/permissions.md, /policies.md, /agents.md | Docs | read 2026-12-09 | subagent own permissions; policies tighten; hidden is not security |
| https://registry.npmjs.org/opencode-ai , /@opencode%2fcli | Registry | read 2026-12-09 | dist-tags |
| https://api.npmjs.org/downloads/point/last-month/opencode-ai , /@opencode/cli | Stats | read 2026-12-09 | 15.3M vs 4.3M |
| https://api.github.com/repos/anomalyco/opencode/releases | Releases | read 2026-12-09 | asset download counts |
| https://github.com/CtrlCarlitos/dotfiles/issues/395 | Issue | 2026-10-12 | user stays on 1.x; install channels |
| https://github.com/Be1l-ai/agent-setup/issues/5 | Issue | 2026-10-11 | V1-only kit silently dead on V2 |
| https://github.com/open-gsd/gsd-core/issues/5331 | Issue | 2026-10-12 | OpenCode 2.0 support request; ADR with V1 sunset |
| https://github.com/EveryInc/compound-engineering-plugin/issues/1557 , /1752 | Issues | 2026-08/09 | dual V1/V2 support requests |
| https://github.com/seregatte/kfg/issues/51 | Issue | 2026-07-27 | converter drops tools/permission |
| https://github.com/willem445/opencode-rosetta/issues/1 | Issue (bot plan) | 2026-08-24 | mapping tables; "only translate denies widens" |
| https://github.com/intellectronica/ruler/issues/678 , /790 , /592 | Issues | 2026-07 to 09 | custom frontmatter request; model alias; unknown keys |
| https://github.com/dyoshikawa/rulesync/issues/4105 , /4164 , /3876 , /3822 , /2230 , /2496 , /2415 , /1878 , /4049 | Issues (bot-heavy) | 2026-06 to 12 | pass-through failures; loss reporting; reorder |
| https://github.com/dallay/agentsync/issues/693 | Issue | 2026-10-22 | loss-reporting adapter story |
| https://github.com/Goldziher/ai-rulez/issues/196 | Issue | 2026-09-30 | generated OpenCode agent mode fix |
| https://github.com/vercel-labs/skills/issues/1929 , /2026 , /2496 | Issues | 2026-08 to 10 | agent installs; safety use case |
| https://github.com/tompassarelli/north/issues/1041 | Issue | 2026-11-10 | enforce outside provider hooks |
| https://code.claude.com/docs/en/sub-agents.md , /permissions.md | Docs | read 2026-12-09 | tool restriction wording; plugin field ignores |
| https://github.com/anthropics/claude-code/issues/78063 , /94202 , /58645 , /25061 , /27099 | Issues | 2026-02 to 11 | frontmatter restriction not holding |
| https://dev.to/terminalblog/beware-claude-codes-disallowedtools-dont-reach-subagents-your-deny-list-is-a-parent-only-guard-319j | Blog | 2026 (page 404 on fetch) | parent-only deny; snippet |
| https://github.com/agentsmd/agents.md/issues/105 | Issue | 2025-11-24 | structured tool permissions proposal |
| https://github.com/agentskills/agentskills/issues/249 , /330 , /485 , /690 , /144 , /520 , /573 , PR 171, discussion 181 | Issues/PR | 2026-01 to 11 | permission/capability proposals; allowed-tools ambiguity |
| https://github.com/agentclientprotocol/agent-client-protocol/pull/3003 | RFD | 2026-11-27 | permission config-option category |
| https://github.com/affaan-m/ECC/issues/2389 | Issue | 2026-06-29 | semantic verb proposal |
| https://hn.svelte.dev/item/46868318 | HN thread | about 2026-02 (page gives "10 months ago") | LNAI permission translation warnings |
| https://community.openai.com/t/sync-codex-and-claude-code-configs-skills-agents-mcp-permissions/1380517 | Forum | 2026-05 to 07 | sync tool; vocabulary mismatch |
| https://dev.to/nlsmdn/a-single-source-of-truth-for-ai-agent-permissions-claude-codex-gemini-opencode-1khl | Blog | 2026-05-18 | single-source permissions generator |
| https://www.stephanmiller.com/opencode-2-renamed-almost-every-key-in-my-config-heres-what-changed-from-version-1/ ; https://codepick.dev/en/guides/opencode-2-permission-rules/ ; https://dev.to/buildloops/i-migrated-my-claude-code-workflow-to-opencode-heres-what-broke-5ajc ; https://pub.towardsai.net/opencode-2-0-turned-your-coding-agent-into-a-daemon-4663135862c4 | Blogs | 2026 | user migration accounts (last two snippet-only) |
| https://developers.redhat.com/articles/2026/08/18/securing-claude-code-plug-ins-best-practices-repository-security | Article | 2026-08-18 | hooks as supply-chain surface (snippet) |

## Negatives and gaps

- No Hacker News or Reddit thread specifically on OpenCode V2 agent permissions or on pass-through fields was found. Search tools did not index Reddit; HN coverage is the LNAI thread only. Absence is not proof.
- Many rulesync issues, and the rosetta plan, are written by maintainers' automated agents; their frequency and speed are not human-demand evidence. Ovid's skills#1929 comment is also AI-posted and says so.
- Contradiction, unresolved: Be1l-ai/agent-setup#5 says a V1 `permission` block was ignored on 2.0.26 (top-level config), while opencode#54044 and #50598 show the V1 `permission` frontmatter block applied on 2.0.12 to 2.0.22. The two may concern different surfaces (config file vs agent frontmatter) or versions.
- Contradiction on Claude Code: docs say a subagent has "independent permissions"; #78063 (open) says parent `disallowedTools` do not reach it; #27661 on parent hooks and permission rules was closed the day it was opened. Which behaviour current Claude Code has was not tested.
- Superdev #379/#419 pages 404 (from sibling artifact); not re-fetched.
- terminalblog DEV page returned 404 to WebFetch; its content is from a search summary only.
- Reasons for closure of agentskills#249, #330 and PR #171 were not read beyond what is quoted.
- Whether `opencode-ai` 1.x receives further releases after v1.19.6 was inferred from the latest 100 release objects, not from a maintainer statement.
- MCP spec threads were not searched; "Q7 MCP" is a gap.
- A claim that V2 docs call 2.0 "beta" is from a search snippet only.
- Sources over 18 months old: none.

## Leads

- OpenCode `/report` compatibility issues and the `migrate-v1` label: a direct count of V1 permission regressions after 2.0.x would settle the Be1l-ai versus #54044 contradiction.
- rulesync `opencodev1:` section and `raiseOpencodeAgentToV2` code: the only shipped example of emitting both dialects from one source; read it for ordering and warning behaviour.
- agentskills discussion #181 and #330 closure comments: the spec maintainers' stated reason for not adding a permissions field is not read here.
- Claude Code #78063 and #94202 fix commits: whether current builds enforce subagent `disallowedTools` decides how strong a restriction a canonical list can promise on the Claude side.
- MCP specification and ACP RFD tracker: search for a tool-allowlist or per-agent capability proposal; none found in this pass.
- Copilot CLI and Gemini CLI issue trackers: no per-agent restriction reports were gathered from them in this lane.

## Durable search terms

opencode agent permissions frontmatter not applied; opencode "read as one format" agent files; opencode migrate-v1 agent frontmatter; opencode V2 permissions list silently ignored; opencode "permission" "permissions" mixed dialects; `@opencode/cli` npm downloads; opencode-ai latest dist-tag 1.19.6; rulesync subagents opencode permission; rulesync doctor conversion-warning permissions; ruler custom frontmatter harness-specific subagent; ruler subagent tools model alias codex; agentsync capability adapters loss reporting; "only translate denies" silently widens access; vercel skills install agents directory subagents; claude code disallowedTools not inherited subagent; claude code plugin subagents hooks mcpServers permissionMode ignored; subagent tools allowlist security boundary convenience; agentskills allowed-tools string vs list; agents.md structured tool permissions proposal; agentskills capabilities field proposal discussion 181; ACP permission config option category RFD; semantic verbs cross-harness skill portability; LNAI sync permissions Cursor no ask level; single source of truth agent permissions generator.
