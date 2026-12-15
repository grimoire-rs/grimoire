# ADR: Native vendor keys for agents, skills and rules

<!--
Architecture Decision Record
Owner: Architect (/hex-architect), written inside /hex-plan (xhigh)
Handoff to: Builder, Security Auditor
Companion spec: .agents/specs/design_native_vendor_keys.md (field-level contracts, test catalogue)
-->

## Metadata

**Status:** Proposed
**Date:** 2026-12-09
**Deciders:** Michael Herwig (maintainer)
**Beads Issue:** N/A (grimoire-rs/grimoire#464)
**Related PRD:** `.agents/discussions/agent-opencode-permission.md` (ratified 2026-12-09, 41 settled items; this ADR is bound by them)
**Tech Strategy Alignment:**
- [x] Decision follows Golden Path in `.claude/rules/product-tech-strategy.md` (Rust 2024, Tokio; no new dependency: `serde_yaml` 0.9 parses and re-serializes, `toml_edit` 0.25, already a dependency, writes the Codex table)
- [ ] OR deviation justified in Rationale section
**Domain Tags:** security | integration | api
**Supersedes:** `adr_structured_vendor_metadata.md` (Proposed 2026-07-17, never accepted). The plan marks that file; this ADR does not edit it.
**Superseded By:** N/A

## Context

An agent artifact cannot carry OpenCode's per-agent `permission` object
(grimoire-rs/grimoire#464). The OpenCode and Kilo renders also drop the
common `tools` field, so an agent limited on Claude Code installs
unlimited on OpenCode. The owner widened the ask: one general mechanism that
lets an author pass any harness field grim does not type, for agents,
skills and rules, without waiting for a grim release per upstream key.

Facts this decision rests on (all read from source on 2026-12-09, see
`.agents/research/research_native_vendor_keys_plan_discover_20261209.md`):

- `metadata` is a `BTreeMap<String, String>` on all three kinds
  (`src/skill/agent_frontmatter.rs:59`). A `<client>.<field>` key whose
  prefix is a known client is projected per vendor (`partition_metadata`,
  `src/install/render.rs:266`); an unknown own key warns and drops
  (`render.rs:293-305`); a foreign key drops silently (`:311-313`).
- `native` is not a client name, so a key `native.opencode.permission`
  is **plain metadata today**: it reaches every client's file as a string.
- The shared skill pool (`.agents/skills`) demands byte-equal files across
  its members (`src/install/vendor.rs:589-625`); the default writers
  (codex, gemini, zed, amp, agents, goose) cannot leave it.
- Codex agents are TOML from a fixed flat struct (`src/install/vendor_codex.rs:567-636`).
- OpenCode and Junie rules carry no frontmatter; Copilot's rule renderer is
  hand-written and drops non-string values (`vendor_copilot.rs:565-590`).
- Claude and Qoder write the canonical agent file verbatim, `extra`
  included (`vendor_claude.rs:607-614`, `vendor_qoder.rs:289-292`), so a
  top-level `hooks:` reaches `.claude/agents/` ungated (source-read, proof P1).
- `grim install` reports `AlreadyInstalled` without comparing to a fresh
  render (`src/install/installer.rs:2209-2211`, proof P2).
- Feature tokens (`src/oci/features.rs:18`) are checked for every kind
  by every reader (`src/fetch.rs:361`, `src/resolve/graph.rs:728`,
  `installer.rs:3087`); no skill, rule or agent path stamps one today.
- The consent record keys `<binding>@<registry>/<repository>` with no kind
  (`src/hook/consent.rs:171-174`), gated kinds are hook, settings, mod
  (`consent.rs:182-188`).
- No config `Bool` defaults to on; per-vendor `Option<bool>` is the
  precedent (`VendorOptions.shared_skills`, `src/config/declaration.rs:384-404`).
- No route carries manifest data to a renderer: `MaterializeRequest` and the
  `skill_index` / `agent_index` / `rule_index` calls hold none, and the layer
  fetch returns bytes only (`installer.rs:~3040-3060`). Plan review found it;
  D17 adds the route.

## Decision Drivers

| # | Driver | Weight |
|---|---|---|
| W1 | Principle 9: no breaking change to a shipped artifact, surface or install | 5 |
| W2 | Security: nothing that makes a harness run commands reaches it without workspace consent (I4, T1, T3) | 5 |
| W3 | Adoption: a new upstream field works on the grim release that ships this and every later one, no registry row | 4 |
| W4 | One shape, one merge rule, one gate across agents, skills, rules | 3 |
| W5 | Determinism: output never depends on key order in the source file | 3 |
| W6 | Smallest change to the render code (KISS, no new dependency) | 2 |

## Industry Context & Research

**Research artifacts:** the seven listed under the discussion's `## Research`
plus `research_native_vendor_keys_plan_discover_20261209.md`.
**Trending approaches:** a reserved first-party lane beside the neutral
core (OpenAPI `x-`, PEP 621 `[project]` + `[tool.*]`, rulesync's per-target
section spread). Kubernetes Ingress annotations show the failure mode of an
untyped lane with no classification: it eroded into typed fields.
**Key insight:** the passthrough is safe only if grim still knows *which*
passed field makes a harness execute something. Hence the three classes and
the consent gate, not an allowlist.

## Considered Options

The authoring shape (`native.<client>.<path>` string keys in `metadata`,
YAML second parse) is ratified and not re-opened here. The options below are
for the questions the ratification left to this ADR. Scores are weighted
1 (poor) to 5 (good) against W1..W6; the full option set per question lives
in the decision it belongs to.

### Option 1: Activate the prefix for every artifact

**Description:** from the shipping release on, every `native.<client>.*`
metadata key is a native key, whatever grim built the artifact.

| Pros | Cons |
|------|------|
| Simplest install rule | Changes installed bytes of any published artifact that already carries such a key (W1 break) |
| No dependency on the token | An old artifact can enter the consent gate and stop installing |

Score: W1 1, W2 4, W3 5, W4 5, W5 5, W6 5 = 77.

### Option 2: Activate the prefix only under the `native-keys` feature token (chosen)

**Description:** `grim build` stamps `native-keys` whenever a key matches
the grammar; install treats `native.*` keys as native only when the
manifest lists the token, otherwise as plain metadata exactly as today.

| Pros | Cons |
|------|------|
| Every published artifact keeps its bytes and its behaviour (W1) | Two code paths for one key spelling |
| The token is required anyway, so a grim that predates this refuses with "update grim" | A hand-pushed manifest without the token gets plain metadata (harmless: a string in `metadata`) |

Score: W1 5, W2 5, W3 5, W4 5, W5 5, W6 4 = 108.

### Option 3: A new top-level frontmatter block (`rs.grimoire.clients.<c>.raw`)

**Description:** the shape weighed and set aside in the discussion.

| Pros | Cons |
|------|------|
| No string-in-YAML | Owner set it aside; a reserved top-level key cannot be taken back |
| | Breaks the Agent Skills `metadata` contract for skills (skills-ref rejects unknown top-level keys) |

Score: W1 4, W2 4, W3 5, W4 3, W5 5, W6 2 = 89.

## Decision Outcome

**Chosen Option:** Option 2, with decisions D1..D23 below.

**Rationale:** it is the only option that is additive for every shipped
artifact and still turns an old grim's silent drop into "update grim".

### Decisions

Each decision states its Principle 9 reading. "Additive" means: a shipped
artifact, config, lock, JSON report or exit code behaves as before.

#### D1. Key grammar

A native key is a `metadata` key `native.<client>.<seg>(.<seg>)*` where
`<client>` is a `ClientTarget` name that reserves a namespace (every client
except `agents`, the `KNOWN_NAMESPACES` set) and each `<seg>` is one or more
characters other than `.`. `native.<client>` with no segment is refused at
build (exit 65, D10); an empty segment (`native.opencode..x`, trailing dot)
is refused the same way. A `,` inside a segment (`native.claude.a,b`) is
refused at `grim build`, `release` and `publish` (exit 65), because consent
entries join field names on `,`. `native.<x>.*` with `<x>` no known client stays
plain metadata and warns at build ("names no client grim knows"). A path
segment cannot contain a dot, so a dotted harness key is written inside its
parent's value. Lists are set whole; there is no list index segment.
Dotted segments have no escape, now or later (D23). Principle 9: additive
for every published artifact (D2 keeps untokened artifacts unchanged).
**Build-side residual:** E1 to E4, E6, E7 make `grim build` exit 65 on a source that
built before, for example one that carries `native.opencode: x`. The
published artifact is untouched; the author's next build fails with the
message. Named in the stability entry and the changelog (spec §C12).

#### D2. Feature token `native-keys` (Q10)

One token for all three kinds. `annotations_for_skill`, `_for_rule`,
`_for_agent` stamp it through `add_feature` when the frontmatter holds a
D1 key; `release`/`publish` keep it. A reader without the token refuses
(65, "update grim") at the three existing reader seams. Install treats
`native.*` keys as native **only** when the manifest lists the token; else
they stay plain metadata, byte for byte as today (answers B2). Local path
sources and dev installs are packed by the running grim, which stamps; D17
says how the render knows. The token has a revision policy (D23).
Principle 9: additive for registry artifacts; `KNOWN_FEATURES` is
append-only. Path-source residual: D17.

#### D3. Second parse

The string value is parsed with `serde_yaml` 0.9 as one YAML document.
Any YAML value is allowed (mapping, sequence, scalar, null). An empty or
whitespace-only value is YAML null. A parse error is exit 65 at build and
publish (`metadata_invalid`, `src/command/build.rs:641-647`), with the
parser's line and column. Guidance, in docs and in the error text: a value
that is not a plain word goes in a `|` block exactly as the harness file
holds it, because an inline quoted value loses its quotes in the first
parse (`"1.10"` arrives as the number 1.1). Tags, merge keys, non-string keys and
serializer errors are handled by D18. Principle 9: additive.

#### D4. Merge rule

For one (artifact, client): (1) the renderer builds the document as today
(common fields, then typed `<client>.*` keys, which already replace common
fields); (2) the derived block, if any (D8), is set at its field; (3) native
keys for this client apply, sorted by segment count ascending, then by key
bytes. Each key replaces the node at its path and nothing else; missing
intermediate mappings are created; an intermediate that is not a mapping is
replaced by one and the discarded value is reported (build warning, install
warning, never an error). A replaced key keeps its position; a new key is
appended in apply order. Precedence is therefore common < typed < derived <
native, the same for every client. Algorithm and edge cases: spec §C3. A native key cannot set a reserved
field (D18). Principle 9: additive.

#### D5. Consent classes and the gate (Q3)

Every native field is classified by its **first path segment** against a
per-client, per-kind table: `harmless`, `command-running`, or `unknown`
(not in either list). Definition: *command-running* means the harness
starts a process, a server or a network endpoint because the field is set,
outside its per-tool-call permission check (research EXEC = yes, narrowed:
a grant of permission is harmless, since enforcement is the harness's,
`adr_artifact_trust_model.md:165`, and the typed grants already ship
ungated). Day-one tables: spec §C5. Two refinements: a value predicate for widening
values and extensible containers classify `unknown` (D19).

- `harmless` passes with no flag and no consent.
- `command-running` and `unknown` need the flag (D6) and workspace consent.
  Without them the artifact is **not installed for that client** and the
  warning names the artifact, client, field and class; other clients of the
  same artifact install normally. Writing the file with the gated field
  removed is rejected: it could drop a restriction and leave the agent wider
  than authored (Q3).
- Consent entry: `<binding>@<registry>/<repository>#native:<fields>`, where
  `<fields>` is the sorted, comma-joined list of `client.field` for every
  gated field of the package, on every client and on the D7 path (D20). The
  record stays v2: `sources` is a plain string set, so the format does not
  change. A later version that adds a gated field changes the string and
  asks again. The lock diff shows only a digest change, not the new field;
  the prompt and the build report's `native_fields` show it. Hooks keep
  their existing residual, unchanged.
- The ladder is `hook::trust::arming` unchanged: flag, `--no-trust-workspace`,
  `--trust-workspace`, plain-HTTP registry, global scope (consented), record,
  then a TTY prompt. `is_gated` stays per kind; a new predicate answers
  "this skill, rule or agent package carries a gated native field".
- Outcome: `InstallOutcome::Skipped` for that client and exit 0. The JSON
  row keeps its `status` meaning and gains `clients_skipped` (D21).
- Withdrawn consent converges: the gate runs before the `AlreadyInstalled`
  short-circuit and removes an unmodified output (D20).
- Unknown fields for a client with no table: every field is `unknown`.

Principle 9: additive for every shipped artifact (no shipped artifact
carries a native key, D2). It is a new gate on shipped *kinds*, which amends
trust ADR decision 2 (D15); the owner ratified the gate on 2026-12-09.
The typed keys `claude.permission-mode` and `codex.sandbox-mode` ship
ungated today and are unchanged here (Deferred). Consequence for the verbatim
path: what the gate covers there is the owner's ruling on CD-1 (D7). Under
option C a field grim cannot classify is **not** gated on the Claude and
Qoder verbatim path, so the fail-closed reading holds only for the native
lane.

#### D6. Experimental flag `options.experimental.native_keys` (Q4)

Adopted with a narrower reach than the recommendation. The flag gates the
**consent-requiring classes only**: with it off, a `command-running` or
`unknown` field skips its client with the flag message, and
`--trust-workspace` does not override it (as for hooks). `harmless` native
fields and the derived block (D8) are **not** behind the flag. Evidence:
I4 requires new execution capability to ship off by default, which the
flag does; putting harmless fields behind it would make #464's agent install
without its `permission` for every consumer who has not opted in, the
silent widening Q3 rejects, and would contradict the ratified "harmless
passes ungated". The derived block is not a native key and has its own
opt-out (D9). The authoring surface (`native.*`), the class tables and the
consent behaviour are listed Unstable until 1.0 on `stability.md`, so a
table may still move a field toward `command-running`. The basis for that
entry is not `stability.md:644-658`, which covers paths and layout. The
basis for changing file contents is `adr_render_layout_stability.md`, the
self-heal proof (D13) and the owner's ratification.
Principle 9: additive (new key under `deny_unknown_fields`
`ExperimentalOptions`; a config an older grim reads with the key exits 78,
the accepted shape of every experimental flag).

#### D7. The Claude and Qoder verbatim path (Q8) — **owner decision, Constitution Deviation CD-1**

**Pre-shipment owner gate.** Nothing ships a change to the verbatim path,
and no docs or records mention it, until the owner rules on CD-1. The
options, each with its spec text and message ids (spec §C13):

- **A.** Unknown top-level agent keys kept in `extra` and written verbatim
  for Claude and Qoder are classified by the claude and qoder agent tables
  and pass the same gate: `command-running` and `unknown` keys need the flag
  and consent (W21); known harmless keys pass. This changes what an already
  published agent does on its next materialization: a breaking change to a
  shipped path.
- **B.** Gate `command-running` top-level keys only (W21); an `unknown` key
  warns at build and install and keeps installing (W22).
- **C.** Warn only, at build and install, naming the key and its class
  (W23). Nothing on the verbatim path is gated. The D15 amendment says so
  plainly: the Claude and Qoder verbatim path stays outside the gate.

Recommendation unchanged: A matches the ratified item. Depends on proof P1.

#### D8. Derived permission block for OpenCode and Kilo (Q1, Q2, B7)

> **Amended 2026-12-15** by `adr_vendor_format_generation.md`: OpenCode now derives a V2 `permissions` rule list by default. The V1 `permission` block described below is unchanged for Kilo and for OpenCode under `options.vendors.opencode.format = "v1"`.

When an agent sets the common `tools` field and no native key names the
whole `permission` field, the OpenCode and Kilo renders write a V1
`permission` mapping derived from it: `"*": deny` first, then one entry per
mapped tool, then the always-on entries. Table, specifier and MCP rules,
the `.env` read guard and every warning: spec §C7. Summary:

- Many-to-one mapping (`Write`, `NotebookEdit`, `MultiEdit` to `edit`)
  widens a grant; build and install warn when a listed name brings in more
  than the author listed.
- A name with no OpenCode key (Q2) is left out (narrower) and warned at
  build and install.
- `Tool(specifier)` entries are not translated: the tool stays denied and a
  warning names the entry and the native key that would allow it.
- MCP `mcp__<server>__<tool>` maps to `<server>_<tool>`, `mcp__<server>__*`
  and `mcp__<server>` to `<server>_*`; characters outside `[A-Za-z0-9_-]`
  become `_`.
- OpenCode-only keys (Q1): `question` and `todowrite` always `allow`;
  `list` `allow` when any of `read`, `grep`, `glob` is allowed; `skill` and
  `lsp` stay under `"*": deny`; `doom_loop` is written as `ask` (a guard,
  not a tool, so the deny-first base must not change it).
- `external_directory: ask` is written explicitly. V1's default is `ask`
  with whitelisted directories allowed; the `"*": deny` base would otherwise
  deny skill resources and every path outside the project, where a Claude
  subagent with `Read` can read them. Cost: the whitelisted directories lose
  their allow and ask instead.
- `question: allow` is kept: Claude grants its equivalent unlisted (Q1). It
  widens V1's default `question: deny` for every derived agent, and the ADR
  says so.
- `read`, when allowed, is written as the guarded pattern map
  (`"*": allow`, `"*.env": ask`, `"*.env.*": ask`, `"*.env.example": allow`),
  never a flat `allow`, which would override OpenCode's `.env` ask
  (superdev #379).
- A native `native.opencode.permission` replaces the whole derived block; a
  sub-path key (`native.opencode.permission.question`) changes one entry
  (D4 order: derived first).
- Absent or empty `tools`: no block (Claude reads absence as "inherit all").

Key-set owner: one `OPENCODE_V1_PERMISSION_KEYS` const in
`src/install/vendor_opencode.rs` (the 14 settings `/permission/<tool>` keys
plus `list`); Kilo gets the derived block only once P0's R5 proves its key set equals or
contains the const; otherwise Kilo gets its own const. P0 proved it: Kilo 7.8.44
contains the const, so Kilo derives from it, without `external_directory` (spec §C7). The settings row literal (`vendor_opencode.rs:123-139`)
is not changed (non-goal); a unit test pins it as a subset of the const, and
the V2 move (#289) unifies them. Principle 9: `stability.md:644-658` covers paths and layout, not file
contents. The basis for changing rendered bytes is
`adr_render_layout_stability.md`, the self-heal proof (D13) and the owner's
ratification of the narrowing.

#### D9. Consumer opt-out `options.vendors.<opencode|kilo>.derive_permission` (Q5)

A per-vendor `Option<bool>` on `VendorOptions`, following `shared_skills`:
unset or `true` derives, `false` writes no derived block. One registry row
`options.vendors.<name>.derive_permission` appended to `ConfigKey::ALL`
(append-only), listed by `grim config list --all` with `default: null`.
`grim config set options.vendors.<other>.derive_permission …` on a vendor
other than opencode or kilo exits 65 (the `shared_skills` precedent); a
hand-written config naming it for another vendor exits 78. No environment
form: it only widens. Options weighed:

| Option | W1 | W2 | W3 | Note |
|---|---|---|---|---|
| **Per-vendor `derive_permission` (chosen)** | 5 | 4 | 5 | precedent exists; OpenCode and Kilo can differ |
| One `options.derive_permission` Bool default on | 5 | 4 | 5 | first default-on Bool; registry collapses `false` defaults to unset (`config.rs:429-481`) |
| `options.experimental.*` flag | 3 | 4 | 3 | an opt-out is not experimental; inverts the default |

The opt-out changes rendered bytes, so it takes effect at the next
materialization (D13, proof P2). Principle 9: additive.

#### D10. Build and publish scan

`grim build`, `grim release` and `grim publish` (dry run included) parse
every native value (D3), classify every native field (D5), and report each
on stderr (one plain `native field …` line per field, printed whatever the
log level, since the report is the point; spec §C10) and in a new
always-present `native_fields` array on the build
report, the release report and each publish report item (`[]` when none):
`{client, kind, key, field, class}`. Warnings (texts in spec §C11): typed key
exists for the field ("use `<client>.<typed>`"), V2-only OpenCode field
(Q7, naming the V1 fields 2.x will ignore), value discarded by a longer path,
unknown client, field with no target on that client (D11), and the tool-limit
warnings (D12). Key names are flagged, never refused. Answers B5: stderr
stays the warning channel; the field list is the structured part a CI or the
VS Code extension can gate on. Principle 9: additive (new JSON field,
always present, `subsystem-cli-api.md`).

#### D11. Where a native value lands, per output format (Q6, B1, B3, B4)

| Output | Rule |
|---|---|
| YAML frontmatter (every markdown agent, every non-pool `SKILL.md`, Claude/Qoder/Cursor/Kiro/Antigravity rules) | D4 merge on the frontmatter mapping |
| Copilot rule (`.instructions.md`) | when a native key applies, the frontmatter is serialized from the merged mapping, so non-string values survive; without one, today's hand-written bytes |
| Codex agent TOML | the `CodexAgent` struct is turned into a `toml_edit::DocumentMut`, so struct order is kept and native keys append (D4 order); values convert YAML to TOML; a null, an empty-key table, an integer above `i64::MAX` or any other value TOML cannot hold is exit 65 at build (E5; only `native.codex.*` keys are checked). A non-string mapping key is E7 for every client (D18) |
| OpenCode rule, Junie rule (no frontmatter) | the native field is dropped with a build and install warning (Q6) |
| Shared skill pool file (`.agents/skills`) | the landing comes from the resolved layout in the render context (D17), so W5 fires per actual layout; Antigravity writes the pool at project scope only. Native skill keys for a client writing the pool are dropped with a build and install warning (build text: "dropped wherever <c> writes the shared .agents/skills file"); for an auto-joiner (cursor, copilot, opencode, warp, droid, kilo, cline) the warning names `options.vendors.<client>.shared_skills = false`, which moves it to its own directory where the key applies; byte equality of the pool is kept (B1) |
| Every other client of the artifact | the client's own native keys apply; every other client's native keys are removed from `metadata`, as foreign typed keys are |

A dropped native field is never gated (nothing reaches the harness).
Principle 9: additive.

#### D12. Tool limits a harness cannot express (Q9)

`grim build` and `grim install` warn, never skip:

- agent with `tools` for Codex, Cursor, Goose: "cannot limit tools; installed
  with every tool" (today install-only, now also build);
- skill with `claude.disallowed-tools` for each non-Claude client that gets
  the skill: "'claude.disallowed-tools' has no equivalent; installed
  without the limit" (W11s; today silent on both).

**Headline:** for any harness P3 could not run, the shipped text is W11u:
`agent '<n>' for <c>: tool names are passed as written; <c> may not limit
them`. Branches A to C apply only to harnesses P3 ran. Q9 is answered by
proof P3 in the plan's first pipeline. Branch A (a
Claude-named list limits, or narrows, on Copilot, Gemini, Droid,
Antigravity): no change. Branch B (an unknown name means every tool, or the
list is ignored): those clients join the agent warning above. Branch C (the
agent fails to load or hangs): they join with the text "may not load". No
derivation for any of them (non-goal). Principle 9: additive (log text).

**P3 outcome and ruling (2026-12-09).** None of the four harnesses ran:
none is installed on the host. Per R2, all four (Copilot, Gemini, Droid,
Antigravity) get W11u at build and install. Source or docs evidence per
harness, none of it a run:

- Gemini CLI: the source rejects a Claude-named `tools` entry in the agent
  schema, the load throws, and the agent is never registered. That is branch
  C by source, high confidence, not run (`agentLoader.ts:92-116`, `:384-391`,
  pinned commit `4206d46b`).
- Antigravity: the docs say an unmapped tool name "may cause the subagent
  process to hang". C-leaning, medium confidence.
- Copilot: the docs (cloud-agent page) say Claude names are aliases and
  unknown names are ignored. A-leaning, medium confidence; the page is not
  specific to the CLI.
- Droid: the check is per name. Names shared with Claude (`Read`, `Grep`,
  `Glob`) are valid ids; unknown ids are a validation error.

A live run is a deferred follow-up. It may move Gemini to branch C text
(`; the agent may not load`). Until then W11u is the shipped text for all
four.

#### D13. Rollout and self-heal

Existing installs pick up the derived block, and any renderer change here,
at their next materialization: a pin move, or a re-materialization of an
unchanged pin. There is no single command that re-materializes an
intact output (`--force` rewrites only drifted outputs). The changelog says
so in those words. The route is: remove the installed file, then
`grim install`, which restores it from the current renderer; or `grim update
<name>` once a new version is published. A re-render command waits for the
render-revision-stamp issue (non-goal). Proof run P2 proves the route and
persistent test T2 keeps it. P0's run confirmed the route (proof R4):
the removed file was rewritten by the current renderer (install row status
`updated`) and `grim status` read `installed`. The route works per output
file: an intact Kilo file kept its old bytes while the removed OpenCode file
was rewritten, so the changelog says to remove each file to refresh. A
`grim release` of an agent `.md` needs `--kind agent`. Self-heal: a fixture installed by an older
grim (`test/src/old_grim.py`, the `test_goose_kilo_agents.py:192-236`
pattern), re-materialized by this grim, leaves `grim status` at
not-modified; a plain artifact with no native key and no `tools` renders
byte-identical for every client. Docs: `agents.md`, `vendor-metadata.md`,
`artifacts.md`, `configuration.md`, `stability.md` (Unstable entry),
`upgrading.md`, site `changelog.md`; catalog `grim-authoring` and
`ai-config-authoring` references.

#### D14. `upstream-refresh` classification step

The skill gains one step: every agent, skill or rule field a refresh finds
on a harness gets a class (harmless or command-running, by the D5
definition) and a row in that client's table; a field it cannot judge stays
unknown and is named in the report. For an object-valued field the step
records the descendant check: either the whole value shape is bounded and
the row says "no descendant executes", or the field is an extensible
container and classifies `unknown` (D19). It also records any value that
widens a field (D19). Gated by `task claude:tests`.

#### D15. Threat-model and trust-ADR amendments

Text in section "Amendments" below; the plan applies it verbatim.

#### D16. Supersession

This ADR supersedes `adr_structured_vendor_metadata.md`: its allowlisted
`FieldType::Json` for one key is replaced by the open native lane plus
classes (no allowlist, ratified; `adr_mod_artifact_kind.md` D16 is the
precedent). The plan sets that file's status line, its
`**Superseded by:**` and a changelog row, adds this ADR's index row in
`.claude/rules/arch-principles.md`, and removes the old file from
`_MISSING_INDEX_ROW_ALLOWLIST` only if it gains a row.

#### D17. Render context carried to every render

Plan review found no route from the manifest to the renderer. A
`RenderContext` now travels with every render:

- `native_active: bool`. For a registry source it is true iff the manifest
  lists `native-keys`. For a path source or a dev install it is true iff a
  metadata key matches the C1 grammar, since the running grim packs it and
  stamps the token.
- The resolved vendor options, including `derive_permission`.
- The resolved landing per scope: the client's own directory or the shared
  pool. Antigravity writes the pool at project scope only.

It travels on `MaterializeRequest` and on the `skill_index`, `agent_index`
and `rule_index` calls, and staging keeps it beside the bytes
(`StagedArtifact`; the layer fetch at `installer.rs:~3040-3060` returns only
bytes today). Every site uses it the same way: install and its re-render
sites (`installer.rs:~1326`, `~1498`), adoption (`adoption.rs:212`, `:733`),
`grim export plugin` (`src/export/stage.rs:~1639`), `src/mcp/render.rs:~200`,
`grim fetch --vendor` (`src/fetch.rs:~1131-1150`) and expected-output
hashing (`expected_outputs.rs`). The same bytes in two manifests that differ
only in the token render differently; a test proves it, with a warm cache
and offline.

**Path-source residual (Principle 9):** a locked path or dev source whose
plain `native.*` metadata predates this release activates on upgrade, or
fails E1 to E4, E6, E7 at its next pack. It is named in the Principle 9 notes, the
stability entry and the changelog, and an upgrade fixture tests it.
Principle 9: additive for registry artifacts; the path-source residual is
named.

#### D18. Reserved fields and second-parse hardening

- A native key cannot set `name` (E6 at build, exit 65, for skills, agents,
  rules and Codex), `metadata`, or grim's provenance comment. `description`
  is allowed with build warning W18, because search and `describe` read the
  artifact's own description and a native one makes them disagree.
- E4 applies at any depth and to `!!` shorthand tags. A `<<` merge key
  anywhere is refused with E4 and no merge is applied: js-yaml, PyYAML and
  go-yaml apply merge keys, so the harness would read what grim did not
  validate.
- A mapping key that is not a string, at any depth, is refused for every
  client (E7).
- A serializer error on the native path propagates: exit 65 at build, a
  client-local skip (W12) at install. `serialize_mapping` no longer turns it
  into `{}` (`render.rs:738-746`) on this path.
- No alias refusal and no size cap are needed. serde_yaml 0.9.34 stops alias
  expansion at 100 times the event count (`de.rs:474-482`), caps nesting at
  128 (`de.rs:112`) and errors on a duplicate key (`mapping.rs:812-818`,
  `:840-853`).
- At install, a hand-pushed artifact whose native value fails YAML parse or
  TOML conversion is refused for that client only, before any write (W12).

Principle 9: additive for registry artifacts; build-side residual in D1.

#### D19. Value-sensitive classes and extensible containers

Classification stays by first path segment, plus a **value predicate** for
widening values. These classify `command-running` (gated):

- Claude, Qoder, Junie `permissionMode: bypassPermissions`, and any value the
  D14 refresh marks widening;
- Codex `sandbox_mode: danger-full-access` and `approval_policy: never`.

Other values of those fields stay harmless. Antigravity
`commandExecutionPolicy` stays command-running: it is an execution policy.
Claude Code's own docs treat the field as privileged: plugin subagents
ignore `hooks`, `mcpServers` and `permissionMode` for security reasons
(https://code.claude.com/docs/en/sub-agents).

An object-valued field is `harmless` only when its whole value shape is
bounded and the table records it with a "no descendant executes" note:
OpenCode and Kilo `permission` and `tools` maps. Extensible containers grim
cannot bound classify `unknown` (gated), authored whole or by sub-path:
Claude `experimental`, Codex `features`, `skills`, `permissions` and
`model_provider`, OpenCode and Kilo `options` and `request`, Copilot `handoffs`. The
C5 tables carry the result. Principle 9: additive (a new lane).

#### D20. Consent drift and withdrawal

Drift: the entry names the gated fields (D5), so a version that adds one
re-asks. Withdrawal: the gate is evaluated before the `AlreadyInstalled`
short-circuit (the integrity gate at `installer.rs:~2144-2211`; the early
return at `~1054`). When consent is withdrawn (`grim consent revoke`, flag
off, `--no-trust-workspace`, drift to a new gated field), the next install
removes the grim-managed output for that (artifact, client) if it is
unmodified, as uninstall would. A locally modified output stays in place
with warning W19. A gated field never stays loaded after consent ends.
Principle 9: additive.

#### D21. Partial skip reporting

The artifact JSON row keeps its `status` meaning: `installed` when any
selected client installed, `skipped` only when every selected client is
skipped. A new additive, always-present array `clients_skipped:
[{client, reason, fields}]` (`[]` when none) on `InstallEntry`
(`src/api/install_report.rs`) carries per-client skips. `grim status` for an
unfetched package whose content decides gating reads the existing
`unknown` or `unproven` wording, never `gated`. Principle 9: additive
(`subsystem-cli-api.md`).

#### D22. Export

`grim export plugin` renders native fields as install does and prints the
native field classes. `command-running` and `unknown` fields are included
with warning W20. Reason: export is the package owner's own act, and the
receiving harness's plugin trust applies (Claude Code plugin subagents
ignore `hooks`, `mcpServers` and `permissionMode`). Threat-model note (T1,
a malicious package author): export gives such an author no reach that
publishing did not already give. Principle 9: additive.

#### D23. One-way names frozen in the contract wave

- Token `native-keys`. A semantic change ships `native-keys-2`; the token is
  never redefined.
- `native_fields` elements: `client`, `kind`, `key` (the raw metadata key),
  `field` (the harness field path), `class`. The `class` set is open: a
  consumer must accept new values. `class` reflects the building grim's
  tables.
- Dotted segments have no escape, permanently.
- A Codex native key that collides with a typed struct field follows D4
  order (the native key replaces it in place; test T45).

Principle 9: additive; these names are one-way, so they freeze first.

### Options weighed for the remaining real choices

Weighted total over W1..W6 (weights 5, 5, 4, 3, 3, 2; each option scored 1..5).

| Decision | Option | Total | Why not / why |
|---|---|---|---|
| D5 missing consent | **Skip the artifact for that client** | 104 | chosen: never wider than authored |
| | Write the file with gated fields removed | 83 | can drop a restriction (Q3) |
| | Skip the artifact on every client | 87 | punishes clients the field never reaches |
| D6 flag reach | **Flag gates consent-requiring classes only** | 106 | chosen: I4 met, harmless passes as ratified |
| | Flag gates every native key and the derived block | 81 | #464 agent installs unrestricted by default |
| | No flag, Unstable label only | 90 | execution capability on by default, against I4 |
| D10 report channel | **stderr lines plus additive `native_fields` JSON** | 104 | chosen: CI can gate on class |
| | stderr only | 92 | no machine-readable class |
| | A general JSON warnings channel | 85 | wider surface than asked; deferred |
| D11 skill pool | **Drop for pool writers, hint auto-joiners** | 103 | chosen: pool byte equality kept |
| | Union of every pool member's native keys in the one file | 80 | one client's field lands in another's file |
| | Auto-eject the client from the pool | 84 | implicit layout move on content |
| | Refuse at build | 78 | blocks an artifact that works on non-pool clients |

### Open questions, answered

| Q | Question | Evidence | Decision |
|---|---|---|---|
| Q1 | OpenCode tools with no Claude name | Claude grants equivalents unlisted; prior-art table | Adopted: deny by default; `question`, `todowrite` always; `list` with read/grep/glob; plus `doom_loop: ask` (D8) |
| Q2 | `tools` name with no OpenCode key | narrower-never-wider precedent (kfg#51, superdev) | Adopted: left out, warn at build and install (D8) |
| Q3 | Install without consent | dropping a gated field can widen | Adopted: skip that artifact for that client, say so (D5) |
| Q4 | Experimental flag | I4; "harmless passes ungated" (settled) | Adopted narrower: `options.experimental.native_keys` gates only consent-requiring classes; derivation and harmless fields not behind it (D6) |
| Q5 | Opt-out name and file | `VendorOptions` `Option<bool>` precedent; no default-on Bool | `options.vendors.<opencode\|kilo>.derive_permission` in `grimoire.toml` (D9) |
| Q6 | Frontmatter-less output | OpenCode, Junie rules | Adopted: drop with build and install warning (D11) |
| Q7 | V2-only OpenCode field | V2 switch rule (harness-formats Part 5) | Adopted: warn at build naming the ignored V1 fields; derived V1 block kept (D10) |
| Q8 | Gate the verbatim path | trust ADR: a gate on a shipped kind is prohibited except D15 | Owner gate before shipment (CD-1); options A, B, C; recommended A (D7) |
| Q9 | Claude names on Copilot, Gemini, Droid, Antigravity | unverified | Conditional on proof P3, three branches (D12) |
| Q10 | One token or per kind | one mechanism | Adopted: one token `native-keys` (D2) |

### Design questions raised by discover, answered

| # | Question | Decision |
|---|---|---|
| B1 | Native skill key vs the shared pool | D11: drop with warning for pool writers; auto-joiners get the `shared_skills = false` hint |
| B2 | `native.*` is plain metadata today | D2: activation keyed on the token; untokened artifacts unchanged |
| B3 | Codex TOML | D11, D18: struct to `toml_edit::DocumentMut` (order kept), 65 at build when unrepresentable |
| B4 | Frontmatter-less outputs, Copilot renderer | D11 |
| B5 | Build report channel | D10: stderr warnings plus additive `native_fields` JSON |
| B6 | Consent key and class lists | D5, D20: package key plus the gated field list; class tables in one module `src/install/native_classes.rs` keyed by client and kind, one lookup that returns "no table" (every field `unknown`) for an unlisted client (plan ruling R3) |
| B7 | Derivation table and key-set owner | D8, spec §C7 |
| B8 | `claude.disallowed-tools` warnings | D12, spec §C11 |
| B9 | Proof dependencies | "Proofs" below |

### Proofs this ADR depends on

| Proof | Claim | Decisions that depend on it | If the proof fails | Outcome (P0, 2026-12-09) |
|---|---|---|---|---|
| P1 | An agent with top-level `hooks:` installs that key into `.claude/agents/` today | D7, CD-1, the verbatim paragraph of D15 | No shipped path carries the key: D7 shrinks to a guard on a path that does not write `extra`, CD-1 is void, the amendment drops the verbatim paragraph | **True.** Top-level `hooks:` and `mcpServers:` reach `.claude/agents/` and `.qoder/agents/` verbatim today, ungated, also under grim 0.17.0. CD-1 stands; P1-FAIL does not apply | |
| P2 | `grim install` on an unchanged pin reports `AlreadyInstalled` after a renderer change | D13 changelog text and forcing route, D9 timing, self-heal test shape | Install re-renders: the changelog says the block appears on the first `grim install` after upgrade, the opt-out acts at once, the D13 clarification closes | **True.** After a renderer change, `grim install` on an unchanged pin reports `unchanged` and leaves the file untouched | |
| P3 | Claude-named `tools` on Copilot, Gemini, Droid, Antigravity | D12 warning set | Branch B or C of D12 | **Not run** for all four harnesses (`not run: not installed on the host`). Source and docs evidence per harness is in D12; all four get W11u |
| R4 | Removing an installed file, then `grim install`, re-renders it with the current renderer | D13 route text | Name another route in D13 | **True.** Row status `updated`; `grim status` reads `installed`. The route works per output file |
| R5 | Kilo 7.8.44 `ConfigPermissionV1` equals or contains `OPENCODE_V1_PERMISSION_KEYS` | D8 (Kilo derivation), spec §C7 | Kilo gets its own const | **True (contains).** The 15 keys plus five more. One Kilo difference: no `external_directory` entry (spec §C7) | |

P1 and P2 run first in the plan; P3 runs before D12's warning set is coded. Evidence for every row: `.agents/research/research_native_vendor_keys_proofs_20261209.md`.

### Constitution Deviations

| ID | Decision | What breaks | Needs | Options |
|---|---|---|---|---|
| CD-1 | D7 | An already published agent with a top-level `hooks:`, `mcpServers:` or unclassified key stops installing for Claude and Qoder until the consumer sets `native_keys` and consents | **Pre-shipment owner gate.** Nothing ships the verbatim-path change, and docs and records wait, until the owner rules. Option A or B needs authorisation of a Principle 9 exception (as for `adr_mod_artifact_kind.md` D15); option C needs the ruling because it records that the path stays ungated | **A (recommended, matches the ratified item):** full gate (W21); changelog and `upgrading.md` name it as a security tightening, the fix is flag plus `grim consent allow`. **B:** gate `command-running` keys only (W21); unknown top-level keys warn at build and install (W22) and keep installing. **C:** warn only, gate nothing on the verbatim path (W23); the T1 gap stays open and the D15 amendment says so plainly |

Example for A: package `acme/review` v1.2 ships `agents/review.md` with a
top-level `color: blue` and `author: acme`. `color` is a known Claude field
and passes; `author` is unclassified, so on Claude the agent is skipped
with "native field 'author' is not classified …" until consent. Under B it
installs with a warning. That example is the cost of A: junk keys gate too.

### Quantified Impact

| Metric | Before | After | Notes |
|---|---|---|---|
| Agent fields reachable without a grim release | 95 of 185 | every documented field, classes gating 13 command-running ones | harness-formats research counts |
| OpenCode/Kilo agents with `tools` installed unlimited | all | none, unless opted out | D8, D9 |
| Bytes changed for a shipped artifact with no `tools` | n/a | 0 | D2; D7 under CD-1 option A changes install outcome, not bytes |

### Consequences

**Positive:**
- #464 is solved by authoring, and the next upstream field needs no release.
- Command-running fields are gated in one place for all three kinds. The
  existing ungated verbatim hole closes fully under CD-1 option A, for
  command-running keys under B, and stays open under C.
- OpenCode and Kilo honour an author's `tools` limit by default.

**Negative:**
- Gemini rejects an agent with an unknown key and OpenCode V1 forwards one to
  the provider: a wrong native key fails per harness. Mitigated by the
  `unknown` class needing consent and by the build report.
- The derived table is grim-owned vocabulary that can drift from OpenCode.
- The opt-out and every renderer change act only at the next
  materialization (P2).
- Build-side residual: E1 to E4, E6, E7 make `grim build` exit 65 on a source that
  built before (D1). Path-source residual: a locked path or dev source with
  plain `native.*` metadata activates on upgrade (D17).

**Risks:**
- A class table misses a command-running field: it reads `unknown` and is
  gated, so the failure is friction, not exposure (fail closed). This holds
  for the native lane. On the Claude and Qoder verbatim path it holds only
  under CD-1 options A and B.
- A table later moves a field from harmless to command-running: Unstable
  label until 1.0 (D6), changelog entry.
- Consent covers a package and its gated field set, not a version: a version that adds a gated field re-asks (D20), and the lock diff shows only a digest change. Hooks keep their existing T1 residual (I5).

## Technical Details

### Architecture

```mermaid
sequenceDiagram
    autonumber
    actor Author
    actor Consumer
    participant Build as grim build / publish
    participant Reg as OCI registry
    participant Inst as grim install
    participant Rend as Vendor renderer
    participant Gate as Consent ladder
    participant Client as Harness file

    Author->>Build: agent.md with metadata native.opencode.permission
    Build->>Build: D1 grammar, D3 YAML parse (65 on error)
    Build->>Build: D5 classify, D10 report native_fields, warnings
    Build->>Reg: push, manifest requires-features += native-keys
    Consumer->>Inst: grim install
    Inst->>Reg: fetch manifest
    alt reader lacks native-keys token
        Inst-->>Consumer: exit 65, update grim
    end
    Inst->>Rend: render per client with the RenderContext (D17)
    Rend->>Rend: D8 derived permission (OpenCode, Kilo, unless opted out)
    Rend->>Rend: D4 apply native keys, shortest path first
    Rend->>Gate: gated fields for this client?
    alt harmless only
        Gate-->>Rend: pass
        Rend->>Client: write file
    else command-running or unknown
        Gate->>Gate: flag, --[no-]trust-workspace, transport, scope, record, prompt
        alt consented
            Rend->>Client: write file
        else not consented
            Gate-->>Consumer: skipped for client, warning names field and class, exit 0
        end
    end
```

### API Contract

New and changed surfaces (all additive except CD-1):

- Authoring: `metadata["native.<client>.<path>"]` (D1).
- Annotation: `com.grimoire.requires-features` may list `native-keys`.
- Config: `options.experimental.native_keys` (bool), `options.vendors.opencode.derive_permission`,
  `options.vendors.kilo.derive_permission` (`Option<bool>`).
- JSON: `native_fields` on build, release and publish item reports.
- Install: `clients_skipped: [{client, reason, fields}]` on every artifact row, `[]` when none (D21); the row `status` keeps its meaning.
- Config consent entry: `<binding>@<registry>/<repository>#native:<fields>` (D5, D20).

### Data Model

```text
NativeKey { client: ClientTarget, path: Vec<Segment>, value: serde_yaml::Value, source_key: String }
NativeClass = Harmless | CommandRunning | Unknown
RenderContext { native_active: bool, vendor_options: ResolvedVendorOptions, landing: Own | Pool }
Table per (Vendor, ArtifactKind): harmless: &[&str], command_running: &[&str]
Consent record v2: format unchanged; native entry "<binding>@<registry>/<repository>#native:<sorted client.field list>"
```

## Interface changes

Authoring (agent, `agents/review.md`):

```yaml
---
name: review
description: Reviews a diff
tools: Read, Grep, Glob, Bash
metadata:
  opencode.temperature: "0.2"
  native.opencode.permission.question: |
    deny
  native.claude.hooks: |
    PreToolUse:
      - matcher: Bash
        hooks:
          - type: command
            command: ./guard.sh
  native.codex.nickname_candidates: |
    [Rex, Ray]
---
Review the diff.
```

`grim build ./agents/review.md --kind agent` (stderr):

```text
native field opencode 'permission.question' (harmless) in agent 'review'
native field claude 'hooks' (command-running) in agent 'review': consumers need [options.experimental] native_keys and workspace consent
native field codex 'nickname_candidates' (harmless) in agent 'review'
WARN agent 'review' for codex: cannot limit tools; installed with every tool
```

Build JSON (excerpt): `"native_fields": [{"client":"claude","kind":"agent","key":"native.claude.hooks","field":"hooks","class":"command-running"}, …]`.

OpenCode output `.opencode/agents/review.md` (Kilo identical in shape):

```yaml
---
description: Reviews a diff
temperature: 0.2
permission:
  '*': deny
  read:
    '*': allow
    '*.env': ask
    '*.env.*': ask
    '*.env.example': allow
  glob: allow
  grep: allow
  list: allow
  bash: allow
  todowrite: allow
  question: deny
  external_directory: ask
  doom_loop: ask
---
<!-- provenance comment -->
Review the diff.
```

Claude output `.claude/agents/review.md` after consent: the canonical
frontmatter with `metadata` minus every `native.*` key and with top-level
`hooks:` holding the parsed mapping. Without consent: no file for Claude.

Codex output `.codex/agents/review.toml`:

```toml
name = "review"
description = "Reviews a diff"
developer_instructions = "Review the diff.\n"
nickname_candidates = ["Rex", "Ray"]
```

Install (no consent, project scope, non-TTY), stderr and JSON row:

```text
WARN agent 'review' not installed for claude: native field 'hooks' makes claude run commands and needs workspace consent; run `grim consent allow`, or pass --trust-workspace for this run
WARN agent 'review' for codex: cannot limit tools; installed with every tool
```

```json
{"kind":"agent","name":"review","status":"installed","clients_skipped":[{"client":"claude","reason":"workspace-not-consented","fields":["hooks"]}]}
```

Config: `grim config set options.experimental.native_keys true`,
`grim config set options.vendors.opencode.derive_permission false`.

## Amendments (D15, applied by the plan, verbatim)

**`.claude/rules/arch-threat-model.md`, appended to the I2 exception
block, after the settings paragraph:**

> **Native vendor keys share this exception on the same terms**
> (`adr_native_vendor_keys.md`, trust ADR decision 2). A skill, rule or agent
> package whose native keys hold a `command-running` or `unknown` field sits
> in the same consent record as an entry
> `<binding>@<registry>/<repository>#native:<fields>` under its package key,
> where `<fields>` lists the gated `client.field` pairs. A new version that
> adds a gated field changes the entry and is asked again; the lock diff shows
> only a digest change, and the prompt and the build report's `native_fields`
> show the field (I5). A `harmless` field is ungated by design. A field grim
> cannot classify is gated, so a gap in a class table is friction, never
> exposure, **for the native lane**. Withdrawn consent removes an unmodified
> output on the next install.
>
> [Per the owner's CD-1 ruling, exactly one of these follows.]
> **A:** the same gate covers the Claude and Qoder verbatim path for
> `command-running` and `unknown` top-level agent keys.
> **B:** the same gate covers `command-running` top-level keys on that path;
> an unknown key warns and installs.
> **C:** the Claude and Qoder verbatim path stays outside the gate: a
> top-level agent key there is written as authored, with a warning at build
> and install, and a field grim cannot classify on that path is **not**
> gated.

**`.claude/rules/arch-threat-model.md`, "Applying it", the exception clause
becomes:** "… unless it is the hook-consent exception recorded under I2
above, as extended to the `settings` and `mod` kinds and to native vendor
keys, and the mod exceptions under I1 …".

**`.agents/adr/adr_artifact_trust_model.md`, a new box after the mods
amendment:**

> ### ⛔ AMENDED 2026-12-09 — decision 2 carries a fourth scoped exception: **native vendor keys**
>
> `adr_native_vendor_keys.md` gates the `command-running` and `unknown`
> native fields of skills, rules and agents on the one workspace consent
> record and on `[options.experimental] native_keys`. The owner ratified the
> gate in `.agents/discussions/agent-opencode-permission.md` on 2026-12-09.
> The reason is not that these kinds are dangerous; it is that the native
> lane is new and never shipped, so a gate on it breaks no shipped artifact
> (the `native-keys` token keeps every published `native.*` key plain
> metadata). One record, one prompt, one answer; global scope is consented.
> Decision 1 still holds in full. The same gate on the Claude and Qoder
> verbatim path (option A: `command-running` and unknown top-level agent keys)
> was ratified in `.agents/discussions/agent-opencode-permission.md`. It
> shipped on the recommended option through decision-queue record
> `d01M9EABY0642FVM9VHKA0BZZKV` (two-way, proceeded on its recommendation).
> It departs from Principle 9, as D15 of the mod ADR does, and the two "stays
> prohibited" statements name it. Owner confirmation is pending at merge.

## Implementation Plan

1. [ ] Proofs P1, P2 (first pipeline), P3 before D12.
2. [ ] D1–D4 core: key grammar, token, second parse, merge (render.rs).
3. [ ] D11 per-format application; D8 derivation; D9 config key.
4. [ ] D5–D7 class tables, gate integration (consent sites listed in the discover research §1).
5. [ ] D10 build scan and JSON; D12 warnings.
6. [ ] D13 docs, changelog, self-heal fixture; D14 skill step; D15 amendments; D16 supersession.

## Validation

- [ ] Every test in spec §T passes; `task verify`, `task catalog:verify`, `task docs:check`, `task claude:tests`.
- [ ] Security review of D5, D7 and the amendments (security-auditor).
- [ ] Owner ruling on CD-1 recorded before anything ships the verbatim-path change; docs and records wait for it.

## Deferred

- A command that re-materializes intact outputs (with the render-revision stamp issue).
- ~~OpenCode V2 render and V2 `permissions` derivation~~ Done 2026-12-15 for agents (grimoire-rs/grimoire#468, `adr_vendor_format_generation.md`). The settings kind (#289) stays open.
- Gating the typed `claude.permission-mode` and `codex.sandbox-mode` keys, which ship ungated today (D19).
- Codex `codex.sandbox-mode` drift, Kiro agent decline reason, OpenCode 2.x not sending `temperature`/`top_p` (each its own issue).
- The `grim build` nudge that moves `disable-model-invocation`/`paths` into `claude.*` and removes them for other harnesses.
- A `describe` field listing an artifact's native fields.
- Typed registry rows for the 42 plain-scalar fields (the native lane covers them meanwhile; a typed row then earns the D10 hint).

## Links

- [Discussion](../discussions/agent-opencode-permission.md)
- [Spec](../specs/design_native_vendor_keys.md)
- [adr_tool_namespaced_metadata_rendering.md](./adr_tool_namespaced_metadata_rendering.md), [adr_agent_artifact_kind.md](./adr_agent_artifact_kind.md)
- [adr_hook_workspace_consent.md](./adr_hook_workspace_consent.md), [adr_settings_artifact_kind.md](./adr_settings_artifact_kind.md), [adr_mod_artifact_kind.md](./adr_mod_artifact_kind.md) (D15, D16)
- [adr_artifact_trust_model.md](./adr_artifact_trust_model.md), [adr_render_layout_stability.md](./adr_render_layout_stability.md)
- grimoire-rs/grimoire#464, #289

---

## Changelog

| Date | Author | Change |
|------|--------|--------|
| 2026-12-09 | Claude (/hex-plan architect) | Initial draft from the ratified discussion |
| 2026-12-09 | /hex-plan review | Review fix pass: render context (D17); reserved fields and parse hardening, E6, E7, W18 (D18); value-sensitive classes and extensible containers (D19); consent entry per gated field set, revocation convergence, W19 (D20); `clients_skipped` (D21); export, W20 (D22); one-way names (D23); CD-1 is a pre-shipment owner gate with options A, B, C and W21 to W23 (D7); `external_directory: ask` and Kilo conditional on R5 (D8); W11u headline (D12); D13 route text; Principle 9 residuals named: E1 to E4, E6, E7 fail builds that passed before, and path sources with plain `native.*` metadata activate on upgrade; Unstable basis corrected to `adr_render_layout_stability.md`, the self-heal proof and owner ratification |
| 2026-12-09 | P0 proofs | Proofs outcomes filled (P1, P2, R4, R5 true; P3 not run); D12 per-harness evidence and W11u for all four; D13 route confirmed per output file |
