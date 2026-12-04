# Plan: Index views, a published tree of named browse filters

## Status

- **Plan:** plan_index_views
- **Active phase:** 1 — grim pipelines (GP1, GP2, then GP3)
- **Step:** awaiting /hex-finalize (GP1 to GP3 executed and reviewed; GP4, GP5 and indexer pipelines gated)
- **Last update:** 2026-12-04 (after 17856c86: docs(config): say when bare p in exclude hides p itself)
- State:   review
- Tier:    xhigh
- Tier-grammar: 5
- Updated: 2026-12-04
- Next:    /hex-finalize for GP1 to GP3; GP4, GP5 and every indexer pipeline still wait on the gates in § Gates
- Finalize: 2026-12-04, GP1 to GP3 published as pull request 454; release gate `task --force verify` green; deep run on the first push red in one job (macOS skip ceiling), fixed by a ceiling of 310 and published again

---

## Header

- **Goal contract (binding):** `.agents/goals/adr-index-views.md`. Never prompt; every doubt is recorded below as question, research, decision. The meta-plan gate is approved by the goal loop's brief.
- **Source:** `.agents/adr/adr_index_views.md` (Proposed, D1 to D15) and `.agents/specs/design_index_views.md` (field-level contracts, test catalogue). Their decisions bind this plan; this plan designs inline and cites them (no architect re-run, no research re-run). Section numbers below (`§ 6.1`) are the design's.
- **Repositories:** `grimoire-rs/grimoire` (this worktree; pipelines `GP*`), `grimoire-rs/indexer` (local `/home/mherwig/dev/grimoire-rs/indexer`; contract wave `CW-I`, pipelines `IP*`), `grimoire-rs/vscode` (no change, confirmed). This run holds **no grant for any act in the indexer or the extension**: every `IP*` row is planned in full for a later run that holds one.
- **Branch:** `hex/adr-index-views` from `origin/main` at `2881d23b`. Indexer work starts from indexer `main` at `98e87e1` (`v0.8.0`) on a branch of the later run's choosing.
- **Classification:** large; one-way door (high) for the `views.toml` format, the published view list, the root `views` member, the URL parameters, the reserved id `all` and the alias-equals-id convention. Tier `xhigh` (auto). Overlays: `architect=inline` (ADR and design exist and were reviewed), `research=skip` (seven persisted research files plus the discover file below), `adversary=on` (this plan rules on three open one-way-door questions).
- **Gate commands.** grim: `env -u OCX_GLOBAL TMPDIR=$HOME/.cache/xtmp task verify` (a stray `/tmp/.git` on the shared host breaks three settings tests); docs steps add `env -u OCX_GLOBAL task docs:check` (Node 24) and `env -u OCX_GLOBAL task catalog:verify`. Indexer: `task check`, `npm run typecheck:tests`, and `GRIM_CHECKOUT=<grim clone> npm run conformance:check`.
- **Research:** [`research_index_views_plan_discover.md`](../research/research_index_views_plan_discover.md) (file and symbol anchors in all three repositories, written by this run), plus the ADR's: `research_index_views_{architecture_map,layering_precedent,design_gap_check}.md`, `research_index_audience_views_{recon,prior_art,community,competitive}.md`.
- **Hygiene for every worker:** never commit unless the executing orchestrator says so; never write `.claude/hooks/.state/commit-verified` by hand or shape a command around the commit guard; `/usr/bin/python3`, not `python3`; zsh, quote globs; no temp files in the repository.

## Objective

Ship index views as the ADR decides: an operator-authored `views.toml`, compiled by the indexer into a published view list, picked, built, shared and exported on the index site as one ordinary `[[registries]]` entry. grim reads no view list; it owns the glob case file both matchers are held to, proves it ignores the new data, proves the copied command works, and documents the published shape once it may freeze.

## Scope

**In:** D1 to D15, the § 13 test catalogue, the rollout order (pilot, grim, indexer, extension: nothing).
**Out:** releases, tags and the indexer's `GRIM_REF` move to an unreleased tag (owner acts, § Gates); the pilot itself (needs a real company index); everything the ADR lists under Deferred; the grim `namespace` search field and column (OQ2 ruling below).

## Planner rulings on the ADR's open questions

Rulings made by the planner in an unattended run, not by the owner. Owner acceptance is a review step of the grim pull request that carries GP3 (it records them in the ADR). Each ruling keeps the one-way door closed until the pilot can confirm it.

### R1 — OQ1: what a parent view shows, and what a folder include mark writes

- **Situation.** Reading A (a view shows its own rules plus every ancestor's) and reading B (its own plus every descendant's) store the same `views.toml`, but A's published list carries one `effective` include and exclude pair per view, one `[[registries]]` entry per export and one rule pair per share link; B needs a union that one pair cannot carry. The folder mark is site editor behaviour and writes ordinary patterns.
- **Ruling.** Build reading A and mark option (d): an include mark on folder `p` writes bare `p` (the folder and everything below); a per-node "this folder only" modifier, not a fourth state in the include, exclude, unset cycle, switches it to `p/*`. Reading A freezes only at gate F1 (the pilot recorded and these rulings accepted); until then nothing that encodes it is published: no indexer `main` merge, no indexer release, no indexer docs deploy, no grim `#spec-views` page. The mark is UI, not a format, so it stays a two-way door. Known cost: a bare `p` include on a view that has child views triggers the D2 leak warning, which is what steers operators to the modifier.
- **Alternative.** Reading B with mark (b) `p/**`. Example: parent include `a/**` with exclude `a/b/**`, and a descendant include `a/b/c/**`. Under B the parent shows `a/**` minus `a/b/**` plus `a/b/c/**`; one include and one exclude list cannot say "all of `a/b` except `a/b/c`" without a negated class, which the view grammar refuses (ADR § Key insight). The export, the `effective` field and the share link would all change shape.

### R2 — OQ2: does grim gain a `namespace` search field and column

- **Situation.** The JSON field is a one-way door on a released report (Principle 9), and the same serializer feeds the MCP `grim_search` tool, so it would freeze two surfaces. No first-release consumer needs it: the site's search file already carries `namespace` (today only in a card's `title` tooltip; `PackageRow.tsx:98-102` records that a visible namespace was removed from table rows because it wrapped the cell); the extension parses JSON structurally and would ignore it.
- **Ruling.** No grim change in the first release. D11 lands as the site part only, as the ADR names it: the namespace shown as visible text on cards, labelled "namespace", never "owner" (IP5). Table rows keep the indexer's tooltip decision. The JSON field and the plain `Namespace` column stay Deferred, as the ADR recommends.
- **Alternative.** Append `namespace` after `serves` in `SearchEntry` (`"namespace": "github.com/acme"`, `null` for an `oci` row), move the three field-count assertions from 17 to 18, add the plain column, and accept the field on MCP `grim_search` items too. It would let the TUI and extension label rows by publisher, at the cost of freezing a field on two surfaces before anyone reads it.

### R3 — OQ3: do company OCI paths mirror the org tree

- **Situation.** Views match the OCI path a publisher chooses; the gate verifies namespace and host only. If a company's paths do not encode unit, segment and team, path globs cannot express a team view.
- **Ruling.** Assume they do for the first release; the pilot records it (P1). No grim namespace-match key now: a new `RegistryConfig` key makes an older grim exit 78 and is a one-way door the pilot has not yet justified. What a pilot answer of "no" means is not decided here: it goes to the owner at F1 as a decision point (freeze anyway, or first a follow-up ADR for a separate namespace-match key, never a new candidate on `include`).
- **Alternative.** Add the namespace-match key now (`[[registries]] namespace = ["github.com/acme-payments"]`), accepting exit 78 on every grim before it, so team views work for companies with flat registry paths.

## Freeze schedule (what freezes when)

| Surface | Owner | Freezes at | Until then |
|---|---|---|---|
| Case-file layout and case ids | grim | never public; internal, append-only from GP1's merge | ids stable, answers changed only by ADR |
| `configuration.md` depth idioms and the `acme/**`-versus-bare-`acme` answer | grim | GP3 merge (it documents released, already frozen matching) | n/a |
| `views.toml` keys, id grammar, pattern grammar, D3 semantics (reading A) | indexer | first indexer release that reads `views.toml` (gate R-IDX, after F1) | indexer integration branch only; the pilot installs it from `npm pack` or a git ref |
| Published list `c/v/` (`schema: 1`), root `views` member, reader rules | indexer, documented by grim | GP4 merge in grim and R-IDX, both after F1 | grim test data only (GP5), no spec page |
| URL parameters `view`, `include`, `exclude`, `name`, `icon`; empty marker; reserved `all` | indexer | R-IDX | local or PR-preview site builds only, never a Pages deploy |
| Alias of a published view equals its `id` | indexer | R-IDX | as above |
| Built-in icon names (authored in `views.toml`, published in the list; append-only per D12) | indexer | R-IDX | as above |
| Folder-mark behaviour, storage keys, name-to-glyph mapping | indexer | never (internal or UI) | n/a |
| grim `namespace` JSON field | grim | not in this release (R2) | n/a |

**Indexer integration branch.** Every `CW-I` and `IP*` pipeline lands on one indexer integration branch (for example `feat/index-views`), never on indexer `main`, until F1. Indexer `.github/workflows/pages.yml` deploys the docs site on every push to `main` touching `docs/**`, and `release.yml` publishes any `v*` tag to npm with no pre-release channel, so a `main` merge or a tag before F1 would publish the format.

## Gates (acts this plan cannot perform)

- **R1-REL** (optional) — a grim release carrying GP1 to GP3 (the next minor after `v0.17.0`). Owner act. Ships grim's own value early; no indexer step waits on it.
- **P1-PILOT** — the pilot of ADR rollout step 0, after IP3 and IP4 land on the indexer integration branch: one real company index authors `views.toml` and runs the indexer from `npm pack` or a git ref, building locally or in a PR check, with no Pages deploy and no shared links. Record in the ADR: view count; own and effective pattern counts per view against the extension's 10-pattern cap and the 16, 80, depth-5 and 1,024 limits; the inflated view-list size against 8 MiB; the longest CLI command against 8,191 characters and the longest generated share link against 2,000 (both from C-112's functions); and the OQ3 answer. Owner or company act. The pilot's own `views.toml` is not frozen by it.
- **F1-FREEZE** — P1 recorded in the ADR, the rulings R1 to R3 accepted at review (and the owner's call on a pilot "no" for OQ3), the ADR moved from Proposed to Accepted by the owner. Unblocks GP4, the indexer integration branch's merge to `main`, and R-IDX.
- **R2-REL** — a grim release carrying GP4 and GP5 (and GP1 to GP3 if R1-REL never happened). Owner act. Unblocks IP1b (`GRIM_REF` must name a tag holding both the case file and the adopted conformance tree).
- **R-IDX** — the indexer release that ships views, after IP1b and the integration branch's merge to indexer `main`. Owner act.
- **Indexer grant** — every `CW-I` and `IP*` step, and the conformance generation GP5 consumes, needs an act in `grimoire-rs/indexer` (branch, edit, commit). This run has none.
- **Red conformance job, expected** — from IP3 until IP1b the indexer CI `conformance` job (`ci.yml`, outside `task check`) fails on the integration branch, because the seed now emits a `views` member that grim's tree at `GRIM_REF` lacks. It is not a blocker for IP4 to IP7 or the pilot; IP1b turns it green and it blocks the merge to indexer `main`.
- **Windows proof** — C-009's `cmd` half runs only in grim's `verify-deep.yml` (manual dispatch) on a pushed branch. Push and dispatch are outside this run; GP2's done-evidence names that run.

## Decision coverage by repository

| D | grim (this repo) | Needs indexer | Done-evidence |
|---|---|---|---|
| D1 `views.toml` home | none (ADR only) | IP2 reader, IP6 page | needs indexer |
| D2 flat list, limits, errors, warnings | none | CW-I types, IP2 | needs indexer |
| D3 downward inheritance | `layered-team` case (GP1) pins the § 5.3 rows | IP3 `effectiveRules`, IP6 | needs indexer |
| D4 view pattern subset | `view_grammar: false` cases and the charset boundary in the case file (GP1) | IP1a `validateViewPattern` | needs indexer |
| D5 published list, root member, `index.html` digest, retention | GP2 proves grim ignores it; GP5 adopts a real emitted tree; GP4 spec section and `stability.md` row | IP3 emit and retention, IP4 site loader | needs indexer |
| D6 default view, All tab | none | IP4 precedence, IP5 notice | needs indexer |
| D7 export forms | GP2 proves the copied command and the TOML snippet against grim; GP4 documents the copy | IP4 export, IP5 buttons, IP7 end-to-end | grim part in-repo; rest needs indexer |
| D8 URL parameters | none | IP4 | needs indexer |
| D9 browser storage | none | IP4, IP5 | needs indexer |
| D10 glob parity | GP1 case file and runners; GP3 rule invariant | IP1a vendor and matcher, IP1b pin | grim part in-repo; pin needs indexer |
| D11 namespace display | none (R2) | IP5 cards | needs indexer |
| D12 icons | none | IP2 validation, IP3 copy, IP5 render | needs indexer |
| D13 gate | none | IP2 | needs indexer |
| D14 grim and extension read no view list | GP2 tests; GP5 conformance tree with a real view list; extension confirmed unchanged (discover) | IP3 seeds the conformance fixture | GP2 in-repo; GP5 needs indexer |
| D15 clients beyond the site | GP4 reader rules and "after the command" docs | IP4 site decoder, IP6 | grim part in-repo after F1; rest needs indexer |

## Component contracts

grim (`GP*`):

- **C-001 Case-file layout** (`test/data/browse-filter-cases.json`, design § 6.5): `{"schema": 1, "filters": [{"id", "view_grammar", "include": [..], "exclude": [..], "rows": [{"registry", "repository", "visible"}]}], "invalid": [{"id", "pattern"}], "refs": [{"id", "ref", "registry": str|null, "repository": str|null}]}`. Ids unique across the file and never reused; cases append-only; `schema` bumps only for a layout change. JSON, two-space indent, trailing newline. A doc comment on the runner states: changing an expected `visible` changes frozen semantics and needs an ADR.
- **C-002 Filter runner** (test in `src/config/registry_filter.rs`): for every `filters` case, `RegistryFilter::new(&include, &exclude)` is `Ok` and `matches(registry, repository) == visible` for every row; for every case with `view_grammar: false`, each of its patterns passes `validate_filter_pattern`. A failure names the case id and row.
- **C-003 Invalid runner** (same module): every `invalid[].pattern` fails `validate_filter_pattern`. A pattern grim accepts is never placed here (it becomes a `view_grammar: false` filters case).
- **C-004 Refs runner** (test in `src/catalog/index_package.rs`): an `IndexPackage` built from JSON with that `ref` yields from `into_entry` exactly `registry` and `repository`, or no entry when both are `null`. No production change.
- **C-005 Case coverage:** every id in design § 6.5 "Minimum initial cases", in that order, with the gap-check additions it already lists; the `invalid` and `refs` rows get ids of the form `invalid-unclosed-class`, `invalid-unclosed-brace`, `invalid-empty`, `invalid-blank`, `invalid-braces-33`, `invalid-1025-bytes`, `refs-ghcr`, `refs-host-with-port`, `refs-noslash`, `refs-leading-slash`. Answers marked "whatever grim answers" (`globstar-bare-self`, `empty-alternate`, `class-range-trailing-dash`, every `view_grammar: false` case, `empty-registry`) are recorded from a run, never assumed, and listed in the GP1 commit body.
- **C-006 Cache invalidation:** `taskfiles/rust.taskfile.yml` `rust-sources` includes `test/data/browse-filter-cases.json`, so editing only the JSON re-runs `rust:verify`.
- **C-007 Root ignores `views`:** `parse_root` accepts a root whose `views` member is any JSON value (`{"sha256","size"}`, `null`, string, array, number, bool, object) and returns the same `Root`; `Root` gains no field.
- **C-008 No `c/v/` request:** an index whose `c/root.json` names a `views` blob and serves `c/v/sha256/<d>.json.gz` gives the same `grim search --format json` items as the same index without the member, and grim requests nothing under `/c/v/`.
- **C-009 Copied command and snippet (D7):** the exact strings the site will emit, `grim config registry add <alias> --index <url> --include="<p>" … --exclude="<p>" …` and the `--global` form, run through an explicit shell (`/bin/bash` on POSIX via `executable=`, `cmd` on Windows via `shell=True`, and `pwsh -Command` where `pwsh` is on PATH, else that case skips with the reason), exit 0 and store every pattern verbatim and in order; a 32-character alias works; the `[[registries]]` TOML snippet of § 5.4 with the same lists loads and browses the same rows. Patterns cover every D4 character class: letters, digits, `. _ - / :`, `*`, `**`, `?`, `[ab]`, `{a,b}` with `,`.
- **C-010 Depth idioms doc:** `configuration.md` § Browse filters states `p/*` (direct children, not `p`), `p/**` (everything below; whether it matches bare `p` is GP1's recorded answer) and bare `p` (itself and everything below).
- **C-011 Records:** `subsystem-tests.md` gains the case-file invariant (grim owns it, append-only, stable ids, indexer pins it at `GRIM_REF`, changed answer needs an ADR); the ADR's three open questions gain the planner rulings R1 to R3 marked "planner ruling, owner acceptance pending", plus a changelog row; `grim-usage/references/registries.md` reviewed for drift.
- **C-012 (gated F1) Spec section:** `package-index.md` root table gains a `views` row after `search`; a new `### View list {#spec-views}` between `#spec-blobs` and `#spec-stats` states the § 6.2 shape, producer rules (additive only under `schema: 1`), reader rules 1 to 7 with both discovery contracts, the 8 MiB cap, the icon path rule, presence not promised, and "no grim release reads it yet".
- **C-013 (gated F1) Stability row:** `stability.md` package-index transport row names the view list and the root `views` member as frozen additive-only, presence not promised, and keeps the rest of `c/` private.
- **C-014 (gated F1) Copy docs:** `configuration.md` § Browse filters gains an "Index views" paragraph (a view copied from an index site is an ordinary entry; alias is the view id; a copy never follows later edits; an unfiltered entry for the same index still shows everything; grim 0.13.0 minimum; not access control); `hosting-an-index.md` points operators to the indexer's `views.toml` reference page; drift review of `grim-authoring/references/hosting-an-index.md`, `grim-usage/references/registries.md`, `grim-usage/references/updating.md`.
- **C-015 Adopted conformance tree (needs indexer):** `test/data/conformance/**` replaced byte-for-byte by the indexer's `conformance:gen` output from IP3's seed, which carries a `views.toml`; its `c/root.json` names a `views` blob and the tree holds that `c/v/` blob. `src/catalog/conformance_tests.rs` passes unchanged: grim adopts the root, browses the same rows, and its manifest check covers the new files. No hand edit of the tree.

indexer (`CW-I`, `IP*`; every one needs indexer):

- **C-101 Types and fixtures (contract wave):** `src/views/types.ts`: `ViewsFile`, `ViewDecl`, `ViewDiagnostic {subject, problem}`, `CompiledView`, `PublishedViewList` (exactly § 6.2, every key present), `ViewFilter`, `PatternRule` (the § 5.6 rule strings). Fixtures `test/views/fixtures/layered.views.toml` (ADR D2 file) and `layered.list.json` (its § 6.2 blob with the § 5.3 effective table). Stub signatures in `src/views/{glob,file,effective,compile}.ts` and `src/renderer/astro/lib/views.ts` throw `not implemented`. `Catalog` props and `GrimoireData.digests` gain an optional `views` member. `test/views/contract.test.ts` asserts only that the fixtures parse into the types and that the golden list has every § 6.2 key on every view; it never asserts that a stub throws, so no pipeline edits it. CW-I owns it alone.
- **C-102 `validateViewPattern(p): PatternRule | null`** (D4): `null` for a valid view pattern; otherwise the first failing rule in this order: `empty pattern`, `longer than 200 characters`, `character not allowed`, `starts with -`, `braces nested deeper than 4`, `does not compile` (the last covers empty `[]`, `/` in a class, `**` in braces, `**` not a whole segment, unbalanced brackets). Example: `-a[` gives `starts with -`.
- **C-103 `compileFilter(include, exclude): ViewFilter` and `matches(f, registry, repository): boolean`** (D10): grim's rule (dual candidates, exclude wins, empty include admits all, wildcard-free auto-expansion, case-sensitive, `*`/`?` within a segment). Compiles each pattern to an automaton simulated as a state set; never builds a `RegExp` from a pattern and never expands braces to a list; worst case linear in pattern length times path length; compiled once per filter. `splitRef(ref)` splits at the first `/`, `null` on an empty side.
- **C-104 Case-file conformance:** vendored-copy half (IP1a): `test/conformance/browse-filter-cases.json` byte-identical to grim's file; vitest matches only `view_grammar: true` filters cases through C-103 and asserts that every pattern of a `view_grammar: false` case is refused by C-102 (never matched); every `invalid` pattern is refused by C-102; `refs` through `splitRef`. grim alone matches both classes. Pinned half (IP1b): `scripts/gen-conformance.mjs --pinned` and the CI sparse-checkout also diff `test/data/browse-filter-cases.json`.
- **C-105 `readViewsFile(repoRoot, config)` and `effectiveRules(views)`:** returns `{file, errors, warnings}` per § 6.1: every error row and the row-independent warnings (unknown key, unknown icon name, recursive include on a view with children, empty effective include under narrowing descendants), exact texts `views.toml: <subject>: <problem>` (design § 6.1 is normative for every string). `effectiveRules` is the D3 function (concatenation root first, exact duplicates removed, first kept), file-only, so the 8 MiB compiled-size error is computed here and the gate reports it. TOML errors use the line-and-column-only `parseToml` convention. Icons: `inside` exported from `src/marketplace/read.ts` (no copy), a walk that refuses a symlink on every path component under `views/icons/` (not only the leaf `readRegular` refuses), the `LOGO_FILE`-shaped name grammar, a view-specific 32 KiB cap checked before `logoOk`'s magic-byte test. The build throws `SiteConfigError` (exit 65) listing every error; warnings print as `warn:` lines.
- **C-106 Gate rule:** `views.toml` and `views/icons/**` are in-bounds, never auto-merged, reason `view changes need maintainer review`; one reason per C-105 error; id diff between `options.root` and `options.prTree` copies adds `view "<id>" removed or renamed: shared links, tabs and copies that name it break` per vanished id; a move adds none; no base file means no diff.
- **C-107 `compileViews(file, rows)`:** `depth`, `effective` (from C-105's `effectiveRules`), `count` (rows admitted, deprecated included), `default`, and the two row-dependent warnings (`matches no package`; `its own include patterns admit no package once inherited excludes apply`); output equals C-101's golden list for the layered fixture rows.
- **C-108 Emit and retention:** blob `c/v/sha256/<d>.json.gz` via `gzipDeterministic` (`<d>` over inflated bytes); declared icons copied to `c/v/sha256/<d>.<png|webp>` with index-relative paths; root `views: {sha256, size}` or `null`; `index.html` names the views digest, size, default id and default count, growth under 200 bytes at 1,024 views; with a default, the 48 server-rendered cards are the first 48 non-deprecated rows it admits under `compare(a, b, 'name')` and the count reads "48 of <n>". No `views.toml`: package output unchanged apart from `views: null`. Retention keeps the previous root's view list and its icons: `src/state/anchor.ts` `parseRoot` reads the `views` slot, `src/state/retention.ts` gains closure kind `v` for the `.json.gz` list and for `.png`/`.webp` icons named by that list; a two-build test shows build 2's output still serves build 1's list and icons. The conformance seed gains a `views.toml` with one `x-` icon so the generated tree carries a real list (consumed by GP5).
- **C-109 Site view-list loader:** digest and inflated size from `index.html` only (never `c/root.json`); reader rule 1: verify SHA-256 and size of the inflated bytes and cap inflation at 8 MiB (the existing `lib/digestfetch.ts` verifies neither, so the loader adds both); on a fetch failure, digest mismatch, size mismatch or oversize: S3 rungs 1 and 2 (retry with `cache: 'reload'`; reload `index.html` and use its fresh digest and size), then All with `views are unavailable`; reader rules 2 to 7 of § 6.2 (unknown keys ignored, mistyped view skipped with its descendants, `schema` other than 1 means no views, icon accepted only under the path, type and digest rule).
- **C-110 URL state** (`lib/views.ts`): parse and write per § 5.5 and § 6.3 (precedence, empty marker, 80 per list, first `view` wins, notices that never echo pattern text, readable encoding, saved-entry match on reload).
- **C-111 Storage:** § 6.4 keys under `grim.views.v1:<base>:`, caps, validation on read, read-modify-write, `storage` event refresh, failed-save notice, no write on load, import or switch except `last`.
- **C-112 Export** (design § 5.4 normative for every string): § 5.4 slug, CLI global and project forms, 8,191-character check and TOML snippet, VS Code link (`addRegistryUrl` gains `include`/`exclude`; absent over 10 with the reason; 0.3.0 line), share link (2,000-character cap), index entry (placed, flattened, disabled with reason; non-ASCII escapes), AI prompt (fixed text, data sentence, toml fence), the unfiltered-entry hint and the grim 0.13.0 line.
- **C-113 Site UI** (design § 5.5, § 5.6, § 5.9 normative for strings): a tab strip below the banner whose first tab is always All; bookmarked views as tabs (at most 12); a right-aligned combo tab showing the selected or last-picked view (published first, then saved, fuzzy search via `lib/search.ts`) with per-row hover actions (edit for saved, new from this, copy link); a "new empty view" button beside it; an edited view shows in the combo tab, never an extra tab. Notice `Showing view "<name>": <n> of <N> packages` with "show all"; "Shared link" and "Saved in this browser" labels; zero-hit `<N> matches in All`. Editor side panel with the § 5.9 tree (R1 mark and modifier; exclude writes bare `p`; struck-through excluded folders, muted unreached ones), rule pills linking to nodes, fuzzy folder filter, icon picker (short row plus searchable "more" list), two icon buttons copying the global and project command. Built-in icon vocabulary of § 6.1 mapped to glyphs. Namespace as visible text on cards, labelled "namespace" (table rows unchanged, R2). Header command bar follows the selected view.
- **C-114 Responsiveness:** view switch at 20,000 rows within the § 8 target (100 ms, recorded, not a hard gate on CI noise) for the `fraud` view and for the `near-miss-backtrack` include; a compilation spy shows one compile per list per switch.
- **C-115 Reference page:** `docs/reference/views.md` (every key, limit, error and warning; both directions of cross-layer exclusion; "change `name`, never `id`; never reuse a retired id"; next to `default`: "A view is not access control: every package stays in the published search file and on the All tab; keep a private package out of the index."; link to the grim ADR), nav and index entries, `output-layout.md` (`c/v/`), upgrade notes.
- **C-116 Cross-repo end-to-end:** for the layered fixture, the exported project command run against a real grim (the binary of `GRIM_REF`) on the built index lists exactly the rows the site matcher admits for that view.

## User-experience scenarios

- **S-001** Operator opens a PR adding `views.toml` → gate declines auto-merge with `view changes need maintainer review` and one reason per error. Error: an invalid parent → reason `views.toml: view "x": parent "y" does not exist`.
- **S-002** Operator renames id `fraud` to `fraud-team` → reason `view "fraud" removed or renamed: …`. A move (new `parent`, same id) adds none.
- **S-003** Build with an invalid file → exit 65 listing every error; warnings print and never fail.
- **S-004** Build without `views.toml` → root `views: null`, no `c/v/` file, package output unchanged; site shows only All.
- **S-005** Visitor opens the bare site of an index with a default → default view, one-line notice with "show all"; a stored last pick is shown in the combo tab, not selected.
- **S-006** Visitor picks a team view and copies the global command → runs it → `grim search` lists exactly the rows the site showed. Error: a grim before 0.13.0 exits 64 on `--include` (the site states the minimum).
- **S-007** Visitor opens a share link with one invalid pattern → no rule applied, notice `this link's view was not applied: include #3: character not allowed`, never the pattern text.
- **S-008** Visitor saves a shared view, reloads, opens a second tab → the saved entry is selected after reload; the other tab's picker refreshes. Error: blocked storage → `saved views are not stored in this browser`.
- **S-009** A view with 11 effective includes → VS Code button disabled, reason `more than 10 include patterns`; CLI command offered.
- **S-010** A command over 8,191 characters → marked `longer than the 8191 characters cmd.exe accepts`, TOML snippet with its target file offered.
- **S-011** Team lead builds a view from a published base and copies the index entry or AI prompt → a placed block with `parent`, or a flattened block with the `# not placed under …` reason, or a disabled action naming the broken rule.
- **S-012** grim user browses an index that publishes views → identical rows, no `/c/v/` request (GP2).
- **S-013** A grim change alters a case answer → grim's runner fails; after release, the indexer's pinned check fails until the vendored copy and the TypeScript matcher agree.
- **S-014** A crafted link with `acme/*a*a*a*a*a*a*a*a*a*a*a*a*b` → the tab stays responsive.
- **S-015** The view-list fetch fails after both rungs → All tab with `views are unavailable`.
- **S-016** A grim user pastes the copied command in bash, cmd or PowerShell → patterns arrive verbatim (GP2 covers bash and cmd).

## Error taxonomy and edge cases

The design is the source: build errors and warnings § 6.1 (texts, exit 65, gate reasons), link notices § 5.6, unknown-view notice § 5.5, storage failure § 6.4, reader degradation § 6.2, export disabled reasons § 5.4. Edge cases enumerated there and covered by the tests of each step: empty effective include with narrowing descendants, recursive include on a parent (leak warning), ancestor exclude erasing own includes (warning), child exclude of company packages (no warning), `view=all` with and without a default, the empty marker, 80 versus 81 patterns, 2,000 versus 2,001 characters, 8,191 versus 8,192 characters, 10 versus 11 patterns, depth 5, 1,024 views, alias collision with the registry alias (`-2`), a saved view whose base disappeared, two sites on one Pages origin. grim-side edge cases: `views` member of every JSON type (C-007), registry `""` (`empty-registry`), refs `noslash` and `/acme`.

## Constitution check (`AGENTS.md` › Core Principles)

| Principle | Status |
|---|---|
| 1 Understand first | Discover ran across all three repositories; anchors persisted |
| 2 Prove it works | Every step is test-first; grim answers recorded from runs |
| 3 Keep it safe | D4 charset, bounded matcher, text-only rendering, raster icons, prompt escaping (ADR § 7) |
| 4 Keep it simple | No grim production change; refs tested through the existing parser instead of an extracted helper |
| 5 Don't repeat yourself | **Deviation** (recorded in ADR § Boundary 1): the site carries a second implementation of grim's glob rule, held by the case file |
| 6 Ship it | Branch work, never push; releases are owner gates |
| 9 Preserve compatibility | Additive only: no grim report, config or layout change; the published formats freeze only at F1 |

## Contract wave

- **grim: none.** GP1 and GP2 share no file and no interface; the only cross-repo contract grim owns (C-001) is created by GP1's first step and frozen by design § 6.5.
- **indexer: CW-I** (needs indexer) — C-101 stubs, golden fixtures and contract tests, committed once on the indexer integration branch before any `IP*` starts.

## Parallelization

| Pipeline | Repo | Scope | Expected Files | Wave | Depends on | Marks | Status |
|---|---|---|---|---|---|---|---|
| GP1 case file | grimoire | C-001 to C-006, S-013 (grim half); D3, D4, D10 grim parts | `test/data/browse-filter-cases.json` (new), `src/config/registry_filter.rs` (tests), `src/catalog/index_package.rs` (tests), `taskfiles/rust.taskfile.yml` | 1 | — | | merged |
| GP2 non-reader and copy proofs | grimoire | C-007 to C-009, S-012, S-016, S-006 (grim half); D5, D7, D14 grim parts | `src/catalog/index_root.rs` (tests), `test/tests/test_index_transport.py`, `test/tests/test_registry_view_copy.py` (new) | 1 | — | | merged |
| GP3 idioms and records | grimoire | C-010, C-011; D10 rule, rulings R1 to R3 | `docs/src/content/docs/configuration.md`, `catalog/skills/grim-usage/references/registries.md`, `.claude/rules/subsystem-tests.md`, `.agents/adr/adr_index_views.md`, `.agents/specs/design_index_views.md` | 2 | GP1 | | merged |
| CW-I contract wave | indexer | C-101 | `src/views/types.ts`, `src/views/{glob,file,effective,compile}.ts` (stubs), `src/renderer/astro/lib/views.ts` (stub), `src/renderer/types.ts`, `src/renderer/astro/components/Catalog.tsx` (props type only), `test/views/fixtures/*`, `test/views/contract.test.ts` | I1 | indexer grant | | pending |
| IP1a matcher | indexer | C-102, C-103, C-104 (vendored copy), S-014; D4, D10 | `src/views/glob.ts`, `test/views/glob.test.ts`, `test/views/cases.test.ts`, `test/conformance/browse-filter-cases.json` (new) | I2 | CW-I | hard, review | pending |
| IP2 file and gate | indexer | C-105, C-106, S-001, S-002; D1, D2, D3 (`effectiveRules`), D12 (validation), D13 | `src/views/file.ts`, `src/views/effective.ts`, `src/marketplace/read.ts` (export `inside` only), `src/validate/core/views.ts`, `src/validate/index.ts`, `test/views/file.test.ts`, `test/views/effective.test.ts`, `test/validate/views.test.ts` | I3 | IP1a | | pending |
| IP4 site logic | indexer | C-109 to C-112, S-007 to S-011, S-015; D6, D7, D8, D9, D15 (site reader) | `src/renderer/astro/lib/views.ts`, `src/renderer/astro/lib/commands.ts`, `src/renderer/astro/lib/catalog.ts`, `test/renderer/views-*.test.ts`, `test/renderer/commands.test.ts`, `test/renderer/catalog.test.ts` | I3 | IP1a | review | pending |
| IP3 compile, emit, retention | indexer | C-107, C-108, S-003, S-004; D3, D5, D6 (server render), D12 (copy) | `src/views/compile.ts`, `src/renderer/site-views.ts` (new), `src/emit/root.ts`, `src/state/anchor.ts`, `src/state/retention.ts`, `src/cli/build.ts`, `src/renderer/index.ts`, `src/renderer/astro/pages/index.astro`, `test/conformance/seed.mjs`, `test/views/compile.test.ts`, `test/emit/root.test.ts`, `test/state/retention*.test.ts`, `test/renderer/index-page.test.ts`, `test/cli/build*.test.ts` | I4 | IP2 | hard | pending |
| GP5 adopt conformance tree | grimoire | C-015; D5, D14 grim proof on a real emitted list | `test/data/conformance/**` | gated | IP3, GP1, gate F1 | | pending |
| IP5 site UI | indexer | C-113, C-114, S-005, S-006 (site half); D6, D9, D11, D12 (render) | `src/renderer/astro/components/Catalog.tsx`, `src/renderer/astro/layouts/Base.astro`, `src/renderer/astro/components/{ViewTabs,ViewPicker,ViewEditor,ViewIcon}.tsx` (new), `src/renderer/astro/components/PackageCard.tsx`, `test/renderer/views-ui.test.tsx`, `test/renderer/hydrate.test.tsx`, `test/renderer/catalog-scale.test.tsx` | I5 | IP3, IP4 | hard | pending |
| IP6 reference docs | indexer | C-115; D1, D2, D3, D13, D15 docs | `docs/reference/views.md` (new), `mkdocs.yml`, `docs/reference/index.md`, `docs/reference/output-layout.md`, `docs/reference/config-schema.md`, `docs/ops/upgrade-notes.md` | I5 | IP3, IP4 | | pending |
| GP4 spec and copy docs | grimoire | C-012 to C-014; D5, D7, D15 grim docs; P1 record | `docs/src/content/docs/package-index.md`, `docs/src/content/docs/stability.md`, `docs/src/content/docs/configuration.md`, `docs/src/content/docs/hosting-an-index.md`, `catalog/skills/grim-authoring/references/hosting-an-index.md`, `catalog/skills/grim-usage/references/registries.md`, `catalog/skills/grim-usage/references/updating.md`, `.agents/adr/adr_index_views.md` | gated | GP3, gate F1 | | pending |
| IP1b pin | indexer | C-104 (pinned diff) | `test/conformance/GRIM_REF`, `scripts/gen-conformance.mjs`, `test/conformance/check.test.ts`, `.github/workflows/ci.yml` | gated | IP1a, gate R2-REL | | pending |
| IP7 cross-repo end-to-end | indexer | C-116, S-006 | `test/conformance/views-e2e.test.ts` (new), `.github/workflows/ci.yml` (conformance job) | gated | IP3, IP4, IP1b | | pending |

Waves `I1` to `I5` are indexer waves after the indexer grant. GP5 waits for F1 so the tree it adopts is the frozen format, never a pre-pilot one that R1-REL could ship. `gated` rows start when their named gate opens. IP1b and IP7 both edit `ci.yml`; IP7 depends on IP1b. IP3 and IP1b touch different conformance files (`seed.mjs` versus the pin, script and check).

```mermaid
graph TD
  subgraph grimoire
    GP1 --> GP3
    GP2
    GP3 --> GP4
    GP5
  end
  subgraph indexer
    CWI[CW-I] --> IP1a
    IP1a --> IP2
    IP1a --> IP4
    IP2 --> IP3
    IP3 --> IP5
    IP4 --> IP5
    IP3 --> IP6
    IP4 --> IP6
    IP1a --> IP1b
    IP1b --> IP7
    IP3 --> IP7
    IP4 --> IP7
  end
  GP1 --> GP5
  IP3 --> GP5
  F1 --> GP5
  IP3 --> PILOT{{gate P1-PILOT}}
  IP4 --> PILOT
  PILOT --> F1{{gate F1}}
  F1 --> GP4
  GP4 --> R2{{gate R2-REL}}
  GP5 --> R2
  R2 --> IP1b
  F1 --> MERGE{{indexer branch to main}}
  IP5 --> MERGE
  IP6 --> MERGE
  IP7 --> MERGE
  MERGE --> RIDX{{gate R-IDX}}
```

- **Critical path:** CW-I → IP1a → IP2 → IP3 → P1-PILOT → F1 → GP4 → R2-REL → IP1b → IP7 → indexer merge → R-IDX. Owner gates dominate wall-clock time; the longest agent chain is CW-I → IP1a → IP2 → IP3 → IP5.
- **Shippable after wave 2 (grim):** the case file with both runners, the D14 and D7 proofs, the depth-idiom docs and the recorded rulings; a grim minor can release it (R1-REL) with no indexer change. **Pilot-ready after wave I4 plus IP4:** an indexer build from the integration branch that validates, gates, compiles, emits and exports views; nothing published.
- **Under-parallelization:** IP2 waits for IP1a because the file validator calls `validateViewPattern`; IP3 waits for IP2 because compile consumes `effectiveRules` and the file model; IP5 is one pipeline because `Catalog.tsx`, `Base.astro` and the shared hydrate tests are one conflict zone (discover § Conflict zones); GP3 waits for GP1 because it documents GP1's recorded answer.

## Pipeline steps

Each step is one fresh agent: write the failing tests first, then implement, then run the gate named. A step that edits a contract-wave file reports it. A heavy step may run as two agents on the same worktree; never as two pipelines.

### GP1 — case file (grimoire)

1. Create `test/data/browse-filter-cases.json` per C-001 with every C-005 id; harvest the inline cases listed in discover § Inline cases where they add a row the minimum set lacks (keep the inline tests). For "whatever grim answers" rows, write a first guess.
2. Add the filters and invalid runners to the `registry_filter.rs` test module (serde into local test structs; load via `env!("CARGO_MANIFEST_DIR")`). Run `cargo test registry_filter`; replace each guessed answer with grim's actual answer and list every recorded answer for the commit body. If a planned `view_grammar: false` pattern is rejected by `validate_filter_pattern`, move it to `invalid` and record that.
3. Add the refs runner to the `index_package.rs` tests (C-004). Add the file to `rust-sources` (C-006). Gate: `task rust:verify`, then full `task verify`; every existing filter test, unit and acceptance, passes unchanged.

### GP2 — non-reader and copy proofs (grimoire)

1. `index_root.rs`: extend `parse_root_leaves_plane_members_and_search_untyped` (or add `parse_root_ignores_a_views_member`) for every JSON shape of `views` (C-007).
2. `test_index_transport.py`: add `/c/v/` to `UNPUBLISHED_TREE`; new test serving a root written with `write_root_json(…, views={"sha256": d, "size": n})` and a blob written by hand at `c/v/sha256/<d>.json.gz` (`_write_blob` serves only `flat` and `stats`), asserting identical items to the same index without the member and no `/c/v/` request (C-008).
3. New `test_registry_view_copy.py` (C-009): build the project and global command strings exactly as § 5.4 writes them (alias of 32 characters, includes then excludes, `--include="<p>"`), run them through the explicit shells of C-009 with the test runner's grim binary path under an isolated `GRIM_HOME`, read the stored entry back with `grim config registry show <alias> --format json` (as `test_config_registry.py:853` does), assert verbatim order; then load the equivalent TOML snippet into a fresh config and assert the same entry and the same `grim search` rows over a small index fixture. Gate: `task verify` (pytest acceptance included). Done-evidence also names a `verify-deep.yml` run on the pushed branch for the Windows `cmd` half (§ Gates).

### GP3 — idioms and records (grimoire)

1. `configuration.md` glob-dialect paragraph: add the `p/*`, `p/**`, bare `p` lines with GP1's recorded bare-self answer (C-010). Review `grim-usage/references/registries.md` per `catalog/README.md` tiers; edit only if it states depth behaviour.
2. `subsystem-tests.md`: three-line case-file invariant (C-011); stay under the 200-line rule budget; `task claude:tests`.
3. ADR records: under each of the ADR's open questions add the matching ruling (R1, R2, R3) labelled "planner ruling, owner acceptance pending"; keep the `[NEEDS CLARIFICATION]` text; add a changelog row; mirror one line in the design's § 13b. Gate: `task verify`, `task docs:check`, `task catalog:verify`.

### GP5 — adopt the conformance tree (grimoire; needs indexer)

1. After F1, with IP3 (and any pilot-driven change to it) on the indexer integration branch, run the indexer's `conformance:gen` against this grim checkout (`GRIM_CHECKOUT`), so it rewrites `test/data/conformance/**`; never edit the tree by hand. Run `cargo test conformance` and the full gate; a failure means grim reads something it must not (D14) and stops the pipeline for root-cause analysis. Gate: `task verify`.

### GP4 — spec and copy docs (grimoire; after F1)

1. Record the P1 results in the ADR (§ Migration and rollout step 0) if the gate's owner has not; the ADR status moves to Accepted only by the owner.
2. `package-index.md`: `views` row and `#spec-views` section (C-012), the example blob identical to C-101's golden list.
3. `stability.md` row (C-013); `configuration.md` "Index views" paragraph and `hosting-an-index.md` pointer (C-014).
4. Catalog drift for the three skill references (C-014). Gate: `task verify`, `task docs:check`, `task catalog:verify`.

### CW-I — contract wave (indexer)

1. Create the indexer integration branch. Types, stubs, `Catalog` props and `digests` optional `views`, fixtures and contract tests (C-101). Gate: `task check` with the contract tests green.

### IP1a — matcher (indexer)

1. Vendor grim's case file from the grim commit that landed GP1 into `test/conformance/browse-filter-cases.json`; write `test/views/cases.test.ts` per C-104 and `glob.test.ts` for C-102 (each rule string, the precedence order, one pattern from each excluded character class and a leading `-`) and C-103 (state-set simulation, compile-once spy, a 150-character near-miss path under a time bound).
2. Implement `validateViewPattern`, `compileFilter`, `matches`, `splitRef` in `src/views/glob.ts` until every case passes. No `RegExp` built from pattern text (a test greps the module for `new RegExp` and `RegExp(`). Gate: `task check`.

### IP2 — file and gate (indexer)

1. `test/views/file.test.ts` and `effective.test.ts`: one minimal file per § 6.1 error row (incl. registry-alias id, leading `-`, U+200B, U+E000, U+2028 names, the 8 MiB worst case of § 13 and the same file with short patterns) and per row-independent warning; `effectiveRules` on the § 5.3 file gives the § 5.3 effective table; icon symlink (leaf and directory), escape, oversize and bad-name cases.
2. Implement `readViewsFile` and `effectiveRules` (C-105), export `inside`, and the exit-65 path through `SiteConfigError`.
3. `test/validate/views.test.ts` and the gate rule (C-106): review-only paths, error reasons, the 8 MiB reason, the id diff (rename, delete, move, no base file). Gate: `task check`.

### IP4 — site logic (indexer)

1. Loader (C-109) with an injected `fetch`: wrong digest, wrong size, oversized inflation, recovery through both rungs with a fresh digest and size, then `views are unavailable`; reader rules on a fixture with an unknown top-level key, an unknown view key, a mistyped `name` (skipped with descendants), `schema: 2`, and bad icon path, type and digest.
2. URL parse and write (C-110): every § 13 "Indexer, site" case for precedence, empty marker, 80 and 81 patterns, notices, saved-entry reload, URL import refusing one pattern from each excluded character class and a leading `-`.
3. Storage (C-111) with a fake `localStorage` and `storage` events: every § 13 storage case.
4. Export (C-112): slug examples, CLI forms, 8,191/8,192, VS Code 10/11 and the 0.3.0 line, share 2,000/2,001, index entry placed, flattened and disabled, escapes, AI prompt, a view of 80 effective patterns per list surviving "new view from this", save and reload unchanged; `addRegistryUrl` gains `include`/`exclude`. Gate: `task check`.

### IP3 — compile, emit, retention (indexer)

1. `compile.test.ts`: the layered fixture rows give the § 5.3 membership, the two row-dependent warnings (including the § 13 legacy-team case), and C-101's golden list (C-107).
2. Emit (C-108): blob, icons, root member, `digestsOf` views key, `index.astro` default render and count; tests for no-file output, growth under 200 bytes at 1,024 views, 48 cards all in the default view. Wire `build.ts`; a build-level test shows exit 65 listing every error and `warn:` lines (S-003).
3. Retention (C-108): `anchor.ts` reads `views`, `retention.ts` kind `v` with icons, two-build regression test. Extend the conformance seed with a `views.toml` and one `x-` icon. Gate: `task check`, `npm run bench:scale` at a small size.

### IP5 — site UI (indexer)

1. Tabs, combo tab and picker, notices and labels, zero-hit hint (C-113), coexisting with `applyView` and the `grim.catalog.view` pref (new identifiers prefixed `indexView`); `Base.astro` pre-paint script learns `view`, `include`, `exclude`; a test shows the header command bar showing the selected view's command.
2. Editor side panel and tree (§ 5.9 with R1's mark and modifier): tests that an exclude mark writes the bare node path, a `**/legacy-*` rule shows only as a pill, a pill equal to a mark's pattern opens and highlights its node, loading a view restores marks and pills, and the editor refuses one pattern from each excluded character class and a leading `-`; icon picker; export buttons wired to C-112.
3. Namespace as visible text on cards (D11, R2), responsiveness tests (C-114) on a 20,000-row synthetic list from the `bench-scale` generator. Gate: `task check`; Lighthouse `quality:web` where Chrome exists.

### IP6 — reference docs (indexer)

1. Write `docs/reference/views.md` (C-115) and the nav, index, layout and upgrade-note entries; cross-check the blob example against C-101's golden list. Lands on the integration branch only (the docs site deploys from `main`). Gate: the indexer's docs build and `lychee` task.

### IP1b — pin (indexer; after R2-REL)

1. Move `GRIM_REF` to the R2-REL tag; extend `pinnedInventory` in `scripts/gen-conformance.mjs`, the CI sparse-checkout and `check.test.ts` with `test/data/browse-filter-cases.json`; run `conformance:check`. Unrelated conformance-tree drift stops the step and is reported as its own indexer task.

### IP7 — cross-repo end-to-end (indexer)

1. `views-e2e.test.ts` in the conformance job: build the layered fixture index, take C-112's project command for `fraud`, run it with the grim release binary of `GRIM_REF` (downloaded in CI) against the built index, compare `grim search --format json` repositories with the rows the site matcher admits (C-116).

## Doubts decided by the planner

Each: question → research → decision.

1. **Tier.** high or xhigh? → classify.md: a new one-way door with only a Proposed ADR, published formats, cross-repo, large → **xhigh**, architect inline (the ADR's own design ran at xhigh and was reviewed).
2. **Where the refs cases run.** The split has no standalone function → discover: inline `split_once` in `IndexPackage::into_entry`; its tests already build records from JSON → **test through `into_entry` in `index_package.rs`; no helper extracted** (no production change, no refactor commit).
3. **Case-file path versus the indexer's pin.** The pinned check reads only `test/data/conformance` → that tree is indexer-generated and manifest-checked, so a grim-owned file inside it breaks ownership and the manifest refusal → **keep the ADR's `test/data/browse-filter-cases.json`; the indexer adds a second pinned path** (IP1b).
4. **Editing only the JSON skips cached tests.** → `rust-sources` lacks `test/data/**` → **add the case file to `rust-sources`** (C-006).
5. **A test of a non-site client's root re-read (design § 13 "Discovery").** → D14 forbids any reader of the list outside the site in the first release; a reader written only for a test is dead code → **not built now; the rule is specified in GP4 and IP6 and its test lands with the first non-site reader.** Divergence from one design test line.
6. **Name clash on the site** (`grim.catalog.view` pref, `applyView`, `View`). → the URL key `view` is frozen by D8 and does not collide with a storage key → **keep the URL key; new identifiers use an `indexView` prefix; no rename of existing code.**
7. **D7 proof on the grim side.** The gap check offered an optional shell-run test → the quoting and charset claim is a grim-observable contract and costs one acceptance file → **added as GP2 step 3** (C-009) with explicit bash, cmd and, where installed, PowerShell; the cmd half needs a `verify-deep` dispatch on a pushed branch, fish stays a documented claim.
8. **Logo hardening pipeline.** → discover: `src/logo.ts` already ships the magic-byte check, but `inside` is private, `readRegular` refuses only a leaf symlink and `logoOk` caps at 1 MiB → **no hardening pipeline; IP2 exports `inside`, adds an every-component symlink walk and a 32 KiB view cap.**
9. **Release shape.** → the ADR lets the case file ship before the pilot; the spec docs and the adopted conformance tree must wait → **R1-REL (optional) carries GP1 to GP3; R2-REL carries GP4 and GP5 and is the tag IP1b pins; GP4 reaches grim `main` before R-IDX.**
10. **Moving `GRIM_REF` from `v0.15.0`.** → the move also re-pins the conformance tree → **IP1b stops and reports unrelated tree drift instead of fixing it there.**
11. **Retention of the view list** (review finding). → indexer `src/state/retention.ts` keeps only closure kinds `f/p/s/q` and `src/state/anchor.ts` drops unknown root slots, while ADR D5 says retention keeps the list → **IP3 adds kind `v` (list and icons) with a two-build test** (C-108).
12. **Conformance tree after the root changes shape** (review finding). → IP3 makes `views` always present in the root, so the indexer's pinned check fails against any grim tag holding the old tree → **GP5 adopts the regenerated tree (with a real view list) in grim; IP1b pins once, to R2-REL.**
13. **Publication before F1** (review finding). → indexer `pages.yml` deploys docs on every `main` push and `release.yml` publishes every `v*` tag → **all indexer work stays on an integration branch until F1; the pilot installs from `npm pack` or a git ref and deploys nothing.**
14. **Namespace on table rows** (review finding). → ADR D11 names cards; `PackageRow.tsx:98-102` records a deliberate removal of the row namespace for wrapping → **cards only; rows keep their tooltip.**
15. **Which warnings need rows** (review finding). → `matches no package` and the own-includes warning need package rows, the 8 MiB check needs only the file → **`effectiveRules` and structural warnings in IP2 (file-only, so the gate reports them); row-dependent warnings in IP3's compiler.**

Decided during execution of GP1 to GP3:

16. **Shared verify TMPDIR deleted mid-run.** A lock test failed with ENOENT → the shared `$HOME/.cache/grim-verify-tmp` was removed by another session on the host → **gates use a private `grim-verify-tmp-tri`**.
17. **Red wave-2 gate on an unchanged module.** `recheck_reuses_the_cached_catalog_only_while_the_file_is_unchanged` failed with no Rust change in the wave → isolated runs passed 2 of 3 at load average about 50 → **host-load flake, recorded as a retro entry; the fix-pass gate ran green.**
18. **Skip ceiling.** The fix-pass gate warned 308 skipped against `SKIP_CEILING` 304 → the four extra skips are this plan's cmd and pwsh cases; CI runners ship pwsh, so each CI leg adds two → **the ceiling is 306: `6101d981` set the local count 308, and a follow-up commit corrects it to the CI count.**
19. **Review fix pass.** No Block from any seat or codex → **applied the Warns: non-empty guards in both case runners, a typed and reused shell helper, and the "when `p` is a repository" wording.**

## Deferred findings

Review round 1 (spec reviewer, architect panel, codex `gpt-6.1-sol`) raised 5 Blocks; after de-duplication (the docs-publish Block came from two seats) and re-grading (codex's `view_grammar` Block is a wording Warn) 3 distinct Blocks remained, plus 19 Warns and 9 Suggests. All Blocks and Warns and eight Suggests were fixed in one pass; one re-validation found the Blocks fixed and raised 2 Warns and 1 Suggest, applied without a further round. Left open, for human judgment:

- **Owner acceptance of R1 to R3** and the OQ3 decision point at F1 (§ Gates). Planner rulings, not owner decisions.
- **Pilot (P1-PILOT)** needs a real company index; no one in this run can perform it.
- **Windows `cmd` and PowerShell proof of C-009** needs a pushed branch and a `verify-deep.yml` dispatch.
- **Spec Suggest 5:** IP5 and IP4 step 4 are heavy for one agent each; the plan allows two agents per step on one worktree rather than splitting the pipeline.

## Schedule log

- 2026-12-04: GP1 `e54aae30`, GP2 `aa2fd84b`, GP3 `43d1beb8` and `13f66c11`; review call (tier high, 3 sonnet seats plus codex), fix pass `1850d3c8` and `17856c86`; skip ceiling `6101d981`, corrected to 306 after it.
