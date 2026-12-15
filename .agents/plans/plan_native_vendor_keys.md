# Plan: Native vendor keys and the derived OpenCode permission block

## Status

- **Plan:** plan_native_vendor_keys
- **Active phase:** 6 — closing-review fixes F1 to F6 (review `review_hex-agent-opencode-permission-fe2f5834.md`)
- **Step:** /hex-execute → done (F1 to F6, docs pass and fix review committed; final gates green)
- **Last update:** 2026-12-10 (after 3bfeb204: fix: let a stray non-UTF-8 byte not hide a gated native field)
- State:   review
- Feature-branch: hex/agent-opencode-permission
- Tier:    xhigh
- Tier-grammar: 5
- Updated: 2026-12-10
- Next:    /hex-finalize

---

## Header

- **Source (binding):** `.agents/discussions/agent-opencode-permission.md` (State `handed-off → loop`, 41 settled items). Every settled item binds this plan; nothing is cut. Request: [grimoire-rs/grimoire#464](https://github.com/grimoire-rs/grimoire/issues/464).
- **Design records written by this run:** `.agents/adr/adr_native_vendor_keys.md` (Proposed, D1 to D23, supersedes the Proposed `adr_structured_vendor_metadata.md`) and `.agents/specs/design_native_vendor_keys.md` (contracts C1 to C15, messages E1 to E7 and W1 to W23 with W7 reserved and W11u, test catalogue T1 to T57). Section references below (`spec §C7`, `ADR D8`) are theirs.
- **Branch:** `hex/agent-opencode-permission` (this worktree). Pipelines run in worktrees under `.agents/worktrees/` and merge back onto this branch in wave order.
- **Classification:** large; one-way door (high) on frozen surfaces: agent, skill and rule frontmatter handling (`metadata` keys under `native.`), the consent gate reaching stable kinds, renderer output, a new feature token, two config keys and a JSON report field. Tier `xhigh` (auto). Overlays: `architect=on` (no accepted ADR covered the decision; the July ADR was Proposed), `research=skip` (seven persisted research artifacts of 2026-12-09 plus the discover file), `adversary=on`.
- **Research:** [`research_native_vendor_keys_plan_gapcheck_20261209.md`](../research/research_native_vendor_keys_plan_gapcheck_20261209.md) (review-panel gap check), [`research_native_vendor_keys_plan_discover_20261209.md`](../research/research_native_vendor_keys_plan_discover_20261209.md) (anchors written by this run: consent sites, config keys, install short-circuit, skill pool, per-client output formats, build and token seams, conflict zones), plus the discussion's seven: `research_agent_opencode_permission_{recon,prior_art}_20261209.md`, `research_agent_vendor_passthrough_{archaeology,competitive,community,harness_formats}_20261209.md`, `research_tool_restriction_cross_client_audit_20261209.md`.
- **Gate commands:** `env -u OCX_GLOBAL TMPDIR=$HOME/.cache/xtmp task verify` (a stray `/tmp/.git` on the shared host breaks three settings tests); docs steps add `env -u OCX_GLOBAL task docs:check` (Node 24) and `env -u OCX_GLOBAL task catalog:verify`; AI-config steps add `env -u OCX_GLOBAL task claude:tests`. Subsystem dev-loop gate for Rust steps: `env -u OCX_GLOBAL TMPDIR=$HOME/.cache/xtmp task rust:verify`.
- **Hygiene for every worker:** never push; commit only when the executing orchestrator says so, signed off (`-s`), Conventional Commits; stage and commit in two separate commands; never write the commit-guard stamp by hand or reshape a command around the guard; `/usr/bin/python3`, not `python3`; the `gh` on PATH is a broken shim; never `pkill -f` or `killall`; no temp files in the repository.

## Objective

An author writes a harness field grim does not type as `metadata["native.<client>.<path>"]` on an agent, skill or rule, and it reaches that harness's installed file on every grim that ships this work, with no registry change. Fields that make a harness run commands, and fields grim cannot classify, reach a harness only after workspace consent. OpenCode and Kilo agents honour the common `tools` list through a derived V1 `permission` block by default. Where a harness cannot express an author's tool limit, grim warns at build and install and keeps installing.

## Scope

**In:** ADR D1 to D23 and every spec contract, for agents, skills and rules: key grammar and token-keyed activation, second YAML parse, the merge rule, per-output application (YAML frontmatter, Codex TOML, Copilot rules, dropped with a warning for frontmatter-less rules and the shared skill pool), consent classes and the gate, the `native_keys` experimental flag, the verbatim-path gate (behind owner decision OD-1), the derived permission block and its opt-out, the feature token, the build and publish report, the tool-limit warnings, rollout and self-heal, the `upstream-refresh` step, the threat-model and trust-ADR amendments, the supersession, docs and catalog drift.

**Out (deferred, recorded in ADR › Deferred, not issues):** OpenCode V2 render and V2 `permissions` derivation (with [#289](https://github.com/grimoire-rs/grimoire/issues/289)); a render-revision stamp and a command that re-materializes intact outputs; Codex dropping `tools` and Kiro agents being declined (separate decisions); the `codex.sandbox-mode` drift, the stale Kiro decline reason, OpenCode 2.x not sending `temperature`/`top_p`; the build nudge that moves `disable-model-invocation`/`paths` into `claude.*`; a `describe` field listing native fields; typed registry rows for the 42 plain-scalar fields. Also out for this run's acts: push, pull request, issues, merge, release (owner).

## Open questions and planner rulings

The ten questions of the discussion, each settled from its `Recommended:` line unless evidence contradicts it (evidence and option tables: ADR › "Open questions, answered").

| Q | Decision | Source |
|---|---|---|
| Q1 OpenCode tools with no Claude name | deny under `"*": deny`; `question`, `todowrite` always `allow`; `list` `allow` with read, grep or glob; `doom_loop: ask` added (a guard, not a tool) | Recommended, extended by ADR D8 |
| Q2 `tools` name with no OpenCode key | left out, warn at build and install (W15) | Recommended |
| Q3 install without consent | skip that artifact for that client, say so (W8, W9, W10) | Recommended |
| Q4 experimental flag | `options.experimental.native_keys`, but it gates only the consent-requiring classes; harmless fields and the derived block stay outside it | Recommended narrowed by evidence (R1) |
| Q5 opt-out | `options.vendors.<opencode\|kilo>.derive_permission` (`Option<bool>`, unset derives) in `grimoire.toml`, no environment form | Recommended, placed by ADR D9 |
| Q6 frontmatter-less output | drop the native field with a build and install warning (W4) | Recommended |
| Q7 V2-only OpenCode field | warn at build, naming the V1 fields 2.x will ignore (W2); derived V1 block kept | Recommended |
| Q8 gate the verbatim path | option A (full gate, security tightening in the changelog) is the recommendation, but it breaks a shipped path (Principle 9 deviation CD-1): **owner decision OD-1, a pre-shipment gate** (R6) | Recommended; owner authorisation needed |
| Q9 Claude-named `tools` on Copilot, Gemini, Droid, Antigravity | decided by proof P3 in pipeline P0; ADR D12 branches A, B, C; R2 covers a harness P0 cannot run | Recommended (test first) |
| Q10 one token or per kind | one token, `native-keys` | Recommended |

Planner rulings, made in an unattended run (owner acceptance is a review step of the pull request):

- **R1 (Q4).** The flag does not gate harmless native fields or the derived block. Evidence: putting them behind an opt-in flag makes the #464 agent install without its `permission` for every consumer who has not opted in (the silent widening Q3 rejects) and contradicts the ratified "harmless passes ungated". I4 (new execution capability ships off) is met because the flag gates exactly the command-running and unknown classes.
- **R2 (Q9, P3).** P0 runs each of Copilot CLI, Gemini CLI, Factory Droid and Antigravity when it can install and authenticate the harness on the host (none is installed on 2026-12-09). For a harness it cannot run, it reads the harness's tool-list parser where source is public (Gemini CLI) and records `not run` with the reason. A harness left unproven gets the warning text `agent '<n>' for <c>: tool names are passed as written; <c> may not limit them` (W11u, added to spec §C11 by P0), never branch A's silence and never branch B's "installed with every tool", because neither is proven.
- **R3 (spec §C5).** All consent class tables live in one module, `src/install/native_classes.rs`, keyed by client and kind, instead of per-vendor consts in 16 vendor files. One file keeps the D14 upkeep in one place and keeps class data out of the vendor files three later pipelines edit. Spec §C5 and ADR B6 are updated to say so.
- **R4 (ADR D13 clarification).** The forcing route the changelog names is "remove the installed file, then `grim install`" (a missing recorded output makes `integrity_gate` re-render, `src/install/installer.rs:2184`), and `grim update` once a new version is published. P0 proves the route; a re-render command stays deferred with the render-revision stamp.
- **R6 (OD-1 is a pre-shipment gate).** The settled item (the gate covers the Claude and Qoder verbatim path) and Principle 9 (no breaking change without owner authorisation) conflict on this one path, and a planner can waive neither. Waves 1 to 3 do not depend on the path and proceed. VG, and DOC and REC after it, wait for the owner's ruling, so the branch never ships an amendment or docs that misstate the path. Review history: a draft defaulted to option C when unruled; the architect panel and the cross-model review both rejected that, because C silently substitutes a ruling and leaves the I2 amendment's "unclassified is gated" claim false for Claude and Qoder.
- **R7 (review fixes).** The plan review (spec reviewer, architect and researcher panel, cross-model adversary) changed the design records; the decisions are the ADR's (D17 to D23, messages E6, E7, W18 to W23, W11u, spec §C13 to §C15, tests T37 to T57) and the spec's: a render context carried from the manifest to every render site (CW), a reserved key set (`name`, `metadata`, provenance), second-parse hardening (tags and `<<` at any depth, non-string keys, serializer errors propagate, Codex through `toml_edit`), value-sensitive classes (`permissionMode: bypassPermissions`, `sandbox_mode: danger-full-access`, `approval_policy: never` are command-running), extensible containers classify unknown, a consent entry per gated field set (`<key>#native:<fields>`), revocation convergence before the integrity short-circuit, an additive `clients_skipped` array, `external_directory: ask` in the derived block, Kilo derivation conditional on R5, export warns and includes. Findings and their triage: § Review record.
- **R5 (spec §C7 clarification).** P0 reads OpenCode tag `v1.19.6` (V1 permission defaults: the `.env` read map, `doom_loop`) and Kilo `7.8.44` (`ConfigPermissionV1` key set) at source and corrects spec §C7 items 3 and 4 before the contract wave freezes tests.

[NEEDS CLARIFICATION: owner ruling OD-1 on Constitution Deviation CD-1 (ADR D7): gate the existing Claude and Qoder verbatim path for unknown top-level agent keys.] Recommended: option A, as the ratified item says ("the same rule covers the existing Claude and Qoder verbatim path"), named in the changelog as a security tightening with its fix (flag plus `grim consent allow`). Waves 1 to 3 build without it; VG, DOC and REC wait for it (R6).

## Gates (acts this plan cannot perform)

| Gate | Owner act | Unblocks |
|---|---|---|
| OD-1 | Rule on CD-1 before wave 4: **A** full gate on the verbatim path (recommended; an agent such as `acme/review` with a top-level `hooks:` stops installing for Claude until the consumer consents); **B** gate `command-running` top-level keys only, unknown keys warn and keep installing; **C** warn only, the verbatim path stays outside the gate and the amendment says so | VG, then DOC and REC |
| P1-FAIL | Only if P0 shows a top-level `hooks:` does **not** reach `.claude/agents/` today: CD-1 is void and VG shrinks to a guard (ADR › Proofs) | VG shape |
| PUSH | Push the branch, open the pull request, merge, release | landing |

## Constitution check (`AGENTS.md` › Core Principles)

| Principle | Check | Result |
|---|---|---|
| 1 Understand first | discover file and seven research artifacts; P0 proves the two source-read claims before design rests on them | pass |
| 2 Prove it works | every contract has a failing-test-first step; T1 to T57 | pass |
| 3 Keep it safe | command-running and unknown fields gated by flag and consent; no environment form for either key | pass |
| 6 Ship it | branch only, never push | pass |
| 9 Preserve compatibility | D2 keys activation on the token, so every published artifact keeps its bytes (T15, T32); new config keys, token, JSON fields (`native_fields`, `clients_skipped`) and flag are additive; the derived block changes file contents, which `adr_render_layout_stability.md` plus the self-heal proof (T31) plus the owner's ratification allow. Named residuals, recorded in the ADR, `stability.md` and the changelog: a source that built before can now fail `grim build` with E1 to E4, E6 or E7, and a locked path or dev source whose plain `native.*` metadata predates this release activates on upgrade (upgrade fixture in RN) | pass, except CD-1 |

**Constitution Deviations**

| ID | Decision | What breaks | Needs |
|---|---|---|---|
| CD-1 | ADR D7 (VG, options A and B) | an already published agent with a top-level `hooks:`, `mcpServers:` or unclassified key stops installing for Claude and Qoder until the consumer sets `native_keys` and consents | owner authorisation (gate OD-1), as for `adr_mod_artifact_kind.md` D15; option C needs none |

## Component contracts

Each contract cites the spec section that carries its field-level detail; a tester writes the failing tests from the spec, not from code.

- **C-001 Key grammar and activation** (spec §C1, ADR D1, D2). A `metadata` key `native.<client>.<seg>(.<seg>)*` with `<client>` in `KNOWN_NAMESPACES` is native **only when the render context says the artifact is active**: a registry source carries the `native-keys` token; a path source or dev install is active when a key matches the grammar (the running grim packs it). Otherwise every `native.*` key is plain metadata and the artifact renders today's bytes. `native.<client>` alone is not supported: E1 (65 at build); an empty segment is E2; an unknown client is W6 and plain metadata. At install, an untokened artifact is never refused. Residuals as in the Constitution check.
- **C-002 Second parse** (spec §C2, D3). The string value is parsed by `serde_yaml` into a mapping, sequence, string, number, bool or null; several documents, a parse error (E3), a YAML tag or a `<<` merge key at any depth (E4), or a non-string mapping key at any depth is 65 at build, release, publish and dev install; serializer errors propagate instead of rendering `{}`; at install a value that fails to parse or convert refuses that client only, before any write (W12). A value that parses to null from a non-empty source warns W13.
- **C-003 Merge** (spec §C3, D4). Order: generated or common value, typed `<client>.<field>`, derived block, then native keys sorted by (path length, key bytes); each key replaces exactly the node at its path; descending through a non-mapping discards it with W3; a replaced key keeps its position; output depends only on the key set. Native keys cannot set the reserved `name` (E6), `metadata` or grim's provenance comment; `description` warns. Only active native keys are removed from the output `metadata`; an unknown-client `native.*` key stays as plain metadata.
- **C-004 Per-output application** (spec §C4, D11). YAML frontmatter outputs merge in place; Copilot rules serialize the merged mapping when a native key applies (non-string values survive); Codex agents render through `toml_edit::DocumentMut`, keeping struct order, and native keys append (E5 at build for a value TOML cannot hold); OpenCode and Junie rules drop with W4; a skill whose resolved landing (render context) is the shared pool drops with W5 (auto-joiners get the `shared_skills = false` hint; Antigravity per scope) and pool bytes stay equal; a dropped field is never gated.
- **C-005 Consent classes** (spec §C5, D5). Day-one tables classify each field by its first path segment as harmless, command-running or unknown, per client and kind, in `src/install/native_classes.rs`, plus a value predicate for widening values (`permissionMode: bypassPermissions`, `sandbox_mode: danger-full-access`, `approval_policy: never` are command-running); an extensible container grim cannot bound (Claude `experimental`, Codex `features`, `skills`, `permissions`, `model_provider`, OpenCode and Kilo `options` and `request`, Copilot `handoffs`) is unknown whether set whole or by sub-path; a client with no table classifies every field unknown; no field is in both lists; every registry `KnownField.native` is harmless.
- **C-006 Consent gate** (spec §C6, D5). An (artifact, client) whose rendered content holds a command-running or unknown native field is gated; the consent entry is `<binding>@<registry>/<repo>#native:<sorted client.field list>` (record v2, no format change), so a version that adds a gated field asks again; the ladder is `hook::trust::arming`; one shared prompt per command; per-package verdict; the gate is evaluated before the integrity short-circuit, and when consent ends (revoke, flag off, `--no-trust-workspace`, drift) the next install removes the unmodified managed output for that client and warns on a modified one; not consented means that client is skipped: the row's `status` stays artifact-level (`skipped` only when every selected client is skipped) and an additive always-present `clients_skipped` array names client, reason and fields; exit 0, W8 or W9; `grim status` reads `gated` when every selected client is gated and the existing unproven wording for an unfetched package.
- **C-007 Experimental flag** (spec §C8, D6). `options.experimental.native_keys` (bool, default off, no environment form) gates only the consent-requiring classes: off means W10 and a skip; `--trust-workspace` does not override it; harmless fields and the derived block ignore it.
- **C-008 Verbatim-path gate** (D7, held by OD-1). Unknown top-level agent keys kept in `extra` and written verbatim for Claude and Qoder are classified by the Claude and Qoder agent tables (keys grim models are never classified) and, per the ruling, pass C-006 (A: command-running and unknown; B: command-running only, unknown warns) or only warn at build and install (C); message ids per option in spec §C11.
- **C-009 Derived permission block** (spec §C7, D8). OpenCode and Kilo agents with a non-empty common `tools`, no native key at path `[permission]` and no opt-out get a V1 `permission` mapping: `"*": deny` first, mapped keys in `OPENCODE_V1_PERMISSION_KEYS` order, MCP keys after, the always-on entries (`todowrite`, `question` allow; `doom_loop`, `external_directory` ask; `list` with read, grep or glob), `read` as the guarded `.env` map; warnings W14 to W17. Kilo derives only when P0's R5 shows its key set matches the const, else from its own const. One const `OPENCODE_V1_PERMISSION_KEYS` in `vendor_opencode.rs` owns the key set; the settings `/permission/<tool>` literal stays and is pinned as a subset.
- **C-010 Opt-out key** (spec §C8, D9). `options.vendors.<opencode|kilo>.derive_permission` (`Option<bool>`, unset derives, `false` writes no block); `config set` for another vendor exits 65, a hand-written one 78; listed by `grim config list --all` with `default: null`; in the generated config schema.
- **C-011 Feature token** (spec §C9, D2). `native-keys` is appended to `KNOWN_FEATURES` and stamped by `annotations_for_{skill,rule,agent}` exactly when a C-001 native key exists, merged with other tokens; a grim without it answers exit 65 "update grim" at fetch, resolve and install.
- **C-012 Build and publish report** (spec §C10, D10). `grim build`, `grim release`, `grim publish` (dry run included) print one `native field <client> '<path>' (<class>) in <kind> '<name>'` stderr line per native field in plain output, and carry an always-present `native_fields` array (`client, kind, key` = raw metadata key, `field` = harness path, `class` from the building grim's tables and documented as an open set; sorted by key, `[]` when none) on the build report, the release report and each publish item; W1, W2, W6, W13 at build.
- **C-013 Tool-limit warnings** (spec §C11 W11, W11s, D12). An agent with `tools` warns W11 at build and install for Codex, Cursor and Goose (and the P3 branch B or C clients, or W11u per R2); a skill with `claude.disallowed-tools` warns W11s at build (listing clients) and install (per non-Claude client). Never a skip.
- **C-014 Rollout and self-heal** (spec §C12, D13). An existing install picks up the derived block at its next materialization (pin move, or the R4 route); a fixture installed by grim 0.17.0 and re-materialized by this grim leaves `grim status` not-modified; a plain artifact renders byte-identical for every client.
- **C-015 `upstream-refresh` step** (D14). The skill gains one step that classifies every newly found agent, skill or rule field of a harness as harmless or command-running and adds the row to `src/install/native_classes.rs`; a field it cannot judge is named in the report as unknown.
- **C-017 Render context** (ADR D17 onward). One `RenderContext` (native active, resolved vendor options including `derive_permission`, resolved landing per scope) travels on `MaterializeRequest` and every `skill_index`, `agent_index` and `rule_index` call, is kept through staging, and is used identically by install, adoption, `grim export plugin`, `src/mcp/render.rs`, `grim fetch --vendor`, the installer re-render sites and expected-output hashing. Same bytes under two manifests that differ only in the token render differently, warm cache and offline included.
- **C-018 Export** (ADR). `grim export plugin` renders native fields as install does and prints their classes; command-running and unknown fields are included with a warning, since the receiving harness's plugin trust applies.
- **C-016 Records and docs** (D15, D16, spec §C12). The threat-model I2 amendment and the trust-ADR amendment applied verbatim from ADR › Amendments; the July ADR marked superseded; this ADR indexed in `arch-principles.md`; watchlist rows 20 and 129 updated; `agents.md` Limitations rewritten; `vendor-metadata.md`, `artifacts.md`, `configuration.md`, `stability.md` (Unstable entry), `clients.md`, `upgrading.md`, `json-interface.md`, `hooks.md` (consent covers native fields) and the catalog `grim-authoring`, `grim-usage` and `ai-config-authoring` references updated; a docs line tells CI to assert an empty `clients_skipped`; the changelog text (spec §C12) recorded for the release's `changelog` skill run.

## User-experience scenarios

- **S-001** The #464 author puts the `permission` object in `metadata["native.opencode.permission"]` as a `|` block → `grim build` prints `native field opencode 'permission' (harmless) in agent '<n>'`, publish stamps `native-keys`, install writes that object into the OpenCode agent file. Error: invalid YAML → E3, exit 65.
- **S-002** An author sets `native.gemini.some_new_field` that no grim release knows → the value reaches the Gemini agent file; the class is unknown, so the consumer sees W10 (flag off) or W9 (flag on, no consent) and the agent installs for Gemini after `grim consent allow`. Error: none beyond the skip.
- **S-003** An agent with `tools: Read, Grep, Bash` and no OpenCode key → OpenCode and Kilo files carry the derived block of spec §C7. With `native.opencode.permission` set → exactly that object, nothing derived. With `native.opencode.permission.question: |\n  deny` → derived block with `question: deny`.
- **S-004** A consumer sets `grim config set options.vendors.opencode.derive_permission false` → next materialization writes no derived block for OpenCode; Kilo still derives. Error: the key on `claude` → exit 65.
- **S-005** A package agent carries `native.claude.hooks` → in an unconsented workspace with the flag off the Claude copy is skipped with W10; with the flag on, W8; every other client installs; after `grim consent allow` (or `--trust-workspace`) Claude installs. JSON row `installed` with `clients_skipped: [{client: claude, ...}]`, exit 0.
- **S-012** The consumer runs `grim consent revoke` (or turns the flag off) after S-005 installed → the next `grim install` removes the unmodified `.claude/agents/<n>.md` and warns; a hand-edited copy stays with a warning.
- **S-006** `native.opencode: |\n  x: 1` → E1, exit 65; `native.opencode..x` → E2; a `!tag` or `<<` value at any depth → E4; `native.codex.x: "~"` → E5; `native.claude.name` → E6.
- **S-007** A consumer on grim 0.17.x installs a tokened artifact → exit 65 with the existing "update grim (this is grim X)" text.
- **S-008** An artifact with no native key and no `tools` → byte-identical output for every client; an untokened artifact that happens to carry `native.*` keys → today's bytes.
- **S-009** An agent with `tools` → `grim build` and `grim install` print W11 for Codex, Cursor and Goose; a skill with `claude.disallowed-tools` → W11s naming the non-Claude clients at build, per client at install.
- **S-010** A project installed an agent with `tools` under grim 0.17.0 → after upgrade `grim install` reports `unchanged` (P2); removing `.opencode/agents/<n>.md` and running `grim install` writes the derived block; `grim status` then shows not-modified.
- **S-011** A skill with `native.codex.x` → Codex writes the shared `.agents/skills` file, so the field is dropped with W5 at build and install; pool bytes stay equal; `native.cursor.x` on an auto-joiner names `options.vendors.cursor.shared_skills = false` in W5.

## Error taxonomy and edge cases

Every text, trigger, place and exit code: spec §C11 (E-codes exit 65 at build, release, publish; W-codes never change an exit code). Edge cases pinned by tests: sub-path over a scalar (W3, T8), a `#` value parsing to null (W13), key order permutations (T7), a dotted harness key written inside its parent's `|` block, a native key on an untokened artifact (T15), a native key for a client whose output drops it (never gated), a consented package whose next version adds a gated field (asks again, through the field-set entry), consent withdrawn after install (output removed), a client whose landing moves into the pool beside a pool writer (W5).

## Interface changes

The authoring surface, the build report, two config keys and a feature token are added; OpenCode and Kilo agent output gains a derived block; the verbatim-path gate changes a shipped path and waits on OD-1. Pseudo examples in full: ADR › Interface changes; sequence diagram: ADR › Technical Details › Architecture.

::::interface-change[metadata native.<client>.<path>]{#ic-native-keys surface=artifact-frontmatter kind=added compat=compatible}
A `metadata` key under `native.` carries a harness field verbatim; active only in an artifact stamped `native-keys`.

:::example[Author an OpenCode permission]{#ex-native-author mode=pseudo shape=config}
```yaml
metadata:
  opencode.temperature: "0.2"
  native.opencode.permission: |
    "*": deny
    read: allow
```
:::
::::

::::interface-change[grim build native_fields]{#ic-native-fields surface=grim-cli kind=added compat=compatible}
Build, release and each publish item gain an always-present `native_fields` array; plain output prints one line per native field.

:::example[Build an agent with native keys]{#ex-native-build mode=pseudo shape=cli}
```console
$ grim build ./agents/review.md --kind agent
native field opencode 'permission' (harmless) in agent 'review'
native field claude 'hooks' (command-running) in agent 'review': consumers need [options.experimental] native_keys and workspace consent
```
:::
::::

::::interface-change[config keys native_keys and derive_permission]{#ic-native-config surface=grim-config kind=added compat=compatible}
`options.experimental.native_keys` (bool, off) and `options.vendors.<opencode|kilo>.derive_permission` (`Option<bool>`, unset derives).

:::example[Opt out of the derived block]{#ex-derive-optout mode=pseudo shape=cli}
```console
$ grim config set options.vendors.opencode.derive_permission false
```
:::
::::

::::interface-change[feature token native-keys]{#ic-native-token surface=oci-annotations kind=added compat=compatible}
`com.grimoire.requires-features` gains `native-keys` on an artifact with a native key; an older grim answers "update grim".
::::

::::interface-change[install report clients_skipped]{#ic-clients-skipped surface=grim-cli kind=added compat=compatible}
Each install, update and add row gains an always-present `clients_skipped` array; the row's `status` keeps its artifact-level meaning.
::::

:::evidence[Per-client skip report]{#ev-clients-skipped level=black-box source=planned result=not-run covers=ic-clients-skipped step=CG.3}
Test: test_native_gate_reports_clients_skipped
Step CG.3 writes it.
:::

::::interface-change[OpenCode and Kilo agent render]{#ic-derived-permission surface=install-layout kind=changed compat=compatible}
An agent with `tools` gains a derived V1 `permission` block at its next materialization (render layout is Unstable; self-heal proved).

:::example[Derived block for tools Read, Grep]{#ex-derived-block mode=pseudo shape=config side=after}
```yaml
permission:
  "*": deny
  read: {"*": allow, "*.env": ask, "*.env.*": ask, "*.env.example": allow}
  grep: allow
  list: allow
  todowrite: allow
  question: allow
  doom_loop: ask
  external_directory: ask
```
:::
::::

::::interface-change[Claude and Qoder verbatim path gate]{#ic-verbatim-gate surface=install-layout kind=changed compat=breaking}
Under OD-1 option A, an agent's unknown or command-running top-level key needs the flag and consent before the Claude or Qoder copy installs; under C the path only gains build and install warnings, which is compatible.
::::

:::evidence[Native key reaches the file]{#ev-native-reach level=black-box source=planned result=not-run covers=ic-native-keys step=RN.3}
Test: test_native_key_reaches_agent_file_per_client
Step RN.3 writes it.
:::

:::evidence[native_fields report]{#ev-native-fields level=black-box source=planned result=not-run covers=ic-native-fields step=BT.2}
Test: test_build_reports_native_fields
Step BT.2 writes it.
:::

:::evidence[Config keys]{#ev-native-config level=black-box source=planned result=not-run covers=ic-native-config step=CG.1}
Test: test_derive_permission_key_rejects_other_vendors
Step CG.1 writes it.
:::

:::evidence[Old grim refuses]{#ev-native-token level=black-box source=planned result=not-run covers=ic-native-token step=BT.3}
Test: test_old_grim_refuses_native_keys_artifact
Step BT.3 writes it.
:::

:::evidence[Derived block and self-heal]{#ev-derived level=black-box source=planned result=not-run covers=ic-derived-permission step=RN.5}
Test: test_derived_permission_block_for_tools
Step RN.5 writes it.
:::

:::evidence[Verbatim gate]{#ev-verbatim level=black-box source=planned result=not-run covers=ic-verbatim-gate step=VG.1}
Test: test_top_level_hooks_agent_gated_for_claude
Step VG.1 writes it, after OD-1.
:::

:::not-verified{#nv-1}
- No code exists yet; every block above is pseudo or planned.
- P1, P2 and P3 are unproven until pipeline P0 runs them.
- The verbatim-gate shape depends on owner ruling OD-1 (R6).
:::

## Contract wave

**CW** runs once, after P0 and before any other code pipeline (P0's R5 step corrects spec §C7 before contract tests freeze). It is the contract wave, not a pipeline, so it carries no Parallelization row; every pipeline from wave 2 on starts from it. It freezes every one-way name (R7, ADR S1 items) and every cross-pipeline signature, with behaviour unchanged. Committed once:

- **Render context plumbing (behaviour identical).** `RenderContext {native_active: bool, vendor options incl. derive_permission, landing}` in `src/install/native.rs`; carried on `MaterializeRequest` (`src/install/client_target.rs`), kept on the staging record that carries the fetched layer from the manifest read (`src/install/installer.rs` ~3040-3060 returns only bytes today; CW names or adds the carrier), passed to every `Vendor::skill_index`, `agent_index`, `rule_index` (`src/install/vendor.rs` and each `src/install/vendor_*.rs`), and built at every render caller: `src/install/adoption.rs` (~212, ~733), `src/export/stage.rs` (~1639), `src/mcp/render.rs` (~200), `src/fetch.rs` (~1131-1150), `src/install/installer.rs` (~1326, ~1498), `src/install/expected_outputs.rs`. Renderers ignore it until their pipeline lands.
- **`src/install/native.rs`** (new): types `NativeKey`, `NativePath`, `NativeClass {Harmless, CommandRunning, Unknown}`, `NativeField {client, kind, key, field, class}`, `NativeScan {fields, warnings, errors}`, `Landing`; fns `parse_native_keys`, `second_parse`, `merge_native`, `lands`, `toml_representable`, `scan`, `consent_entry(package_key, gated_fields) -> String` (spelling `<key>#native:<sorted client.field list>`); bodies `unimplemented!()`.
- **`src/install/native_classes.rs`** (new): `native_class(client, kind, field, value) -> NativeClass` stub (the value feeds the widening predicate) and the table type.
- **`src/install/native_verbatim.rs`** (new): `verbatim_gated_keys(client, extra) -> Vec<NativeField>` and `verbatim_warnings(client, extra) -> Vec<String>`, both returning empty (today's behaviour) until VG.
- **`src/install.rs`**: declare the three modules.
- **Config.** `src/config/declaration.rs`: `ExperimentalOptions.native_keys`, `VendorOptions.derive_permission: Option<bool>` with accessors; registry rows `options.experimental.native_keys` and `options.vendors.<name>.derive_permission` in `src/command/config_keys.rs` and `src/command/config.rs` (get, set, unset, section map, the exit 65 for another vendor), the key pins in `test/tests/test_hooks_port_contracts.py`, schema regenerated with `task schema` (generated, never edited); acceptance T19 in `test/tests/test_native_config_keys.py` (new), and T57 (`test_contract_wave_names`: the frozen JSON field names, config key names and token name) in the same file.
- **Reports.** Always-present `native_fields: []` on `src/api/build_report.rs`, `src/api/release_report.rs`, each `src/api/publish_report.rs` item, and `clients_skipped: []` on `src/api/install_report.rs` rows (and update and add rows that reuse them); JSON field and element names frozen per spec §C10.
- **Token.** `src/oci/features.rs`: `NATIVE_KEYS_FEATURE = "native-keys"` const (appended to `KNOWN_FEATURES` by BT, not here); revision policy in a doc comment (a semantic change ships `native-keys-2`).
- **Derivation stub.** `src/install/vendor_opencode.rs`: `pub(crate) const OPENCODE_V1_PERMISSION_KEYS` (per spec §C7 as corrected by P0) and `derive_permission(tools: &str, client) -> (Option<Value>, Vec<String>)` stub.
- **Contract tests.** One `#[test]` per spec §C1 to §C3 and §C7 example, in `native.rs` and `vendor_opencode.rs`, each `#[ignore = "contract: <step id>"]`; the implementing step removes the `ignore`. Tests that push tokened artifacts before BT stamps tokens pass the annotation through `make_artifact(..., annotations={"com.grimoire.requires-features": "native-keys"})` (`test/src/helpers.py:207`).

Gate: full `task verify` green (the contract tests are ignored, the plumbing changes no bytes: `test_render_clients.py` and the golden fixtures pass unchanged).

## Parallelization

| Pipeline | Scope | Expected Files | Wave | Depends on | Marks | Status |
|---|---|---|---|---|---|---|
| P0 | proofs P1, P2, P3 (Q9); rulings R2, R4, R5; feeds C-008, C-009, C-013, C-014 | `.agents/research/research_native_vendor_keys_proofs_20261209.md` (new), `.agents/adr/adr_native_vendor_keys.md` (untracked until committed), `.agents/specs/design_native_vendor_keys.md` (untracked until committed) | 1 | — | | merged |
| RS | upstream-refresh step, C-015 | `.claude/skills/upstream-refresh/SKILL.md`, `.claude/skills/upstream-refresh/references/researcher-brief.md`, `.claude/skills/upstream-refresh/references/deep-pass.md` | 1 | — | | merged |
| NK1 | native model: C-001, C-002, C-005; S-006 (grammar half) | `src/install/native.rs` (new in CW), `src/install/native_classes.rs` (new in CW) | 2 | P0 | | merged |
| RN | render: C-003, C-004, C-009, C-013, C-014, C-017 (render half), C-018; S-001, S-002 (render half), S-003, S-004, S-008, S-009, S-010, S-011 | `src/install/render.rs`, `src/install/vendor_codex.rs`, `src/install/vendor_copilot.rs`, `src/install/vendor_opencode.rs`, `src/install/vendor_kilo.rs`, `src/install/vendor_cursor.rs`, `src/install/vendor_goose.rs`, `src/install/vendor_gemini.rs`, `src/install/vendor_droid.rs`, `src/install/vendor_antigravity.rs`, `src/install/vendor_claude.rs`, `src/install/vendor_qoder.rs`, `src/install/vendor_kiro.rs`, `src/install/vendor_junie.rs`, `src/export/stage.rs`, `test/tests/test_native_keys_render.py` (new), `test/tests/test_native_keys_upgrade.py` (new), `test/tests/test_derived_permission.py` (new), `test/tests/test_tool_limit_warnings.py` (new), `test/tests/test_goose_kilo_agents.py` | 3 | NK1 | hard | merged |
| CG | consent gate: C-006, C-007, C-017 (gate half); S-002 (consent half), S-005, S-012 | `src/hook/consent.rs`, `src/hook/policy.rs`, `src/hook/trust.rs`, `src/command/hook_consent.rs`, `src/command/consent/allow.rs`, `src/command/consent/revoke.rs`, `src/command/status.rs`, `src/command/uninstall.rs`, `src/tui/app.rs`, `src/install/installer.rs`, `src/install/client_target.rs`, `src/api/install_report.rs`, `test/src/consent_driver.py`, `test/tests/test_native_keys_consent.py` (new) | 3 | NK1 | hard, review | merged |
| BT | build scan and token: C-011, C-012; S-001 (build half), S-006, S-007 | `src/oci/features.rs`, `src/oci/annotations.rs`, `src/command/build.rs`, `src/command/release.rs`, `src/command/publish.rs`, `src/skill/local_pack.rs`, `src/api/build_report.rs`, `src/api/release_report.rs`, `src/api/publish_report.rs`, `test/tests/test_native_keys_build.py` (new), `test/tests/test_old_grim_native_keys.py` (new) | 3 | NK1 | review | merged |
| VG | verbatim-path gate: C-008 under owner ruling OD-1 (pre-shipment gate, R6) | `src/install/native_verbatim.rs` (new in CW), `test/tests/test_native_keys_verbatim.py` (new) | 4 | CG, BT | review | merged |
| DOC | docs and catalog: C-016 (docs half), C-014 changelog text | `docs/src/content/docs/agents.md`, `docs/src/content/docs/vendor-metadata.md`, `docs/src/content/docs/artifacts.md`, `docs/src/content/docs/configuration.md`, `docs/src/content/docs/stability.md`, `docs/src/content/docs/clients.md`, `docs/src/content/docs/upgrading.md`, `docs/src/content/docs/commands.md`, `docs/src/content/docs/json-interface.md`, `docs/src/content/docs/hooks.md`, `catalog/skills/grim-authoring/references/agent-spec.md`, `catalog/skills/grim-authoring/references/vendor-metadata.md`, `catalog/skills/grim-authoring/references/rule-spec.md`, `catalog/skills/grim-authoring/references/skill-spec.md`, `catalog/skills/grim-usage/references/troubleshooting.md`, `catalog/skills/grim-usage/references/updating.md`, `catalog/skills/grim-usage/references/publish.md`, `catalog/skills/ai-config-authoring/SKILL.md` | 5 | RN, VG | | merged |
| REC | records: C-016 (records half), D15, D16 | `.agents/adr/adr_structured_vendor_metadata.md`, `.agents/adr/adr_artifact_trust_model.md`, `.claude/rules/arch-threat-model.md`, `.claude/rules/arch-principles.md`, `.claude/tests/test_ai_config.py`, `.agents/upstream-watchlist.md`, `test/SUITE_FLOOR` | 5 | RN, VG | | merged |

RN joins three chains that were sequential anyway (merge and outputs, then the derived block that native sub-path keys merge onto, then the tool-limit warnings that share `render.rs`, `vendor_codex.rs` and `test_goose_kilo_agents.py`), so one pipeline loses no parallelism and keeps every file in one owner. VG starts only after owner ruling OD-1 (R6) and after CG (the gate it feeds) and BT (whose `scan` reports its build warnings). DOC and REC document and record what VG shipped, so they follow it; the branch ships after wave 5, which therefore waits for OD-1.

```mermaid
graph TD
  subgraph W1[wave 1]
    P0[P0 proofs]
    RS[RS upstream-refresh step]
  end
  CW[[CW contract wave]]
  subgraph W2[wave 2]
    NK1[NK1 native model]
  end
  subgraph W3[wave 3]
    RN[RN render]
    CG[CG consent gate]
    BT[BT build scan and token]
  end
  subgraph W4[wave 4]
    VG[VG verbatim-path gate]
  end
  subgraph W5[wave 5]
    DOC[DOC docs and catalog]
    REC[REC records]
  end
  P0 --> CW
  CW --> NK1
  NK1 --> RN
  NK1 --> CG
  NK1 --> BT
  OD1{{owner gate OD-1}} --> VG
  CG --> VG
  BT --> VG
  RN --> DOC
  VG --> DOC
  RN --> REC
  VG --> REC
```

- **Critical path:** P0 → CW → NK1 → RN → DOC for agent work (RN is the longest pipeline: eight steps); owner gate OD-1 → VG → DOC for wall-clock time.
- **Shippable after wave: 5** — the native lane, the consent gate, the derived block, the warnings, the verbatim path as ruled, docs and records. Waves 1 to 3 run without the owner; wave 4 waits for OD-1.
- **Under-parallelization:** NK1 is alone in wave 2 because RN, CG and BT all call its parser and class lookup; RN is one pipeline for the reason above; VG is small but must follow CG, BT and the ruling; RS is the only work with no code dependency and runs beside P0.

## Pipeline steps

Each step is one fresh agent: write the failing tests first (or remove the `ignore` from the step's contract tests), then implement, then run the step gate. Step gates are focused (`cargo test <module>`, `pytest -k <file>`); the full `task verify` runs at the last step of each pipeline. A step that edits a contract-wave file says so in its report. Steps cite spec sections for every text and value.

### P0 — proofs (first pipeline; no code is committed)

1. **P1.** Build the current branch tip (`cargo build`), run a throwaway registry with the test harness (`test/` zot fixture, or `pytest -k` on a scratch test file kept outside the repository), publish an agent whose frontmatter has a top-level `hooks:` mapping and a top-level `mcpServers:` mapping, install for claude and qoder, and record whether each key is in `.claude/agents/<n>.md` and `.qoder/agents/<n>.md` (commands, grim version, file excerpt).
2. **P2.** With the same harness: install an agent that sets `tools` for opencode with `GRIM_OLD_BIN` 0.17.0 (`test/src/old_grim.py`), run the current tip's `grim install --format json` on the shared `$GRIM_HOME`, and record the row status. Then apply a throwaway one-line change to the OpenCode agent render in a scratch worktree under `.agents/worktrees/` (removed afterwards), build it, run `grim install` again on the unchanged pin, and record the status (`unchanged` proves P2). Prove R4: remove the installed agent file, run `grim install`, and record that the file is rewritten by the current renderer and `grim status` reads not-modified.
3. **P3 (Q9, R2; may run as its own agent).** For each of Copilot CLI, Gemini CLI, Factory Droid and Antigravity: try to install the harness into a scratch prefix outside the repository and run one agent whose `tools` is `Read, Grep` with a prompt that needs a third tool; record whether the agent loaded, which tools it could call, and the harness version. Where the harness cannot be installed or authenticated, read its tool-list parser at a pinned commit (Gemini CLI is public) and record `not run: <reason>`; apply R2.
4. **R5.** Read OpenCode tag `v1.19.6` V1 permission defaults (agent and global; the `.env` read patterns, `doom_loop`, `external_directory`, `question`, `list`) and Kilo `7.8.44` `ConfigPermissionV1`; record key sets and default values with file and line at those tags.
5. Write `.agents/research/research_native_vendor_keys_proofs_20261209.md` (project research template) with every transcript excerpt. Update ADR › Proofs (outcome column), D12 (W11u for each harness P3 could not run; branch per harness it ran), D13 (confirm the R4 route text), spec §C7 (correct items 3 and 4 and the Kilo condition), spec §C11 (the W11 client list). Report a false P1 to the orchestrator, which marks gate P1-FAIL in this plan. Gate: no repository code changed (`git status` shows only the three `.agents/` files of this pipeline).

### RS — upstream-refresh step

1. Add the classification step to `.claude/skills/upstream-refresh/SKILL.md` Default run (after Collect): every newly found agent, skill or rule field of a harness gets class harmless or command-running per ADR D5's definition (including the value predicate for widening values and the "no descendant executes" check for an object-valued field) and a row in `src/install/native_classes.rs`; an unjudgeable field is reported as unknown. Add the Routing row (harmless is class b additive; command-running is class c). Put the detail in `references/researcher-brief.md` (Claims template, Handling) and `references/deep-pass.md` §1. Gate: `task claude:tests` (body budget, description budget, CSO checks).

### CW — contract wave (after P0)

1. Write everything listed under § Contract wave. Gate: full `task verify` green with the contract tests ignored; no rendered byte changes.

### NK1 — native model

1. Implement C-001 and C-002 in `native.rs` per spec §C1 and §C2: grammar, activation from the render context, second parse with the hardening of spec §C2 (tags and `<<` at any depth, non-string keys, single document), E1 to E4, E6, W6, W13, `toml_representable` (E5), `lands` (resolved landing, Antigravity per scope; OpenCode and Junie rules have no frontmatter), `consent_entry`. Unit tests from the spec tables first, including serde_yaml limit cases (repetition, depth, duplicate keys).
2. Implement C-005: the day-one tables of spec §C5 in `native_classes.rs`, the widening value predicate, extensible containers as unknown; tests T33 (no field in both lists; every vendor registry `KnownField.native` harmless; every client that renders a kind has a table or a documented "no table"). Implement `scan` (fields with class, W1, W2, the `description` warning). Gate: `cargo test native`, then full `task verify`.

### RN — render (hard)

1. **Merge.** Remove the `ignore` from the C-003 contract tests; unit tests T4 to T8 and the reserved-set and mixed-namespace tests in `render.rs`; then apply `merge_native` after typed lifting in the shared frontmatter seams (`project_skill`, `project_rule`, `project_agent`, `agent_frontmatter_block`, `render_agent_canonical`) and in every `agent_index` and `rule_index` that builds its own mapping (Kiro rules build after projection, `vendor_kiro.rs` ~362); strip only active native keys; an active artifact with a native key leaves the verbatim fast path; serializer errors propagate. Gate: `cargo test render`.
2. **Outputs.** C-004: Codex agents through `toml_edit::DocumentMut` (bytes unchanged without a native key), Copilot rule serialized from the merged mapping when a native key applies, W4 and W5 from the render context's landing (extend `every_pool_capable_vendor_renders_the_universal_skill_bytes` with a `native.*` key; Antigravity per scope; an auto-joiner beside a pool writer), install-side W12 refusing the client before any write; `grim export plugin` (`src/export/stage.rs`) prints the class warning of C-018. Gate: `cargo test vendor_`.
3. **Render acceptance.** `test_native_keys_render.py`: T9, T10, T11, T15 (same bytes under two manifests that differ only in the token, warm cache and offline included), T32 (golden bytes for a plain artifact and for an untokened artifact carrying `native.*`), golden bytes for `"*.env": ask` and a `no` string; `test_native_keys_upgrade.py`: a locked path source with plain `native.*` metadata, before and after upgrade (the named residual). Gate: `pytest -k native_keys`.
4. **Derivation table.** Remove the `ignore` from the C-009 contract tests; unit tests T20 (Write without Edit W14, Monitor W15, `Bash(git *)` W16, `mcp__gh.x__y` to `gh_x_y`, `Agent(a)` to `task`, empty `tools` W17) and T34 (settings `/permission/<tool>` keys a subset of `OPENCODE_V1_PERMISSION_KEYS`); implement `derive_permission` per spec §C7 as corrected by P0. Gate: `cargo test vendor_opencode`.
5. **Derived block.** Set the block in the OpenCode `agent_index` after typed keys and before native keys (C-003 order), and in Kilo's per the R5 condition; honour `derive_permission` from the render context and a native key at path `[permission]`. Flip the `tools`-drop tests (`vendor_opencode.rs:666-680`) and the Kilo drop warning; remove the stale "waits on `FieldType::Json`" comments (`vendor_kilo.rs:46,103`). Acceptance `test_derived_permission.py`: T16 (exact block incl. `external_directory` and `question`), T17, T18 (opt-out through `write_config(vendors=...)`), T2 (grim 0.17.0 install, current grim reports `unchanged`, the R4 route writes the block) and T31 (status not-modified after re-materialization); update the Kilo assertions in `test_goose_kilo_agents.py`. Gate: `pytest -k derived_permission`.
6. **Loader check.** With the `opencode` binary on this host (record its version), load a derived agent and record that allowed tools run and denied ones are refused, including an MCP name and a `.env` read; Kilo `not run` unless installed. Record the transcript in the step report and in the plan's Notes (evidence for the review record).
7. **Tool-limit warnings, tests.** `test_tool_limit_warnings.py`: T21 (agent with `tools`: W11 at build and install for Codex, Cursor, Goose, plus the P0 branch B or C clients, W11u for each harness P3 could not run) and T22 (skill with `claude.disallowed-tools`: W11s at build listing clients, at install per non-Claude client); update the Goose drop assertion in `test_goose_kilo_agents.py`.
8. **Tool-limit warnings, code.** Build-side warnings in the render validators (`validate_agent_metadata`, `validate_namespaced_metadata`), install-side texts in the vendor `agent_index` functions and the skill path; the copilot, gemini, droid and antigravity vendor files change only for their W11 or W11u text. Gate: full `task verify`.

### CG — consent gate (hard, review)

1. **Gate plumbing.** Acceptance T23 to T26 in `test_native_keys_consent.py` first; then a new gated class at the consent sites of the discover file § 1 (`is_gated`, `GATED_KINDS`, `config_consent_keys`, `consent_flag_on`, `reviewed_consent_keys`, disclose list, `ConsentPolicies`, messages W8 to W10, allow and revoke wording, `uninstall.rs`), entries spelled by `native::consent_entry`; gated fields are the native fields of `native::scan` that `lands` keeps for the client, plus `native_verbatim::verbatim_gated_keys`; harmless fields never consult the ladder. Gate: `cargo test consent`.
2. **Install outcome.** Evaluate the gate before the integrity short-circuit; skip the gated client only, fill `clients_skipped`, keep the row's artifact-level `status`; on withdrawn consent (revoke, flag off, `--no-trust-workspace`, drift to a new gated field) remove the unmodified managed output for that client and warn on a modified one. Tests: mixed and all-skipped rows, revoke, flag off, explicit deny, drift after a successful install (S-012). Gate: `pytest -k native_keys_consent`.
3. **Prompt and status.** One shared prompt per command (`ConsentNoun` gains native fields; extend `consent_driver.py`), T27 and T28 (field-set drift asks again); `grim status` reads `gated` when every selected client is gated and the existing unproven wording for an unfetched package; the TUI seam if it enumerates kinds (`src/tui/app.rs`). Gate: full `task verify`.

### BT — build scan and token (review)

1. Append `NATIVE_KEYS_FEATURE` to `KNOWN_FEATURES`; stamp it in `annotations_for_{skill,rule,agent}` exactly when `scan` finds a native key (unit T35, merged with `dependencies`).
2. Acceptance `test_native_keys_build.py` first (T12, T13, T30: E1 to E7 exit 65 for each kind through `grim build`, `grim release`, `grim publish --dry-run` and a dev install; the stderr lines; `native_fields` content, order, `[]`), then call `scan` and `native_verbatim::verbatim_warnings` from `validate_and_pack` and `local_pack.rs`, map errors to `metadata_invalid` (exit 65), print the lines in plain output only, fill `native_fields` on the build report, the release report and each publish item.
3. `test_old_grim_native_keys.py`: T14 for each kind (grim 0.17.0 refuses a tokened skill, rule and agent with "update grim", the `test_old_grim_mods.py:352-367` pattern). Gate: full `task verify`.

### VG — verbatim-path gate (review; after owner ruling OD-1)

1. Acceptance `test_native_keys_verbatim.py` first (T29 for the ruling: under A an agent with a top-level `hooks:` is skipped for Claude and Qoder without consent and installs after consent; under B only command-running keys skip and unknown keys warn; under C every key installs and build and install warn with the key and its class; message ids per spec §C11).
2. Implement `verbatim_gated_keys` and `verbatim_warnings` in `native_verbatim.rs`: classify `extra` keys on the Claude and Qoder verbatim path with the C-005 tables (keys grim models are never classified). Record in the plan's Notes which ruling shipped. Gate: full `task verify`.

### DOC — docs and catalog

1. Docs per spec §C12 and ADR D13: `agents.md` (Limitations rewritten, emit matrix OpenCode and Kilo rows, the Codex, Cursor and Goose warning, the verbatim path as VG shipped it), `vendor-metadata.md` (the native lane beside typed keys, the `|` block rule, "`native.<client>` alone is not supported", the July-ADR citation at `:302` replaced), `artifacts.md`, `configuration.md` (both keys; the opt-out acts at the next materialization), `stability.md` (Unstable entry for `native.*`, class tables, the flag; the named residuals), `clients.md` (gap entries with explicit `{#id}` anchors), `commands.md` (`native_fields`, build lines, `clients_skipped`), `json-interface.md` (both JSON fields; `class` is an open set), `hooks.md` (the consent record covers native fields; a CI line asserting an empty `clients_skipped`), `upgrading.md` (derived block at next materialization, the R4 route, the opt-out, the verbatim-path change as ruled). Each page keeps its `doc_type` declaration; no prose sentence over 25 words.
2. Catalog drift: `grim-authoring` references (`agent-spec.md`, `vendor-metadata.md`, `rule-spec.md`, `skill-spec.md`), `grim-usage` references (`troubleshooting.md`, `updating.md`, `publish.md`) and `ai-config-authoring/SKILL.md`. Record the changelog text of spec §C12 (no single forcing command; the R4 route; the residuals; the verbatim path as ruled) in this plan's Notes for the release's `changelog` skill run. Gate: `task docs:check`, `task catalog:verify`, full `task verify`.

### REC — records

1. Supersession (D16): `adr_structured_vendor_metadata.md` status line, `**Superseded by:** adr_native_vendor_keys.md`, changelog row; index row for `adr_native_vendor_keys.md` in `.claude/rules/arch-principles.md`; remove the old file from `_MISSING_INDEX_ROW_ALLOWLIST` in `test_ai_config.py` only if it gains a row.
2. Amendments (D15) verbatim from ADR › Amendments into `.claude/rules/arch-threat-model.md` (I2) and `adr_artifact_trust_model.md`, with the verbatim-path paragraph matching the ruling VG shipped (under C: the path stays outside the gate, said plainly). Watchlist rows `:20` and `:129` (permission now authorable; derived block); `:49` unchanged. Raise `test/SUITE_FLOOR` to the count the merged branch collects. Gate: `task claude:tests`, full `task verify`.

## Testing strategy

Spec › Test catalogue T1 to T57 is the coverage list; each T id is assigned to a step above (T1 and T3 are P0's proof runs P1 and P3, not catalogue tests, and P0's run P2 precedes the persistent T2; T19 in CW; T33 in NK1; T2, T4 to T11, T15 to T18, T20 to T22, T31, T32, T34 in RN; T23 to T28 in CG; T12 to T14, T30, T35 in BT; T29 in VG; T36 is every gate; review-pass tests: T57 in CW; T41, T43, T47, T48, T49 in NK1; T37, T38, T39, T42, T44, T45, T46, T53, T54, T55, T56 in RN; T50, T51, T52 in CG; T40 in BT). REC raises `test/SUITE_FLOOR` once, at the end; no new skip or xfail. Text I/O in tests always names `encoding` and `newline` (`test_text_io_hygiene.py`).

## Rollback plan

Every pipeline merges as its own commits onto the branch; a pipeline that fails review is reverted by its commits without touching the others (CW stubs stay, unused). After release, a consumer turns the derived block off with `derive_permission = false`, and the native lane is inert for any artifact without the token.

## Risks

| Risk | Mitigation |
|---|---|
| P1 false: CD-1 rests on a path that does not exist | P0 runs it first; gate P1-FAIL reshapes VG |
| OD-1 not ruled in time | waves 1 to 3 finish without it; VG, DOC and REC wait (R6), so nothing ships a misstated path |
| Consent withdrawn but a gated agent file stays loaded | CG step 2 removes the unmodified managed output before the integrity short-circuit |
| A harmless parent hides an executing child | extensible containers classify unknown; the RS step records a descendant check per object-valued field |
| P3 harnesses cannot be run on the host | R2: an unproven harness gets the hedged W11u text, never a claim |
| Pool byte divergence | C-004 drops native skill keys on pool writers; the pool byte test is extended with a `native.*` key |
| Derived block widens via many-to-one names or loses the `.env` guard | W14 names the widening; R5 checks the `.env` defaults at source before tests freeze |
| A later version of a consented package adds a second gated field without a prompt | stated residual (T1/I5) in the D15 amendment; T28 pins the behaviour |
| Hot files (`installer.rs` 11136 lines, `render.rs`) | each has exactly one owning pipeline (CG, RN) |

## Notes

- Changelog text for the release's `changelog` skill run is filled in by DOC step 2.
- **Changelog text (for the release changelog run).** Native vendor keys: a skill, rule or agent now carries any harness field grim does not type as `metadata` key `native.<client>.<path>`, with a YAML value (use a `|` block for exact bytes). A package with such a key carries the `native-keys` feature token, so a grim that predates it refuses the package with exit 65 and an "update grim" message. Fields that run commands, or that grim has not classified, install only with `[options.experimental] native_keys` plus workspace consent; harmless fields install freely. `grim build`, `release` and `publish` list each field in an always-present `native_fields` array, and `install` and `update` report skipped clients in an always-present `clients_skipped` array. OpenCode and Kilo agents now get a `permission` block derived from the common `tools` field (opt out per client with `options.vendors.<opencode|kilo>.derive_permission = false`). Codex, Cursor and Goose agents with `tools` warn that the client cannot limit tools, and Copilot, Gemini, Droid and Antigravity warn that the names are passed as written. **Security tightening:** on Claude Code and Qoder, a top-level agent key that runs commands (`hooks`, `mcpServers`, `permissionMode: bypassPermissions`) or that grim has not classified is no longer copied without consent. To keep it, set `grim config set options.experimental.native_keys true` and consent with `grim consent allow` (or `--trust-workspace` for one run); otherwise remove the key. Harmless keys such as `color` are unaffected, and an older grim still installs such an agent as before. Upgrade notes: no single command re-materializes every intact output, so the derived block and the opt-out reach an installed agent when it is next written (`grim update <name>`, or remove the installed file and run `grim install`; `--force` rewrites only drifted files). Residuals: `grim build` now exits 65 on a source with an invalid `native.<client>` key, and a locked path source or dev install with plain `native.*` metadata activates it on upgrade. `question: allow` in the derived block widens OpenCode's default `question: deny` for an agent run as the primary.
- Adversary and panel findings, and the deferred list, are recorded in § Review record.
- **Proofs (P0, 2026-12-09):** P1 true: a top-level `hooks:` and `mcpServers:` reach `.claude/agents/` and `.qoder/agents/` verbatim today, under grim 0.17.0 too, so CD-1 stands and gate P1-FAIL does not apply. P2 true: an unchanged pin reports `unchanged` after a renderer change. R4 true: removing the file and running `grim install` re-renders it; `grim status` reads `installed` (per output file). P3: no harness ran (none installed), so per R2 copilot, gemini, droid and antigravity get W11u. R5: OpenCode v1.19.6 keys equal the const; Kilo 7.8.44 contains them. Evidence: `.agents/research/research_native_vendor_keys_proofs_20261209.md`.
- **OD-1:** recorded in the decision queue as `d01M9EABY0642FVM9VHKA0BZZKV` (two-way, proceeding on its recommendation): VG ships option A. Every VG commit carries `Hex-Assumes: d01M9EABY0642FVM9VHKA0BZZKV`.

### Execution decisions (unattended run, orchestrator)

Each: situation; ruling; alternative.

- **X1 Landing shape.** The commit guard (`.claude/hooks/pre_commit_verification.py`) admits a commit only with a full `task verify` stamp under 300 s old in the committed tree, and ignores `--no-verify`. Ruling: worker worktrees are edit-only; the orchestrator copies a pipeline's files onto this branch, runs the full gate here, and commits there, so pipelines land as direct commits, not `--no-ff` merges. Alternative: commit through `hex worktree commit`, which the guard does not inspect; rejected as dodging the guard.
- **X2 Red base gate.** `task claude:tests` failed on the base commit (vendored skill `hex-diagram` unlisted; no ADR index row for this ADR). Ruling: fixed in one `chore` commit, pulling the index row forward from REC step 1. Alternative: wait for REC; rejected, since no commit could pass the guard meanwhile.
- **X3 TMPDIR.** Another session removed `$HOME/.cache/grim-tmp` during a gate run. Ruling: gates here use a private `TMPDIR` outside `/tmp`; `$HOME/.cache/grim-tmp-duo` was removed the same way, so the gate now uses `$HOME/.local/state/duo-verify-tmp`. Alternative: the shared directory, which failed every tempdir test.
- **X4 CW overlap.** Ruling: CW started beside P0, without the §C7 const values and contract tests, which RN step 4 writes after P0's correction. Alternative: CW strictly after P0; it gains nothing, since only §C7 depends on P0.
- **X5 P3.** No harness was installable without installing a client. Ruling: W11u for all four (R2). Gemini source shows a Claude-named `tools` entry fails the agent schema (branch C by source, not run); a live run is deferred. Alternative: branch C text for Gemini from source alone; rejected by R2.
- **X6 Kilo block.** Kilo drops the catch-all when it evaluates `external_directory`, so a derived `ask` would only narrow Kilo's own allow-list. Ruling: Kilo derives from the shared const but omits `external_directory`. Alternative: identical block for both; a no-op at best for Kilo.
- **X7 `list`.** `list` is inert in OpenCode v1.19.6 (no tool asks it). Ruling: keep `list: allow` (harmless, forward-compatible). Alternative: drop it from the block.
- **X8 Activation in NK1.** NK1 runs alone in wave 2, and CW left `native_active` a constant `false`. Ruling: NK1 also derives it at staging, fetch, MCP render and export (`native::native_active_for`), reading the token off the one manifest fetch the layer fetch already makes (a bounded status run counts every fetch). Alternative: leave activation to RN; rejected, since NK1's tests could not then reach an active render.
- **X9 Key order of the new report arrays.** CW put `clients_skipped` mid-row in the update and add reports, which broke the frozen key order (C-013 tests). Ruling: appended last on every row, after `plugin` and `abandoned_entries`; acceptance key pins updated. Alternative: mid-row placement; rejected by Principle 9.
- **X10 RN split.** RN has eight steps. Ruling: steps 1-3 run beside CG and BT in wave 3; steps 4-8 run as a second agent once steps 1-3 land, since they share `render.rs`. Alternative: one agent for all eight; rejected as too long for one context.
- **X11 Workers do not run pytest.** Briefs allow workers only `cargo check` and narrow `cargo test` on the shared target dir. Ruling: workers write acceptance tests; the orchestrator runs them in the merged tree and returns failures to a fixer. Alternative: a target dir per worktree; rejected for build time and disk.
- **X12 Warning texts.** `native::scan` worded W6, W13 and W18 differently from spec §C11. Ruling: the spec text is the contract; `scan` now emits it verbatim. Alternative: amend the spec to the code's wording.
- **X13 Auto-joiner W5.** A dev install with Codex and Cursor writes the pool once, from the pool writer's render, so Cursor never renders and its W5 never prints (spec §C4 wants it). Ruling: the acceptance test is held back from RN steps 1-3 and handed to RN steps 4-8 with the fix. Alternative: land the failing test; rejected, the gate must stay green.
- **X14 BT test fixes.** The worker's publish manifest named `host/prefix` as `registry` (a bare host is required), and its Claude-rule case expected `model` harmless (spec §C5 lists only `paths`). Ruling: fixed in the tests; `test/taskfile.yml` gains the new old-grim module, which the suite's own guard requires. Alternative: none.
- **X15 Token check made black-box.** The contract wave's config-keys test read `src/oci/features.rs` to prove the token name. Ruling: once BT shipped the token, the test releases a skill with a native key and reads `com.grimoire.requires-features` off the manifest. Alternative: keep the source read; rejected as testing text, not behaviour.
- **X16 CG known limits (deferred).** The TUI install paths build a native policy with no record entries, so a gated registry package there skips (fails closed) and the TUI has no native prompt; `grim add` does not fill `clients_skipped` on its row (install and update do). Ruling: deferred, recorded for review. Alternative: extend CG now; deferred because the TUI seam is outside CG's tested surface.
- **X17 W21 flag-off tail.** Spec §C11 gives W21 one tail (consent allow or --trust-workspace) for every cause. Ruling: with the flag off the line keeps W21's head and ends with the `config set options.experimental.native_keys true` command, as W10 does, because consent alone cannot install it. Alternative: the single W21 tail; rejected, it names a step that does not help.
- **X18 Verbatim agents in the consent prescan.** A verbatim-only agent carries no `native-keys` token (it installs on 0.17.0 today), so CG's token-filtered prescan never asked about it. Ruling: every registry agent is a native candidate (`native_candidate` takes the kind), so the prescan, `grim consent allow` and `status` scan its verbatim keys; the token filter stays for skills and rules; no token is stamped for verbatim keys. The prescan does not filter by selected client (no client parameter reaches `native_packages`), so a tokenless agent with `hooks:` is prompted even when neither Claude nor Qoder is selected; install-time skips still filter by client.
- **D-1 Deferred: pack-time W11s on a dev install.** A dev install packs its source first, so the build-time W11s line lists every non-Claude client even under `--client claude` (`src/skill/local_pack.rs`). Deferred to review: harmless noise, not a wrong write.
- **X20 Review fix pass (review call 1 plus the codex adversary).** Fixed: native consent now refuses a relative, in-workspace or shared `GRIM_HOME` (new `NotArmedReason::GrimHomeRefused`); the global config's insecure hosts are read when only `native_keys` is on; `consent allow` opens no store on a fresh home and names packages it could not read; a no-op install re-scans carriers from the store only (new `OciAccess::store_only`) and warns once on a miss; `outputs_pending` leaves out gated clients; `grim publish` checks every native key before the first push; Droid agents render native keys; build prints W3, W4 and W5; a `,` in a native path segment is refused at build (consent entries join fields on `,`); a value one client cannot hold skips that client (W12, `native-value-invalid`) instead of failing the artifact; a parameterized MCP entry in `tools` is dropped with W16 instead of widening. Rulings where the spec is silent: the `,` refusal text is new (no E-code in §C11); `grim fetch --vendor` and export still fail on a refused native value, since that render was asked for; the re-scan warning carries no remedy clause. Alternative: stamp the token for verbatim keys; rejected, it would make 0.17.0 refuse agents it installs today.
- **Fix run F1 to F6 (closing review `review_hex-agent-opencode-permission-fe2f5834.md`, owner fix set).** Decisions taken in the run, each situation; ruling; alternative:
  - **Y1 Same false claim outside the named files.** The trust ADR (two "stays prohibited" lines, the box, the history row) and `arch-threat-model.md` I2 also called the verbatim gate an owner ruling. Ruling: corrected in the F6 commit to "shipped on queue record `d01M9EABY0642FVM9VHKA0BZZKV`, owner confirmation pending at merge". Alternative: leave them; rejected, a record would keep the claim F6 removes.
  - **Y2 W16 text for a guard collision.** The spec's W16 text says the key "stays denied", which a skipped `doom_loop` (kept at `ask`) is not. Ruling: reuse the spec text unchanged, as the fix set says. Alternative: a new warning text; rejected, it would add a message the spec does not list.
  - **Y4 F5 commit type.** The skill and rule consent tests passed on the current code, so the gate already covered both kinds and no Rust changed. Ruling: committed as `test:`, not `fix:`. Alternative: `fix:` as the fix set planned; rejected, no behaviour changed.
  - **Y5 F4 red proof.** The F4 worker wrote the fix before running its tests. Ruling: the red proof came from withholding the fix inside `RenderContext::preview` (both tests failed), then restoring it. Alternative: rerun from a reverted tree; not worth a second release build.
  - **Fix review (one sonnet round over `94621b0a..ef5f498f`).** Fixed: the consent scan read the staged document as strict UTF-8, so one stray byte made it see no gated field while the renderers decode lossily and still wrote the field (fail-open, `grim_render` and install); the `grim_render` refusal now escapes publisher-chosen names. Listed, not fixed (outside the fix set or pre-existing): skill and rule top-level frontmatter keys are copied verbatim and not gated (not a regression; the ADR covers agents only for the verbatim path); a `,` inside a verbatim top-level key can alias a two-field consent entry (hardening); W16 wording for a guard key (Y2); bundle add `[]` (Y3); `key == "*"` in the guard check is unreachable; a degraded fetch scope renders previews with no vendor options; no `grim_render` test for skills, rules or Qoder.
  - **Y3 `clients_skipped` on a bundle add.** An add row stands for its target; a bundle has no install row of its own, and a `ClientSkipped` entry names no artifact. Ruling: the row carries the target's own skips; a bundle add keeps `[]`. Alternative: merge the members' skips; rejected, the merged list cannot say which member was skipped.
- **X19 Status store guard.** CG's status path opened the store for every native carrier, which created `$GRIM_HOME/blobs` and friends on a home that never fetched (two record-cache status tests). Ruling: open it only when `$GRIM_HOME/blobs` exists. Alternative: none.
- **Issue #470 closure (2026-12-15), the minor gaps left by native vendor keys.** Decisions, each situation; ruling; alternative:
  - **X21 TUI notice.** Closed by change (X16's TUI part): the TUI status line and the "Skipped" notes panel name the kind, the artifact, the client, the gated fields and the reason slug. The TUI still asks no native consent.
  - **X22 Consent scan filters by selected client.** Closed by change; reverses the X18 limit. Owner decision 2026-12-15. `install`, `install <path>`, `update` and `add` ask about a package only when a selected client (`--client` or detection) lands one of its gated fields. `grim consent allow` stays unfiltered and covers every declared package. Whole packages are dropped, a kept package keeps its entry; the record write is a union, so an earlier grant survives a run with other clients.
  - **X23 Bundle `grim add` keeps `clients_skipped: []`.** Closed by decision, Y3 is final. Owner decision 2026-12-15. Documented in `json-interface.md`.
  - **X24 Dev-install tool-limit line.** Closed by change for the skill line (D-1): the pack step no longer lists every non-Claude client; the install prints the line per installed client. The agent lines stay at pack time because `'tools' is empty; no permission block is derived` (W17) has no install-time twin; splitting only some lines was not worth it.
  - **X25 Guard-collision wording.** Closed by change; amends Y2. An MCP tool whose key collides with a guard (`doom_loop`, `external_directory`) warns "is a permission guard and is not widened for <client>" with the `native.<client>.permission.<key>` key to allow it; the spec's W16 row carries the variant.
  - **X26 Degraded fetch scope reads the global vendor options.** Closed by change: `fetch`, `describe` and the MCP `grim_fetch` and `grim_render` tools honour the global `[options.vendors.*]` table when no scope resolves.
  - **X27 Export warns for gated top-level agent keys.** Closed by change: the plugin-trust warning also covers `hooks` and `mcpServers`, which Claude and Qoder copy verbatim.
  - **X28 `grim_render` tests.** Closed by tests: the gated-field refusal is pinned for a skill and a rule (`native.claude.hooks`, claude) and for a verbatim `hooks:` agent rendered for Qoder. All three refused on the unchanged code; no defect found.
  - **X29 `hook` to `command` module cycle.** Closed by refactor: `command::status::cause_from_refusal` moved to `ArmRefusal::cause()` in `src/install/hook_registrar.rs`; `src/hook/` names `crate::command` in doc comments only.
  - **X30 `E8` for the `,` refusal.** Closed by change; closes X20. Spec §C11 gains the row, the code and tests carry the id; the message text is unchanged. The ADR lists reading "E1 to E4, E6, E7" name the errors that fail a formerly passing build, not the full set, and stay as written.

## Review record

One round, plan-artifact scope, 2026-12-09: `reviewer` focus spec (sonnet), panel `architect` and `researcher` (sonnet), cross-model adversary (`codex exec -m gpt-6.1-sol`, read-only sandbox; the configured `codex:rescue` skill is not installed on this host, so the direct call named in `hex.md` › Preferences ran). Adversary: 1 of 1 ran. Researcher findings: [`research_native_vendor_keys_plan_gapcheck_20261209.md`](../research/research_native_vendor_keys_plan_gapcheck_20261209.md).

Verdicts: spec reviewer "ready with fixes" (2 Block, 13 Warn); architect "do not approve yet" (3 Block, 9 Warn); researcher no Block (6 Warn); adversary 7 Block, 5 Warn. Every Block was fixed in the one fix application (ADR, spec, this plan); Block findings that agreed across seats were merged:

| Finding (seats) | Fix |
|---|---|
| No route carries the token, the opt-out or the landing to the renderers (spec, architect, adversary) | CW freezes a render context through staging and every render caller (C-017) |
| BT, CG, RN missed files they must edit (spec, adversary) | Expected Files completed: report structs, `uninstall.rs`, `tui/app.rs`, Kiro, Junie, Claude, Qoder vendors, export |
| Native keys could overwrite `name` and break rebinding (architect) | reserved set, E6 |
| Option C as an unruled default leaves the gate bypassable and substitutes a ruling (architect, adversary) | R6: OD-1 is a pre-shipment gate; VG, DOC, REC wait |
| Revoked consent leaves a gated agent loaded (adversary) | gate before the integrity short-circuit, managed output removed (S-012) |
| Extensible containers and widening values pass as harmless (adversary, architect, researcher) | containers unknown; value predicate for `bypassPermissions`, `danger-full-access`, `never` |
| Per-client skip misreports the artifact row (adversary) | additive `clients_skipped`, row status keeps its meaning |
| Contract tests fail the intermediate gates (adversary, spec) | contract tests ignored with the owning step; focused step gates; CW gate full verify |
| Serializer errors, `<<`, non-string keys, tags at depth (researcher) | spec §C2 hardening; Codex through `toml_edit` |
| Derived `"*": deny` denies `external_directory` (researcher) | `external_directory: ask`; `question: allow` justified; Kilo conditional on R5 |

Deferred findings (need human judgment, not blocking):

- Consent residual for hooks stays as it is (the field-set entry closes it for native fields only); aligning hooks is the owner's call.
- The typed keys `claude.permission-mode` and `codex.sandbox-mode` still pass widening values ungated (ADR › Deferred); the native lane gates the same values.
- Loader-level proof for Kilo is `not run` unless a Kilo binary is installed; RN step 6 records it.
- `grim export plugin` includes command-running fields with a warning, relying on the receiving harness's plugin trust (C-018); an owner may prefer a refusal.
