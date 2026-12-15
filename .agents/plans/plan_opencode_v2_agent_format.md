# Plan: OpenCode V2 agent format

## Status

- **Plan:** plan_opencode_v2_agent_format
- **Active phase:** 3 — Docs and records (implemented, not merged)
- **Step:** awaiting /hex-review
- **Last update:** 2026-12-15 (after d686924b: chore(agents): teach the release and CI rules the canary flow)

---

## Overview

**Status:** In Progress
**Author:** Claude
**Date:** 2026-12-15
**Beads Issue:** N/A (grimoire-rs/grimoire#468)
**Related ADR:** [adr_vendor_format_generation.md](../adr/adr_vendor_format_generation.md)

## Objective

Render OpenCode agents in OpenCode's V2 frontmatter format by default, behind a
per-client `format` key that pins the generation.

## Scope

### In Scope

- `options.vendors.opencode.format` (`v1` | `v2`), unset means the newest generation grim renders (V2 now).
- OpenCode agent render: V2 `permissions` rule list, `disabled`, left-out and dropped fields, V1 fallback for a native key under a V1-only field.
- One write-time warning for OpenCode 1.x while `format` is unset.
- User docs, catalog drift, ADR, watchlist rows.

### Out of Scope

- Kilo (keeps the V1 `permission` block).
- The OpenCode settings kind and MCP shapes (issue #289); they read `format` later.
- `plugin_api` (stays its own key).

## Key Decisions

| Decision | Rationale |
|----------|-----------|
| One `format` key per client; unset follows the newest generation | Owner decision 2026-12-15; the concept for later vendor bumps |
| Explicit value pins | Lets a 1.x user stay on V1 |
| V1-only native key keeps the agent V1, with a warning | `native.opencode.permission*` keeps working |
| Existing installs change at next materialization | Same as the derived-block rollout |

## Work Packages

- [x] **WP1 config key:** `VendorOptions.format`, `check_format` (65 at set, 78 at load), `config get/set/unset/list`, schema, `add` rewrite keeps it. Files: `src/config/declaration.rs`, `src/config/project_config.rs`, `src/command/{config,config_keys,add}.rs`.
- [x] **WP2 renderer:** `FormatGeneration`, V2 rule list, typed-field handling, V1 fallback, one-x warning. Files: `src/install/{native,target,render,client_target,vendor_opencode,vendor_kilo}.rs`, `src/fetch.rs`; tests under `test/tests/`.
- [ ] **WP3 docs and records:** user docs, catalog, ADR, watchlist, rules index, this plan. Pending review.

## Verification

```sh
env -u OCX_GLOBAL task verify
env -u OCX_GLOBAL task claude:tests
env -u OCX_GLOBAL task catalog:verify
env -u OCX_GLOBAL task docs:check
cargo test -p grimoire docs
```

## Files to Modify

See the work packages. Docs: `docs/src/content/docs/{agents,configuration,vendor-metadata,clients,commands,stability,upgrading}.md`; catalog: `catalog/skills/grim-authoring/references/agent-spec.md`, `catalog/skills/grim-usage/references/updating.md`.
