# Research: Index views — plan discover anchors (grim, indexer, extension)

## Metadata

**Date:** 2026-12-03
**Domain:** cli
**Triggered by:** hex-plan xhigh "Index views" (`.agents/plans/plan_index_views.md`)
**Expires:** 2027-03-03

Read-only. grim at `2881d23b` (branch `hex/adr-index-views`, equal to `origin/main`; latest tag `v0.17.0`). Indexer `/home/mherwig/dev/grimoire-rs/indexer` at `98e87e1` (`v0.8.0`, clean). VS Code `/home/mherwig/dev/grimoire-rs/vscode` at `9230dcd` (`v0.5.0`). Extends `research_index_views_architecture_map.md`; nothing there is repeated. Line numbers drift: search by symbol.

## grim

- **Case-file loading convention.** Tests read data at runtime from `env!("CARGO_MANIFEST_DIR")` (`src/catalog/conformance_tests.rs:56-57` `ConformanceTree::checked_in()`, `src/install/install_state.rs:5871` `golden()`). No `include_str!`, no `#[path]`. `test/data/` holds `conformance/`, `golden/`, `index_e2e/`, `index_flat_unchanged/`. The conformance tree refuses any file not in its `MANIFEST.json` except `MANIFEST.json` and `README.md` (`conformance_tests.rs:82`), and it is indexer-generated. A loose `test/data/browse-filter-cases.json` beside it trips no check.
- **Cache gap.** `taskfiles/rust.taskfile.yml:6-14` `rust-sources` lists only Rust sources and manifests. Editing only the case file would not re-run cached `rust:verify` tests. Add the file to that list.
- **Matcher API** (`src/config/registry_filter.rs`, 1383 lines, test module from `:604`): `RegistryFilter::new(include: &[String], exclude: &[String]) -> Result<Self, String>` (`:432`), `matches(&self, registry: &str, repository: &str) -> bool` (`:466`), `compile_pattern` (`:245`), `compile_set` (`:310`), `pattern_within_limits` (`:159`), private `expand_pattern` (`:68`), limits `:81`, `:101`, `:130`. No string-list helper; tests inline `&["x".to_string()]`.
- **Validator the CLI uses:** `validate_filter_pattern(&str) -> Result<(), String>` at `src/config/project_config.rs:480` (blank, control characters, then `compile_set` on one pattern); CLI wrapper `src/command/config.rs:589-594`.
- **Ref split:** no standalone function. Inline in `IndexPackage::into_entry` (`src/catalog/index_package.rs:101`): `split_once('/')`, empty side returns `None`. Tests from `:203` build a record from JSON. `split_host_namespace` (`src/catalog/registry_catalog.rs:1523`) is a different split; never reuse it.
- **Root parse:** `parse_root` (`src/catalog/index_root.rs:57`) reads `schema`, `planes`, `generation`, `flat`, `stats` only. Tests `parse_root_leaves_plane_members_and_search_untyped` (`:284`) and `parse_root_ignores_expires_and_unknown_members` (`:295`); none names `views`. `test/data/conformance/c/root.json` has `"search":null`, no `views`.
- **No `c/v/` fetch:** grim builds only `c/root.json` and `c/f/sha256/<d>.json.gz` URLs (`src/catalog/index_http.rs:253`, `:259`). `test/tests/test_index_transport.py:32` `UNPUBLISHED_TREE = ("/c/p/", "/c/s/", "/c/q/", "/c/root.json.")` is asserted unrequested at `:86`. `test/src/index_fixture.py:287` `write_root_json(root, flat, stats, **overrides)` adds top-level members.
- **Search JSON (only for OQ2):** `SearchEntry` `src/api/search_report.rs:177`; field count 17 asserted at `:866`, `:962`, `:1130`; golden `test/data/index_flat_unchanged/search_rows.json`; MCP `src/mcp/server.rs:75`.
- **Docs anchors:** `package-index.md` root field table `:358-366` (a `views` row goes after `search`), `#spec-blobs` `:384`, `#spec-stats` `:412` (a `#spec-views` section fits between them), declaration `doc_type: reference` at `:6`. `stability.md:44` package-index transport row says everything else under `c/` is private. `configuration.md` `#browse-filters` `:420-747`; the glob-dialect paragraph (`:504-517`) already states `acme/*` versus `acme/**` and bare auto-expansion, but not whether `acme/**` matches bare `acme`. `commands.md:195-221` registry add. Docs gate `task docs:check` (Node 24; `docs/check_urls.py`, declarations, landing, npm audit and test).
- **Catalog drift candidates:** `catalog/skills/grim-usage/references/registries.md` (browse filters), `catalog/skills/grim-usage/references/consume.md:26-40`, `catalog/skills/grim-authoring/references/hosting-an-index.md`, `catalog/skills/grim-usage/references/updating.md:88` (`c/root.json`). `task catalog:verify` builds packages; it does not check prose.
- **Rules:** no rule names `registry_filter.rs`, the case file or `c/root.json`. `subsystem-artifact-kinds.md:17-24`, `:70` carry the indexer-to-grim conformance protocol (the opposite direction). `test/**` loads `subsystem-tests.md`.
- **Inline cases to harvest:** `registry_filter.rs` `:1005-1256`, `:1342` (both-empty, include-only, exclude-only, exclude wins, s002, order independence, c003 to c007, s010, s011); `test/tests/test_registries.py:959-1085` (S-001 to S-003).

## Indexer

- **Gate command:** `task check` (lint, typecheck, vitest, `dev:smoke`, pack-smoke). Outside it: `npm run typecheck:tests`, `npm run conformance:check` (needs `GRIM_CHECKOUT`), Lighthouse `quality:web`. Tests: vitest, `test/<area>/*.test.ts(x)`.
- **Nothing named `views` exists.** smol-toml precedent: `src/validate/core/marketplace.ts:60-72` `parseToml` reports line and column only, because smol-toml quotes source lines into PR comments; reuse it.
- **Exit 65:** throw `SiteConfigError` (`src/config.ts:239` `fail()`), `IndexValidationError` or `RenderInputError`; `src/cli/main.ts:92-95` maps them to `EXIT.data`. `build.ts:37` loads config before `compileIndex` (`src/data/index.ts`).
- **Gate:** path gate `src/validate/index.ts:140-165`; `MARKETPLACE_FILES` checked with `.includes` at `:148`, `:153`, `:222`, `:268`. Base tree is readable without git: `options.root` (trusted base checkout) and `options.prTree`, read with `readIndexFile(root, relative, maxBytes)` (`src/validate/adapters/files.ts:26`, symlink-safe, size-capped, returns `missing | text | error`). The id diff is two reads.
- **Emit:** `Root` `src/emit/root.ts:19-35` has `search: BlobRef | null`; input `:46`; existence check `:70-76`; `publishDist(…, search)` `:123-141`. Blob writer precedent `prepareSiteSearch` `src/renderer/site-search.ts:23-52` with `gzipDeterministic` (`src/emit/gzip.ts`). `index.html` digests: `digestsOf()` `src/renderer/index.ts:1105`, applied `:1160`, typed `GrimoireData.digests` (`src/renderer/types.ts:~145`, today `{search, stats, css}`). 48 cards: `pages/index.astro:70-76`, `WINDOW = 48` `Catalog.tsx:69`, `compare` `lib/order.ts:105`. S1 4 KB test `test/renderer/index-page.test.ts:235`, also `scripts/bench-scale.mjs:164-258`, `test/bench/scale.test.ts`.
- **Site:** `Catalog.tsx` 2107 lines: URL read `applyView` `:767-797`, URL write effect `:845-865`, `popstate` `:810-814`, prefs `PREF="grim.catalog."`, `readPref` `:102`, `writePref` `:110`. Pre-paint script `layouts/Base.astro:121-136` hard-codes URL keys `q`, `kind`, `kw` and prefs. Command bar `lib/commands.ts:112` `registryAddCommand`, `:134` `registryScopeChoices`; `lib/catalog.ts:348` `addRegistryUrl`. Fuzzy scorer `lib/search.ts:371` `skimScore`, `:483` `createSearchIndex`. `namespace` already a search-file column (`lib/searchfile.ts:31`), shown on cards (`PackageCard.tsx:112`), only a tooltip on table rows (`PackageRow.tsx:46-47`, `:98`).
- **Conflict zones:** `Catalog.tsx`, `Base.astro`, `pages/index.astro`, `lib/catalog.ts`, `src/renderer/index.ts`, `types.ts`; shared tests `test/renderer/hydrate.test.tsx`, `catalog-scale.test.tsx`.
- **Name collisions:** pref `grim.catalog.view` (`cards`/`table`), state `setView`, function `applyView`, type `View`. New code needs distinct identifiers; the URL key `view` (D8) does not collide with a storage key.
- **Conformance pin:** `test/conformance/GRIM_REF` = `v0.15.0`. `scripts/gen-conformance.mjs:56-80` `--pinned` needs `GRIM_CHECKOUT` (local grim clone), reads only `GRIM_TREE = "test/data/conformance"` via `git ls-tree`/`cat-file`. CI `ci.yml:96-124` clones grim at the tag with sparse-checkout `test/data/conformance` into `.grim`. A second pinned path (the case file) needs `pinnedInventory` and the sparse-checkout list extended.
- **Icons:** logo hardening already shipped: `src/logo.ts` (`sniffLogo`, `logoOk`, `MAX_LOGO_BYTES`), `src/marketplace/read.ts` `readRegular` `:359` (`O_NOFOLLOW`), `inside` `:325`, `LOGO_FILE` `:56`. `lucide-preact` and `@mdi/js` used across components.
- **Docs:** `docs/reference/*.md`, mkdocs nav `mkdocs.yml:109-117`; a new page also needs `docs/reference/index.md`, `output-layout.md`, `docs/ops/upgrade-notes.md`.
- **Bench:** no vitest bench; `scripts/bench-scale.mjs --entries N` inflates `test/fixtures/dev`; `test/renderer/catalog-scale.test.tsx` covers the island at scale.

## VS Code extension

No change needed. Handler `src/extension.ts:404-429`, parser `parseAddRegistryLink` `src/webview/model.ts:2472-2509`: repeated `include`/`exclude` via `getAll`, at most 10 each, 200 characters, printable ASCII without space, alias `^[A-Za-z0-9][A-Za-z0-9_-]{0,31}$`, https only, 2048-character cap, unknown keys ignored, filtered link refused on grim below 0.13.0 when the version is known. First honoured in `v0.3.0` (`fa8b34c`, `CHANGELOG.md:135`). Search JSON read by `JSON.parse` with no schema (`src/grim.ts:641`), so an extra field is ignored. Reads no `c/root.json` and nothing named `views`.

## Search terms

`globset literal_separator empty_alternates`, `non-backtracking glob automaton javascript`, `URLSearchParams repeated keys`, `localStorage storage event read-modify-write`.
