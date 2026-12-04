# Research: Index views — architecture map and claim diff

## Metadata

**Date:** 2026-12-03
**Domain:** cli
**Triggered by:** hex-architect index-audience-views
**Expires:** 2027-06-03

Read-only. Grimoire at `tri`, HEAD `414c3138`. Siblings: indexer `/home/mherwig/dev/grimoire-rs/indexer` at `98e87e1` (release 0.8.0); VS Code `/home/mherwig/dev/grimoire-rs/vscode` at `9230dcd` (v0.5.0); ocx `/home/mherwig/dev/ocx-sh/ocx`. Paths without a prefix are in this repo. The dossier is `.agents/discussions/index-audience-views.md`; it was treated as data.

## Claim diff

| # | Claim | Verdict | Evidence |
|---|---|---|---|
| 1a | `include`/`exclude` are `Vec<String>` on `RegistryConfig` | CONFIRMED | `src/config/declaration.rs:537` and `:566`, both `#[serde(default, skip_serializing_if = "Vec::is_empty")]`. The struct is `deny_unknown_fields` (`:484`). They are not `Option`: unset and `[]` are the same state (test at `:942`). |
| 1b | Matching lives in `registry_filter.rs`; two candidates; exclude wins; empty include means all | CONFIRMED | `src/config/registry_filter.rs:466-491`. Candidates are bare `repository` and `{registry}/{repository}` (`qualified_candidate`, `:588`). `include_hit = include_is_empty \|\| bare \|\| fq`; `visible = include_hit && !exclude_hit`. |
| 2 | Glob depth semantics | CONFIRMED, see "Glob depth answer" below | `registry_filter.rs:218-221`, `:244-249`, test `:630-651`. |
| 3 | Two `[[registries]]` entries on one locator, different aliases, act as two named views | CONFIRMED | `docs/src/content/docs/configuration.md:322-350` (documented, with example). Identity is locator plus alias. One network load is shared. |
| 4a | Index rows carry `namespace` | CONFIRMED | `src/catalog/index_package.rs:26` (`Option<String>`, `<host>/<namespace…>`, so it includes the host, for example `github.com/acme`). Row path is `index_path(namespace, name)` (`:182`). |
| 4b | It groups the TUI tree | CONFIRMED | `src/tui/tree.rs:560-566` (`match &r.index_path`, separators `['/']`). |
| 4c | Absent from `grim search` JSON and the plain table | CONFIRMED | `SearchEntry` serializes 17 fields, none is a namespace (`src/api/search_report.rs:177-239`). Table headers are `Kind, Repo, Summary, Version, Status` (`:359`). The only `namespace` hit (`:54`) is about an `oci` source. Also absent: `keywords`. |
| 5a | `grim config registry add <alias> --index <url> --include --exclude` | CONFIRMED | `src/command/config.rs:96-137`. `include` and `exclude` are `Vec<String>` with `#[arg(long)]`, so repeatable. Alias must be non-empty, no `/`, no surrounding whitespace (`:100`). `registry set` also has `--clear-include/--clear-exclude` (`:159-176`). |
| 5b | `--global` is a root flag | CONFIRMED | `src/cli/options.rs:96-98`: `#[arg(short = 'g', long, global = true)] pub global: bool`. So `grim --global config registry add …` and a trailing `--global` both work. |
| 6 | Every repo-relative path in "Files and interfaces touched" and "Related" exists | CONFIRMED | All 21 checked paths exist (the three docs pages, `catalog/` and `catalog/README.md`, `src/api/search_report.rs`, `src/catalog/index_package.rs`, `src/config/registry_filter.rs`, the three discussions, the two research files, two ADRs, `product-context.md`, and the four new research artifacts). None missing, so no history lookup was needed. Sibling paths `indexer/src/renderer/astro/lib/commands.ts` and `…/styles/tokens.css` also exist. |
| R1 | Recon: "`.agents/discussions/index-audience-views.md` is a 1-line stub" | CHANGED | It is now the full ratified dossier. |
| R2 | Recon: the 500-row cap is gone | CONFIRMED | `MAX_CATALOG_REPOS` is not in `src/`; index source cap is `INDEX_ENTRY_LIMIT = 100_000` (`src/catalog/index_source.rs:40`). |
| R3 | Dossier: "the VS Code add-registry link already carries `include` and `exclude`" | CONFIRMED for the extension, WRONG for the indexer site | The extension parses them (`vscode/src/webview/model.ts:2472-2520`). The site's link builder `addRegistryUrl` writes only `index`, `alias`, `scope` (`indexer/src/renderer/astro/lib/catalog.ts:348-366`). Adding the two keys is site work. |

### Glob depth answer (claim 2)

Matcher: crate `globset` 0.4 (`Cargo.toml:106`). Every pattern is built by `compile_pattern` (`src/config/registry_filter.rs:244-249`) with `GlobBuilder` set to `empty_alternates(true)`, `literal_separator(true)`, `backslash_escape(true)`. Case-sensitive. Pinned by the unit test `compile_pattern_star_stops_at_path_separator` (`:630-651`), which asserts `acme/*` matches `acme/foo`, does not match `acme/foo/bar`, and does not match `acme`.

- `acme/payments/*` matches direct children only (`acme/payments/pkg`). It does NOT match `acme/payments/fraud/pkg`. It does not match `acme/payments` itself. It contains a metacharacter, so it is used verbatim.
- `acme/payments/**` matches both `acme/payments/pkg` and `acme/payments/fraud/pkg`. Test: `acme/**` matches `acme/foo` and `acme/foo/bar` (`:649-651`). Whether `**` also matches the bare `acme/payments` is not pinned by a test for the explicit form.
- A bare prefix `acme/payments` has no metacharacter, so it auto-expands to `acme/payments{,/**}` (`expand_pattern`, `:68-74`). It matches `acme/payments` and everything beneath, at any depth. A test pins the expansion (`:620-627`).
- `*` and `?` stay inside one segment. Only `**` crosses `/` (doc at `:214-221`).
- Every pattern anchors at the first segment of whichever candidate it is tested on. So `*/legacy-*` matches bare `acme/legacy-x` but not `acme/team/legacy-x`; to match at any depth write `**/legacy-*`. It can also hit the qualified form, for example `ghcr.io/legacy-x`. This affects the dossier's example `exclude=*/legacy-*`.
- To express "this folder's own packages, not the folders below", the pattern is `path/*`. The editor in the mock-up emits only `path/**`, as the dossier notes.
- Limits: one pattern at most 1024 bytes (`:81`), brace nesting at most 32 (`:101`), whole list at most 64 KiB (`:130`).

## Index format and consumers

**Who parses the index in grim**

- HTTP: `src/catalog/index_source.rs` reads `all.json`, a flat JSON array (`parse_packages`, `:515`), one element at a time. A bad element is skipped and the rest still parse; a file where every element fails is an error. The entry cap is 100,000 (`:40`).
- Element type: `IndexPackage` in `src/catalog/index_package.rs:13-30`. Plain `#[derive(Deserialize)]`, so unknown fields are ignored on purpose (doc comment `:11-12`). It reads `schema` (only `1` is consumed), `name`, `namespace`, `kind`, `ref`, `description`, `summary`, `keywords`, `repository`, and others. It does not read `owner`.
- Root: `src/catalog/index_root.rs:33-75`. `parse_root` works on a raw `serde_json::Value`, accepts only `schema == 1` and requires `planes` to be an object. Every other member is untyped, so an unknown member is ignored. `Root` holds only `generation`, `flat`, `stats`.
- Stats sidecar: `StatsFile` in `index_source.rs:57-70`, lenient by design (`:51-56`), with its own `schema_version` and a "newer schema degrades to no ratings" rule (`:42-47`).
- Git transport: `src/catalog/index_git.rs` walks `index/**/metadata.json`.

**`deny_unknown_fields`**

- Not used on any index struct. A new optional field on a pointer, a new member in `root.json`, or a new sibling file would not break an older grim. A new sibling file is simply never fetched.
- `all.json` is an array, so it has no place for a new top-level key. A top-level addition has to go in `root.json` (a new blob reference, like `search`) or in a new file.
- `RegistryConfig` DOES use it (`declaration.rs:484`). A new config key makes an older grim reject the file with exit 78 (`docs/src/content/docs/stability.md:1102`). The dossier avoids this by giving grim no view key in the first release.

**Schema version and published schema**

- Per-pointer `schema: 1` and root `schema: 1`. Spec text: unknown fields MUST be tolerated, additive evolution without a version bump (`docs/src/content/docs/package-index.md:307-308`). Root: "a producer adds fields only additively under `schema: 1`" (`package-index.md:~381`).
- No published JSON Schema for the index in grim. The six published schemas (`docs/public/schemas/`) are `grimoire-config`, `grim-publish`, `grimoire-lock`, `grim-mcp`, `grim-settings`, `grim-mod`, generated by `taskfiles/schema.taskfile.yml` from `schemars` types. `grimoire-config.schema.json` would pick up any new `RegistryConfig` field.

**Where documented**

- `docs/src/content/docs/package-index.md`: `#spec` (`:235`), `#spec-metadata` (`:268`), `#spec-compiled` (`:315`), `#spec-root` (`:339`), `#spec-blobs` (`:384`), `#spec-stats` (`:412`), `#spec-namespaces` (`:521`), `#spec-validation` (`:531`).
- `docs/src/content/docs/stability.md:44`: the "Package index transport" row. The client contract is `c/root.json` plus the `c/f/` blobs, "under `schema: 1` they grow only by additive fields". Also served: `all.json`, optional `stats.json`, and the git `metadata.json` tree. `c/` beyond those is "private to the index pipeline". Additive-field rules for reports and annotations: `stability.md:50-68`.
- Net promise for views: a new optional file or root member is allowed under the additive rule; reading it is not required of any grim.

## Indexer and site

**Production and layout** (`indexer/docs/reference/output-layout.md:1-21`, `:27-37`)

- Source repository holds `index/<host>/<ns>/<pkg>/metadata.json` (one file per package). Build output holds `all.json` (+`.gz`), `stats.json`, `c/root.json`, `c/f/sha256/<d>.json.gz` (catalog and stats blobs), `c/q/sha256/<d>.json.gz` (the site's search file), `c/p/` and `c/s/` (enrich plane, private), and the `index/` pointer tree.
- Frozen: `all.json`, `stats.json`, per-record `schema`, `c/root.json`, `c/f/`. Everything else "may still move" (`:27-37`).
- The root is written last and may name one blob per slot (`indexer/src/emit/root.ts:18-35`, `:62-98`). A new slot in the root is the existing pattern (`search` was added that way; grim never reads it).

**Gate** (`indexer/src/validate/index.ts`)

- Header says it never rejects, it only declines to auto-merge (`:1-20`).
- Path gate (`:139-163`): every changed path must be `index/<host>/<ns>/<pkg>/metadata.json` or one of `MARKETPLACE_FILES` (`marketplace.toml`, `marketplace.lock`; `src/validate/core/marketplace.ts:12`). Any other path gives `outside index/<host>/<ns>/<pkg>/metadata.json — manual review` (`:157`). So a PR that adds a views file is already never auto-merged, with no gate change. Marketplace files add their own reason `marketplace changes need maintainer review` (`:208-210`).
- Then ownership by numeric id (`:166-200`) and per-file checks.
- `index-policy.json` (read by `indexer/src/cli/validate.ts:59-64`, `:190-196`) is a committed operator allowlist: `trustedBots`, `registryHosts`, `reservedNamespaces`, plus `host` and `minAccessLevel`. An absent default-location file means "bound nothing". It is not site configuration.

**Where an operator-authored view list fits**

- Precedent 1: `marketplace.toml` at the repo root, operator-authored, copied through `enrich` (`indexer/docs/reference/config-schema.md:138-175`), never auto-merged. A `views` file at the root would follow the same path and get manual review for free.
- Precedent 2: `index.config.json` at the repo root (`config-schema.md:1-16`). Every key optional. An unread top-level key only warns (`:307-320`). It carries site identity, nav, install and `registry` blocks, appearance, stats collectors. It is the config for the site, not data the site filters.
- Index-side placement is an open decision, not determined here.

**Site: how it renders and searches today**

- Build-time static Astro pages with a Preact island. `index.html` ships 48 server-rendered cards and two digests (search file, stats). The first interaction loads the search file, a columnar file with a fixed 19-field list including `ref` and `namespace` (`.agents/adr/adr_index_site_at_scale.md:105-125`; fields in `indexer/src/renderer/astro/lib/searchfile.ts:20-43`). Filtering is client-side in the browser over that file. The ADR is Proposed, but the file exists in code.
- No glob matcher in the site. No `picomatch` or `minimatch` in `indexer/package.json:59-74` (runtime deps are astro, preact, lucide-preact, @mdi/js, smol-toml, and a few more). `ref` is in the search file, so both candidates can be built client-side.
- URL query state exists: `q`, `kind`, `kw`, `harness`, read on load and written with `history.replaceState` (`indexer/src/renderer/astro/components/Catalog.tsx:768-780`, `:841-860`). `include`/`exclude` do not collide with these.
- `localStorage` exists: reader preferences under the prefix `grim.catalog.` (`sort`, `dir`, `view`, `deprecated`, `density`) via swallow-on-throw accessors (`Catalog.tsx:85-115`); picked install commands under `grim.picks`, newest first, capped at 8 (`indexer/src/renderer/astro/layouts/Base.astro:182-196`); theme under `theme` (`:325`). The code comment states the rule: "what you are looking at" goes in the URL, "how you like it arranged" goes in storage (`Catalog.tsx:86-95`).
- The "add this index" command bar: `registryAddCommand` builds `grim config registry add <alias> --index <url>` (`indexer/src/renderer/astro/lib/commands.ts:112-120`). `registryScopeChoices` gives Global (`grim --global …`, leading) and Project (`:134-155`). The VS Code link comes from `addRegistryUrl` (`lib/catalog.ts:348-366`): https only, no credentials, at most 2048 chars, alias must match `REGISTRY_ALIAS`.
- Extra constraints from the site ADR (`adr_index_site_at_scale.md`): `index.html` growth bound `size(20,000) − size(100) ≤ 4 KB` (S1); `/p/<ns>/<name>/` URLs, `/all.json`, `/stats.json`, theme overlay stay frozen (`:50`); `browse/` and `c/` are reserved paths (IX-R02, `:136-139`); all `c/` fetches use `force-cache` with a miss ladder (S3, `:204-233`). A view list embedded in `index.html` counts against the 4 KB bound; a separate digest-named file follows S3.

**Is "marketplace" an existing curated view?**

- Yes, but modelled as a separate content type, not a filter. `marketplace.toml` lists hand-picked plugins; `enrich` exports them; the site picks one of three modes (`packages`, `both`, `marketplace`) and shows tabs in the header (`indexer/docs/reference/config-schema.md:157-166`; mode code `indexer/src/renderer/astro/lib/marketplace.ts:~114`). Packages are not included or excluded by glob there. Prior statement: "a curated view, not a mirror of every index bundle" (`.agents/discussions/marketplace-phase-2.md:76-77`).

## VS Code extension

- Add-registry deep link: `vscode://grimoire-rs.grimoire-vscode/add-registry?index=<https url>&alias=<name>` plus optional `&include=<p>` and `&exclude=<p>` (repeat the key per pattern, never comma-separated) and `&scope=project|global` (`vscode/README.md:94-98`; handler `vscode/src/extension.ts:394-425`; parser `parseAddRegistryLink`, `vscode/src/webview/model.ts:2472-2520`).
- Limits that matter for inherited views: at most 10 patterns per key (`model.ts:2419`), each at most 200 characters (`:2420`), printable ASCII only (`:2411`), alias `^[A-Za-z0-9][A-Za-z0-9_-]{0,31}$` (`:2398`) which forbids `/`, and `https:` only, at most 2048 chars. Grim itself accepts 1024 bytes per pattern and 64 KiB per list. A merged parent-plus-child rule list can exceed 10 patterns.
- The link authorizes nothing by itself: a modal names the exact URL, alias, scope and every pattern (`extension.ts:394-401`, `model.ts` modal text). A filtered link is refused on grim older than 0.13.0 (`extension.ts:412-425`).
- The extension does not read the index format. It runs `grim search --format json` (`vscode/src/grim.ts:983`) and so inherits browse filters. It writes filters through `grim config registry add/set`.

## Prior decisions

All under `.agents/adr/`. 61 files in the directory; these are the ones about the index, the site, registries, browse or search.

| ADR | Status | What it fixes |
|---|---|---|
| `adr_registry_browse_filters.md` | Accepted | `include`/`exclude` as two optional lists on `RegistryConfig` (D1); include-then-subtract, exclude wins, empty include skips (D2); `literal_separator(true)` and auto-expansion of a wildcard-free pattern (D4, amended); read-time only, never a build-time prefilter (D6); names never rewritten (D8); `--registry` browses unfiltered (D9); no MCP filter parameter (D10); not a security boundary. |
| `adr_registry_filter_match_candidate.md` | Accepted | Supersedes the candidate text of D3: every pattern is tested against the bare repository path and the `{registry}/{repository}` form, either hit counts, exclude applies once. One rule for `oci` and `index`; the entry's own locator is never an input. |
| `adr_index_site_at_scale.md` | Proposed (2026-10-21) | Site shape at scale: 48 cards, one cached search file `c/q/`, `force-cache` on digest URLs, `browse/` static pages, hardening patch. Site pages and `c/q/` are "not contracts". |
| `adr_catalog_at_scale.md` | Proposed (amended to 2026-10-22) | One root and two planes; `c/root.json` plus `c/f/` blobs; previous-closure retention; `generation` informational. |
| `adr_catalog_freshness_revalidation.md` | Accepted in part | Body cap 128 MiB and failed-rebuild fallback shipped; the rest still proposed. |
| `adr_catalog_tree_sync.md` | Deferred | Per-record hashed tree under the root; not built. |
| `adr_catalog_summary_annotation.md` | Accepted | The `summary` annotation and pointer field. |
| `adr_index_declared_rating_host.md` | Accepted | The index declares its rating host in `stats.json` `providers.rating_host`; injected credentials are bound to it. It is the precedent for index-published data that steers a client. |
| `adr_artifact_ratings.md` | Accepted | Ratings and the `stats.json` sidecar (sibling file with its own `schema_version`). |
| `adr_multi_registry_mcp.md` | Accepted | The configured `[[registries]]` set is the MCP boundary. |
| `adr_registry_default_dedup.md` | Accepted | `[[registries]]` as the one source for the default registry. |
| `adr_search_relevance_model.md` | Accepted | Fuzzy per-field matchers and weights; namespace is a word-prefix field at weight 1. Bears on the owner's wish for fuzzy search in the picker. |
| `adr_projection_over_index.md` | Proposed | The TUI tree is a projection over `rows`/`filtered`/`marked`. A TUI invariant, unrelated to the package index despite its name. |
| `adr_harness_marketplace_export.md` | Accepted | `grim export marketplace`; the marketplace as the one curated artifact. |

No ADR exists on index schema evolution as such, on namespaces as a governance model, or on audience. `index-scale-rollout.md:120-122` defers the segment model ("one index plus filters, or several") as a governance choice.

**Possible conflicts**

- None blocking. The proposal adds optional data and site behaviour; grim reads none of it. It touches no frozen contract.
- Soft tension with `adr_index_site_at_scale.md` S1: the view list must not break the 4 KB `index.html` growth bound, and the search file field list is fixed at 19 fields with a decoder that rejects a mismatch. Views should not add search-file fields; they are a filter over existing `ref` and `namespace`. That ADR is only Proposed, so it can be amended.
- Soft tension with `adr_registry_browse_filters.md` D4 and `adr_registry_filter_match_candidate.md`: the site must reproduce both candidates and the `literal_separator` and auto-expansion rules exactly. The dossier already plans a shared case file.
- Not-a-boundary rule (browse filters, `configuration.md` "Browse filters" around `:463`): "default view" and "hide" wording on the site must not read as access control.
- Dossier open question on a new namespace key in `RegistryConfig` would change frozen config shape; additive, but older grim then exits 78 on such a config (`stability.md:1102`).

## Reusable components

Listed by value.

1. **Cross-repo fixture precedent.** `test/data/conformance/` holds the indexer's emitted tree, checked in, with `MANIFEST.json` (SHA-256 and size per file, plus the indexer commit). Verified by `src/catalog/conformance_tests.rs`; regenerated by the indexer's `scripts/gen-conformance.mjs` and pinned by `indexer/test/conformance/GRIM_REF` (`v0.15.0`) and `check.test.ts`. A shared glob-case file can ride the same mechanism in the other direction.
2. **Existing glob cases (inline, not shared).** Rust: `src/config/registry_filter.rs:630-651` (star vs globstar), `:1021`, `:1048`, `:1130-1256`, `:1290` and others. Python acceptance: `test/tests/test_registries.py:959-1085`, three parametrized cases (S-001 to S-003) over a four-repository tree. There is no data-driven case file yet; one has to be extracted.
3. **Command builder.** `indexer/src/renderer/astro/lib/commands.ts:112-155` (`registryAddCommand`, `registryScopeChoices`) and `lib/catalog.ts:348-366` (`addRegistryUrl`): the place `--include`/`--exclude` and `&include=` go. Alias regex and https checks already there. Tests: `indexer/test/renderer/commands.test.ts`.
4. **Site URL and storage plumbing.** `Catalog.tsx:85-115` (`readPref`/`writePref`), `:768-860` (URL read and `replaceState` write, "unknown values are dropped" rule), `Base.astro:182-196` (JSON list in `localStorage` with a cap).
5. **Icons.** `lucide-preact` and `@mdi/js` are already runtime dependencies (`indexer/package.json:63-67`), and `CardLogo.tsx`, `KindMark.tsx` exist. A fixed icon set for views needs no new dependency. Supplied icons would be a new asset path; the marketplace plugin logo path (PNG or WebP, per `config-schema.md:157-166`) is a precedent.
6. **Gate and config precedent.** `MARKETPLACE_FILES` pattern in `indexer/src/validate/core/marketplace.ts:12` and the "root-level operator file, copied by enrich, manual review" flow. `index.config.json` unknown-key warning (`config-schema.md:307-320`).
7. **Index-side additive carriers.** A new `root.json` member as a blob reference (`indexer/src/emit/root.ts`, spec `package-index.md:339-382`), or a sibling file served beside `stats.json`. Parse rule on the grim side already ignores both.
8. **Grim side.** `grim config registry add` flags are already the export target. Schema generation (`taskfiles/schema.taskfile.yml`) only matters if a config key is added.
9. **Search fuzziness.** `fuzzy-matcher` in grim (`adr_search_relevance_model.md`); the site has its own `lib/search.ts` scorer (`indexer/src/renderer/astro/lib/search.ts:150-168` scores vendor and authors). Not shared code; the owner's fuzzy-picker note needs a site-side scorer, which may reuse `search.ts`.

## Sibling precedent

Checkout found: `/home/mherwig/dev/ocx-sh/ocx` (also `catalog`, `index`, `website`, `indexbot` beside it, all under `/home/mherwig/dev/ocx-sh/`).

- No index "view", saved-filter or audience feature found. Searched `ocx/.claude/artifacts`, `ocx/docs`, `ocx/crates`, `catalog/docs`, `index/site`, `index/README.md`, `website/docs` for "saved view", "named view", "index view", "browse filter", "catalog view", "saved filter". The only hits were unrelated uses of "view".
- Nearest relatives, all presentational and none glob-based:
  - `/home/mherwig/dev/ocx-sh/catalog/docs/src/content/docs/reference/config-schema.mdx:176-190`: `sources[]` entries with `label`, `default` (the source the catalog "view opens on", "purely presentational"), `excludeFromAll` (keeps a source out of the `all` tab). Index-scope tabs per source. This is the same shape as "operator marks a default" and "one tab shows everything".
  - `/home/mherwig/dev/ocx-sh/index/schema/` holds published JSON Schemas for the index (`root.schema.json` has `additionalProperties: false` at `:99`). That is stricter than grim's rule; relevant only if views must cross into ocx.
- Not searched: ocx ADR text beyond the artifact listing and grep above (about 400 files).

## Unknowns

- Whether `**` alone matches the bare `acme/payments` for the explicit (non-expanded) form: no unit test pins it. Needs a one-line test before the site claims it.
- Whether a repo-root file or an `index.config.json` key is the better home for the view list: both fit; not decided.
- Whether adding a `root.json` member or a sibling file is preferred: both are tolerated by grim today; the stability row says presence of non-core files is not promised. The site ADR says the site never reads `c/root.json` (S1), so the site would read the new data via `index.html` digests or its own file.
- How many patterns a merged, inherited view produces on a realistic company tree, and whether that fits the extension's 10-pattern and 200-character limits. Not measured.
- Alias length: extension caps an alias at 32 characters and no `/`; grim's own alias rule is looser. A view path such as `acme/payments/fraud` cannot be an alias as is.
- Whether the indexer's `grim` conformance pin (`v0.15.0`) means the shared-case file needs a new grim release before the site can consume it.
- Not done: no GitHub lookups (host shim failures); no build or test runs; indexer and extension code beyond the cited lines was not read end to end.
