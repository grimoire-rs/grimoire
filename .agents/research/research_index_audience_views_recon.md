# Research: Index audience views — codebase recon

## Metadata

**Date:** 2026-12-03
**Domain:** cli
**Triggered by:** hex-discuss index-audience-views
**Expires:** 2027-06-03

Read-only recon. Grimoire at `tri` (HEAD 414c3138); siblings under `/home/mherwig/dev/grimoire-rs/` (`indexer` at 98e87e1 release 0.8.0, `vscode` at 9230dcd v0.5.0). No recommendation. Sibling paths below are prefixed `indexer/` or `vscode/`.

## 1. Include/exclude filters

- **Declared:** two optional `Vec<String>` on `RegistryConfig`, `src/config/declaration.rs:566` (`exclude`; `include` just above), `#[serde(default, skip_serializing_if = "Vec::is_empty")]`. Per `[[registries]]` entry, in project or global `grimoire.toml`. Table at `docs/src/content/docs/configuration.md:308-309`, section `#browse-filters` at `:422-600`.
- **CLI to write them:** `grim config registry add --include/--exclude`, `registry set` with `--clear-include/--clear-exclude` (`src/command/config.rs:172-176`, `:1835-1836`). Also addressable config keys (`registry.<alias>.exclude`, ADR D12). No flag filters a single `grim search` call; the TUI popup `F` filters kind only (`docs/src/content/docs/browse.md` "Filter and sort popup").
- **Semantics:** globset, compiled in `src/config/registry_filter.rs`. Every pattern is tested against two strings: bare repository path (`acme/tools`) and `{registry}/{repository}` (`ghcr.io/acme/tools`); a hit on either counts (`registry_filter.rs:466-491`). Include empty means skip the check; exclude wins, applied once to the combined verdicts. A wildcard-free pattern auto-expands to `p{,/**}`; `*` stops at `/`, `**` crosses (`.agents/adr/adr_registry_browse_filters.md` D2 `:121`, D4 `:268`, amendment `:538`). Match is on the OCI ref, never kind, name leaf alone, keywords, or index namespace.
- **Index rows:** the candidate is the pointer's `ref` split at the first `/` (`src/catalog/index_package.rs:101-123`), so an index filter matches the OCI ref path, not the index `<host>/<namespace>` path. Stated in `.agents/discussions/index-scale-rollout.md:120-121`: "filters match the ref path, not the index namespace".
- **Scopes:** project entries first, then global; a global entry that a project entry repeats (same locator and alias) is shadowed and its filter dropped with a warning (`src/config/registry_resolve.rs:330-440`, warn at `:431`). Two entries on one locator in one file are two views, both browsed, one tree root each (`configuration.md:327-346`; `src/catalog/catalog_service.rs` loads each locator once).
- **Honored by:** `grim search`, TUI, MCP `grim_search` (inherited through `load_catalog`, `src/catalog/catalog_service.rs:52`, `CatalogScope::Browse`). **Not honored by:** `grim status --check` (`CatalogScope::Complete`), `--registry` (browses unfiltered, ADR D9 `:435`), resolve/lock/install (explicitly "not access control", `configuration.md:463-466`). MCP has no filter or registry argument (ADR D10 `:443`; `src/mcp/tool_args.rs:~98-101`). VS Code and the indexer add no filtering of their own: the extension reads `grim search --format json` (`vscode/src/catalog.ts`) so it inherits filters; it writes them through `grim config registry add/set` and accepts `&include=`/`&exclude=` on its `add-registry` deep link (`vscode/README.md:94-98`, `:222-226`). The indexer's `registry` config block is `{alias, index?}` only, no include/exclude (`indexer/docs/reference/config-schema.md`, "Install and registry").
- **Docs:** `docs/src/content/docs/configuration.md#browse-filters`; ADRs `.agents/adr/adr_registry_browse_filters.md`, `adr_registry_filter_match_candidate.md`. The doc's own motivating case is this topic: "a platform team that only ever installs from `acme/platform` still pages past marketing's and data's packages ... the usual fix is to split the index in two" (`configuration.md:~426-430`).

## 2. Index entry contents (who owns, who for)

Pointer fields, `docs/src/content/docs/package-index.md:268-310`: `name`, `kind`, `ref`, `description`, `summary`, `keywords`, `repository`, `deprecated`, `replaced_by`, `serves`, `license`, `created`, `owner{github|login,id}`; compiler adds derived `namespace` (`<host>/<ns…>`, `:365`). Spec text: "grim's read side ignores `owner` entirely" (`:305`).

| Datum | Author-declared or derived | In grim CatalogEntry | Searchable | Shown / facet |
|---|---|---|---|---|
| OCI path segments (org, team folders) | publisher's push path | `registry`+`repository` (`src/catalog/registry_catalog.rs:233-237`) | yes, namespace by word prefix (`src/catalog/search_match.rs:288-343`) | flat/tree path; filter candidate |
| index `namespace` (forge account or GitLab group path) | derived from directory, owner-verified by the indexer gate | `index_path` (`:238-244`) | no (`.agents/research/research_index_findability_change_rate.md:20`) | TUI tree grouping for index rows (`src/tui/tree.rs:564-566`) and detail header (`src/tui/detail.rs:243`); not in `grim search` JSON |
| `owner.{github,login,id}` | author-declared, gate-verified | not deserialized (`IndexPackage` has no owner field, `index_package.rs:13-30`) | no | not anywhere in grim |
| `keywords` | author (annotation `com.grimoire.keywords`, `src/oci/annotations.rs:287`) | yes | yes (fuzzy, ×2) | TUI detail "Keywords:" (`detail.rs:~270`); not in `grim search` JSON (`search_report.rs:~215-235` serializes 17 fields, no keywords) |
| `kind` | author | yes | exact filter, `--kind` | TUI `f`/`F` filter; extension |
| `summary`/`description` | author | yes | yes | yes |
| `authors` (OCI `image.authors`) | author flag/`[metadata]` in `publish.toml`; else git commit author under `--git` (`src/command/publish.rs:337-366`, `src/oci/git_provenance.rs:119,206`) | `oci.authors`, OCI-sourced rows only (`registry_catalog.rs:86-101`) | no | TUI detail "Authors:" (`detail.rs:309`); `grim search` JSON `oci` object, absent on index rows ("the phone book carries no annotations", `search_report.rs:~195`) |
| `vendor` | author; default derived from the release repository namespace (`publish.rs:343`, `:363`) | `oci.vendor`, OCI rows only | no (grim); indexer site search does score vendor/authors (`indexer/src/renderer/astro/lib/search.ts:150-168`) | TUI detail "Vendor:" (`detail.rs:312`) |
| `repository` URL, `license`, `created`, `deprecated` | author | yes | no | detail/JSON |
| `source` (which `[[registries]]` entry) | derived at browse time | `SearchSource{alias,locator}` (`search_report.rs:64-80`) | no | see 3 |
| `labels`, `audience`, `visibility`, `team`, `owner` annotation | not found | none | none | none |

Index-site facets today are kind and keyword only (`indexer/src/renderer/astro/components/Catalog.tsx:781-782`); `CardPackage` carries `namespace` but renders it only as a tooltip (`PackageRow.tsx:46-47`, `:98-103`). `IndexRecord` in the indexer carries `authors`, `vendor`, `support` etc. from enrichment (`indexer/src/renderer/types.ts:40-60`), none of which reach grim's `all.json` reader.

## 3. Multi-index setup

- Every declared `[[registries]]` entry is browsed (`oci` and `index` mixed); the TUI draws one collapsible root per entry labelled by alias, else raw locator (`configuration.md:290-296`, `:~300` alias row; `src/tui/tree.rs:530-600`). Flat TUI list adds a Registry column in multi-registry mode (`src/tui/render.rs:371`, `:516`, `:1097-1107`).
- `grim search` merges all sources into one globally relevance-ranked table; ties break on source declaration order then full ref (`src/command/search.rs:4-30`). The plain table has five columns, Kind, Repo, Summary, Version, Status, with no source column (`src/api/search_report.rs:359`); `--format json` rows carry `source:{alias,locator}` and the envelope `sources[]` with `ok`/`error`/`capped` (`search_report.rs:64-120`, `:183`). The VS Code extension keys rows by source and groups "by scope/registry" (`vscode/src/catalog.ts:118-122`, `vscode/src/webview/model.ts:1795`).
- `--registry` collapses the browse to named registries, unfiltered, alias-less (`src/config/registry_resolve.rs:300-315`). Short-id resolution is separate: default registry, never the browse set (`configuration.md:290-296`).
- Same-locator duplicates across scopes dedupe by (normalized locator, alias); the filter of the shadowed one is lost (see 1).

## 4. Indexer side

- No crawler. Packages enter by PR: `grim publish --announce` opens a PR adding `index/<host>/<namespace>/<pkg>/metadata.json` (`docs/src/content/docs/package-index.md:239-262`). The operator configures: `index-policy.json` with `trustedBots` (login, optional id, scoped `namespaces`), `registryHosts` allowlist (empty means any public DNS host), `reservedNamespaces`, `host`, `minAccessLevel` (`indexer/src/validate/index.ts:62-80`, `indexer/src/validate/core/ownership.ts:19-57`). The gate verifies the author owns the namespace by numeric account id, the ref's host is allowlisted, and the ref resolves (`indexer/docs/explanation/security-and-trust-model.md:50-51`). It does not tie the ref's registry path to the announcing namespace (`.agents/research/research_index_findability_change_rate.md:58`).
- Operator config `index.config.json` is site identity, nav, install block, appearance, stats collectors (`indexer/docs/reference/config-schema.md`). No allow/deny list of packages, no audience, no per-team view, no namespace-scoped site. Marketplace is the only curated view: `marketplace.toml` hand-picked plugins (`indexer/docs/reference/config-schema.md` "Marketplace"; `.agents/discussions/marketplace-phase-2.md:76-77`).
- Extension room: spec says "Unknown additional fields MUST be tolerated by consumers (additive schema evolution without a version bump)" (`package-index.md:~307`); `IndexPackage` ignores unknowns (`src/catalog/index_package.rs:13`); root `schema: 1` grows "only additively" (`package-index.md:~395`). Gap: a new pointer field needs both the indexer compiler and the grim reader to carry it, since grim ignores `owner` today.

## 5. Prior decisions

- Segment model deferred as governance: "**Segment model out of this ADR**: with the cap gone both models work (filters match the ref path, not the index namespace); the choice is governance (owner, 2026-10-17)." `.agents/discussions/index-scale-rollout.md:120-122`; also out of scope at `:27-31` ("segment model (one index + filters vs several — governance ADR); index governance guide ... keyword/owner fields in search output, duplicate detection (later findability ADR)"). `.agents/discussions/index-structure.md` Out of scope lists "Segment model and governance". No governance or findability ADR exists in `.agents/adr/` (listing checked).
- Filters are the shipped answer to "one index, many consumers": `docs/src/content/docs/configuration.md:~430` "A filter narrows the view instead of the deployment."; ADR context `adr_registry_browse_filters.md:36-45`; filter is not a boundary (`:81-90` drivers, `configuration.md:463`).
- Marketplace is "a curated view (hand-picked seed ...), not a mirror of every index bundle" (`.agents/discussions/marketplace-phase-2.md:76-77`). Claude Code marketplace "entries have no audience field ... separate marketplaces for separate audiences" (`.agents/research/research_internal_catalog_success_at_scale.md:96`). Catalog research: ownership coverage and orphan ownership are the cited health metrics (`:29-34`, `:67-71`).
- Findability research says: not available today, filter by owner (`research_index_findability_change_rate.md:28`); not searched: owner and index namespace (`:20`); extension cannot facet by owner or keywords (`:50`); "Per-source browse filters can slice one index into named views by namespace glob" (`:124`); adding owner/keywords to search JSON "is additive under Principle 9" (`:123`).
- `.agents/discussions/artifact-metadata-placement.md` is a 3-line stub (State: active, no content). `.agents/discussions/index-audience-views.md` is a 1-line stub.
- ADRs under `.agents/adr/` with no audience, visibility or team content: `adr_catalog_at_scale.md`, `adr_index_site_at_scale.md` (only lists `namespace`, `vendor`, `authors` as search context, `:119`), `adr_catalog_summary_annotation.md`, `adr_multi_registry_mcp.md` (configured set is the boundary, `§5`), `adr_search_relevance_model.md` (namespace word-prefix ×1, `:127`).

## 6. Frozen contracts and additive room

Per `docs/src/content/docs/stability.md`:

- **Frozen:** `grimoire.toml` schema (`:35`); `--format json` report shapes incl. `grim search` items (`:34`); MCP tool and argument names (`:~46`); package-index transport, root and blobs, "under `schema: 1` they grow only by additive fields" (`:44`); `com.grimoire.*` annotations (`:43`); browse-filter semantics froze on first release (ADR drivers `adr_registry_browse_filters.md:~90`).
- **Additive room:** new optional JSON report field (`:50-60`), new `com.grimoire.*` annotation key, "an absent key means this artifact does not say" (`:62-68`), new optional index pointer field (reader tolerance, `package-index.md:~307`), new optional `RegistryConfig` key. Cost of a new config key: `RegistryConfig` has `deny_unknown_fields`, so an older grim rejects a config using it with exit 78 (`stability.md:1102-1108`, the same trade `include`/`exclude` made).
- **Not frozen:** which rows a search returns and their order (`stability.md:675-679`); TUI appearance and keybindings (`:672-674`); the catalog cache (`:1118-1125`).
- Changing existing filter semantics is not possible; only widening is (case-insensitivity note, ADR D4).

## Negative

- No `owner`, `team`, `audience`, `visibility`, `labels` field exists in pointer, annotations, `CatalogEntry`, search JSON or MCP args.
- `SearchEntry` JSON has no `keywords` and no namespace; only `oci{authors,vendor}` (OCI rows) and `source`.
- Index rows never carry `oci` annotations, so authors and vendor are blank for index-sourced rows in search and TUI detail, regardless of publisher.
- Filters cannot match index namespace or owner; only OCI ref path. Where OCI path and index namespace diverge, the path a team sees in the index tree is not the path a filter targets.
- Stale in the findability research: the "visible 500" cap (`research_index_findability_change_rate.md:30-34`, `:124`) no longer holds; `MAX_CATALOG_REPOS` is absent from `src/`, and the search rule says an index source "is never truncated" (`.claude/rules/subsystem-cli-commands.md`, `grim search` row).
- No GitHub lookups done (host shim failures).

## Leads

- Verify `src/tui/tree.rs` index-namespace grouping against a real multi-team index (unmeasured).
- Indexer enrichment already holds `authors`, `vendor`, `support`; check which could ride `all.json` additively (`indexer/src/renderer/types.ts:40-60`).
- Compare `grim config registry` view UX with the VS Code add-registry deep link as a delivery path for preset views.
- `--registry <index-url>` builds a forced source as `SourceKind::Registry` (`registry_resolve.rs:303-310`): check it handles an index locator.
- Docs and extension handling of the shadow-drops-filter case (`registry_resolve.rs:431`).
