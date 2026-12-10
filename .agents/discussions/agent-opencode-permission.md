# Discussion: Vendor passthrough block and per-agent OpenCode permission

State: handed-off → loop · Updated: 2026-12-09
Ratified: 2026-12-09 → loop
Settled: 41 settled, 0 tentative, 0 open
Confidence: ratified by owner (typed "yes ratify and drain then into loop" after the fourth restate, items 1 to 41); research vintage 2026-12-09 (seven research artifacts; web findings come from machine-summarised doc fetches, and two code claims rest on source reads, not runs: see Verification)
Participants: owner + hex-discuss; one session, 2026-12-09

## Intent

An agent artifact cannot carry OpenCode's per-agent `permission` block
(grimoire-rs/grimoire#464, reported against grim 0.17.1). The OpenCode
render also drops the common `tools` field and writes nothing in its place,
so a package whose agents are tool-restricted on Claude Code and Copilot
installs unrestricted agents on OpenCode. The reporter post-processes the
installed OpenCode agent files outside grim, and the next `grim install` or
`grim update` overwrites that.

The issue proposes three things: an `opencode.permission` object on agents,
an optional derivation of that block from `tools`, and alignment with the
settings kind's `/permission` rows and their move to OpenCode's V2
`permissions` (grimoire-rs/grimoire#289).

The owner widened the ask on 2026-12-09: the design is a general shape, not
one key. Grimoire keeps a harness-agnostic canonical format and must also
let an author pass harness-specific configuration through, because requests
for per-harness optimisations keep arriving and adoption cannot wait on a
grim release each time a harness adds a key.

## Non-goals

- [settled · agent] The issue's two side gaps, Codex dropping `tools` and
  Kiro agents being declined, are separate decisions and not part of this
  one. Neither are the three unrelated drifts listed under Threads.
- [settled · human] Moving grim's OpenCode agent render to the V2 dialect
  is a separate issue and not part of this ADR.
- [settled · human] A render-revision stamp, which would let `grim status`
  and `grim install` notice an output written by an older renderer, is a
  separate issue and not part of this ADR.
- [settled · agent] No harness-neutral permission language, and no
  derivation for any harness other than OpenCode and Kilo.
- [settled · agent] The settings kind's OpenCode `/permission/<tool>` rows
  (`src/install/vendor_opencode.rs:123`) and their move to V2
  (grimoire-rs/grimoire#289) are not changed here. The derived block shares
  their key set, so the ADR names one owner for that set.

## Requirements

- [settled · human] One general mechanism for harness-specific
  configuration, object-valued fields included, checked for how it
  integrates with the existing typed `<vendor>.<field>` metadata keys and
  stays consistent with them.
- [settled · human] A new upstream key must not block adoption until grim
  learns it. Today an unknown `<vendor>.<field>` key is dropped with a
  warning (`src/install/render.rs:304`).
- [settled · recon] No harness-agnostic permission representation exists
  to adopt. No standard or draft defines per-agent allow, ask and deny with
  patterns: the Agent Client Protocol's permissions are runtime-only, MCP
  tool annotations are untrusted hints, and the proposals filed against
  agents.md and the Agent Skills repository are unaccepted. The Agent Skills
  `allowed-tools` field is marked experimental, covers skills only, and its
  meaning has diverged between restrict and pre-approve. The common `tools`
  allowlist is the only concept the harnesses share.
- [settled · human] No per-key allowlist decides what may pass through.
  An allowlist needs a grim release per new key, and consumers run many
  grim versions, so the same package would behave differently per machine.
- [settled · human] The `upstream-refresh` skill
  (`.claude/skills/upstream-refresh/`) gains a step that classifies newly
  found harness agent fields as harmless or command-running, so the lists
  below stay current.
- [settled · human] The loss of an author's tool limits is checked on
  every supported client, for skills and agents, and the ADR covers what
  the audit found, not OpenCode alone.
- [settled · human] A consumer can opt out of the derived OpenCode
  permission block through a grim configuration key. Its name and file are
  the ADR's to place.
- [settled · human] Native keys are built for agents, skills and rules
  in the same piece of work, with one shape, one merge rule and one consent
  gate across the three.
- [settled · agent] An artifact that carries a native key stamps a feature
  token (`src/oci/features.rs`), so a grim that predates the mechanism
  answers "update grim" and does not install the artifact with the block
  silently missing.
- [settled · agent] `grim build` and `grim release` parse every native value
  and fail with exit 65 when it is not valid YAML, as a bad typed
  literal does today.

## Decisions

- [settled · human] Outcome shape: a goal loop through `/hex-loop`, whose
  entry is `/hex-plan`. The owner first chose an ADR through
  `/hex-architect` and changed to the loop at the drain on 2026-12-09; the
  plan decides whether it writes an ADR first.
- [settled · human] `.agents/adr/adr_structured_vendor_metadata.md` stayed
  Proposed because nobody had asked for the feature in July 2026, not
  because its shape was rejected. The new ADR supersedes it.
- [settled · human] Native fields that make a harness run
  commands (Claude agent-level `hooks`, `mcpServers`) are allowed, gated
  behind workspace consent. The agent's own recommendation was to refuse
  them at build; the owner chose the gate on 2026-12-09.
- [settled · human] Authoring shape: harness-specific fields grim does
  not type are written as `metadata` keys, one key per field, and grim
  parses the string value a second time as YAML, so maps, lists, booleans
  and numbers are all expressible. The source file stays inside the Agent
  Skills string-to-string `metadata` contract. Replaces the earlier pick of
  one whole-block string per vendor; a reserved top-level block
  (`rs.grimoire` › `clients` › `<client>` › `raw`) was weighed and set
  aside because it can be added later without breaking anything, while a
  reserved top-level key cannot be taken back.
- [settled · human] A harness-native key carries the marker `native.` in
  front: `native.<client>.<path>`, where `<path>` uses the harness's own
  field names. Everything under `<client>.` is grim-typed and validated;
  everything under `native.` is passed through. An unmarked unknown
  `<client>.<field>` key keeps today's behaviour: a typo warning and a drop
  (`src/install/render.rs:305`). `native` is also the registry's own word
  for the harness-side name (`KnownField` in `src/install/vendor.rs`). The
  owner rejected `raw` as the word on 2026-12-09.
- [settled · human] `<path>` may address a nested field with dotted
  segments (`native.opencode.foo.bar`), so a single nested value can be set
  as a plain scalar. Where keys overlap, grim overwrites and does not fail
  the build, where that is possible.
- [settled · human] A native key needs at least one path segment after
  the client. `native.opencode` with no field is not supported: it would
  name the root of the harness file, where replacing would erase everything
  grim renders and merging would be a second rule. `grim build` refuses it
  with exit 65 and points to `native.opencode.<field>`. The ADR and the
  docs state this in so many words.
- [settled · human] Precedence, the same for every client: a value grim
  generates or renders from a common frontmatter field is replaced by a
  typed key for that client, and that in turn by a native key.

  ```yaml
  metadata:
    opencode.temperature: "0.2"     # typed: grim's name, validated
    native.opencode.permission: |   # native: OpenCode's name, passed through
      "*": deny
      read: allow
    native.opencode.some_version: |
      "1.10"
  ```
- [settled · agent] Authors write a native value that is not a plain word in a `|` block exactly as
  it would appear in the harness file. An inline quoted value loses its
  quotes in the first parse, so `"1.10"` would arrive as a number; the
  docs and the build output say so.
- [settled · human] grim scans native keys at `grim build` and
  `grim publish --dry-run`: the value must parse as YAML (exit 65 if not),
  each native field is reported with its consent class, and a native field that
  grim also has as a typed key gets a hint to use the typed one. Key names
  are flagged, never refused.
- [settled · agent] How native keys combine: each key replaces the node
  at its path and nothing else. Keys apply from the shortest path to the
  longest, so the result does not depend on the order of keys in the file
  (`metadata` is parsed into a sorted map,
  `src/skill/agent_frontmatter.rs:59`, and YAML does not guarantee mapping
  order). A value that a longer path discards entirely is reported as a
  build warning, never an error. A path segment cannot contain a dot, so
  such a key is written inside its parent's `|` block; lists are set whole.
- [settled · human] The same rule holds against a block grim derives.
  The normal renderer writes first. `native.opencode.permission` names the
  whole field and replaces the derived block; a sub-path key such as
  `native.opencode.permission.question` changes that one entry and the rest
  of the derived block stays.
- [settled · human] Consent gate trigger, three classes per harness.
  Fields grim lists as harmless pass ungated. Fields grim lists as
  command-running (Claude `hooks`, `mcpServers`) need workspace consent and
  get a message that says so. Any field grim does not know also needs
  consent, with a message that asks the user to file an issue so the field
  gets classified. The same rule covers the existing Claude and Qoder
  verbatim path for unknown top-level keys.
- [settled · human] grim derives an OpenCode permission block from the
  common `tools` list by default, because an agent that lists specific
  tools is expected to be limited to them. The agent's own recommendation
  was not to derive; the owner chose the default on 2026-12-09.
- [settled · human] The derived block is a fallback. A native key that
  names the whole permission field replaces it, and grim then writes
  nothing derived.
- [settled · human] grim writes OpenCode's V1 form now: the derived
  block is a V1 `permission` object and the OpenCode agent render stays on
  V1 fields, which 1.x and 2.x binaries both read. Moving the render to V2
  is a separate issue, to be opened, alongside grimoire-rs/grimoire#289 for
  the settings rows. The owner first said to assume V2 and chose V1 on
  2026-12-09 after the adoption numbers: 15.3M monthly npm downloads for
  1.x against 4.3M for 2.x, and a 1.x binary does not read V2 fields.
- [settled · agent] Kilo takes the V1 `permission` form and gets the same
  derivation.
- [settled · agent] grim defines no permission language of its own.
- [settled · human] Where a harness has no field that can express an
  author's tool limit (Codex, Cursor and Goose for an agent's `tools`; the
  18 non-Claude clients for a skill's `claude.disallowed-tools`), grim keeps
  installing and warns at `grim build` and at install, for skills as well
  as agents. It does not skip the artifact and derives nothing there.
- [settled · human] Existing installs pick up a changed render at their
  next materialization (a pin move or a reinstall). The changelog says so
  and names the command that forces it.

## Assumptions

- [settled · recon] The string-to-string `metadata` contract comes from
  the Agent Skills specification, which governs skills. Agents use Claude
  Code's subagent format as their canonical form and adopted the same
  `metadata` rule by choice (`.agents/adr/adr_agent_artifact_kind.md:79-84`).
  The specification covers skills only and is silent on unknown top-level
  keys; its reference validator `skills-ref` rejects them, and so do the
  claude.ai upload and the Skills API. Claude Code ignores unknown skill
  and subagent keys. The "spec purity" argument in
  `.agents/adr/adr_tool_namespaced_metadata_rendering.md:17-21` is written
  for `SKILL.md`.

## Success criteria

- [settled · agent] The agent from grimoire-rs/grimoire#464, authored with
  its `permission` object in `metadata["native.opencode.permission"]`, builds, publishes and
  installs, and the OpenCode agent file carries that object.
- [settled · agent] A harness field grim has never heard of, written as a
  native key, reaches the installed file on the grim release that ships this
  work and on every later one, with no registry change.
- [settled · agent] An agent with `tools` and no OpenCode permission key
  installs for OpenCode and Kilo with a permission block that allows only
  the listed tools. The same agent with its own permission key installs
  with exactly that key and nothing derived.
- [settled · agent] An agent, skill or rule whose native keys include a
  command-running or unknown field does not reach a harness in a workspace
  that has not consented, and the message names the field and its class.
- [settled · agent] A plain artifact with no native key renders the same
  bytes as before, except the OpenCode and Kilo agents that gain a derived
  block.

## Threads

- **Earlier decision on the same gap.**
  `.agents/adr/adr_structured_vendor_metadata.md` (Proposed 2026-07-17,
  never accepted, plan unexecuted) chose `FieldType::Json`: a string in
  `metadata["opencode.permission"]`, parsed as inline YAML and re-emitted
  with sorted keys, allowlisted to that one key. It rejected a nested
  vendor block in frontmatter for two reasons: it departs from the Agent
  Skills `metadata` contract, and it creates a second authoring mechanism
  beside the typed keys. It left `hooks` and `mcpServers` to the hook and
  MCP kinds. Open: why it stalled.
- **OpenCode now has two agent dialects.** V1 `permission` is an object and
  works on 1.x and 2.x binaries. V2 `permissions` is a rule list, read by
  2.x only, last match wins. One V2-only field makes the whole file V2 and
  V1 fields are then ignored with a log line. The issue's example is V1.
  Source: the prior-art artifact below; the 1.x behaviour is inferred from
  the schema and not run.
- **Deriving from `tools`.** No comparable tool translates a common tool
  list into OpenCode permissions, apart from one that maps an empty list to
  deny-all. Names fold many-to-one (Claude `Write`, `NotebookEdit` and
  `MultiEdit` all become OpenCode `edit`), which widens a grant. No vendor
  documents a mapping. grim has no such table and declines the same kind of
  translation for `model`.
- **Old grim.** A grim that predates the mechanism installs the agent and
  leaves it unrestricted: an unknown metadata key is dropped with a
  warning, and an unknown top-level frontmatter key lands in `extra`
  (`src/skill/agent_frontmatter.rs:63`) and is not rendered for OpenCode.
  Feature tokens (`src/oci/features.rs:18`) are checked for every kind and
  would turn that into "update grim"; no agent path stamps one today.
- **An ungated passthrough already exists for Claude and Qoder.** Read from
  source, not run: unknown top-level agent keys are kept in `extra`
  (`src/skill/agent_frontmatter.rs:61-63`), the Claude and Qoder renders
  write the canonical file out verbatim (`src/install/vendor_claude.rs:607-614`,
  `src/install/vendor_qoder.rs:291`), and the publish gate warns only on a
  top-level key shaped `<vendor>.<field>` (`src/install/render.rs:843-855`).
  A top-level `hooks:` or `mcpServers:` in an agent file therefore reaches
  `.claude/agents/` with no warning and no consent check, while
  `docs/src/content/docs/agents.md` › "Limitations" says those fields cannot
  be authored. Every other harness drops `extra`. The threat model and the
  trust ADR do not mention agent-level `hooks` or `mcpServers`.
- **Later kinds already ship passthrough beside typed fields.** Hooks pass
  `[hooks.<client>]` keys into the client element unchecked and refuse only
  keys grim writes itself. Mods take a native sidecar (`[claude] manifest`);
  the owner ruled on 2026-12-03 that grim does not restate a harness schema
  and rejected an allowlist (`.agents/adr/adr_mod_artifact_kind.md:341-371`).
  Settings and MCP stay typed with no passthrough. Both postdate the July
  ADR, which weakens its "two parallel mechanisms" objection.
- **Size of the gap.** About nine object-valued fields wait on the
  unaccepted July ADR (OpenCode and Kilo `permission`, Codex
  `nickname_candidates`, Copilot `skills` and `mcp-servers`, Claude `hooks`
  and `mcpServers`; `.agents/upstream-watchlist.md:20,27,129`).
- **OpenCode dialect adoption.** The 1.x package took 15.3M npm downloads in
  30 days against 4.3M for the 2.x package. 2.x reads a V1 agent file; 1.x
  cannot read V2. At least five OpenCode issues in September and October
  2026 report a V2 `permissions` list that silently did nothing.
- **How others treat a dropped restriction.** A converter that dropped agent
  `tools` and `permission` had it filed as a bug (seregatte/kfg#51). Two
  projects wrote "treat permission weakening as a hard error" and rejected
  "only translate denies" as silent widening. The reporter's own derived
  block in the issue holds six entries that no `tools` list implies (`.env`
  ask, `external_directory`, `question`, `skill`, an MCP pattern).
- **Passthrough failure modes elsewhere.** rulesync had a non-mapping section
  value break generation and keys land under the wrong name; its maintainer
  asked that unknown passthrough never count as a verified guarantee. Where
  a neutral core held (OpenAPI `x-`, PEP 621 `[project]`), it reserved a
  first-party lane; Kubernetes Ingress annotations eroded and were replaced
  by typed Gateway API fields.
- **Measured gap.** Across 14 agent formats (185 documented fields, with
  overlap between OpenCode V1, V2 and Kilo): 95 are rendered today, 7 are
  dropped on purpose, 42 are plain scalars or string lists that lack only a
  registry row, 20 need a structured value, 17 belong to Kiro, which grim
  declines. A raw block would carry the 62 in the middle two groups.
  `mcpServers` appears in 8 formats in 3 shapes, `hooks` in 5, the
  permission family in 4.
- **Harnesses treat an unknown key differently**, so a wrong key in a raw
  block fails differently per harness: Gemini rejects the whole agent,
  OpenCode V1 and Kilo forward unknown keys to the model provider as
  options, Claude, Qoder, Goose and OpenCode V2 ignore them, Kiro and
  Copilot warn.
- **A renderer change does not reach an existing install by itself.** Read
  from source, not run: `grim install` reports `AlreadyInstalled` when the
  recorded outputs are intact, the record covers the target clients and the
  source content is unchanged (`src/install/installer.rs:2209-2212`). It
  does not compare against what the current renderer would write. A derived
  permission block therefore appears at the next materialization (a pin
  move, a reinstall), not on a grim upgrade, and `grim status` shows
  nothing in between.
- **Derivation needs a tool-name table.** grim would own a mapping from
  Claude-style tool names to OpenCode permission keys. Open points for the
  ADR: OpenCode tools with no Claude name (`list`, `question`, `skill`,
  `todowrite`, `external_directory`, `lsp`), names in `tools` with no
  OpenCode key, and MCP tool patterns (`mcp__server__tool` against
  `server_*`).
- **Unrelated drift found on the way**, each its own issue and not part of
  this decision: `codex.sandbox-mode` writes a key Codex now ignores in a
  role file; the Kiro decline reason may be stale against Kiro's current
  Markdown agent format; an OpenCode 2.x binary does not send the
  `temperature` and `top_p` grim writes.
- **Cross-client audit of tool limits** (source read and vendor docs, not
  run). Agents: the common `tools` list is written as authored for Claude,
  Qoder, Copilot, Gemini, Junie, Droid and Antigravity. It is dropped, with
  a warning at install and none at build, for five of twelve agent clients:
  OpenCode and Kilo (a native target exists: `permission`), Codex (partial:
  `features.*` switches, no tool list), Cursor (partial: `readonly` only)
  and Goose (none). Kiro has `tools` and `permissions.rules`, but grim
  declines Kiro agents. Not verified: whether a Claude-named list limits
  anything on Copilot, Gemini, Droid and Antigravity, whose tool
  vocabularies differ and whose parsers decide whether an unknown name
  means no tool or every tool.
- **Skills lose something different.** The top-level `allowed-tools`
  reaches the installed `SKILL.md` on all 19 targets, because skills
  install verbatim. In Claude Code it pre-approves tools, a grant; Copilot
  reads it the same way; every other harness ignores it or records it
  without enforcing it, which is narrower, never wider. The restriction on
  skills is `claude.disallowed-tools`, and it is dropped without a warning
  on the 18 other clients (`src/install/render.rs:311`). No other harness
  documents a skill-level deny field.
- **A publish nudge works against other harnesses.** `grim build` tells an
  author to move a top-level `disable-model-invocation` or `paths` into
  `claude.*` (`src/install/render.rs:801-817`). OpenCode V2, Zed, Cursor,
  Droid and OpenClaw read the top-level key, so following the nudge removes
  it for them. A separate issue, not part of this decision.
- **Shape reopened.** At the restate the owner disputed the string form:
  native YAML encoded as a scalar string inside YAML reads as odd, and it
  exists only to conform to the Agent Skills `metadata` contract, which few
  harnesses enforce. Facts that bear on it: grim already documents "any
  other key, any YAML, preserved verbatim" for skills, rules and agents
  (`docs/src/content/docs/artifacts.md:193,392,466`), so a source file is
  not held to the specification's strict key set today. Hard rejection of
  an unknown top-level key is known only from `skills-ref`, the claude.ai
  upload and the Skills API; Claude Code ignores such keys. grim re-renders
  an artifact that carries vendor keys, so it can leave a top-level vendor
  block out of every other harness's installed file. The owner also asked
  whether `<vendor>.<field>` keys in `metadata`, each holding one value,
  would serve: that keeps one mechanism beside the typed keys, and still
  needs a string for an object value.
- **Trust.** `.agents/adr/adr_artifact_trust_model.md:165` leaves
  enforcement of a tool restriction with the harness: grim promises that a
  value was delivered, not that it is enforced. An untyped passthrough
  could also deliver fields that make a harness run commands (Claude
  agent-level `hooks`, `mcpServers`), which today arrive only through the
  consent-gated hook kind and the MCP kind.

## Research

- `.agents/research/research_agent_opencode_permission_recon_20261209.md`
  — current code: parse, validate and render path, the one-file rule,
  feature tokens, the mod manifest passthrough.
- `.agents/research/research_agent_opencode_permission_prior_art_20261209.md`
  — OpenCode V1 and V2 permission formats, the `tools` deprecation, how
  other converters handle per-agent restriction. Its doc fetches were
  machine-summarised; spot-check a value before code rests on it.
- `.agents/research/research_agent_vendor_passthrough_archaeology_20261209.md`
  — the two earlier metadata ADRs, how hooks, mods, settings and MCP
  resolved typed versus passthrough, the `extra` field, feature tokens.
- `.agents/research/research_agent_vendor_passthrough_competitive_20261209.md`
  — vendor-extension patterns in comparable tools and outside AI config,
  the Agent Skills specification on `metadata` and unknown keys.
- `.agents/research/research_agent_vendor_passthrough_community_20261209.md`
  — OpenCode V1 and V2 in practice, adoption numbers, passthrough and
  translation complaints. Several cited trackers are agent-written, so
  their counts are not human demand.
- `.agents/research/research_tool_restriction_cross_client_audit_20261209.md`
  — per client, what becomes of `allowed-tools` on skills and `tools` on
  agents, and whether a native target exists. Amp and OpenClaw rows are
  unconfirmed.
- `.agents/research/research_agent_vendor_passthrough_harness_formats_20261209.md`
  — every documented agent field per harness against what grim renders,
  the counts above, unknown-key behaviour, the OpenCode dialect interaction.

## Related

- https://github.com/grimoire-rs/grimoire/issues/464 — the request.
- https://github.com/grimoire-rs/grimoire/issues/289 — OpenCode `permission`
  versus V2 `permissions` drift in the settings kind (open).
- https://github.com/grimoire-rs/grimoire/issues/451 — `[claude] manifest`
  on mods, the native-file passthrough the issue cites as a possible shape
  (closed).
- `docs/src/content/docs/agents.md` › "Limitations" — object-valued vendor
  fields are "not projectable" because `metadata` is a string-to-string map;
  an agent packs exactly one file.
- `docs/src/content/docs/agents.md` › "What each client receives" — the
  OpenCode row drops `tools` ("deprecated upstream"); the Kilo row uses
  OpenCode's shape and drops `tools` with a warning.

## Open questions

- [NEEDS CLARIFICATION: what does the derived block do with OpenCode tools
  that have no Claude-style name (`list`, `question`, `todowrite`, `skill`,
  `external_directory`, `lsp`)?]
  Recommended: deny by default, allow `question` and `todowrite` always and
  `list` whenever `read`, `grep` or `glob` is allowed — Claude Code grants
  the equivalents without listing them, so a strict deny cripples a
  correctly limited agent.
- [NEEDS CLARIFICATION: what happens to a name in `tools` that has no
  OpenCode key?]
  Recommended: leave it out of the derived block and warn at build and at
  install — the result is narrower, never wider.
- [NEEDS CLARIFICATION: what is installed when consent is missing?]
  Recommended: skip that artifact for that harness and say so — writing the
  file with the gated fields removed could drop a restriction and leave the
  agent wider than its author meant.
- [NEEDS CLARIFICATION: agents, skills and rules are stable kinds, and the
  workspace consent record so far serves the experimental hook, settings
  and mod kinds. Do native keys sit behind an `[options.experimental]`
  flag at first?]
  Recommended: yes, one flag for native keys — the harmless-field lists
  are new and will move, and the stability page can then mark the surface
  Unstable until 1.0.
- [NEEDS CLARIFICATION: where does the consumer opt-out for the derived
  block live, and what is it called?]
  Recommended: one key in the grim configuration that `grim config` already
  lists (`src/command/config_keys.rs`), default on — no environment form,
  because it only widens.
- [NEEDS CLARIFICATION: a rule or skill rendered for a harness whose file
  has no frontmatter has nowhere to put a native field. What then?]
  Recommended: drop the native field for that harness with a build warning — the
  same answer a typed key gets where the harness has no such field.
- [NEEDS CLARIFICATION: an author's native OpenCode key naming a V2-only field
  (`permissions`, `request`, `system`, `disabled`) makes OpenCode read the
  whole file as V2 and ignore the V1 fields grim writes. Warn or refuse?]
  Recommended: warn at build, naming the V1 fields that will be ignored —
  grim does not own the dialect choice.
- [NEEDS CLARIFICATION: the existing verbatim path lets a published agent
  carry unknown top-level keys to Claude and Qoder ungated. Applying the
  gate to it changes what those agents do on their next install. Accept?]
  Recommended: yes, as a security tightening named in the changelog, with
  the top-level path kept working once consent is given (Principle 9).
- [NEEDS CLARIFICATION: does a Claude-named `tools` list limit anything on
  Copilot, Gemini, Droid and Antigravity, where grim passes the names
  through unmapped?]
  Recommended: test one agent per harness before the ADR is accepted — if
  an unknown name means every tool, those four belong in the same warning
  as Codex, Cursor and Goose.
- [NEEDS CLARIFICATION: is one feature token enough, or one per kind?]
  Recommended: one token for native keys — the mechanism is the same in
  all three kinds.

## Verification

- Prove by a real run the two claims this record takes from source alone:
  an agent with top-level `hooks:` installs that key into `.claude/agents/`
  today, and `grim install` on an unchanged pin reports `AlreadyInstalled`
  after a renderer change.
- Unit tests in `src/install/render.rs` for the merge rule: typed key kept
  when no native key names the field, native value wins when both name it,
  nothing merged below the top level, deterministic output.
- Acceptance tests under `test/tests/` for each of agents, skills and
  rules: a native key reaches the installed file per harness; a value that is not
  valid YAML fails `grim build` with exit 65; an artifact with a native key is
  refused by a grim without the feature token with the "update grim"
  answer.
- Acceptance tests for the derived block: present for OpenCode and Kilo
  when only `tools` is set; absent when a native key sets the permission field;
  absent when the consumer opt-out is set.
- Warning tests: `grim build` and `grim install` each name the dropped
  limit for an agent with `tools` on Codex, Cursor and Goose, and for a
  skill with `claude.disallowed-tools` on a non-Claude client.
- Acceptance tests for the consent gate: a harmless field installs without
  consent; a command-running field and an unknown field do not, each with
  its own message; both install after consent.
- Self-heal: re-materializing an artifact installed before the change
  leaves `grim status` at not-modified
  (`.agents/adr/adr_render_layout_stability.md`).
- Gates: `task verify`, `task catalog:verify` (the `grim-authoring` and
  `ai-config-authoring` skills describe `metadata`), `task docs:check` for
  `docs/src/content/docs/agents.md` and the metadata reference, and
  `task claude:tests` for the `upstream-refresh` skill change.
