State: handed-off → architect · Updated: 2026-12-03
Ratified: 2026-12-03 → architect
Confidence: ratified by owner (explicit "drain to /hex-architect" after the restate); research vintages 2026-12-03 (4 research artifacts and a 3-seat council; the community lane is thin, adopter blogs only)
Participants: owner + hex-discuss; one session, 2026-12-03

## Intent

The owner's problem, in their words: "there is too much in the index and
it's hard to see who's from whom". Companies run one index per business
unit today. Each unit still holds several teams, and everyone sees
everything. The wish is one index for the whole company, or several, with
some control over what is shown. The include/exclude filters already do
part of this. An open idea is that authors themselves flag when a package
should be shown or included.

Intended outcome of this discussion: an ADR (`/hex-architect`).

## Requirements

Provisional prose, no IDs.

- A company can run one index for all business units and teams.
- Every browse and search surface shows who a package comes from. The
  index `namespace` (forge account or group path, already verified by the
  indexer gate) is the ownership fact. It appears as a column in the plain
  `grim search` table, as an optional field in search JSON, and on the
  index site card. Today it only groups the TUI tree.
- The index site gets a settings panel. A visitor narrows the package list
  by owner, kind and glob, and the list updates live. The panel edits the
  same `include` and `exclude` data a `[[registries]]` browse filter
  carries.
- The site keeps the filter in the URL as readable query parameters, for
  example `?include=acme/team-a/*&exclude=*/legacy-*`. A link is a shared
  view. The browser remembers the last filter.
- The site exports a filter three ways: the `[[registries]]` TOML to
  paste, the VS Code add-registry link (which already carries `include`
  and `exclude`), and a pull request to the index repository that proposes
  the filter as a named view.
- An index may publish an optional list of named views: a name, a short
  description, `include` and `exclude` globs. The site's panel lists them.
  A team adds or changes a view by pull request; the operator merges it.
- The operator may mark one view as the default. The site opens on it and
  says so, with a visible way to show all packages.
- grim reads no view list in the first release. A view reaches grim only
  as an ordinary `[[registries]]` entry the user pasted or added.
- The site matches globs exactly as grim does. One shared file of match
  cases is run by both implementations.
- An index without a view list, and any grim version, behave as today.
- A shared view is importable and installable by its recipient (owner
  requirement, 2026-12-03, after the mock-up rounds). Opening a shared link
  shows the view, and from there the recipient can keep it as a named view
  in their own browser and add it to their grim config with the same
  actions the editor offers: the CLI command for global or project scope
  and the VS Code link. No retyping of globs. The owner's wording was
  short; this reading is the recorder's and `/hex-architect` should confirm
  it.
- Views form a tree of their own (owner requirement, 2026-12-03). An index
  groups its views, and the picker shows the groups as nodes that open and
  close. The picker may also carry a search over view and group names. The
  mock-up shows one level of groups; whether groups nest deeper, and whether
  the group is part of a view's name (a path, as with packages) or separate
  metadata, is undecided and affects the registry alias a view produces.
- Search in the view picker and in the folder tree of the editor is fuzzy
  (owner note for the implementation, 2026-12-03), and so is any other
  search this feature adds. The mock-up matches plain substrings only.
- Views are layered the way the company is (owner requirement,
  2026-12-03): a company-wide layer, then business unit, business segment
  and team. More than one level of nesting, but not deep. A team sees what
  is common to it on every layer above, and nothing from another segment or
  business unit. A layer may also hold side views such as "experimental".
  This supersedes the one-level groups above.
- Each view has an icon. The author picks it from a set, and the index may
  supply its own icons (owner requirement, 2026-12-03).
- A visitor can bookmark views and switch between bookmarked views in one
  click (owner requirement, 2026-12-03).
- Bookmarked views are tabs of the one index (owner correction,
  2026-12-03). The tab strip sits directly below the page banner, not on the
  package search line, which must not collect more controls. One tab always
  shows everything in the index.
- The view picker is the last tab of that strip, aligned right, and works
  as a combo box (owner correction, 2026-12-03). It shows the view last
  picked from the list and opens the list from a drop-down button. Choosing
  another tab does not remove it; it only loses the selected state. The
  browser stores that last pick, so it is still there after a reload.
  Undecided: whether a reload also opens the page on that view or on the
  operator's default.
- No separate "new view" button on the tab strip; the entry in the view list
  is enough (owner correction, 2026-12-03, reversing the earlier wish for
  both).
- A view being edited shows in that same right-hand combo tab, not as an
  extra tab (owner correction, 2026-12-03).
- Owner idea, 2026-12-03, hedged as "maybe overkill": a bookmarked parent
  view becomes a combo tab of its own, pinned left and limited to its
  branch. It remembers the last view picked inside that branch. The mock-up
  shows it.
- Undecided, raised by the owner on seeing that a parent view can be
  picked: what a parent view shows. In the mock-up it shows its own layer
  and the layers above it, not the views below it. The other reading is
  that a parent shows everything beneath it.
- The icon choice offers more than a short row: a "more" control opens a
  searchable list of icons (owner correction, 2026-12-03).
- Selecting several views at once was raised by the owner and left
  undecided ("not sure, maybe not").
- Views that came from the index should be convenient to see and share in
  the TUI and the VS Code extension (owner note during the architect run,
  2026-12-03, "maybe in our architecture run, and maybe later"). A view
  still enters a config through the command that adds it. The point is
  that the index publishes views in a way those clients can understand and
  integrate later. This softens the earlier "no view picker inside grim,
  the TUI or the extension": still not the first release, but the format
  must not block it.

Recorder's proposals on the three points above, not owner decisions:

- A view inherits the rules of the views above it. Picking a team view then
  gives company, business unit, segment and team in one click, which covers
  most of what selecting several views would be for. A copied
  `[[registries]]` entry carries the merged rules, so grim still needs no
  view list.
- Selecting several views maps onto what grim already has: several
  `[[registries]]` entries on one locator are several named views, shown
  together. It is the answer for "my team plus experimental", at the cost of
  a link, a saved view and an export that each carry a list. Proposed as a
  later addition, after the layered tree.
- The layers need an include that takes a folder's own packages and not the
  folders below it (`acme/payments/*` beside `acme/payments/**`), if the
  common packages of a layer live directly in that layer's folder. The
  editor in the mock-up emits only `path/**`.

## Decisions

Owner decisions, 2026-12-03:

- Shared views are published in the index, not as links only and not as a
  new artifact kind.
- A view reaches a user's config as a copy: a normal `[[registries]]`
  entry. No live reference to the published view. Accepted cost: a copy
  goes stale when the team later changes its view.
- The index operator may mark one view as the default a new user starts
  on. Accepted cost: a package missing from that view is not shown until
  the user switches.
- The index site is the only place to pick and build views in the first
  release. A picker inside grim or the VS Code extension can follow later.
- The site has a settings panel to build a filter, keeps it in the URL
  and the browser, and can export it, including as a proposed view for the
  index. This was the owner's idea.
- Shareable URLs use readable query parameters, not a base64 blob.
- Target outcome is an ADR.

Owner corrections after ratification, 2026-12-03, on seeing a mock-up.
Where they conflict with the text above or with Requirements, they win:

- There is no "owner" concept. Packages sit in a tree of path segments
  (for example `acme/platform/legacy`). The site's view control is that
  tree with tri-state checkboxes: a node is included, excluded, or mixed
  when its sub-nodes differ. Read every "owner" in this artifact as "the
  package's path in the tree".
- The primary way to take a view away from the site is the CLI command
  that adds it at global or project scope. The site's existing "add
  registry" command bar (`grim config registry add <alias> --index <url>`,
  with its Global and Project picker and VS Code action, in
  `grimoire-rs/indexer` `src/renderer/astro/lib/commands.ts`) gains the
  view's `--include` and `--exclude` flags. The link and the "propose as
  view" action are secondary.
- A mock-up must follow the index site's own design: the tokens in
  `grimoire-rs/indexer` `src/renderer/astro/styles/tokens.css` and the
  existing catalog controls.

Further owner corrections, 2026-12-03, on the second and third mock-up:

- Each tree node carries one of three explicit marks: include, exclude,
  or not set. A click cycles them. Include marks become `--include`
  patterns and exclude marks become `--exclude` patterns, one per marked
  node; an exclude wins, as in grim. Nothing is inferred from an unticked
  box. This replaces the earlier "included, excluded, or mixed" wording
  and settles how a tree selection is encoded.
- Tree nodes collapse and expand. Below a certain level they start
  collapsed.
- A visitor can name a custom view and save it in the browser. Saved
  views sit beside the published ones, so the site has named views from
  both sources, and a saved view can be shared.
- The "View" control opens a picker of views first (published, then
  saved in this browser). Editing or creating a view is a separate step
  reached from that picker.
- A view can be copied in several forms from one control: the CLI command
  for global scope, the CLI command for project scope, a link, the entry
  as it goes into the index repository, and a prompt that asks an AI
  agent to patch the index repository with the view.
- The copy forms must not take most of the editor's room; the tree does.
- The tree is vertical: one scrolling column with a folder filter. A tree
  laid out sideways, one column per top-level node, does not work at the
  owner's scale (owner, on the fourth mock-up).
- Taking a view away is one compact block: the CLI command box is always
  shown, with its global or project picker. Beside it sit small buttons
  for the share link, the index entry and the AI prompt. No format
  selector, and no text box per form.
- A new empty view has its own direct button beside the view picker, apart
  from "new view from this one".
- Editor actions are icons, not labelled buttons: save in this browser,
  delete, close, share link, index entry, AI prompt. Each keeps a tooltip and
  an accessible name.
- The rule badges stay, but each must point back at the tree: selecting a
  badge opens and highlights its folder. Badges that only repeat the tree are
  duplication.
- The editor must not leave empty space. In the mock-up it sits as a side
  panel beside the live package list, so a mark shows its effect at once.

Owner corrections on the side-panel mock-up, 2026-12-03 ("much better"):

- The kind filter chips keep the full page width. Beside the side panel they
  would wrap into two rows on a small screen.
- A folder that no rule reaches must not look like an excluded one. Strike
  through marks only what an exclude rule removes; an unreached folder is
  muted.
- A parent folder shows when only part of it is in the view, for example an
  included folder with an excluded child. The owner was unsure whether this
  is worth it, so treat it as a preference, not a requirement.
- The command box does not fit in the side panel. The panel carries two icon
  buttons instead, one copying the command for global scope and one for
  project scope. The full command box stays in the page header.
- Each row of the view picker shows its actions on hover or keyboard focus:
  edit (saved views only), new view from this one, copy link. One click from
  the picker reaches the editor. Published views get the same copy and link
  actions.
- The direct "new empty view" button stays next to the picker as well; the
  owner found the menu entry alone less obvious.
- Open, deferred by the owner: the picker box and the selected-view control
  take too much room.

## Threads

- **Closed: who decides what a user sees.** The consumer picks from views
  the index publishes or builds one on the site; the operator may
  preselect one. Authors declare nothing. See Decisions.
- **Closed: how complex the view feature gets.** The site carries it; grim
  gains no view contract.
- **Carried: what a view's globs match.** See Open questions.
- **Carried: relevance or access control.** Asked twice, unanswered. The
  docs already state that a browse filter is not access control
  (`docs/src/content/docs/configuration.md`, "Browse filters").

## Research

- `.agents/research/research_index_audience_views_recon.md` (2026-12-03).
  No owner, team, audience or visibility field exists in grim. Filters
  match only the OCI ref path. The index `namespace` (forge account,
  verified by the indexer gate by numeric id) groups the TUI tree but is
  not searchable, not filterable and absent from search JSON. The plain
  `grim search` table has no source column. Two `[[registries]]` entries
  on one locator already form two named views. Additive room exists for
  optional JSON fields, annotation keys, pointer fields and config keys.
- `.agents/research/research_index_audience_views_prior_art.md`
  (2026-12-03). Per-team catalogs draw complaints about repeated admin
  work and drift (Cursor, Claude Code, Terraform). Backstage defaults to
  an "Owned" filter. Free-form author categories and tags are mislabelled
  or gamed in public registries. Namespace says who published, not whom a
  package is for. No study measures drift of author-declared audience
  fields.
- `.agents/research/research_index_audience_views_community.md`
  (2026-12-03, thin evidence). Reported pain is stale or unknown owners
  more than volume. Hand-written ownership fields decay; ownership that
  is validated or derived held (GitHub repository owners).
- `.agents/research/research_index_audience_views_competitive.md`
  (2026-12-03). Operator or admin curation is the dominant pattern in AI
  tooling, and it is a security allowlist first. No product enforces an
  author-declared audience without admin consent. No vendor answers "too
  many" with consumer filters. Cursor customers with one marketplace per
  team ask for an organization-wide one. Docker's custom MCP catalogs
  (OCI artifacts, admin-curated) are the closest structural match.
- Council, three blind seats (2026-12-03, inline returns, not persisted).
  - Agreed, three of three: show ownership first, using the index
    `namespace` that already exists (search table column, search JSON
    field, site card). No finer index split. No author-declared audience
    field at the start. Nothing hides by default on author-supplied data.
  - Diverged on the second step. Premortem: an optional owner label that
    only labels, operator views only after owner coverage is measured.
    User advocate: an operator-defined default view derived from
    namespace, because a developer who never edits `grimoire.toml` sees
    everything otherwise. Simplicity: nothing new; existing include globs
    delivered through a committed `grimoire.toml` or the VS Code
    add-registry deep link.
  - Shared assumption, unchecked: teams map to the index namespace or the
    first OCI path segment. All three picks rest on it.
  - The premortem seat's 40% unset and 80% coverage figures are that
    seat's assumptions, not measurements.

## Related

- `.agents/discussions/index-scale-rollout.md` — deferred the segment
  model as a governance choice.
- `.agents/discussions/index-structure.md`,
  `.agents/discussions/marketplace-phase-2.md` — marketplace as the only
  curated view today.
- `.agents/research/research_index_findability_change_rate.md` — proposed
  owner and keywords in search JSON and filter-based views.
- `.agents/research/research_internal_catalog_success_at_scale.md`.
- `.agents/adr/adr_index_site_at_scale.md` (Proposed, 2026-10-21) — how
  the site renders and searches at scale; bears on the second open
  question.
- `.agents/adr/adr_registry_browse_filters.md` and
  `.agents/adr/adr_registry_filter_match_candidate.md` (Accepted) — the
  filter semantics the site must reproduce and that the first open
  question may extend.
- Decision home: the ADR belongs in this repository, where every index
  and filter decision already lives. The sibling `grimoire-rs/indexer`
  has a plans directory only (checked 2026-12-03). The site work is
  planned and built there.

## Open questions

- [NEEDS CLARIFICATION: do a company's registry paths or forge accounts
  encode the team, so that a glob on the OCI ref path can express a team
  view?]
  Recommended: assume not always. The site may filter by index namespace
  freely, but an exported `[[registries]]` entry can only carry what grim
  matches. Give grim a new, separate key for namespace matching rather
  than a new match candidate on `include` and `exclude`, which would
  change what existing configs show; filter semantics are frozen
  (`docs/src/content/docs/stability.md`).
- [NEEDS CLARIFICATION: how does the site render and search today, and can
  it filter all packages in the browser at company scale?]
  Recommended: the architect checks the site in `grimoire-rs/indexer`
  first. Recon found only kind and keyword facets and did not read the
  site code.
- [NEEDS CLARIFICATION: must some packages be invisible to other teams?]
  Recommended: out of scope. Views narrow browsing; registry permissions
  protect.
- [NEEDS CLARIFICATION: does the "propose as view" export need a gate rule
  on who may add or change a view?]
  Recommended: operator review of the pull request is enough at first; no
  ownership check on views.
- [NEEDS CLARIFICATION: should the site tell a visitor that the view in
  their link or browser differs from the published view of the same
  name?]
  Recommended: not in the first release.

## Files and interfaces touched

- Sibling repository `grimoire-rs/indexer`, most of the work: the static
  site (settings panel, URL state, browser storage, exports, owner on the
  card), the index schema (optional view list), the gate
  (`src/validate/`) and `index-policy.json`.
- This repository: `src/api/search_report.rs` (owner in the search table
  and JSON), `src/catalog/index_package.rs` (namespace on index rows),
  `src/config/registry_filter.rs` (source of the shared match cases; a
  namespace key only if the first open question is answered that way),
  `docs/src/content/docs/package-index.md`,
  `docs/src/content/docs/configuration.md`,
  `docs/src/content/docs/stability.md`, and the first-party catalog skills
  under `catalog/` (drift review).
- Sibling repository `grimoire-rs/vscode`: no change expected. Its
  add-registry link is an export target as it is.

## Out of scope

- Author-declared owner, audience or visibility metadata.
- A view picker inside grim, the TUI, the MCP server or the extension.
- Live references from a config to a published view.
- Base64 or otherwise opaque view links.
- Filter editors inside the VS Code extension and `grim-gui`.
- Splitting an index per team.
- Access control of any kind.
- A new artifact kind for views.

## Verification

- The shared match-case file passes in grim's filter tests and in the
  site's tests; a case added to one side fails the other until both agree.
- Site: a filter set in the panel appears in the URL, survives a reload,
  and a second browser opening the link shows the same rows.
- Site: each export is checked. The TOML passes grim's config validation
  and browsing with it shows the same rows as the site. The VS Code link
  adds the same entry.
- An index fixture with a view list: the site lists the views and opens on
  the marked default; every released grim reads the index unchanged.
- An index fixture with no view list behaves as before.
- `grim search` shows the namespace in the table and in JSON; existing
  JSON consumers still parse the report (schema golden, additive only).
- Existing configs with `include` or `exclude` show the same rows before
  and after.
- `task verify` and `task catalog:verify` pass here; the indexer runs its
  own gate.
