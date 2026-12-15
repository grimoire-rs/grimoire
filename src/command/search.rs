// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The Grimoire Authors

//! `grim search` — query the registry catalog.
//!
//! Browses every configured registry through the shared
//! [`crate::catalog::load_catalog`] seam (the one `search` / `tui` / `mcp`
//! share): each registry's cached catalog is loaded or coordinately
//! refreshed, filtered with the [`SearchQuery`] matcher (whitespace-split AND
//! of terms: fuzzy-matched over the repo leaf name, keywords, and kind, by
//! word prefix over summary / description / namespace, plus bare kind
//! keywords — `skill`/`rule`/`bundle`/`agent`/`mcp`/`hook`/`settings`/`mod` and plurals — acting as
//! kind filters; an empty query lists everything), and badged
//! against the scope's lock + install-state. An explicit `--registry`
//! (repeatable / comma-separated) collapses the browse set to exactly those
//! registries; otherwise the declared `[[registries]]` (or the single
//! default) are all browsed and flattened into one table.
//!
//! That table is then ranked **globally by relevance** — see
//! [`rank_by_relevance`] — because fuzzy matching admits far more rows than
//! the substring matching it replaced. Ties break on registry-declaration
//! order and then the fully-qualified reference, so the unqueried browse still
//! reads in the order the catalog hands over and `--offset` pages slice one
//! stable list.
//!
//! State is data: `search` always exits 0 on the *browse* — no results, a
//! filter that admits nothing, and an unreachable registry are all exit 0.
//! Offline degrades the same way: the catalog layer serves whatever is
//! cached and never errors on a network-absent run. A config that exists
//! and fails to parse is the one non-browse failure and is **not** data —
//! it exits 78 at either scope, like every sibling command, rather than
//! silently browsing a different registry set.
//!
//! Because the browse never fails, the report has to say *what happened*
//! instead: the `sources` sibling names every browsed source and whether its
//! catalog loaded. Without it a source that failed left only a stderr
//! warning, so a partial browse and an empty catalog produced the same JSON
//! document — a consumer could not tell "nothing published" from "two of your
//! three registries did not answer" (grimoire-rs/grimoire#108). The exit code
//! is deliberately not the carrier: it cannot name *which* source failed.

use crate::config::defaults;
use clap::Args;
use std::borrow::Borrow;
use std::num::NonZeroUsize;

use crate::api::search_report::{
    SearchDownloadVersion, SearchDownloads, SearchEntry, SearchRating, SearchReport, SearchSource, SearchSourceStatus,
};
use crate::catalog::registry_catalog::{CATALOG_GATED_REGISTRIES, REGISTRY_COMPAT_DOCS_URL};
use crate::catalog::{BadgeContext, CatalogEntry, CatalogGroup, CatalogRow, SearchQuery, SortKey, SortMode, badge_of};
use crate::cli::exit_code::ExitCode;
use crate::context::Context;
use crate::install::client_target::ClientTarget;
use crate::install::install_state::{Exempt, InstallState};
use crate::install::mod_store;
use crate::install::path_anchor::AnchorRoots;
use crate::install::status_badge::{Held, StatusBadge};
use crate::install::target::{InstallTarget, active_clients};
use crate::lock::grimoire_lock::GrimoireLock;
use crate::lock::lock_io;
use crate::oci::artifact_kind::ArtifactKind;

use super::scope_resolution;
use super::status;

/// `grim search` arguments.
#[derive(Debug, Args)]
pub struct SearchArgs {
    /// Search terms, whitespace-split and ANDed, case-insensitive. A term
    /// fuzzy-matches the artifact name and keywords (subsequence: its letters
    /// must appear in order but need not be adjacent, so `kubctl` finds
    /// `kube-control`) and matches the start of a word in the summary,
    /// description or namespace. Name hits weigh most, then keywords and the
    /// summary, then the description.
    /// Results are ranked by relevance, best match first, and hits scoring
    /// below `options.search_min_relevance` percent of the best (default 50)
    /// are dropped, with a note on stderr saying how many. A bare kind
    /// keyword (`skill`/`rule`/`bundle`/`agent`/`mcp`/`hook`/`settings`/`mod`, singular
    /// or plural) filters by kind instead of matching as text, unless `--kind`
    /// is given. Empty ⇒ list the whole catalog, unranked, in registry order.
    /// Results are narrowed further by each source's `include`/`exclude`
    /// browse filter — `grim context` shows the active patterns.
    pub query: Vec<String>,

    /// Show only these kinds (repeat the flag or separate with commas). With
    /// `--kind`, every query word matches as text, so `grim search --kind skill
    /// settings` finds a skill named `vscode-settings`.
    #[arg(long, short = 'k', value_delimiter = ',')]
    pub kind: Vec<ArtifactKind>,

    /// Order the results: `name` (ascending, case-insensitive), `updated`
    /// (newest first, undated last), `rating` (most upvotes first, then
    /// newest, unrated last) or `downloads` (most pulled first, then newest,
    /// uncounted last). Unrated, uncounted and undated artifacts sort into a
    /// bucket of their own at the end — never as zero votes, zero pulls or
    /// epoch 0. Given together with a query this replaces relevance ranking; omitted,
    /// results keep today's order (relevance when queried, registry order
    /// otherwise).
    #[arg(long, value_name = "ORDER")]
    pub sort: Option<crate::catalog::SortMode>,

    /// Cap the rows printed to N of the ranked (or `--sort`ed) result,
    /// counted from `--offset`; N must be at least 1. `total` in the JSON
    /// output still counts every match, and `truncated` says whether `items`
    /// is the complete answer. Omitted, every match is listed.
    #[arg(long, value_name = "N")]
    pub limit: Option<NonZeroUsize>,

    /// Skip the first N rows of the ranked (or `--sort`ed) result before
    /// `--limit` applies, to read the next page; N may be 0 (the default).
    /// An `--offset` at or past the end lists nothing and still exits 0.
    /// `total` in the JSON output is unaffected, so `offset + items.length <
    /// total` means more rows remain. Add `--offline` to later page calls so
    /// a cache refresh cannot shift the rows between pages.
    #[arg(long, value_name = "N", default_value_t = 0)]
    pub offset: usize,

    /// Force a catalog rebuild even if the cache is fresh.
    #[arg(long)]
    pub refresh: bool,

    /// Include deprecated artifacts in results (default: hidden unless installed).
    #[arg(long)]
    pub show_deprecated: bool,

    /// Registries to search; repeatable and comma-separated (`--registry a,b`
    /// or `--registry a --registry b`) to browse several at once. Precedence
    /// (highest first): this flag (or the global `--registry`), then
    /// `GRIM_DEFAULT_REGISTRY`, then project config `default_registry`, then
    /// global config. Collapses the browse set to exactly these registries
    /// and browses them unfiltered — a configured `include`/`exclude` does
    /// not apply.
    #[arg(long, value_delimiter = ',', action = clap::ArgAction::Append)]
    pub registry: Vec<String>,

    /// Search the global scope's lock/state for badges instead of the
    /// discovered project.
    #[arg(short = 'g', long)]
    pub global: bool,

    /// Explicit project config path (for scope badge derivation).
    #[arg(long)]
    pub config: Option<std::path::PathBuf>,

    /// Walk-up seed for project-config discovery (no CLI surface — set by
    /// the `grim mcp` per-call `workspace` parameter; the CLI default is
    /// the process cwd).
    #[arg(skip)]
    pub workspace: Option<std::path::PathBuf>,
}

/// Run `grim search`.
///
/// # Errors
///
/// A malformed project or global config (78), a catalog cache parse /
/// version failure, or a genuine registry transport/auth failure during an
/// online rebuild. Offline never errors on the *browse*. A registry always
/// resolves (the built-in fallback is the last tier).
pub async fn run(ctx: &Context, args: &SearchArgs) -> anyhow::Result<(SearchReport, ExitCode)> {
    let access = super::access_seam(ctx)?;
    // Parse the raw query once for the truncation hint (the service applies
    // the same matcher per registry).
    let parsed = SearchQuery::parse_with_kinds(&args.query.join(" "), &args.kind);

    // Resolve the scope's registry set + the best-effort badge inputs once,
    // then browse every configured registry through the shared catalog
    // service (the single seam `search`/`tui`/`mcp` share). A registry given
    // via `--registry` collapses the set to exactly that registry.
    let (registries, lock, state, roots, active, target, scope, cfg_show_deprecated, min_relevance) =
        resolve_scope(ctx, args)?;
    let held = held_best_effort(ctx, scope.as_ref(), lock.as_ref(), &state, &active, target.as_ref()).await;
    let badges = BadgeContext {
        lock: lock.as_ref(),
        state: &state,
        roots: &roots,
        active: &active,
        target: target.as_ref(),
        held: &held,
    };
    // Loaded once, then filtered, scored, ranked and paged over *borrowed*
    // entries: only the returned page is ever cloned into a row, so a search
    // that returns 20 rows no longer holds a copy of the whole catalog.
    let loaded = super::grim(
        crate::catalog::load_catalogs(&ctx.paths(), &registries, &access, ctx.offline(), args.refresh).await,
    )?;
    // A user-facing browse: each source's `include`/`exclude` narrows what is
    // listed (plan C-007). The MCP `grim_search` tool inherits this by
    // delegating to `run`.
    let browsed = loaded.browse(
        &registries,
        &parsed,
        crate::catalog::CatalogScope::Browse,
        ctx.offline(),
    );

    // Read before the groups are consumed below: whether any source's listing
    // is incomplete (its walk could not finish, or its build is still
    // running), which makes `items` an incomplete answer whatever `--limit`
    // says.
    let capped = browsed.any_truncated();

    // A non-empty query against an incomplete listing may be missing matches.
    // Surface it so a short or empty result set is not read as exhaustive.
    // (An empty query is an explicit browse — `capped` in the JSON carries the
    // same fact — so no warning.)
    if capped && !parsed.is_empty() {
        for warning in capped_catalog_warnings(&browsed.groups) {
            tracing::warn!("{warning}");
        }
    }

    // Deprecated artifacts are hidden by default. The effective show flag is
    // the per-run `--show-deprecated` OR the scope's config default; an
    // installed row (badge ≠ NotInstalled — covers direct + bundle installs)
    // is always shown regardless.
    let show = args.show_deprecated || cfg_show_deprecated;

    // Read before the groups are consumed below: whether any source listed
    // rows at all *before* the query and the read-time filters ran. That is
    // what tells an empty table caused by a query, a browse filter or the
    // relevance cutoff apart from one caused by a `_catalog`-gated registry.
    let any_rows_listed = browsed.any_rows_listed();
    // A plain OCI source that actually loaded. Index sources never touch
    // `_catalog`, and a source that failed (unreachable, 401) already
    // reports its own error — the hint would misdiagnose both. Groups are
    // one per resolved registry, in order.
    let any_registry_source = browsed
        .groups
        .iter()
        .zip(&registries)
        .any(|(g, r)| g.error.is_none() && !r.kind.is_index());

    // Every browsed source and whether it loaded, read off the groups before
    // the flatten below consumes them. Group order is registry-declaration
    // order, the same order `grim context` lists `registries[]` in, and under
    // `--registry` it is exactly the collapsed browse set.
    let sources: Vec<SearchSourceStatus> = browsed
        .groups
        .iter()
        .map(|g| SearchSourceStatus {
            alias: g.alias.clone(),
            locator: g.registry.clone(),
            ok: g.error.is_none(),
            error: g.error.clone(),
            capped: g.truncated,
        })
        .collect();

    // Flatten the registry groups into the flat search table, carrying each
    // group's source attribution onto its rows — the alias/locator pair no
    // consumer can reconstruct from `repo` alone (an index serves rows from
    // many hosts). Base order is `CatalogResults::into_flat_rows`': groups in
    // declaration/precedence order, each group's entries already sorted by
    // repository.
    let source_order: Vec<SearchSource> = sources
        .iter()
        .map(|s| SearchSource {
            alias: s.alias.clone(),
            locator: s.locator.clone(),
        })
        .collect();
    let mut scored: Vec<ScoredRow<&SearchSource, &CatalogEntry>> = browsed
        .entries
        .iter()
        .zip(&source_order)
        .flat_map(|(entries, source)| entries.iter().map(move |&e| (source, e)))
        // The badge is only read for a deprecated row that would otherwise be
        // hidden; every other row's verdict does not depend on it.
        .filter(|(_, e)| {
            let deprecated = e.deprecated.is_some();
            let installed = deprecated && !show && badge_of(e, &badges) != StatusBadge::NotInstalled;
            deprecated_row_visible(show, deprecated, installed)
        })
        // Every entry here already passed the same matcher inside `browse`,
        // so it scores; a `None` would mean the two disagreed, and scoring it
        // lowest is the honest degradation.
        .map(|(source, e)| (e.score(&parsed).unwrap_or(i64::MIN), (source, e)))
        .collect();

    // The relevance cutoff decides *which* rows a query returns; `--sort`
    // below only reorders them, so it applies either way. Hidden rows are
    // announced on stderr (never stdout: `grim mcp` speaks JSON-RPC there,
    // and the JSON report stays byte-identical).
    let hidden = apply_relevance_cutoff(&mut scored, min_relevance);
    if let Some(notice) = hidden_rows_notice(hidden) {
        tracing::warn!("{notice}");
    }
    order_results(&mut scored, args.sort, &source_order);
    let (total, truncated) = apply_page(&mut scored, args.offset, args.limit, capped);

    let entries: Vec<SearchEntry> = scored
        .into_iter()
        .map(|(_, (source, e))| search_entry(source.clone(), CatalogRow::from_entry(e, &badges)))
        .collect();

    // An online browse or search whose sources listed nothing at all is
    // most often a registry that gates the `_catalog` endpoint (GitLab SaaS,
    // GHCR, Docker Hub), not a fault — point at the registry-compatibility
    // docs so an empty list is not read as "nothing published". Offline
    // (serves the cache), no loaded plain-OCI source (see above), and any
    // source that listed rows — including a query that simply matched
    // nothing in a populated catalog — all stay quiet.
    if warn_unsupported_browse(ctx.offline(), any_registry_source, any_rows_listed) {
        tracing::warn!(
            "no catalog entries; some registries ({CATALOG_GATED_REGISTRIES}) gate the `_catalog` browse endpoint and an empty list is expected — install/add/release by explicit reference works regardless; see {REGISTRY_COMPAT_DOCS_URL}"
        );
    }

    Ok((
        SearchReport::new(entries, sources)
            .with_completeness(total, truncated)
            .with_offset(args.offset),
        ExitCode::Success,
    ))
}

/// The wire entry for one materialized catalog row.
fn search_entry(source: SearchSource, r: CatalogRow) -> SearchEntry {
    SearchEntry {
        repo: r.repo(),
        source,
        kind: r.kind,
        summary: r.summary,
        description: r.description,
        repository: r.repository_url,
        revision: r.revision,
        created: r.created,
        latest_tag: r.latest_tag,
        version: r.version,
        deprecated: r.deprecated,
        replaced_by: r.replaced_by,
        oci: r.oci,
        // Absence is *unrated*, never `up: 0` — the JSON field stays null.
        rating: r.rating.map(|x| SearchRating { up: x.up, url: x.url }),
        // Same doctrine one signal over: absence is *unknown*, never 0.
        downloads: r.downloads.map(|x| SearchDownloads {
            total: x.total,
            as_of: x.as_of,
            versions: x
                .versions
                .into_iter()
                .map(|v| SearchDownloadVersion {
                    version: v.version,
                    total: v.total,
                })
                .collect(),
        }),
        status: r.badge,
        serves: r.serves,
    }
}

/// One flattened, scored row: relevance score plus its source and the row
/// itself — a [`CatalogEntry`] borrowed from the loaded catalog in `run`, an
/// owned [`CatalogRow`] in the ordering tests.
type ScoredRow<S = SearchSource, R = CatalogRow> = (i64, (S, R));

/// What the orderings read off a row.
trait Ranked {
    fn repo(&self) -> String;
    fn rating(&self) -> Option<u32>;
    fn downloads(&self) -> Option<u64>;
    fn created(&self) -> Option<&str>;
}

impl Ranked for CatalogRow {
    fn repo(&self) -> String {
        CatalogRow::repo(self)
    }
    fn rating(&self) -> Option<u32> {
        self.rating.as_ref().map(|x| x.up)
    }
    fn downloads(&self) -> Option<u64> {
        self.downloads.as_ref().map(|d| d.total)
    }
    fn created(&self) -> Option<&str> {
        self.created.as_deref()
    }
}

impl Ranked for &CatalogEntry {
    fn repo(&self) -> String {
        CatalogEntry::repo(self)
    }
    fn rating(&self) -> Option<u32> {
        self.rating.as_ref().map(|x| x.up)
    }
    fn downloads(&self) -> Option<u64> {
        self.downloads.as_ref().map(|d| d.total)
    }
    fn created(&self) -> Option<&str> {
        self.created.as_deref()
    }
}

/// Sort the flattened rows by relevance, descending, in place, in a **total**
/// order.
///
/// Fuzzy matching admits far more rows than the substring matching it
/// replaced, so ranking is what keeps the best hit visible — and it is
/// **global**, across every registry group rather than within each. The
/// per-entry `source` attribution keeps every row traceable to the
/// `[[registries]]` entry that served it, so leaving declaration order behind
/// loses no information.
///
/// Equal scores tie-break on the source's position in `source_order`
/// (registry-declaration order), then the fully-qualified reference
/// (`registry/repository`). That is the order the catalog already hands over —
/// groups in declaration order, each keyed by the qualified reference, which
/// for an `index` source spans several hosts — written out so `--offset`
/// paging never rests on the incoming order surviving a stable sort: two
/// requests for different pages must slice one and the same list. An empty
/// query scores every row 0, so the unqueried browse is exactly that tie-break
/// order, unchanged from before paging. Extracted so the ordering is unit-testable without a live registry.
fn rank_by_relevance<S: Borrow<SearchSource>, R: Ranked>(
    scored: &mut Vec<ScoredRow<S, R>>,
    source_order: &[SearchSource],
) {
    let mut keyed: Vec<_> = scored
        .drain(..)
        .map(|row| {
            let key = (
                std::cmp::Reverse(row.0),
                source_rank(source_order, row.1.0.borrow()),
                row.1.1.repo(),
            );
            (key, row)
        })
        .collect();
    keyed.sort_by(|(a, _), (b, _)| a.cmp(b));
    scored.extend(keyed.into_iter().map(|(_, row)| row));
}

/// Order the flattened rows: an explicit `--sort` mode, else relevance.
///
/// The one dispatch, extracted so the *choice* is unit-testable and not only
/// the two orderings it chooses between. `--sort` **replaces** relevance
/// rather than composing with it (C-017): composing would let the relevance
/// score dominate, so `--sort rating` would appear not to sort at all.
/// Absent the flag nothing about today's ordering changes, which is the
/// Principle 9 guarantee this function carries.
fn order_results<S: Borrow<SearchSource>, R: Ranked>(
    scored: &mut Vec<ScoredRow<S, R>>,
    sort: Option<SortMode>,
    source_order: &[SearchSource],
) {
    match sort {
        Some(mode) => sort_by_mode(scored, mode, source_order),
        None => rank_by_relevance(scored, source_order),
    }
}

/// The incomplete-listing warning for every truncated group, in group order.
fn capped_catalog_warnings(groups: &[CatalogGroup]) -> Vec<String> {
    groups
        .iter()
        .filter(|g| g.truncated)
        .map(|g| capped_catalog_warning(g.alias.as_deref(), &g.registry))
        .collect()
}

/// The warning for one source whose listing is incomplete: its `_catalog` walk
/// could not finish, or the build that fills it is still running (or was
/// interrupted) in this or another grim. Results and the total are a lower
/// bound until a later run finishes it. The source is named the way the browse
/// filter's per-source warning names it — the alias when one is declared, else
/// the locator — and escaped, since both are authored TOML echoed to a
/// terminal.
fn capped_catalog_warning(alias: Option<&str>, locator: &str) -> String {
    let name = alias.unwrap_or(locator).escape_debug();
    format!(
        "catalog for source '{name}' is incomplete: its listing has not finished, so results and the total are a lower bound; the next online grim search retries it"
    )
}

/// Cut the ordered rows to the `--offset`/`--limit` page, returning
/// `(total, truncated)`.
///
/// `total` is the row count before the cut — the ranked, sorted list the
/// browse filter, deprecated visibility, query and relevance cutoff left.
/// `truncated` is `true` when the rows are not the complete answer: the page
/// skipped or removed at least one, or `capped` says a source's listing is
/// incomplete. The skip precedes the limit, both after [`order_results`],
/// so `offset..offset + limit` is a slice of the one ordered list; an offset
/// at or past the end leaves no rows and is not an error.
fn apply_page<T>(rows: &mut Vec<T>, offset: usize, limit: Option<NonZeroUsize>, capped: bool) -> (usize, bool) {
    let total = rows.len();
    rows.drain(..offset.min(total));
    if let Some(limit) = limit {
        rows.truncate(limit.get());
    }
    (total, capped || rows.len() < total)
}

/// Sort the flattened rows by an explicit `--sort` mode, in place.
///
/// Delegates the comparison itself to [`crate::catalog::browse_sort`], the one
/// comparator `grim search`, `grim tui` and the package index's own catalog
/// page share — three surfaces disagreeing about what "sorted by rating"
/// means is exactly what a shared comparator prevents. That comparator is
/// total within one source, but the same reference can be served by two, so
/// the final key here is the source's position in `source_order`: `--offset`
/// paging never rests on the incoming order surviving a stable sort, the same
/// rule [`rank_by_relevance`] follows.
fn sort_by_mode<S: Borrow<SearchSource>, R: Ranked>(
    scored: &mut Vec<ScoredRow<S, R>>,
    mode: SortMode,
    source_order: &[SearchSource],
) {
    let mut keyed: Vec<_> = scored
        .drain(..)
        .map(|row| {
            let r = &row.1.1;
            let key = SortKey::new(r.rating(), r.downloads(), r.created(), &r.repo());
            (key, source_rank(source_order, row.1.0.borrow()), row)
        })
        .collect();
    keyed.sort_by(|(a, ra, _), (b, rb, _)| crate::catalog::browse_sort::compare(a, b, mode).then(ra.cmp(rb)));
    scored.extend(keyed.into_iter().map(|(_, _, row)| row));
}

/// A source's position in registry-declaration order; an unknown source last.
fn source_rank(source_order: &[SearchSource], source: &SearchSource) -> usize {
    source_order.iter().position(|s| s == source).unwrap_or(usize::MAX)
}

/// Whether to warn that a registry's `_catalog` browse may be unsupported.
///
/// Gate: online (an offline browse legitimately serves the local cache), at
/// least one browsed source is a plain OCI registry that loaded — an
/// index-only set never touches `_catalog`, and a failed source (index or
/// OCI) already gets its own per-source warn and JSON `error`, so this hint
/// would misdiagnose it — AND no source **listed** anything
/// ([`crate::catalog::CatalogResults::any_rows_listed`]), counted before
/// the query, the browse filter and the relevance cutoff.
///
/// Counting before all three is what lets the hint fire under a query (a
/// `_catalog`-gated registry lists nothing whatever you search for) while a
/// query, a filter (C-019 names that one itself) or the cutoff that emptied
/// a populated catalog stays quiet: any listed row proves the browse works.
///
/// Extracted so the gate is unit-testable without a live registry.
fn warn_unsupported_browse(offline: bool, any_registry_source: bool, any_rows_listed: bool) -> bool {
    !offline && any_registry_source && !any_rows_listed
}

/// Drop the rows scoring below `min_percent` of the best, returning how
/// many were dropped. `0` lists every match: [`crate::catalog::retain_relevant`]
/// keeps every row then, including an unscored one carried as `i64::MIN`.
fn apply_relevance_cutoff<T>(scored: &mut Vec<(i64, T)>, min_percent: u32) -> usize {
    let before = scored.len();
    crate::catalog::retain_relevant(scored, min_percent);
    before - scored.len()
}

/// The warning an explicit `--registry` search logs when the config that
/// would supply `options.search_min_relevance` fails to load; `err` is that
/// load error, which names the file.
fn default_cutoff_warning(err: &str) -> String {
    format!(
        "ignoring options.search_min_relevance, using the default cutoff ({}): {err}",
        defaults::SEARCH_MIN_RELEVANCE
    )
}

/// The one stderr line telling the user the relevance cutoff hid rows, or
/// `None` when it hid none.
fn hidden_rows_notice(hidden: usize) -> Option<String> {
    match hidden {
        0 => None,
        1 => Some("1 weaker match hidden; set options.search_min_relevance to 0 to list all".to_string()),
        n => Some(format!(
            "{n} weaker matches hidden; set options.search_min_relevance to 0 to list all"
        )),
    }
}

/// Whether a catalog row survives the deprecated-hiding filter.
///
/// Deprecated rows are hidden unless the effective `show` flag is on, or the
/// row is installed (`installed` = badge is anything other than
/// `NotInstalled`, covering direct and bundle-provided installs). A
/// non-deprecated row is always visible. Extracted so the gate is
/// unit-testable without a full catalog.
fn deprecated_row_visible(show: bool, deprecated: bool, installed: bool) -> bool {
    show || !deprecated || installed
}

/// What [`resolve_scope`] hands back: the ordered browse set, the badge
/// inputs (lock, install state, anchor roots, active clients, and the
/// install target the `Pending` badge needs), the resolved scope the held
/// hook and settings verdicts read, and the scope's `show_deprecated` default.
/// What [`load_badges_best_effort`] hands back, ahead of `show_deprecated`.
type BestEffortBadges = (
    Option<GrimoireLock>,
    InstallState,
    AnchorRoots,
    Vec<ClientTarget>,
    Option<InstallTarget>,
    Option<scope_resolution::ResolvedScope>,
    u32,
);

type SearchScope = (
    Vec<crate::config::ResolvedRegistry>,
    Option<GrimoireLock>,
    InstallState,
    AnchorRoots,
    Vec<ClientTarget>,
    Option<InstallTarget>,
    Option<scope_resolution::ResolvedScope>,
    bool,
    u32,
);

/// The target `grim install` would resolve for `scope`, or `None` when it
/// cannot be resolved (an invalid client name in `[options].clients`).
///
/// Best-effort on purpose: badges are advisory, and a browse must not fail on
/// a config error that only a mutating command needs to enforce. `None` just
/// costs the `Pending` badge, never the search.
fn install_target_best_effort(
    scope: &scope_resolution::ResolvedScope,
    global_clients: &[ClientTarget],
) -> Option<InstallTarget> {
    InstallTarget::parse_with_global(
        &scope.workspace,
        scope.scope,
        &[],
        &scope.options.clients,
        global_clients,
        &scope.options.vendors,
    )
    .ok()
}

/// Resolve the registry browse set and best-effort badge inputs for the
/// search. The registry set spans every configured `[[registries]]` (or the
/// single default), so `grim search` browses all of them at once; an
/// explicit `--registry` (repeatable / comma-separated) collapses the set to
/// exactly those registries. Badge
/// derivation is best-effort — a missing project config just means "nothing
/// installed" rather than a hard failure.
///
/// # Errors
///
/// A malformed or invalid config at **either** scope (exit 78) — the global
/// one via [`super::global_config_tiers`], the project one via the
/// scope resolution below. The `--registry` path reads the configs only
/// best-effort, for badges and the relevance cutoff: a broken one costs
/// just those (with one warning naming it), so an explicit registry keeps
/// working past it.
fn resolve_scope(ctx: &Context, args: &SearchArgs) -> anyhow::Result<SearchScope> {
    // An explicit `--registry` on the command collapses the browse set to
    // exactly those registries (in order, deduped, first is primary),
    // independent of any `[[registries]]` declared in config. No config scope
    // is resolved on this path, so the config `show_deprecated` default is
    // `false` (only the `--show-deprecated` flag can reveal them).
    if !args.registry.is_empty() {
        // The fallback tier is reachable here only via all-empty flag
        // values (`--registry ""`); a browse fallback must be the index,
        // never a `_catalog`-gated registry.
        let registries =
            crate::config::resolve_registries(&args.registry, &[], None, &[], None, super::FALLBACK_INDEX, None);
        let (lock, state, roots, active, target, scope, min_relevance) = load_badges_best_effort(ctx, args);
        return Ok((
            registries,
            lock,
            state,
            roots,
            active,
            target,
            scope,
            false,
            min_relevance,
        ));
    }

    let scope = match scope_resolution::resolve_in(ctx, args.global, args.config.as_deref(), args.workspace.as_deref())
    {
        Ok(scope) => scope,
        // No config to resolve — `NotDiscovered`, or an explicit `--config`
        // path that is not there. Browse the flag/env/global fallback chain
        // via `registries_global_fallback` — the same seam the TUI and fetch
        // use — so the global `[[registries]]`/default tiers are honored
        // and the final tier is the built-in package index (issue #41: a
        // hand-rolled chain here browsed the push-side GHCR fallback,
        // which gates `_catalog`). Badge inputs are empty; with no scope
        // to detect against, treat every client as active (no output is
        // filtered).
        // The global `[options]` come off the same single load, so a
        // `grim config set --global options.search_min_relevance` applies
        // here too.
        Err(e) if scope_resolution::config_not_found(&e) => {
            let (registries, global_options) = super::global_fallback(ctx)?;
            let roots = AnchorRoots::resolve(std::path::PathBuf::new(), ctx);
            return Ok((
                registries,
                None,
                InstallState::empty(std::path::Path::new("")),
                roots,
                ClientTarget::ALL.to_vec(),
                None,
                None,
                false,
                global_options.resolved().search_min_relevance,
            ));
        }
        // A config that EXISTS and failed to parse is a different condition,
        // and it must not share the fallback: browsing a *different* registry
        // set at exit 0 hides the very file the user has to fix, while
        // `grim context` / `config get` / `add` all exit 78 on it naming the
        // path. `config_not_found` is the same predicate `grim tui` uses to
        // separate "offer to init" from "surface the parse failure".
        Err(e) => return Err(anyhow::Error::from(crate::error::Error::from(e))),
    };
    let registries = super::registries_for_scope(ctx, &scope)?;
    let lock = lock_io::load(&scope.lock_path).ok();
    let mut state = scope_resolution::read_state(&scope)
        .map(|read| read.exempt(Exempt::Browse))
        .unwrap_or_else(|_| InstallState::empty(&scope.state_path));
    mod_store::overlay_records(&mut state, &scope.roots.grim_home, &scope.workspace, scope.scope);
    let global_clients = super::global_clients(ctx, scope.scope, &scope.options.clients);
    let active = active_clients(&scope.workspace, scope.scope, &global_clients);
    let target = install_target_best_effort(&scope, &global_clients);
    let show_deprecated = scope.options.show_deprecated;
    let min_relevance = scope.options.resolved().search_min_relevance;
    Ok((
        registries,
        lock,
        state,
        scope.roots.clone(),
        active,
        target,
        Some(scope),
        show_deprecated,
        min_relevance,
    ))
}

/// Load the scope's lock + install-state + anchor roots for badge
/// derivation, degrading to an empty state when no scope resolves or the
/// files are absent/corrupt (badges are advisory, never fail the search).
///
/// Also the `--registry` path's relevance cutoff: the resolved scope's
/// `options.search_min_relevance`, else (no project) the global config's,
/// else the default. Best-effort like the badges — the `--registry` path
/// must keep working past a broken config, so a config that fails to load
/// costs only the setting, announced by one warning naming the file.
fn load_badges_best_effort(ctx: &Context, args: &SearchArgs) -> BestEffortBadges {
    let scope = match scope_resolution::resolve_in(ctx, args.global, args.config.as_deref(), args.workspace.as_deref())
    {
        Ok(scope) => scope,
        Err(e) => {
            // No project: the global config is the one that applies. Any
            // other failure is a config that exists and did not load.
            let min_relevance = if scope_resolution::config_not_found(&e) {
                super::global_fallback(ctx).map(|(_, options)| options.resolved().search_min_relevance)
            } else {
                Err(anyhow::Error::from(crate::error::Error::from(e)))
            }
            .unwrap_or_else(|err| {
                tracing::warn!("{}", default_cutoff_warning(&format!("{err:#}")));
                defaults::SEARCH_MIN_RELEVANCE
            });
            let roots = AnchorRoots::resolve(std::path::PathBuf::new(), ctx);
            return (
                None,
                InstallState::empty(std::path::Path::new("")),
                roots,
                ClientTarget::ALL.to_vec(),
                None,
                None,
                min_relevance,
            );
        }
    };
    let lock = lock_io::load(&scope.lock_path).ok();
    let mut state = scope_resolution::read_state(&scope)
        .map(|read| read.exempt(Exempt::Browse))
        .unwrap_or_else(|_| InstallState::empty(&scope.state_path));
    mod_store::overlay_records(&mut state, &scope.roots.grim_home, &scope.workspace, scope.scope);
    let global_clients = super::global_clients(ctx, scope.scope, &scope.options.clients);
    let active = active_clients(&scope.workspace, scope.scope, &global_clients);
    let target = install_target_best_effort(&scope, &global_clients);
    let min_relevance = scope.options.resolved().search_min_relevance;
    (
        lock,
        state,
        scope.roots.clone(),
        active,
        target,
        Some(scope),
        min_relevance,
    )
}

/// What a plain install would not write for a hook or settings package the
/// lock holds. Built only when the lock declares one; every failure is
/// logged at `debug` and holds nothing, since a browse never fails on it.
async fn held_best_effort(
    ctx: &Context,
    scope: Option<&scope_resolution::ResolvedScope>,
    lock: Option<&GrimoireLock>,
    state: &InstallState,
    active: &[ClientTarget],
    target: Option<&InstallTarget>,
) -> Held {
    let (Some(scope), Some(target)) = (scope, target) else {
        return Held::default();
    };
    let hooks = status::declares_a_hook(scope, lock);
    let settings = status::declares_settings(&scope.set, lock);
    if !hooks && !settings {
        return Held::default();
    }
    let hook_inputs = if hooks {
        status::HookArmingInputs::resolve(ctx, scope, target, lock)
            .inspect_err(|err| tracing::debug!("hook verdicts unavailable for the badges: {err:#}"))
            .ok()
    } else {
        None
    };
    let settings_inputs = if settings {
        status::SettingsArmingInputs::resolve(ctx, scope, target, lock, state)
            .await
            .inspect_err(|err| tracing::debug!("settings verdicts unavailable for the badges: {err:#}"))
            .ok()
    } else {
        None
    };
    status::held(
        &status::HeldScope {
            lock,
            state,
            roots: &scope.roots,
            active,
            target,
            grim_home: ctx.grim_home(),
            lock_matches_config: status::lock_matches_config(&scope.set, lock),
        },
        hook_inputs.as_ref(),
        settings_inputs.as_ref(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args() -> SearchArgs {
        SearchArgs {
            query: Vec::new(),
            kind: Vec::new(),
            sort: None,
            limit: None,
            offset: 0,
            refresh: false,
            show_deprecated: false,
            registry: Vec::new(),
            global: false,
            config: None,
            workspace: None,
        }
    }

    /// The rendered `grim search` help text.
    fn search_help() -> String {
        use clap::CommandFactory as _;

        /// Minimal parse harness so the arg tree renders in isolation.
        #[derive(clap::Parser)]
        struct Harness {
            #[command(subcommand)]
            _cmd: Sub,
        }

        #[derive(clap::Subcommand)]
        enum Sub {
            Search(SearchArgs),
        }

        Harness::command()
            .find_subcommand_mut("search")
            .expect("`search` is a subcommand")
            .render_long_help()
            .to_string()
    }

    #[test]
    fn search_help_states_that_a_browse_filter_can_hide_rows() {
        // W-14 / U5: a user reading only `--help` could not learn that a
        // `[[registries]]` browse filter narrows this command's output at
        // all, nor that `--registry` silently discards it on the same
        // registry. Collapsed first, because clap wraps to the terminal
        // width; the trailing period is clap's to strip, so it is not
        // asserted.
        let collapsed = search_help().split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(
            collapsed.contains(
                "Results are narrowed further by each source's `include`/`exclude` browse filter — `grim context` shows the active patterns"
            ),
            "the query arg must say a filter can hide rows; got:\n{collapsed}"
        );
        assert!(collapsed.contains("--kind"), "help must list --kind; got:\n{collapsed}");
        assert!(
            collapsed.contains(
                "Collapses the browse set to exactly these registries and browses them unfiltered — a configured `include`/`exclude` does not apply"
            ),
            "--registry must say it discards the filter; got:\n{collapsed}"
        );
    }

    #[test]
    fn warn_unsupported_browse_only_when_online_and_nothing_listed() {
        // Online + a registry-kind source + nothing listed → warn (likely a
        // `_catalog`-gated registry). Mixed sets (index + registry) still
        // warn — the registry half may be gated.
        assert!(warn_unsupported_browse(false, true, false));
        // Index-only browse set → quiet: `_catalog` was never involved, and
        // a failed index fetch has its own warn.
        assert!(!warn_unsupported_browse(false, false, false));
        // Something listed → quiet (browse works).
        assert!(!warn_unsupported_browse(false, true, true));
        // Offline → quiet regardless (the cache is the source of truth).
        assert!(!warn_unsupported_browse(true, true, false));
        assert!(!warn_unsupported_browse(true, false, false));
    }

    #[test]
    fn warn_unsupported_browse_stays_quiet_when_a_query_or_filter_emptied_the_result() {
        // H4 and the original false-alarm fix: a populated catalog that a
        // query, an `include` list (C-019 already names it) or the relevance
        // cutoff narrowed to nothing has proved its `_catalog` browse works,
        // so the gate reads the PRE-query listing and stays quiet.
        assert!(!warn_unsupported_browse(false, true, true));
        // …while a gated registry lists nothing whatever the query — the hint
        // now fires under a query too, which the old `parsed.is_empty()`
        // conjunct silenced.
        assert!(warn_unsupported_browse(false, true, false));
    }

    #[test]
    fn zero_min_relevance_keeps_an_unscored_row() {
        // "0 lists every match": a row whose score is `None` is carried as
        // `i64::MIN`, and the cutoff keeps it (and hides nothing) at 0.
        let mut scored = vec![(90, "strong"), (i64::MIN, "unscored")];
        assert_eq!(apply_relevance_cutoff(&mut scored, 0), 0);
        assert_eq!(scored.len(), 2);
    }

    #[test]
    fn cutoff_reports_how_many_rows_it_hid() {
        let mut scored = vec![(100, "a"), (60, "b"), (40, "c"), (10, "d")];
        assert_eq!(apply_relevance_cutoff(&mut scored, 50), 2);
        let kept: Vec<&str> = scored.iter().map(|(_, r)| *r).collect();
        assert_eq!(kept, vec!["a", "b"]);
    }

    #[test]
    fn default_cutoff_warning_names_the_fallback_and_the_cause() {
        assert_eq!(
            default_cutoff_warning("/g/grimoire.toml: bad"),
            "ignoring options.search_min_relevance, using the default cutoff (50): /g/grimoire.toml: bad"
        );
    }

    #[test]
    fn hidden_rows_notice_names_the_count_and_the_setting() {
        assert_eq!(hidden_rows_notice(0), None);
        assert_eq!(
            hidden_rows_notice(1).as_deref(),
            Some("1 weaker match hidden; set options.search_min_relevance to 0 to list all")
        );
        assert_eq!(
            hidden_rows_notice(3).as_deref(),
            Some("3 weaker matches hidden; set options.search_min_relevance to 0 to list all")
        );
    }

    #[test]
    fn search_help_names_the_cutoff_setting_and_every_kind_keyword() {
        let collapsed = search_help().split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(
            collapsed.contains("below `options.search_min_relevance` percent of the best (default 50)"),
            "--help must name the setting, not a hard-coded half; got:\n{collapsed}"
        );
        for kind in ArtifactKind::ALL {
            assert!(
                collapsed.contains(&format!("`{}`", kind.kind_str())),
                "--help must list kind keyword {kind}; got:\n{collapsed}"
            );
        }
    }

    #[test]
    fn no_scope_honors_the_global_min_relevance() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(
            tmp.path().join("grimoire.toml"),
            "[options]\nsearch_min_relevance = 0\n",
        )
        .unwrap();
        let ctx = Context::hermetic(tmp.path().to_path_buf());
        let mut a = args();
        a.config = Some(tmp.path().join("no-such/grimoire.toml"));
        let (.., min_relevance) = resolve_scope(&ctx, &a).expect("scope resolves");
        assert_eq!(min_relevance, 0);
    }

    #[test]
    fn explicit_registry_honors_the_configured_min_relevance() {
        // A resolved project scope supplies its value…
        let tmp = tempfile::tempdir().unwrap();
        let cfg = tmp.path().join("project.toml");
        std::fs::write(&cfg, "[options]\nsearch_min_relevance = 20\n").unwrap();
        std::fs::write(
            tmp.path().join("grimoire.toml"),
            "[options]\nsearch_min_relevance = 0\n",
        )
        .unwrap();
        let ctx = Context::hermetic(tmp.path().to_path_buf());
        let mut a = args();
        a.registry = vec!["ghcr.io".to_string()];
        a.config = Some(cfg);
        let (.., min_relevance) = resolve_scope(&ctx, &a).expect("scope resolves");
        assert_eq!(min_relevance, 20);

        // …and with no project the global config's value applies.
        a.config = Some(tmp.path().join("no-such/grimoire.toml"));
        let (.., min_relevance) = resolve_scope(&ctx, &a).expect("scope resolves");
        assert_eq!(min_relevance, 0);
    }

    #[test]
    fn explicit_registry_survives_a_broken_global_config_with_the_default_cutoff() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("grimoire.toml"), "surprise = true\n").unwrap();
        let ctx = Context::hermetic(tmp.path().to_path_buf());
        let mut a = args();
        a.registry = vec!["ghcr.io".to_string()];
        a.config = Some(tmp.path().join("no-such/grimoire.toml"));
        let (.., min_relevance) = resolve_scope(&ctx, &a).expect("the --registry branch always resolves");
        assert_eq!(min_relevance, defaults::SEARCH_MIN_RELEVANCE);
    }

    #[test]
    fn rank_by_relevance_sorts_descending_across_registry_groups() {
        // Ranking is global: a strong hit from the second registry outranks a
        // weak hit from the first, which declaration order would have put on
        // top.
        let rows = vec![
            scored_row(10, "reg-a", "weak", None, None),
            scored_row(90, "reg-b", "strong", None, None),
            scored_row(50, "reg-a", "mid", None, None),
        ];
        assert_eq!(
            ordered_repos(rows, None),
            vec!["reg-b/strong", "reg-a/mid", "reg-a/weak"]
        );
    }

    #[test]
    fn rank_by_relevance_breaks_ties_on_declaration_order_then_repository() {
        // Equal scores: the source declared first leads whatever the input
        // order, then the repository path orders within a source.
        let rows = vec![
            scored_row(7, "reg-b", "gamma", None, None),
            scored_row(7, "reg-a", "beta", None, None),
            scored_row(7, "reg-a", "alpha", None, None),
        ];
        let order = [source("reg-a"), source("reg-b")];
        let mut scored = rows;
        order_results(&mut scored, None, &order);
        let got: Vec<String> = scored.into_iter().map(|(_, (_, r))| r.repo()).collect();
        assert_eq!(got, vec!["reg-a/alpha", "reg-a/beta", "reg-b/gamma"]);
    }

    #[test]
    fn rank_by_relevance_keeps_the_unqueried_browse_in_declaration_order() {
        // The empty-query browse scores every row 0, so it reads source by
        // source in declaration order, repository-sorted within each — even
        // though `reg-z` sorts after `reg-a` alphabetically.
        let rows = vec![
            scored_row(0, "reg-z", "last", Some(1), None),
            scored_row(0, "reg-a", "first", Some(99), None),
        ];
        let order = [source("reg-z"), source("reg-a")];
        let mut scored = rows;
        order_results(&mut scored, None, &order);
        let got: Vec<String> = scored.into_iter().map(|(_, (_, r))| r.repo()).collect();
        assert_eq!(got, vec!["reg-z/last", "reg-a/first"]);
    }

    #[test]
    fn rank_by_relevance_keeps_a_multi_host_index_source_in_qualified_reference_order() {
        // One `index` source serves several hosts and the catalog hands its rows
        // over keyed by `registry/repository`. Host order and path order
        // disagree here, so a tie-break on the bare repository path would flip
        // the unqueried browse and every equal-score tie.
        let idx = source("https://index.example");
        let row = |score, registry: &str, repository: &str| {
            let (_, (_, r)) = scored_row(score, registry, repository, None, None);
            (score, (idx.clone(), r))
        };
        for score in [0, 7] {
            let mut scored = vec![row(score, "ghcr.io", "zzz/x"), row(score, "quay.io", "aaa/x")];
            order_results(&mut scored, None, std::slice::from_ref(&idx));
            let got: Vec<String> = scored.into_iter().map(|(_, (_, r))| r.repo()).collect();
            assert_eq!(got, vec!["ghcr.io/zzz/x", "quay.io/aaa/x"], "score {score}");
        }
    }

    fn source(registry: &str) -> SearchSource {
        SearchSource {
            alias: None,
            locator: registry.to_string(),
        }
    }

    /// One scored row: a relevance score plus a rated/dated catalog row.
    /// Everything the sort does not read is left at its resting value.
    fn scored_row(
        score: i64,
        registry: &str,
        repository: &str,
        rating: Option<u32>,
        created: Option<&str>,
    ) -> (i64, (SearchSource, crate::catalog::CatalogRow)) {
        let row = crate::catalog::CatalogRow {
            kind: Some("skill".to_string()),
            registry: registry.to_string(),
            repository: repository.to_string(),
            index_path: None,
            summary: None,
            description: None,
            keywords: Vec::new(),
            repository_url: None,
            revision: None,
            created: created.map(str::to_string),
            deprecated: None,
            replaced_by: None,
            oci: crate::catalog::OciMeta::default(),
            latest_tag: None,
            version: None,
            rating: rating.map(|up| crate::catalog::registry_catalog::RatingSummary {
                up,
                target: "t".to_string(),
                url: "https://example/1".to_string(),
                provider: None,
                host: None,
            }),
            downloads: None,
            serves: None,
            badge: StatusBadge::NotInstalled,
        };
        let source = SearchSource {
            alias: None,
            locator: registry.to_string(),
        };
        (score, (source, row))
    }

    /// The repository order the command's real dispatch produces for a given
    /// `--sort` value — the same call `run` makes, so a dispatch that stopped
    /// honouring the flag fails here and not only end-to-end. The source order
    /// is each source's first appearance, which is what `run` hands over
    /// (groups concatenated in registry-declaration order).
    fn ordered_repos(mut scored: Vec<ScoredRow>, sort: Option<SortMode>) -> Vec<String> {
        let mut order: Vec<SearchSource> = Vec::new();
        for (_, (s, _)) in &scored {
            if !order.contains(s) {
                order.push(s.clone());
            }
        }
        order_results(&mut scored, sort, &order);
        scored.into_iter().map(|(_, (_, r))| r.repo()).collect()
    }

    #[test]
    fn sort_rating_orders_the_whole_table_with_unrated_last_s010() {
        // S-010 at the command layer: the flag's three-key order reaches the
        // rendered table, and an unrated row lands in its own bucket at the
        // bottom rather than tying with a genuine `up: 0`. The WHOLE order is
        // asserted, including the two rows that tie on upvotes — a comparator
        // that returned `Equal` there would pass a head-of-list assertion.
        let rows = vec![
            scored_row(0, "ghcr.io", "acme/unrated", None, Some("2026-06-01T00:00:00Z")),
            scored_row(0, "ghcr.io", "acme/zero", Some(0), None),
            scored_row(0, "ghcr.io", "acme/old-five", Some(5), Some("2020-01-01T00:00:00Z")),
            scored_row(0, "ghcr.io", "acme/new-five", Some(5), Some("2026-01-01T00:00:00Z")),
        ];
        assert_eq!(
            ordered_repos(rows, Some(SortMode::Rating)),
            vec![
                "ghcr.io/acme/new-five",
                "ghcr.io/acme/old-five",
                "ghcr.io/acme/zero",
                // Never folded to 0 — it would have sorted level with `zero`.
                "ghcr.io/acme/unrated",
            ]
        );
    }

    #[test]
    fn sort_overrides_relevance_on_a_non_empty_query_s011() {
        // S-011: with a query present, `--sort` REPLACES the relevance
        // ranking. The scores here are deliberately the exact inverse of the
        // rating order, so a comparator that composed the two — or that ran
        // after `rank_by_relevance` and relied on `sort_by`'s stability —
        // would hand back the relevance order instead.
        let rows = || {
            vec![
                scored_row(90, "ghcr.io", "acme/best-match", Some(1), None),
                scored_row(10, "ghcr.io", "acme/most-upvotes", Some(99), None),
            ]
        };
        assert_eq!(
            ordered_repos(rows(), Some(SortMode::Rating)),
            vec!["ghcr.io/acme/most-upvotes", "ghcr.io/acme/best-match"],
            "--sort rating must ignore the relevance score entirely"
        );

        // …and the same input, same query, through the same dispatch without
        // the flag still ranks by score — so the override is the flag's doing
        // and not a regression, and neither assertion can pass by agreeing
        // with the other.
        assert_eq!(
            ordered_repos(rows(), None),
            vec!["ghcr.io/acme/best-match", "ghcr.io/acme/most-upvotes"]
        );
    }

    #[test]
    fn absent_sort_leaves_relevance_ranking_unchanged_principle_9() {
        // Principle 9: `--sort` is a new optional flag, so the flagless run
        // must be exactly what it is today — relevance descending under a
        // query, incoming registry order without one. Both arms run through
        // `order_results`, the dispatch `run` itself calls.
        let queried = vec![
            scored_row(10, "reg-a", "weak", None, None),
            scored_row(90, "reg-b", "strong", None, None),
        ];
        let browse = vec![
            scored_row(0, "reg-z", "last", Some(1), None),
            scored_row(0, "reg-a", "first", Some(99), None),
        ];
        for (rows, label, expected) in [
            (queried, "queried", vec!["reg-b/strong", "reg-a/weak"]),
            // An empty query keeps the browse listing byte-for-byte as the
            // registries declared it — the rating would have reordered it.
            (browse, "browse", vec!["reg-z/last", "reg-a/first"]),
        ] {
            assert_eq!(
                ordered_repos(rows, None),
                expected,
                "the {label} run must be untouched by the new flag"
            );
        }
    }

    #[test]
    fn search_help_documents_the_three_sort_orders() {
        // The flag's accepted values and its relevance-override behaviour are
        // the user-visible half of C-017; a user who cannot learn from
        // `--help` that `--sort` replaces relevance will read a rating sort
        // that "does nothing" as a bug.
        let collapsed = search_help().split_whitespace().collect::<Vec<_>>().join(" ");
        for value in [
            "- name: Leaf name ascending, case-insensitive",
            "- updated: Publishing date descending; undated last",
            "- rating: Upvotes descending, then date descending; unrated last",
        ] {
            assert!(
                collapsed.contains(value),
                "--sort must offer {value:?} as a documented order; got:\n{collapsed}"
            );
        }
        assert!(
            collapsed.contains("Given together with a query this replaces relevance ranking"),
            "--sort must say it overrides relevance; got:\n{collapsed}"
        );
    }

    fn limit(n: usize) -> Option<std::num::NonZeroUsize> {
        std::num::NonZeroUsize::new(n)
    }

    #[test]
    fn total_counts_every_row_before_the_limit() {
        let mut rows = vec![1, 2, 3, 4, 5];
        let (total, truncated) = apply_page(&mut rows, 0, limit(2), false);
        assert_eq!((total, truncated), (5, true));
        assert_eq!(rows, vec![1, 2]);

        // A limit at or above the row count cuts nothing and is not truncation.
        let mut rows = vec![1, 2, 3];
        assert_eq!(apply_page(&mut rows, 0, limit(3), false), (3, false));
        assert_eq!(apply_page(&mut rows, 0, limit(9), false), (3, false));
        assert_eq!(rows, vec![1, 2, 3]);
    }

    #[test]
    fn limit_applies_after_the_order_is_settled() {
        // The rows arrive in the opposite order to their ratings, so a limit
        // applied before the sort would keep the first two arrivals instead of
        // the two most-upvoted.
        let mut scored = vec![
            scored_row(0, "ghcr.io", "acme/low", Some(1), None),
            scored_row(0, "ghcr.io", "acme/mid", Some(5), None),
            scored_row(0, "ghcr.io", "acme/high", Some(9), None),
        ];
        order_results(&mut scored, Some(SortMode::Rating), &[source("ghcr.io")]);
        let (total, truncated) = apply_page(&mut scored, 0, limit(2), false);
        let kept: Vec<String> = scored.into_iter().map(|(_, (_, r))| r.repo()).collect();
        assert_eq!(kept, vec!["ghcr.io/acme/high", "ghcr.io/acme/mid"]);
        assert_eq!((total, truncated), (3, true));
    }

    #[test]
    fn a_capped_source_truncates_even_without_a_limit() {
        let mut rows = vec![1, 2, 3];
        assert_eq!(apply_page(&mut rows, 0, None, true), (3, true));
        assert_eq!(apply_page(&mut rows, 0, None, false), (3, false));
        assert_eq!(rows, vec![1, 2, 3], "no limit leaves every row in place");
    }

    fn ids(n: usize) -> Vec<usize> {
        (0..n).collect()
    }

    #[test]
    fn apply_page_skips_before_it_limits() {
        let mut rows = ids(10);
        assert_eq!(apply_page(&mut rows, 3, limit(4), false), (10, true));
        assert_eq!(rows, vec![3, 4, 5, 6]);

        // Offset alone skips and keeps the rest.
        let mut rows = ids(5);
        assert_eq!(apply_page(&mut rows, 2, None, false), (5, true));
        assert_eq!(rows, vec![2, 3, 4]);

        // A limit reaching past the end is just the tail.
        let mut rows = ids(5);
        assert_eq!(apply_page(&mut rows, 3, limit(9), false), (5, true));
        assert_eq!(rows, vec![3, 4]);
    }

    #[test]
    fn apply_page_offset_zero_is_the_old_limit_behaviour() {
        let mut rows = ids(5);
        assert_eq!(apply_page(&mut rows, 0, None, false), (5, false));
        assert_eq!(rows, ids(5));
        assert_eq!(apply_page(&mut rows, 0, limit(5), false), (5, false));
        assert_eq!(apply_page(&mut rows, 0, limit(2), false), (5, true));
    }

    #[test]
    fn apply_page_offset_at_or_past_the_end_is_empty_not_an_error() {
        for offset in [5, 6, 10_000, usize::MAX] {
            let mut rows = ids(5);
            assert_eq!(
                apply_page(&mut rows, offset, limit(2), false),
                (5, true),
                "offset {offset}"
            );
            assert!(rows.is_empty(), "offset {offset}");
        }
        let mut rows: Vec<usize> = Vec::new();
        assert_eq!(apply_page(&mut rows, 0, None, false), (0, false));
    }

    #[test]
    fn apply_page_an_offset_over_no_rows_skipped_nothing_so_is_not_truncated() {
        // Nothing matched, so `items` is the complete (empty) answer however
        // far the caller offset; only a source cap can make it partial.
        let mut rows: Vec<usize> = Vec::new();
        assert_eq!(apply_page(&mut rows, 5, None, false), (0, false));
        assert_eq!(apply_page(&mut rows, 5, None, true), (0, true));
    }

    /// Write a fresh cache for `ghcr.io` holding `count` rows of an
    /// incomplete listing (`truncated`), the file a `--registry ghcr.io`
    /// browse reads.
    fn seed_capped_cache(home: &std::path::Path, count: usize) {
        let paths = crate::store::paths::GrimPaths::new(home.to_path_buf());
        let path = paths.catalog_file_for("ghcr.io");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let entries: serde_json::Map<String, serde_json::Value> = (0..count)
            .map(|i| {
                let repository = format!("acme/pkg-{i:03}");
                (
                    format!("ghcr.io/{repository}"),
                    serde_json::json!({
                        "registry": "ghcr.io",
                        "repository": repository,
                        "kind": "skill",
                        "fetched_at": "2026-08-09T00:00:00Z",
                    }),
                )
            })
            .collect();
        let file = serde_json::json!({
            "version": 1,
            "registry": "ghcr.io",
            "scope": "",
            "truncated": true,
            "built_at": grimoire_hook_core::time::rfc3339_utc(std::time::SystemTime::now()),
            "entries": entries,
        });
        std::fs::write(&path, serde_json::to_vec(&file).unwrap()).unwrap();
    }

    #[tokio::test]
    async fn a_capped_source_reports_a_lower_bound_on_every_page_through_run() {
        // An incomplete listing reaches `run` only as the cache's `truncated`
        // flag. Seed one with 600 rows: `total` counts them all and
        // `truncated` stays true at offset 0 and at an offset equal to the
        // cached rows' end, where `offset + len < total` alone could not tell
        // the caller anything. Offline, because online a truncated cache is
        // rebuilt.
        use crate::cli::printer::Printable as _;

        let tmp = tempfile::tempdir().unwrap();
        seed_capped_cache(tmp.path(), 600);
        let ctx = Context::hermetic(tmp.path().to_path_buf()).with_offline();
        for (offset, shown) in [(0, 2), (500, 2), (600, 0)] {
            let mut a = args();
            a.registry = vec!["ghcr.io".to_string()];
            a.config = Some(tmp.path().join("no-such/grimoire.toml"));
            a.workspace = Some(tmp.path().to_path_buf());
            a.offset = offset;
            a.limit = NonZeroUsize::new(2);
            let (report, code) = run(&ctx, &a).await.expect("a seeded browse never fails");
            assert_eq!(code, ExitCode::Success);
            let mut buf = Vec::new();
            report.print_json(&mut buf).unwrap();
            let v: serde_json::Value = serde_json::from_slice(&buf).unwrap();
            assert_eq!(v["items"].as_array().unwrap().len(), shown, "offset {offset}");
            assert_eq!(v["total"], 600, "offset {offset}");
            assert_eq!(v["truncated"], true, "offset {offset}");
            assert_eq!(v["sources"][0]["capped"], true, "offset {offset}");
        }
    }

    #[test]
    fn apply_page_a_capped_source_is_truncated_at_any_offset() {
        let mut rows = ids(3);
        assert_eq!(apply_page(&mut rows, 0, None, true), (3, true));
    }

    /// A row for `ghcr.io/acme/tool` served by the named source: the same
    /// reference, and identical in every sort key, from two sources.
    fn served_by(alias: &str) -> ScoredRow {
        let mut row = scored_row(7, "ghcr.io", "acme/tool", Some(3), Some("2026-01-01T00:00:00Z"));
        row.1.0 = SearchSource {
            alias: Some(alias.to_string()),
            locator: "ghcr.io/acme".to_string(),
        };
        row
    }

    #[test]
    fn a_reference_served_by_two_sources_orders_by_declaration_rank_in_every_mode() {
        // Nothing but the source tells these two rows apart, so the order is
        // only deterministic if the source rank is a sort key. Fed in the
        // reverse of declaration order, a comparator that left it to the
        // incoming order would hand back `b` first and a page boundary between
        // the pair would shift between runs.
        let order = [
            SearchSource {
                alias: Some("a".to_string()),
                locator: "ghcr.io/acme".to_string(),
            },
            SearchSource {
                alias: Some("b".to_string()),
                locator: "ghcr.io/acme".to_string(),
            },
        ];
        let modes = std::iter::once(None).chain(SortMode::ALL.map(Some));
        for sort in modes {
            let mut rows = vec![served_by("b"), served_by("a")];
            order_results(&mut rows, sort, &order);
            let aliases: Vec<_> = rows.iter().map(|(_, (s, _))| s.alias.clone().unwrap()).collect();
            assert_eq!(aliases, ["a", "b"], "sort {sort:?} must rank source a before b");
        }
    }

    #[test]
    fn relevance_order_is_independent_of_the_input_order() {
        // Equal scores across two sources and several repositories, shuffled
        // every which way: the output must be the one list, or two page
        // requests could slice different lists.
        let order = [source("reg-a"), source("reg-b")];
        let base = || {
            vec![
                scored_row(7, "reg-a", "m", None, None),
                scored_row(7, "reg-a", "c", None, None),
                scored_row(7, "reg-b", "a", None, None),
                scored_row(7, "reg-b", "z", None, None),
                scored_row(9, "reg-b", "top", None, None),
                scored_row(7, "reg-a", "x", None, None),
            ]
        };
        let expected = vec!["reg-b/top", "reg-a/c", "reg-a/m", "reg-a/x", "reg-b/a", "reg-b/z"];
        let n = base().len();
        // Every rotation and every reversal of the input is a distinct shuffle.
        for rot in 0..n {
            for reverse in [false, true] {
                let mut rows = base();
                rows.rotate_left(rot);
                if reverse {
                    rows.reverse();
                }
                order_results(&mut rows, None, &order);
                let got: Vec<String> = rows.into_iter().map(|(_, (_, r))| r.repo()).collect();
                assert_eq!(got, expected, "rotation {rot}, reversed {reverse}");
            }
        }
    }

    #[test]
    fn pages_of_any_size_concatenate_to_the_unpaged_list_in_every_mode() {
        let order = [source("reg-a"), source("reg-b")];
        let mk = || {
            let mut rows = Vec::new();
            for i in 0..23 {
                // Few distinct scores, ratings and dates, so ties are everywhere.
                let registry = if i % 3 == 0 { "reg-b" } else { "reg-a" };
                let date = ["2026-01-01T00:00:00Z", "2026-02-01T00:00:00Z"][i % 2];
                rows.push(scored_row(
                    (i % 4) as i64,
                    registry,
                    &format!("acme/r{i:02}"),
                    if i % 5 == 0 { None } else { Some((i % 3) as u32) },
                    if i % 7 == 0 { None } else { Some(date) },
                ));
            }
            rows
        };
        let modes = [
            None,
            Some(SortMode::Name),
            Some(SortMode::Updated),
            Some(SortMode::Rating),
            Some(SortMode::Downloads),
        ];
        for mode in modes {
            let mut full = mk();
            order_results(&mut full, mode, &order);
            let unpaged: Vec<String> = full.into_iter().map(|(_, (_, r))| r.repo()).collect();
            assert_eq!(unpaged.len(), 23);

            for k in [1, 2, 3, 5, 7, 22, 23, 40] {
                let mut stitched: Vec<String> = Vec::new();
                let mut offset = 0;
                loop {
                    // A fresh, differently-shuffled input per request: pages
                    // come from separate invocations in real use.
                    let mut rows = mk();
                    rows.rotate_left(offset % 23);
                    order_results(&mut rows, mode, &order);
                    let (total, _) = apply_page(&mut rows, offset, limit(k), false);
                    assert_eq!(total, 23);
                    if rows.is_empty() {
                        break;
                    }
                    offset += rows.len();
                    stitched.extend(rows.into_iter().map(|(_, (_, r))| r.repo()));
                }
                assert_eq!(stitched, unpaged, "mode {mode:?}, page size {k}");
            }
        }
    }

    #[test]
    fn offset_flag_accepts_zero_and_rejects_negatives_and_text() {
        #[derive(clap::Parser)]
        struct Harness {
            #[command(flatten)]
            args: SearchArgs,
        }
        use clap::Parser as _;

        assert_eq!(Harness::try_parse_from(["search"]).unwrap().args.offset, 0);
        for (arg, want) in [("0", 0), ("100", 100)] {
            let parsed = Harness::try_parse_from(["search", "--offset", arg]).expect("a valid offset");
            assert_eq!(parsed.args.offset, want);
        }
        for bad in ["-1", "abc", "1.5", ""] {
            assert!(
                Harness::try_parse_from(["search", "--offset", bad]).is_err(),
                "--offset {bad:?} must be a usage error"
            );
        }
    }

    #[test]
    fn search_help_documents_offset_and_paging() {
        let collapsed = search_help().split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(collapsed.contains("--offset <N>"), "got:\n{collapsed}");
        assert!(
            collapsed.contains("`offset + items.length < total` means more rows remain"),
            "--offset must state the has-more recipe; got:\n{collapsed}"
        );
    }

    #[test]
    fn kind_flag_accepts_repeats_and_commas() {
        #[derive(clap::Parser)]
        struct Harness {
            #[command(flatten)]
            args: SearchArgs,
        }
        use clap::Parser as _;

        let want = vec![ArtifactKind::Agent, ArtifactKind::Skill];
        let commas = Harness::try_parse_from(["search", "--kind", "agent,skill"]).unwrap();
        assert_eq!(commas.args.kind, want);
        let repeats = Harness::try_parse_from(["search", "-k", "agent", "-k", "skill"]).unwrap();
        assert_eq!(repeats.args.kind, want);
    }

    #[test]
    fn kind_flag_rejects_an_unknown_kind() {
        #[derive(clap::Parser)]
        struct Harness {
            #[command(flatten)]
            _args: SearchArgs,
        }
        use clap::Parser as _;

        let err = Harness::try_parse_from(["search", "--kind", "bogus"])
            .err()
            .expect("bogus is not a kind");
        assert_eq!(err.kind(), clap::error::ErrorKind::InvalidValue);
    }

    #[test]
    fn limit_flag_rejects_zero_and_non_integers() {
        #[derive(clap::Parser)]
        struct Harness {
            #[command(flatten)]
            args: SearchArgs,
        }
        use clap::Parser as _;

        let parsed = Harness::try_parse_from(["search", "--limit", "3"]).expect("3 is a valid limit");
        assert_eq!(parsed.args.limit, limit(3));
        assert_eq!(Harness::try_parse_from(["search"]).unwrap().args.limit, None);
        for bad in ["0", "-1", "many", "1.5"] {
            assert!(
                Harness::try_parse_from(["search", "--limit", bad]).is_err(),
                "--limit {bad} must be a usage error"
            );
        }
    }

    #[test]
    fn search_help_documents_limit_and_the_json_total() {
        let collapsed = search_help().split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(collapsed.contains("--limit <N>"), "got:\n{collapsed}");
        assert!(
            collapsed.contains("`total` in the JSON output still counts every match"),
            "--limit must say it caps the rows printed and not the JSON total; got:\n{collapsed}"
        );
    }

    #[test]
    fn capped_catalog_warning_pins_the_wording_and_names_the_source() {
        assert_eq!(
            capped_catalog_warning(Some("acme"), "ghcr.io/acme"),
            "catalog for source 'acme' is incomplete: its listing has not finished, so results and the total are a lower bound; the next online grim search retries it"
        );
        // An unaliased entry is named by its locator, the way the browse
        // filter's own per-source warning names it.
        assert!(
            capped_catalog_warning(None, "registry.example/team")
                .starts_with("catalog for source 'registry.example/team' is incomplete:")
        );
        // A bidi override in an authored alias is escaped, not echoed raw.
        assert!(!capped_catalog_warning(Some("a\u{202e}b"), "r").contains('\u{202e}'));
    }

    fn group(url: &str, alias: Option<&str>, truncated: bool) -> CatalogGroup {
        CatalogGroup {
            registry: url.to_string(),
            alias: alias.map(str::to_string),
            truncated,
            built_at: String::new(),
            served_offline: false,
            error: None,
            rows_before_filter: 0,
            rows: Vec::new(),
        }
    }

    #[test]
    fn capped_catalog_warnings_name_each_truncated_group_alone() {
        let groups = [
            group("ghcr.io/acme", Some("oci"), true),
            // Not truncated: no warning.
            group("ghcr.io/other", None, false),
            group("https://index.example", Some("idx"), true),
        ];
        assert_eq!(
            capped_catalog_warnings(&groups),
            vec![
                capped_catalog_warning(Some("oci"), "ghcr.io/acme"),
                capped_catalog_warning(Some("idx"), "https://index.example"),
            ]
        );
        assert!(
            capped_catalog_warnings(&groups[1..2]).is_empty(),
            "an untruncated group warns nothing"
        );
    }

    #[test]
    fn deprecated_row_visible_hides_only_hidden_deprecated_uninstalled() {
        // show=true reveals everything.
        assert!(deprecated_row_visible(true, true, false));
        assert!(deprecated_row_visible(true, true, true));
        // Non-deprecated rows are always visible.
        assert!(deprecated_row_visible(false, false, false));
        // Installed-but-deprecated stays visible even when hidden.
        assert!(deprecated_row_visible(false, true, true));
        // The one hidden case: hidden, deprecated, and not installed.
        assert!(!deprecated_row_visible(false, true, false));
    }

    #[test]
    fn explicit_registry_collapses_browse_set() {
        // `--registry` on the command collapses the browse set to exactly
        // that registry (historical single-registry behavior), regardless of
        // any configured `[[registries]]`. Hermetic so the developer's
        // environment cannot interpose.
        let tmp = tempfile::tempdir().unwrap();
        let ctx = Context::hermetic(tmp.path().to_path_buf());
        let mut a = args();
        a.registry = vec!["ghcr.io".to_string()];
        let (registries, ..) = resolve_scope(&ctx, &a).expect("scope resolves");
        assert_eq!(registries.len(), 1);
        assert_eq!(registries[0].url, "ghcr.io");
    }

    #[test]
    fn empty_registry_flag_falls_back_to_builtin_index() {
        // Regression (issue #41): `--registry ""` takes the explicit-flag
        // branch, whose fallback tier must be the public package index, not
        // the push-side GHCR fallback (GHCR gates `_catalog`). Reverting the
        // branch's fallback constant to `FALLBACK_REGISTRY` must fail here —
        // no other test drives an all-empty `--registry`.
        let tmp = tempfile::tempdir().unwrap();
        let ctx = Context::hermetic(tmp.path().to_path_buf());
        let mut a = args();
        a.registry = vec![String::new()];
        let (registries, ..) = resolve_scope(&ctx, &a).expect("scope resolves");
        assert_eq!(registries.len(), 1);
        assert_eq!(registries[0].url, crate::command::FALLBACK_INDEX);
        assert!(registries[0].kind.is_index());
    }

    #[test]
    fn no_registry_anywhere_browses_builtin_fallback() {
        // No --registry, no env, no config default anywhere ⇒ the built-in
        // public package index is the sole browse target (never an error):
        // GHCR gates `_catalog`, so a bare registry fallback would browse
        // empty — the index lists the ecosystem instead.
        let tmp = tempfile::tempdir().unwrap();
        let cfg = tmp.path().join("grimoire.toml");
        std::fs::write(&cfg, "[options]\n").unwrap();
        let ctx = Context::hermetic(tmp.path().to_path_buf());
        let mut a = args();
        a.config = Some(cfg);
        let (registries, ..) = resolve_scope(&ctx, &a).expect("scope resolves");
        assert_eq!(registries.len(), 1);
        assert_eq!(registries[0].url, crate::command::FALLBACK_INDEX);
        assert!(registries[0].kind.is_index());
    }

    #[test]
    fn no_scope_falls_back_to_builtin_index() {
        // Regression (issue #41): outside any project — scope resolution
        // fails — the browse fallback must be the public package index,
        // never the push-side GHCR fallback (GHCR gates `_catalog`, so a
        // bare registry fallback browses empty and mis-warns). A missing
        // explicit config path forces `resolve_in` to Err deterministically
        // (no reliance on the CWD walk-up).
        let tmp = tempfile::tempdir().unwrap();
        let ctx = Context::hermetic(tmp.path().to_path_buf());
        let mut a = args();
        a.config = Some(tmp.path().join("no-such/grimoire.toml"));
        let (registries, ..) = resolve_scope(&ctx, &a).expect("scope resolves");
        assert_eq!(registries.len(), 1);
        assert_eq!(registries[0].url, crate::command::FALLBACK_INDEX);
        assert!(registries[0].kind.is_index());
    }

    #[test]
    fn no_scope_honors_global_registries() {
        // Regression (issue #41, second defect): a `[[registries]]`-only
        // GLOBAL config must be honored by a search run outside any project
        // — parity with the TUI and fetch fallbacks, which already fold the
        // global tiers via `registries_global_fallback`.
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(
            tmp.path().join("grimoire.toml"),
            "[[registries]]\nurl = \"global-search.example\"\ndefault = true\n",
        )
        .unwrap();
        let ctx = Context::hermetic(tmp.path().to_path_buf());
        let mut a = args();
        a.config = Some(tmp.path().join("no-such/grimoire.toml"));
        let (registries, ..) = resolve_scope(&ctx, &a).expect("scope resolves");
        let urls: Vec<&str> = registries.iter().map(|r| r.url.as_str()).collect();
        assert_eq!(urls, vec!["global-search.example"]);
    }

    #[test]
    fn explicit_registry_browse_set_carries_no_filter_s014() {
        // Plan S-014 / C-009: `--registry` overrides the browse set rather
        // than selecting within it, so the config's `include`/`exclude` are
        // dropped along with the alias. Reporting the config's patterns here
        // would misdescribe what the run browses (S-019).
        //
        // This also pins the deliberate asymmetry recorded in the plan: the
        // `--registry` branch reads the configs only best-effort (for badges
        // and `options.search_min_relevance`), so it still resolves (exit 0)
        // on a machine with a broken global config.
        let tmp = tempfile::tempdir().unwrap();
        let cfg = tmp.path().join("grimoire.toml");
        std::fs::write(
            &cfg,
            "[[registries]]\nalias = \"acme\"\nurl = \"ghcr.io/acme\"\ninclude = [\"platform/**\"]\n",
        )
        .unwrap();
        let ctx = Context::hermetic(tmp.path().to_path_buf());
        let mut a = args();
        a.config = Some(cfg);
        a.registry = vec!["ghcr.io/other".to_string()];
        let (registries, ..) = resolve_scope(&ctx, &a).expect("the --registry branch always resolves");
        assert_eq!(registries.len(), 1);
        assert_eq!(registries[0].url, "ghcr.io/other");
        assert_eq!(
            registries[0].filter,
            crate::config::registry_filter::RegistryFilter::default(),
            "a forced browse set is genuinely unfiltered"
        );
    }

    #[test]
    fn declared_filter_reaches_the_search_browse_set_s001() {
        // Plan S-001 at the command layer: the patterns authored on a
        // `[[registries]]` entry are compiled onto the source `grim search`
        // browses, so `load_catalog`'s `Browse` scope has something to apply.
        let tmp = tempfile::tempdir().unwrap();
        let cfg = tmp.path().join("grimoire.toml");
        std::fs::write(
            &cfg,
            "[[registries]]\nalias = \"acme\"\nurl = \"ghcr.io/acme\"\ninclude = [\"platform/**\"]\nexclude = [\"platform/legacy/**\"]\n",
        )
        .unwrap();
        let ctx = Context::hermetic(tmp.path().to_path_buf());
        let mut a = args();
        a.config = Some(cfg);
        let (registries, ..) = resolve_scope(&ctx, &a).expect("scope resolves");
        assert_eq!(registries.len(), 1);
        assert_eq!(registries[0].filter.include_patterns(), ["platform/**"]);
        assert_eq!(registries[0].filter.exclude_patterns(), ["platform/legacy/**"]);
        assert!(registries[0].filter.matches("ghcr.io", "platform/foo"));
        assert!(!registries[0].filter.matches("ghcr.io", "platform/legacy/foo"));
        assert!(!registries[0].filter.matches("ghcr.io", "tools/foo"));
    }

    #[test]
    fn malformed_project_config_propagates_instead_of_browsing_another_set_b1() {
        // B1: a project `grimoire.toml` that EXISTS and fails to parse must
        // reach the user, not degrade to the global/built-in browse fallback.
        // `grim context`, `grim config get` and `grim add` all exit 78 on this
        // exact file; a silent exit 0 listing a *different* registry set is the
        // worst of the four answers, and the browse filter this branch shipped
        // is authored by hand into precisely this file.
        let tmp = tempfile::tempdir().unwrap();
        let project = tmp.path().join("project");
        std::fs::create_dir_all(&project).unwrap();
        let cfg = project.join("grimoire.toml");
        std::fs::write(
            &cfg,
            "[[registries]]\nalias = \"acme\"\noci = \"ghcr.io/acme\"\ninclude = [\"acme/[\"]\n",
        )
        .unwrap();
        // `$GRIM_HOME` is the tempdir root, whose `grimoire.toml` is absent —
        // so only the PROJECT arm can produce this error (the global arm was
        // already made loud by `be18386`).
        let ctx = Context::hermetic(tmp.path().to_path_buf());
        let mut a = args();
        a.config = Some(cfg);
        // `let Err(…) else` rather than `expect_err`: `SearchScope` carries
        // `AnchorRoots`, which is not `Debug`.
        let Err(err) = resolve_scope(&ctx, &a) else {
            panic!("a malformed project config must not fall back silently");
        };
        assert_eq!(
            crate::error::classify_error(&err),
            ExitCode::ConfigError,
            "parity with `grim context` / `config get` / `add` on the same file: {err:#}"
        );
        assert!(
            format!("{err:#}").contains("include pattern"),
            "the message must name the offending pattern: {err:#}"
        );
    }

    #[test]
    fn declared_registries_become_the_browse_set() {
        // A project config declaring `[[registries]]` browses all of them.
        let tmp = tempfile::tempdir().unwrap();
        let cfg = tmp.path().join("grimoire.toml");
        std::fs::write(
            &cfg,
            "[[registries]]\nalias = \"acme\"\nurl = \"ghcr.io/acme\"\n\n[[registries]]\nurl = \"registry.corp/team\"\n",
        )
        .unwrap();
        let ctx = Context::hermetic(tmp.path().to_path_buf());
        let mut a = args();
        a.config = Some(cfg);
        let (registries, ..) = resolve_scope(&ctx, &a).expect("scope resolves");
        let urls: Vec<&str> = registries.iter().map(|r| r.url.as_str()).collect();
        assert_eq!(urls, vec!["ghcr.io/acme", "registry.corp/team"]);
    }
}
