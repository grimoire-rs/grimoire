# ADR: Vendor config format generations

<!--
Architecture Decision Record
Companion plan: .agents/plans/plan_opencode_v2_agent_format.md
-->

## Metadata

**Status:** Accepted
**Date:** 2026-12-15
**Deciders:** Michael Herwig (maintainer)
**Beads Issue:** N/A (grimoire-rs/grimoire#468)
**Related PRD:** N/A
**Tech Strategy Alignment:**
- [x] Decision follows Golden Path in `.claude/rules/product-tech-strategy.md` (no new dependency)
**Domain Tags:** integration | api
**Supersedes:** N/A (amends D8 of `adr_native_vendor_keys.md`)
**Superseded By:** N/A

## Context

OpenCode ships two agent frontmatter formats. 2.x reads a file as V2 when it
has any of `permissions`, `request`, `system`, `disabled`, or no key outside
the V2 field set, and ignores V1 keys in such a file. 1.x passes unknown keys
through as model options and applies no restriction. Grim wrote V1 only
(`adr_native_vendor_keys.md` D8, which deferred the V2 render).

Verified 2026-12-15 against OpenCode source at `v2.5.1` and `v1.19.6`, plus a
live run of the 2.5.1 Linux binary that loaded a grim-rendered V2 agent with no
skipped or ignored field. npm `latest` is 1.19.6, and
`https://opencode.ai/install` installs 1.x only; 2.x installs from
`https://opencode.ai/v2/install`. Dated rows: `.agents/upstream-watchlist.md`.

## Decision

### Owner decisions (2026-12-15)

- One generation key per client, named `format`:
  `options.vendors.<client>.format`.
- Unset means the newest generation grim renders. That is `v2` for OpenCode
  from this release, and it moves automatically in a later grim release. An
  explicit value pins it.
- This is the concept for later vendor format bumps.
- The OpenCode settings kind (#289) will read the same key later. It is not
  part of this change.

### Design detail

- `format` accepts `v1` and `v2` and only under `opencode`; another client or a
  value outside the set exits 65 at `grim config set` and 78 for a
  hand-written file. A closed per-client set lets a later client gain a
  generation without a new key.
- OpenCode agents render V2 by default: the `tools` field becomes an ordered
  `permissions` list of `{action, resource, effect}` rules, `disable` is
  written as `disabled`, and `temperature`, `top-p` and `prompt` are left out
  with a warning. `format = "v1"` keeps the previous output byte for byte.
  Kilo is unchanged and keeps the V1 `permission` block.
- An agent with a native key under a V1-only field (`permission`, `tools`,
  `temperature`, `top_p`, `prompt`, `disable`, `maxSteps`, `options`) is written
  in V1 with a warning, so those native keys keep working.
- The default constant is `OPENCODE_DEFAULT_FORMAT`; moving it is the whole
  mechanism for a default bump.
- `plugin_api` stays a separate key. It names the plugin API line for the mod
  kind, defaults to V2 already, and shipped before this concept; folding it
  into `format` would change a released key.
- Existing installs keep their bytes until the next materialization, the same
  as the earlier derived-block rollout.

### Consequence for OpenCode 1.x

The new default fails open for a 1.x user: the agent runs without its
permissions, because 1.x ignores the V2 list. The only in-product signal is one
write-time stderr warning per run, printed while `format` is unset and the run
writes an agent with a `permissions` list. It names `format = "v1"` as the fix
and `format = "v2"` as the way to silence it. No exit code changes.

## Alternatives considered

| Alternative | Why not |
|---|---|
| Follow upstream's default install channel (stay V1 while `opencode.ai/install` installs 1.x) | The owner chose to render the newest generation by default; the V1 path stays one setting away. |
| Detect the client version | Grim renders without running the client, and a detected version would make the same package render differently per machine (`adr_vendor_support_tiers.md`: grim renders artifacts, it does not run at the client's runtime). |
| An agent-only key (for example `agent_format`) | The settings kind (#289) and later kinds need the same switch; one key per client avoids a key per kind. |

## Related

- `adr_native_vendor_keys.md` D8 (amended): derived permission output.
- `adr_render_layout_stability.md`: the render change is Unstable until 1.0.
- `.agents/upstream-watchlist.md`: OpenCode rows "Agent `permission` map" and "OpenCode V1/V2 split".

## Changelog

| Date | Author | Change |
|------|--------|--------|
| 2026-12-15 | Claude | Initial record, Accepted with the owner's decisions of the same date |
