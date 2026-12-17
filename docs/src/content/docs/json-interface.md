---
title: "The JSON Interface"
description: "Every grim command that reports something offers --format json, forming a stable machine-readable interface."
---
<!-- doc_type: reference -->

Every grim command that reports something offers `--format json`. Together
those payloads form one machine-readable surface — the thing a wrapper
script, CI job, or editor extension programs against instead of scraping
tables. This page is the reference for that surface: the envelope rules,
every report shape, the error document, and how exit codes and JSON
interact. The shapes below are [frozen at 1.0][stability-frozen]; changes
are additive only.

## One document per invocation {#one-document}

A `--format json` run writes **exactly one JSON document to stdout** —
a report on success (and on the [documented non-zero
reports](#exit-interplay)), or the [error document](#error-document) on
failure. Nothing else lands on stdout: progress, warnings, and log lines
ride stderr, so `grim … --format json | jq .` always parses.

One boundary sits **before** the contract: a command line that
[clap][clap] cannot parse (unknown flag, missing argument) fails before
grim knows the output format. Those failures print clap's plain-text
usage message and exit `64` (or `0` for `--help`/`--version`) — no JSON
document is emitted. Everything after a successful parse honors the
contract.

Two commands are exempt because stdout *is* their payload: `grim schema`
prints a JSON Schema document, and `grim mcp` speaks JSON-RPC. `grim tui`
owns the terminal and emits no report. In plain mode, `grim fetch` prints
raw artifact content ([payload-plain](#fetch)); its `--format json` is a
normal report.

## Color and the document {#color}

The [`--color`][commands-color] flag can add ANSI escape codes to a
`--format json` document, and those codes are not valid JSON syntax —
inserted between a document's stdout bytes, they make the stream fail a
strict parser (`serde_json`, Python's `json`, `jq`) even though the
underlying values are unchanged.

Two conditions add color: `--color always`, unconditionally, and the
default `auto` mode when stdout happens to be a terminal. Neither holds
for a pipe, a redirect, or a CI runner, so the byte stream a script
already parses is unaffected by this flag — piped `--format json` output
is identical to what earlier releases produced. Never pass `--color
always` into an automated pipeline that parses the document; it is meant
for a human watching a colorized JSON document scroll past in a terminal,
not for scripting.

The [error document](#error-document) is exempt: it is written with
`serde_json::to_string_pretty` directly, bypassing the color-resolution
path every other report goes through, so it is never colorized regardless
of `--color`.

## The items envelope {#items-envelope}

A bare JSON array can never grow: adding any cross-cutting field to a
top-level `[...]` is a breaking change, so under the [additive-field
policy][stability-additive] a bare-array report would be frozen forever.
Every multi-item report therefore wraps its rows in a uniform envelope:

```json
{
  "items": [ … ]
}
```

`items` is always present (an empty result is `{"items": []}`), and the
envelope object may gain sibling fields in a minor release — `grim
publish` carries `announce`, `grim status` carries `checked`, `grim
export marketplace` carries `files`, `grim
search` carries `sources`, `total` and `truncated` (see the [status
row](#shapes-items) below, [the `sources` array](#search-sources) and [the
`total` and `truncated` fields](#search-total)). Commands with enveloped
reports: `lock`, `install`, `status`, `update`, `search`,
`config list`, `config registry list`, `config registry fields`,
`publish`, `export plugin`, and `export marketplace`.

Everything else reports a **single flat object** — those commands concern
exactly one subject (one config file, one artifact, one credential), so
there is no row list to wrap.

## Report shapes {#report-shapes}

### Enveloped reports {#shapes-items}

One row object per item inside `{"items": [...]}`:

| Command | Item shape | Enum values |
|---------|-----------|-------------|
| `lock` | `{kind, name, pinned, action, disposition}` — see [the `lock` rows](#lock-rows) | `action`: `locked`, `unchanged`, `dropped`; `disposition`: `added`, `carried`, `moved`, `dropped` |
| `install` | `{kind, name, target, status, armed, clients_skipped}` — `clients_skipped` is an always-present, last-serialized [array](#clients-skipped), `[]` when no client was skipped — + sibling envelope keys `settings_changes`, always present and `[]` when no [settings value][settings-changes] moved, and `abandoned_entries`, always present and serialized last: the `{path, pointer, element}` entries in a shared, user-owned config file (an adopted MCP entry, a settings value) the run stopped recording but left in place, `[]` normally, sorted and deduplicated, as in the `update` row's key; plain output names each on stderr | `status`: `installed`, `updated`, `unchanged`, `refused`, `skipped` — `armed` is always present and `null` for every non-hook kind; for a hook it is an array of `{client, tier}` naming what this install left armed, sorted, `[]` when the hook installed but armed nowhere (never the same as `null`) |
| `status` | `{kind, name, source, direct, required_by, pinned, state, arming, outputs, outputs_pending, clients_missing, clients_extra, clients_unresolved, deprecated, replaced_by, update_available, moved_nested_bundles, serves}` + sibling envelope key `checked` (bool) — `source`, `direct` and `required_by` say why the row is installed, see [Why an artifact is installed](#status-provenance); `pinned` null until locked, and it never carries the tag the lock records; `arming` is always present, `[]` for every kind but `hook` and `settings`, for a hook armed on every configured client, and for a settings package nothing holds back — see [Hook arming](#hook-arming) for its shape and the closed `cause` table; `outputs` is `[{client, path, element}]`, where `element` is the array element a set-valued settings piece owns and `null` on every other output; `outputs_pending` is the same shape, `element` always `null`, and stays `[]` on a settings row because `status` holds no package document, naming the outputs `grim install` would write **right now** that the install record does not already account for — **materialization drift** — sorted by client and `[]` when an install would write nothing new. Two causes, both real install work: a client that gained support since the last install (present on the machine, or newly configured), and a render-layout move (reported at the NEW path). A present-but-*drifted* output is deliberately absent from it — that is `state: modified`, a different problem with a different remedy — and so is a recorded output whose file was **deleted**, which surfaces as `state: missing`. Unlike `clients_missing` it is reported under autodetect too, because it asks what an install would do rather than what the user configured, and it is derived from the same seam the installer's own no-op check uses. Remediation is `grim install` — **not** `grim update`, which also re-resolves floating tags and rolls the lock forward. `state` is unaffected (an intact artifact at the locked pin still reads `installed`) and the exit code stays `0`; `clients_missing`/`clients_extra` are sorted client-name arrays diffing the project's configured client target against the artifact's recorded install-state clients (`[]` when they agree, incl. always for a declared-bundle row or a dev-install row); measured only against an *explicitly set* `[options].clients` — when it is unset (autodetect), both stay `[]` on every item rather than being verified against live client detection; `clients_missing` additionally omits any configured client whose vendor cannot host that artifact kind at that scope (a Codex rule, say), since no output was ever going to be recorded for it, and is always `[]` on a settings row, as on a bundle row: an install records a client only for the values the package declares for it, which `status` cannot see without the package. A settings row therefore never reports a newly selected client, in `clients_missing` or in `outputs_pending`; `grim install` applies the package to that client; `clients_unresolved` is a sorted client-name array naming every active client whose recorded output could not be resolved (anchor root absent here, or refused by the containment guard) and is therefore missing from `outputs` — `[]` normally; `state` stays `missing` and the exit code stays `0`; `deprecated`/`replaced_by`/`update_available`/`moved_nested_bundles` are the [`--check`](./commands.md#status-check) fields — see the [nullability table](#status-check-nullability) below and [grim status][commands-status] | `state`: `installed`, `stale`, `modified`, `missing`, `outdated` for every kind, plus `gated` and `not-armed` on a [hook](./hooks.md) or settings row, and `untrusted` on a hook row only |
| `update` | `{kind, name, old, new, action, reaped_clients, kept_modified_clients, retained, abandoned_entries, refused, plugin, clients_skipped}` — `clients_skipped` is the always-present [array](#clients-skipped) of the `install` row, serialized after `plugin` — + sibling envelope keys `settings_changes` and `pieces`, both always present and `[]` when empty, and on a [named run](#update-rows) holding only the closure's settings packages: a refused [settings piece][settings-force] travels in `pieces` because `update` emits its report alongside exit `65` — `old` null for a first lock, `new` null for a row with no new pin (a pruned or kept orphan, or a [named run's](#update-rows) unpruned `removed` row); `reaped_clients`/`kept_modified_clients` are sorted client-name arrays (`[]` when no client left the configured set on this row) naming, respectively, the [dropped clients](./commands.md#update) whose unmodified output was deleted and whose locally-modified output was preserved; reap is only attempted against an *explicitly set* `[options].clients` — when it is unset (autodetect), both stay `[]` on every row rather than being verified against live client detection, and a [named run](#update-rows) never reaps, so both stay `[]` there too; `retained` is an always-present array of absolute paths (`[]` normally) naming the on-disk footprint the containment guard refused to delete while the pruned record — or the reaped dropped-client output — was dropped anyway, the same reported-divergence contract as [`uninstall`](#shapes-single)'s `retained`, and distinct from `kept_modified_clients` (a user edit grim preserved and left *recorded*). It also lists a locally edited file the run left at a vendor root that has since moved, on that artifact's row; `abandoned_entries` is `retained`'s counterpart for a managed MCP entry inside a shared, user-owned config file grim never intended to delete — an always-present array of `{path, pointer, element}` objects (`[]` normally), `path` the config file and `pointer` the two-level JSON pointer of the un-spliced member, sorted and deduplicated. `element` is the list element a settings piece owned, else `null`. An entry grim [adopted][commands-update] rather than wrote stays in the file when a reap drops its client, and is named here while the client stays in `reaped_clients`. A new pin can also leave a client unable to represent the server. Its stale entry is named here if grim adopted it and `--force` is absent, or if grim cannot read it. An entry you edited refuses the row (`refused` is `true`) unless `--force` is given, and is then named here as well. That client stays selected, so the row's `reaped_clients` can be `[]`. A settings value grim left in place when the lock dropped it is named here too, on the rows [Ownership][settings-ownership] lists; `refused` is an always-present bool, `true` only on a row whose on-disk bytes drifted from the recorded hash so the [integrity gate](./commands.md#update) left it untouched (rerun with `--force`, which on a bare `grim update` also authorizes its prune and reap deletions, and on a [named run](#update-rows) stops at the closure and authorizes no reap). **A refusal does not suppress the report:** every other artifact in scope still reconciles (the whole lock on a bare run, the closure on a named one) and the report is emitted on stdout as usual, alongside exit `65` — so a refused `grim update` carries a normal report rather than an [error document](#error-document) (see [exit codes and JSON together](#exit-interplay)), and `refused` is what identifies the offending row. Each refusal is also named on stderr; the plain table has no `refused` column; `plugin` is an always-present string-or-null naming the [declared plugin](./commands.md#update-marketplace) a row belongs to under [`--marketplace`](./commands.md#update-marketplace) — `null` on every row of a plain `grim update`, since that mode knows no plugins — serialized last so every pre-existing key keeps its wire position; the plain table has no `Plugin` column either, prefixing `Name` with `<plugin>:` instead; no key carries the `<tag>@<digest>` value a [`marketplace.lock`](./configuration.md#marketplace-toml) holds in `bundle_tag` | `action`: `updated`, `unchanged`, `removed`, `kept-modified`, `restored` — all but `restored` are the lock diff, unaffected by a refusal (the pin rolled forward; only the materialization was refused). `restored` comes from the install outcome, see [the `update` rows](#update-rows) |
| [`export plugin`][commands-export] | `{plugin, client, family, format, path, version, members, omitted}` — `client` may be `qoder`, a `claude`-family plugin; `family` is `claude` or `agent-plugins`; `format` is `dir` or `zip`; `path` is the absolute final output path; `version` is the rendered `plugin.json`'s `<base>+<12-hex-content-hash>` string (see [export's version grammar](./commands.md#export-plugin-output)); `members` is an always-present array of `{kind, name, lock_name, pinned}` — `name` is the emitted (post-rename) name, `lock_name` the name it carries in the lock, and `pinned` its resolved pin or path source — sorted by `(kind, name)`; `omitted` is an always-present array of `{kind, name, reason}`, same sort, `reason` one of the kebab literals `client-declined`, `no-format-surface`, `not-representable` (a [hook](./hooks.md) member is always omitted, `not-representable` for the Claude family and `no-format-surface` for Agent Plugins — an exported plugin runs without grim, which a hook needs at run time) (see the [per-client admission table](./commands.md#export-plugin-admission)); one item per `(plugin, client)` pair actually written, ordered by plugin (byte order) then by `--client`'s selection order; emitted only on success — a refusal (an existing output without `--force`, an empty admitted set, …) is an [error document](#error-document) instead, never a partial report; no key carries the `<tag>@<digest>` value a [`marketplace.lock`](./configuration.md#marketplace-toml) holds in `bundle_tag` | — |
| [`export marketplace`][commands-export-marketplace] | `{plugin, client, family, path, version, action, members, omitted}` + sibling envelope key `files` — `client` is one of `claude`, `copilot`, `codex`, `qoder`, `cursor`; `family` is `claude` or `agent-plugins`; `path` is the absolute path of the plugin tree; `version` is the tree's `<base>+<12-hex>` string, or `null` on a `removed` or `empty` row; `members` and `omitted` are the [`export plugin`][commands-export] arrays, `[]` on a `removed` row, and on an `empty` row `omitted` names every member; a [hook](./hooks.md#export-declines) member always appears in `omitted`, with the same `reason` as in `export plugin`; one item per `(plugin, client)` pair, ordered by plugin (byte order) then by the selected clients' order, then the `removed` rows by client and plugin. `files` is an always-present array of `{client, path, action, plugins}`, one per marketplace file, in client order, then the root `README.md` row, with removed files last: `client` is `null` on the README row, `path` is the absolute file path and `plugins` lists the plugins the file carries (`[]` on a `removed` row). No key carries the `<tag>@<digest>` value a [`marketplace.lock`](./configuration.md#marketplace-toml) holds in `bundle_tag`. Emitted only on success; see [the report](./commands.md#export-marketplace-json) | `action`: `written`, `unchanged`, `removed`, `empty` on an item; `written`, `unchanged`, `removed` on a file |
| `search` | `{kind, repo, source, summary, description, version, latest_tag, repository, revision, created, deprecated, replaced_by, rating, downloads, oci, status, serves}` — `oci` is the curated `{licenses, authors, url, documentation, vendor, compatibility}` object read off the manifest (the same one the TUI detail pane renders), every field `null` when the manifest carried none and `licenses` the only one an index-backed row can supply; `compatibility` is a skill's authored editor/runtime hint and is `null` for every other kind. Repository-level support channels are **not** here — they live on the mutable description companion and are read live by [`grim describe`](./commands.md#describe), never off the disk-cached browse catalog; `kind` is `null` when the catalog row's manifest declares none; `source` is the `{alias, locator}` attribution of the configured [`[[registries]]`](./configuration.md#multiple-registries) entry the row was browsed from — `alias` is `null` when that entry declares none (also under `--registry` and the legacy single-registry fallback), `locator` is byte-identical to the configured value and is **not** derivable from `repo`, which names the artifact's own registry host; `replaced_by` is the successor reference or `null`; `rating` is the [artifact rating](./ratings.md) object or `null` — see [the `rating` object](#search-rating) below; `downloads` is the pull-count object or `null` — see [the `downloads` object](#search-downloads) below. Sibling envelope keys `sources`, `total` and `truncated` (always present) name every browsed source and whether its catalog loaded, how many rows matched, and whether `items` is the whole answer — see [the `sources` array](#search-sources) and [the `total` and `truncated` fields](#search-total) below; see [grim search][commands-search] | `status`: install badge (`installed`, `not-installed`, `outdated`, `modified`, `pending`) |
| [`hook list`][cmd-hook] | `{artifact, id, tier, events, state, arming}` (experimental — see [Stability](./stability.md#unstable)) — one item per declared `[[hooks]]` entry, `arming` nested rather than flattened; `state` and `arming` are the same tokens and shape [`grim status`](#report-shapes) uses for a hook row, never a second derivation of the same gates. Sibling envelope key `launcher` (always present, also when `items` is `[]`) is `{path, sha256, state}`: `path` is the absolute `hooks/grim-hook` path, `sha256` the hex digest of the file there or `null` when it is missing, a directory or a symlink, and `state` one of `current` (the bytes this grim embeds), `stale` (any other file, link or wrong mode), `occupied` (a directory) or `missing`; read without writing | `state`: `installed`, `gated`, `not-armed`, `untrusted` |
| `config list` | `{key, value, set, type, title, description, default, values, constraints, section, advanced}` — `constraints` is `null` except for keys whose list items carry a shape rule beyond closed-set membership; `section` names the settings panel and `advanced` marks keys a UI may hide | — |
| `config registry list` | `{alias, oci, index, include, exclude, default, insecure}` — both locator keys present, exactly one non-null; `include`/`exclude` are the entry's authored [browse-filter](./configuration.md#browse-filters) globs in declaration order, always-present arrays, `[]` when unfiltered; `insecure` is the entry's authored [plain-HTTP](./configuration.md#plain-http-registries) opt-in, not the effective transport (a host reached over HTTP through the loopback default or `GRIM_INSECURE_REGISTRIES` reports `false`) | — |
| `config registry fields` | `{key, type, title, description}` — `key` is the short field name (`oci`, `index`, `default`, `include`, `exclude`, `insecure`), deliberately diverging from `config list`'s dotted `registry.<alias>.<field>` keys; no `value`/`set`/`default`, since a field pattern (not a resolved alias) has no runtime value | — |
| `publish` | `{ref, kind, digest, tags, status, pushed_to, compression, floats_kept, floats_repaired, native_fields}` (`native_fields` is the always-present [array](#native-fields) of the artifact's native vendor fields, `[]` for none and for a failed entry; `floats_kept` is the [`release`](#report-shapes) field of that name, always present and `[]` on skipped and failed entries; `floats_repaired` is the [`release`](#report-shapes) field of that name, always present and `[]` on skipped and failed entries; `ref` is the pull name; `pushed_to` is the push-side reference under a [push/pull registry split](./publishing.md#batch-publish-push-registry), `null` when inactive; `compression` is `none` or `gzip` for skill, rule, agent and hook entries and `null` for bundle, mcp and failed entries — see [`release`](#report-shapes) for what a skipped entry reports) + sibling envelope keys `descriptions` (`{"items": [...]}` of published/planned [description companion](./publishing.md#description-companion) pushes, `{ref, repository, digest, files}`, `digest` `null` under `--dry-run`; empty `items` when no companion was resolved) and `announce` (`{outcome, branch, url, fork}` or `null`; `fork` is itself `{repo, created}` or `null` — populated only when the announce branch landed on an automatically created or reused fork rather than the index repository directly) — see [publish report][publishing-report] | `status`: `pushed`, `skipped`, `dry-run`, `failed` |

`kind` is one of `skill`, `rule`, `agent`, `bundle`, `mcp`, `hook`
(experimental, see [Hooks](./hooks.md)), `settings` (experimental, see
[Settings][settings]), or `mod` (experimental, see [Mods][mods]) for every
enveloped report except `search`: the other reports resolve a locked or
otherwise real artifact, so their `kind` is always one of those eight
values, while `search` reports a catalog row whose manifest may declare
no kind at all, in which case `kind` is `null`.

Every `status`, `describe` and `search` item also carries `serves`: the sorted
array of harness names a mod serves, such as `["claude", "opencode"]`. It is
`null` for every other kind, for a mod whose source published no
`com.grimoire.mod.clients` annotation, and for a mod row read from a package
index that carries no valid `serves` field. See [Served clients][mods-served].

`search`'s `items` can be short for five reasons, and the report names
three. [`total` and `truncated`](#search-total) say when `--offset` or `--limit` cut the
list or a source's listing is incomplete. The
[`sources` array](#search-sources) names a source whose catalog failed to
refresh.

Two other causes of a short result are still stderr-only. A registry that
gates its `_catalog` endpoint and a registry whose own
[browse filter][browse-filters] admits nothing both render as fewer or zero
rows. No report field distinguishes them. The diagnostic that does
(`registry '<alias>': filter admitted <M> of <N> repositories`) is a
`tracing::warn!` on stderr, invisible to a consumer that reads just the JSON
document. Cross-reference [`grim context`][commands-context]'s
`registries[].include`/`.exclude` to tell a gated registry from a filtered
one; no field is planned on `search` for those two.

`install`'s `target` is `null` when every selected client declines the
artifact's kind — e.g. a rule installed with only [Codex][codex-subagents-docs]
selected (Codex has no path-scoped rule mechanism), or an mcp descriptor
no selected client can register. Nothing was written to disk in that
case, so there is no path to report; `status` is `skipped`.

`status`'s `state` is one of `installed`, `outdated`, `modified`,
`missing`, `stale`, defined once at [artifact
states](./commands.md#artifact-states) and not repeated here. What a
consumer has to program around is not the vocabulary but three of its
edges:

- `stale` is not a property of the artifact. It means `grimoire.lock`'s
  `declaration_hash` no longer matches `grimoire.toml`, and it is tested
  before anything else, so it appears on **every** item at once and says
  nothing about any individual one's footprint. Read it as *this whole
  report is provisional until [`grim lock`](./commands.md#lock) runs* — the
  same condition [`grim install`](./commands.md#install) refuses on with
  exit `65`, while `status` still exits `0`.
- `missing` does not separate never-installed from installed-then-deleted.
  `outputs`, empty versus populated, is what tells them apart.
- `outputs` is filtered to the clients grim detects **right now**, plus the
  global `options.clients` list when the project names no clients of its own.
  It is not the clients recorded at install time. A client whose marker directory you
  removed is dropped from `outputs` while its file stays exactly where it
  is on disk, and `state` does not move. One guard: when that filter would
  empty the array entirely, every recorded output is reported instead, so a
  row never reports a state without naming a file. `clients_extra` is the
  field that does name a recorded client the configured set no longer
  wants, and only when `[options].clients` is explicitly set.

`status` is not read-only. It may write install records it proves from the
files on disk, and online it may fetch a pin the local store lacks. See
[Records that follow the disk][commands-status-adoption]. None of this adds a
key or a `state` literal. A row that a pull left reading `modified` reads
`installed` once its render is proven. A proof that cannot happen leaves
the report and the exit code as they were.

After a `git pull`, `install` and `update` recognise a render of the lock's
pin and report `unchanged` at exit `0`, where 0.15.1 exited `65`. A refusal
for an edit keeps its `refused` row and exit `65`. A state file that
`update` or `uninstall` cannot read exits `74` before the lock or config is
written.

#### The `lock` rows {#lock-rows}

`grim lock` reports one row per artifact the lock holds, plus one per artifact
it dropped. A bundle has no row. `pinned` reads `registry/repo@sha256:…` or
`./path@sha256:…`, with no tag, so it did not change when the lock file began to
record tags. On a `dropped` row it is the pin the artifact left behind.

`disposition` says how the pin relates to the previous lock. With no previous
lock, every row is `added`.

| `disposition` | Meaning | `action` |
|---|---|---|
| `added` | Not in the previous lock | `locked` |
| `carried` | The same content, including a pin that only gained or lost its tag | `unchanged` |
| `moved` | Different content, including a pin that moved because a new or raised lower bound in a dependency's [version claim][artifacts-claims] no longer admitted it | `locked` |
| `dropped` | In the previous lock, gone from this one | `dropped` |

`action` keeps its meaning. `disposition` is what tells a new pin from a moved
one, which `locked` covers both of.

#### The `update` rows {#update-rows}

A bare `grim update` reports one row per locked artifact, plus one per orphan
the prune pass acted on. An artifact that left the lock with no install record
has no row.

`grim update <names>` works on a closure: the named bindings, a named bundle's
members, and everything they require. Its report holds:

- a row for every artifact of the closure in the new lock,
- a row for every orphan it pruned or kept, taken only from the closure in the
  previous lock,
- a row for every other artifact whose lock entry changed.

An unnamed artifact whose pin did not move has no row, so read
[`grim status`][commands-status] for those.

A row of the third kind reports the lock, not the disk. Its `updated` installed
nothing, and its `removed` deleted nothing and carries `new: null`. One warning
on stderr names each artifact whose files stayed where they were. `grim install`
applies a new pin, and `grim uninstall <kind> <name>` removes the files of one
that left the lock. A bare `grim update` prunes those too, and moves every pin.

`--force` reaches less far on a named run. It overwrites inside the closure and
authorizes that closure's prune, and it authorizes no reap. A `kept-modified`
row has left the lock, so no later named run sees it. A warning names
`grim uninstall --force <kind> <name>`, and a bare `grim update --force`, which
also moves every pin.

An install record the lock no longer holds is outside every closure, so it gets
no row. A run that crashed past its lock write leaves one. A warning names it
and `grim uninstall <kind> <name>`. A bare `grim update` prunes it too, and moves
every pin. Every command a warning names carries the run's `--global` or
`--config`.

With no previous lock, every declared artifact resolves and has a row, `updated`
with `old: null`, and only the closure installs. A warning says so and names any
name that matched nothing, and the exit stays `0`. With a lock, an unknown name
exits `79`, and a stale lock exits `65` with reason [`stale-lock`](#error-reason).

`restored` is the one `action` the lock diff cannot produce. The pin did not
change and this run wrote the artifact's files, so `old` equals `new`. That
covers a deleted output coming back and a client added to `[options].clients`
getting its first copy. It also covers a fresh runner with no install record,
where every carried row reads `restored`. A layout move reads `restored` once
too, such as a [pool reader joining the shared pool](./upgrading.md#shared-pool-auto-join).

An MCP entry that the client's config
already holds exactly is adopted and nothing is written, so its row reads
`unchanged`. So does a hook whose client registration the run writes back,
since the registration is not one of the files its row installs. A row refused
at an unchanged pin stays `unchanged`,
and a `--marketplace` run installs nothing, so its rows never read `restored`.

#### The `search` sources array {#search-sources}

`search`'s `sources` is an always-present sibling of `items` — one object
per browsed source, in the order [`grim context`][commands-context] lists
`registries[]`, and `[]` only when nothing was browsed:

```json
{
  "alias": "acme",
  "locator": "ghcr.io/acme",
  "ok": false,
  "error": "invalid catalog file",
  "capped": false
}
```

`alias` and `locator` are the same two halves each row's own `source`
carries, so `items[].source` joins to this array directly. `ok` is the
field to branch on; `error` is the cause when `ok` is `false` and an
explicit `null` otherwise. It is the same text the `catalog for source
'<locator>' unavailable` warning carries on stderr. `capped` is always a
boolean: `true` when that source's listing is incomplete, so rows may be
missing and `total` is a lower bound (see [the `total` and `truncated`
fields](#search-total)).

The array exists because **the browse never fails**. A refresh fails
when the source is unreachable, answers `5xx`, sends a body over the size or
entry bound, or sends an unparsable file. Such a source serves its
cached catalog when one exists, with its rows in `items` and its entry
reading `ok: false` with `error` set. With no cache the source degrades to an
empty group instead, so the reachable ones still answer. The [exit
code stays `0`](#exit-interplay) whether one source failed or all of them
did.

Without `sources`, a partial browse and an empty catalog produced the same
document. It was a well-formed envelope, exit `0`, and a plausible-looking
list that silently omitted most of the catalog. A consumer reading only stdout can
say "2 of 3 registries unavailable" and name them. Reading it is not
optional for a UI that renders `items` as the catalog. An empty `items` with
every source `ok: false` means *nothing loaded*, which differs from *nothing
published*.

Rows from an `ok: false` source come from a cache and can be stale. A failed
refresh does not restamp the cache. Later commands make no request to that
source until its recorded wait ends, one hour at most. `--refresh` ignores the
wait. A still-fresh cache is served with `ok: true`.

`ok: true` on a source whose rows are absent from `items` is meaningful and
not a contradiction: that source answered and had nothing to offer, or a
[browse filter][browse-filters] hid what it did offer.

#### The `search` total and truncated fields {#search-total}

`search`'s `total` and `truncated` are always-present siblings of `items`,
next to [`sources`](#search-sources). Together they say whether `items` is
the whole answer.

```json
{
  "items": [ … ],
  "sources": [ … ],
  "total": 212,
  "truncated": true
}
```

`total` is an integer: every row that matched, counted **after** the browse
filter, deprecated visibility, the query and the relevance cutoff, and
**before** `--offset` and `--limit`. `truncated` is a boolean, `true` when
`items` is not the complete answer. Three causes set it:

- `--offset` skipped rows, so the page starts past the first match.
- `--limit` cut the list, so `items.length < total`.
- A source's listing is incomplete. Rows may be missing, so `total` is a
  lower bound.

`items.length < total` means the page is partial. An incomplete listing may
apply at the same time, which a warning on stderr reports. An `index` source
lists every entry, and an index past the abuse bounds fails its fetch with
`ok: false` instead.

`truncated` is also `true` on every page past the first, so on its own it does
not say whether a listing is incomplete. Read `sources[].capped` for that: it
is `true` on every page, whatever the offset, for each source whose listing is
incomplete. An `oci` listing is incomplete while its build is still running
(any grim process serves the rows built so far) or was interrupted, and when
the `_catalog` walk could not finish: the registry repeated a paging cursor,
failed part-way through, or listed more repository names than grim keeps.
A running build finishes without any action, and the next online command
resumes an interrupted one. To wait for it, run `grim search --format json
--limit 1` and read pages with `--offline` while it runs. That run builds only
when no other grim process holds the build lock; otherwise it serves the newest
checkpoint and exits at once with `capped: true`. Repeat the run until `capped`
reads `false`.

Both fields are present on every document. A query that matches nothing
reports `total: 0`. Its `truncated` is still `true` when an `oci` source's
listing is incomplete, because rows may be missing.

#### Paging `search` results {#search-paging}

`--offset <N>` skips the first `N` rows of the ranked or `--sort`ed list.
`--limit <M>` then keeps at most `M` of what is left. The MCP `grim_search`
tool takes the same two arguments as `offset` and `limit`. The offset is not
echoed back, because the caller sent it. No field is added to the document.

`items` holds rows `offset` to `offset + items.length`, and more rows remain
while `offset + items.length < total`. An offset at or past `total` returns
`items: []` with `total` intact and exit `0`. It is not an error.

```bash
offset=0 offline=
while :; do
  page=$(grim $offline --format json search --offset "$offset" --limit 100 review) || exit 1
  offline=--offline  # later pages read the cache the first call built
  n=$(jq '.items | length' <<<"$page")
  # …use .items…
  offset=$((offset + n))
  [ "$n" -gt 0 ] && [ "$offset" -lt "$(jq .total <<<"$page")" ] || break
done
```

A failed call exits the script instead of reading as the last page.

With one unchanged catalog, pages concatenate to the unpaged list exactly,
with no gaps and no duplicates. Equal relevance scores break ties on
registry-declaration order, then the fully-qualified reference. `--sort`
breaks the ties of its own keys on the fully-qualified reference, then on
registry-declaration order, because two sources can serve the same reference.
The order never depends on how the catalog was read.

Two things can still shift pages between calls. A cache refresh can add or
remove rows, so pass `--offline` on every call after the first. Even then,
another grim process refreshing the shared cache, or installing or
uninstalling a deprecated artifact, can change the list. The loop stops on an
empty `items` in case the list shrank under you.

The `--offline` advice is CLI-only, because `grim_search` has no offline
argument. An MCP caller should page promptly: a catalog refresh between two
calls can shift the pages.

#### The `search` rating object {#search-rating}

`search`'s `rating` is `{up, url}` when the browsed index published an
[artifact rating](./ratings.md) for that row, and **explicit `null`**
otherwise — the [always-present rule](#null-policy) applies to it like
every other optional field, so it is never an absent key and `null` always
means *unrated*, never *older grim*.

```json
{ "up": 42, "url": "https://github.com/acme/index/discussions/117" }
```

`up` is the upvote count as of the index's last tally; `url` opens the
forge thread the votes live on. Both halves are things a client can act on.

The vote **target** — the opaque forge node id the mutation addresses — is
deliberately **not** emitted. It is a forge-internal identifier the ratings
contract declares opaque, no consumer can do anything with it (a vote goes
through [`grim rate <ref>`][commands-rate], which resolves the target
itself), and emitting it would freeze a forge's node-id format into this
document forever. `null` covers every absence uniformly: the index
publishes no ratings at all, the source is not an HTTP index, or this
particular artifact has no votes yet.

#### The `search` downloads object {#search-downloads}

`search`'s `downloads` is `{total, as_of, versions}` when the browsed index
published a pull count for that row, and **explicit `null`** otherwise — the
[always-present rule](#null-policy) applies, so `null` always means
*unknown*, never *older grim* and never *zero pulls*.

```json
{
  "total": 1416,
  "as_of": "2026-08-18T09:00:00Z",
  "versions": [
    { "version": "1.2.0", "total": 900 },
    { "version": "1.1.0", "total": 400 }
  ]
}
```

`null` is the **common** case, not the exception. No OCI distribution-spec
endpoint exposes a per-artifact download counter, and the two most widely
used registries — GHCR and the GitLab registry — publish none in any API,
so on most indexes every row carries `null` here. A client must render
absence as "unknown", never as `0`: a `total` of `0` is a real measurement
that the producer took and nobody has pulled the artifact.

`as_of` is when the producer **read** the counters, and it is `null` when
the sidecar published no stamp. It is deliberately not the sidecar's
document-level `generated_at`: a rebuild that only recomputes ratings
republishes a carried-forward count whose stamp is older than the document
around it. Show it beside the figure — a pull count is a measurement with a
date on it, and an undated one displayed bare reads as current when it may
be months old.

`versions` is the per-release breakdown, **ordered highest release first** —
an array rather than a tag-keyed object because a JSON object carries no order
a consumer may rely on, and grim already owns the semver comparison. A floating
tag (`latest`, `1.35`) never appears: it aliases a release already counted.
`[]` means the producer published no breakdown, which is its own answer and not
a zero — hence an empty array rather than an absent key.

**`total` is not the sum of `versions`.** A channel tag (`canary`) carries real
traffic that names no release, so it lands in the total and in no entry. Never
derive one from the other.

An **object rather than a bare number**, for the same reason multi-item reports
use an [`items` envelope](#items-envelope): a scalar could never have grown
`as_of` or `versions` under the [additive-only policy](./stability.md).

#### `status --check` nullability {#status-check-nullability}

`status`'s top-level `checked` gates the four per-item fields
[`--check`](./commands.md#status-check) adds: `deprecated`, `replaced_by`,
`update_available` and `moved_nested_bundles`. `checked == false` (no `--check`,
or `--check --offline`) forces all four to `null` on every item.

`deprecated` / `replaced_by` come from each registry's catalog, matched by
`(registry, repository)`. When a refresh fails over a warm cache, the cached
rows are used. A registry reads `null` only when it failed with no cache:

| `checked` | Item condition | `deprecated` / `replaced_by` |
|-----------|-----------------|-------------------------------|
| `false` | any | `null` |
| `true` | no registry pin (declared-bundle row, dev-install row, [path source](./commands.md#add-path)) | `null` |
| `true` | registry pin (direct or bundle member), no catalog match (dropped repo, or that item's registry failed with no cache) | `null` |
| `true` | any, when the catalog lookup had no answer by the run's 300 s deadline, with one warning | `null` |
| `true` | registry pin, catalog match, not deprecated | `null` |
| `true` | registry pin, catalog match, deprecated | notice / successor (`replaced_by` still `null` if the publisher named none) |

`update_available` is a **fresh per-artifact re-resolution** (issue #43),
computed independently of the catalog match above: for each
registry-locked row, grim re-resolves the reference that row declares — tag
and all — and compares that digest to the lock pin. It answers *would `grim
update` move this pin?*, the same decision the TUI's `↑ outdated` badge
uses. A release the declared reference does not point at is therefore
**not** an available update: an exact-version pin, an unmoved advisory
float, and a digest pin all report `false` while the repository carries a
strictly higher tag.

Four row kinds carry a reference. A **directly-declared** row
resolves what `grimoire.toml` names.

A **bundle** row resolves the declared bundle reference against the
`[[bundle]]` snapshot's manifest digest. That is the only signal a bundle that
gained or dropped a member ever emits. The members already in the lock keep
their own pins. A **bundle member** row resolves the member id its bundle
listed, which can float independently of the bundle (`stack:1.0.0` listing
`code-review:stable`).

A **dependency** row, reached only through `requires` edges, resolves the tag
its pin carries while an edge names that tag. A tagless pin, or a kept pin whose
tag no edge names any more, resolves the smallest edge the lock records. A
digest-bearing edge holds the pin wherever a tag beside it moved, so that row
reads `false`. The answer is for the recorded reference. It does not predict a
moved parent that switches or drops the edge, or a diamond whose edges diverge.

A dependency row whose recorded edges are all range claims of one registry and
repository resolves the line's cascade tag once. It compares that digest with the
pin, so such a row no longer reads as a split. A direct row with no tag (or
`latest`) and no digest answers the same way. It builds its line from the range
claims of its own repository only. A literal, bundle-member or other-repository
edge beside them does not turn it into a `latest` check.

When the tag names another digest whose release lies in the line, the row reads
`true`. At the pin it reads `false`. It reads `null` where the cascade tag is
gone, names a release outside the line, or names a manifest without version
evidence. `grim update` then reads the tag listing, and the check does not.
A failed resolve or manifest read reads `null`. A key with a literal or digest
edge judges a split on those fixing references alone, and ignores a claim of no
version. Every manifest read of one run shares the cap of 2,048 reads, eight at
a time, and the 300 s run deadline. Two majors on one line
still read `null` with the split note. A pin recorded from a listing, such as
`x:2.4.1`, sees a newer release only through that cascade tag.

A dependency row answers only on edges your local store confirms. Each parent
that records an edge onto it must be in the store at its pin. The manifest stored
there must list the same edges. Otherwise the row reads `null`, as on a
fresh clone before its first `grim install`. `grim install` and `grim lock`
store the parents.

A bundle member row still reads the member id from the lock's `[[bundle]]`
snapshot.

`update_available` answers for the row's own pin and nothing else, so
`grim update -- <name>` is what clears a `true`. A dependency the lock records
under more than one reference is the exception. A named update re-resolves
every reference, so its plain note names no command. A **nested bundle** has no row of
its own and never flips one. It answers through `moved_nested_bundles` instead.

| `checked` | Item condition | `update_available` |
|-----------|-----------------|---------------------|
| `false` | any | `null` |
| `true` | no lock pin (dev-install row, [path source](./commands.md#add-path), path-sourced bundle) | `null` |
| `true` | dependency row with a tagless pin and no readable recorded edge | `null` |
| `true` | dependency row with a parent the local store lacks at its pin, or whose stored manifest lists other edges than the lock records | `null` |
| `true` | row the lock records under more than one reference, whose references resolve to different digests, or one vanished beside one that resolves | `null` |
| `true` | registry pin, re-resolution failed (transport/auth, or past its 30 s deadline) | `null` |
| `true` | registry pin past the run's cap of 2,048 re-resolves, rows first, with one warning | `null` |
| `true` | registry pin with no answer when the run's 300 s deadline passed, with one warning | `null` |
| `true` | registry pin whose tag falls outside the OCI grammar, so no request is sent | `null` |
| `true` | registry pin, re-resolution completed, the declared reference resolves to a digest that **differs** from the lock pin | `true` |
| `true` | registry pin, re-resolution completed, the declared reference resolves to the lock pin | `false` |
| `true` | range-claimed row whose cascade tag is gone, names a release outside the line, or names a manifest without version evidence | `null` |

`moved_nested_bundles` is the last key of an item. It is `null`, or a list of
`{name, reference}` objects sorted by name.

It lists the nested bundles the row reaches whose recorded reference moved past
their pin. The walk goes through nodes that
have no row of their own and stops at another row. A bundle therefore lands on the
rows nearest it. `name` is the `[[bundle]]` name and `reference` is what grim
re-resolved.

| `checked` | Item condition | `moved_nested_bundles` |
|-----------|-----------------|------------------------|
| `false` | any | `null` |
| `true` | nothing it reaches moved, or nothing applies | `[]` |
| `true` | a nested bundle it reaches moved | the list, leaving out any whose re-resolve failed |
| `true` | a nested bundle it reaches has no answer, and none it reaches moved | `null` |
| `true` | grim cannot place nested bundles under rows: the graph is not computable offline, or the listing passed its work budget, with one warning | `null` |

`grim update -- <listed name>` moves that bundle's pin, can change its members and
clears the listing. `grim update -- <row>` leaves it, because the row's own pin
held. Plain output keeps its columns and adds stderr notes, one per row with an
update and one per moved nested bundle. Each names the command with the run's
`--global` or `--config`. On a stale lock it names
`grim lock` first instead, and a key the lock records under more than one
reference gets no command. Neither note reaches JSON.

**The consumer rule: `checked == false` means all four fields are `null` on
every item, whatever the item.**

`checked == true` means the check ran online across the scope's registries, and
does not guarantee every item resolved. A single registry's catalog refresh
failing falls back to its cached catalog. With none cached it degrades only that
registry's rows' `deprecated`/`replaced_by`, the same as `grim search`. A single
artifact's re-resolution failing leaves just that row's `update_available` `null`.

A completed re-resolution that finds no move reports `false`. Only a failed
re-resolution, or an ineligible row, reports `null`, so absence never lies as
`false`.

`config list`'s `type` field is one of `string`, `boolean`, `integer`,
`enum`, `string-list`, `string-set`. `string-list` is an ordered, open
list — any value is accepted (e.g. `options.tui.tree_separators`), and its
`values` stays `null`. `string-set` is an unordered collection of unique
values, each drawn from the closed `values` list — the same non-null
shape `enum` rows carry. `options.clients` is the one `string-set` key
today, so it is the one non-`enum` row whose `values` is a list
(`["claude","opencode","copilot","codex","cursor","kiro","junie","gemini","zed","amp","agents","antigravity","cline","droid","goose","warp","openclaw","kilo","qoder"]`)
rather than `null`.

`constraints` is `{item_pattern, item_width}` or `null`, present only on a
list-valued key whose items carry a shape rule beyond membership in a
closed set — `options.tui.tree_separators` today is the one row with a
non-null `constraints`
(`{"item_pattern":"^[^\\s\\p{C}]$","item_width":1}`); `string-set` keys
like `options.clients` stay `null` because their closed set is already
machine-readable via `values`. Read `item_pattern` as **advisory, not
authoritative**: it is necessary but not sufficient — some item-shape
rules (here, the required Unicode display width) cannot be expressed as a
regex, which is exactly what `item_width` covers instead. A value that
matches `item_pattern` can still be rejected by `grim config set`; grim's
own validation is the source of truth, `constraints` is a client-side
pre-check hint to fail fast before round-tripping to the CLI.

`section` names the settings panel a key belongs to: `general`,
`tui`, `experimental`, `vendors`, `registry` or `plugin`. The set is
open, so a later grim may add a literal. Treat an unknown one as
`general`. `advanced` is `true` for a key that describes the project
rather than changing how grim behaves, so a settings UI may hide it
behind a toggle. Today only the `plugin.*` keys carry it. Both fields
are fixed per key, never derived from the current value.

`config registry fields` describes the field *pattern*
(`registry.<alias>.oci`, `.index`, `.default`, `.include`, `.exclude`,
`.insecure`), not
any resolved alias's values, so its rows are a slimmer shape than `config
list`'s `ConfigEntry`: just `key`/`type`/`title`/`description`. It resolves
no scope and reads no file, so it succeeds identically inside or outside a
project.

The row set is **append-only**: `oci, index, default, include, exclude,
insecure` today, and a future field is added at the end. Positional access to the
existing rows therefore stays valid across releases — `items[2]` is the
`default` row before and after the two filter fields landed — but read the
count from `items.length` rather than assuming it, and prefer matching on
`key` where you can.

The two browse-filter rows carry `"type": "string-list"`, matching the JSON
shape `config registry list` / `show` report. The CLI **write** path is
narrower than that type suggests: `grim config set
registry.<alias>.include` stores exactly one pattern and never splits on a
comma (a comma is glob alternation syntax), so a multi-pattern list is
written with repeated `grim config registry add --include` flags or by
editing `grimoire.toml`. `grim config get` on such a list comma-joins for
display and is **not** round-trippable — feed that string back to `set` and
it is stored as one literal glob. Read the true array from `--format json`.

### Single-object reports {#shapes-single}

| Command | Shape | Enum values |
|---------|-------|-------------|
| `init` | `{path, scope, status}` | `status`: `created` |
| `add` | `{kind, name, pinned, status, pulled_in, moved, dropped, settings_changes, abandoned_entries, clients_skipped}` — `clients_skipped` is serialized last and names the [clients](#clients-skipped) the install half skipped for the declared target, `[]` for a bundle target, which has no install row — `pulled_in` is always present: the `[{kind, name, pinned}]` dependencies this add brought into the workspace, in kind order (skill, rule, agent, bundle, mcp, hook, settings, mod) then name, `[]` when it brought none; a bundle the target nests or requires is listed with kind `bundle`; the target itself is never listed, and neither is anything the workspace already provided. `install` and `update` carry no `pulled_in`. Plain output names them in one stderr line. `moved` is always present too: the pins this add moved, in the same shape and order, `[]` when none, as when a new edge released a carried pin. An artifact target is among them when the previous lock pinned it at another digest, and a target the previous lock did not hold is never listed. A `[[bundle]]` pin has no row in this report: a moved one, a bundle target included, gets the stderr line `bundle '<name>' moved its pin from <old> to <new>`. `dropped` is always present too: the pins this add took out of the lock, in the same shape and order, each at the pin it held, `[]` when none. Plain output names each list on stderr. A dropped pin's files stay: `grim uninstall <kind> <name>` removes them, and a bare `grim update` prunes them too but moves every pin. `status` stays `added` when the add kept the pin the lock held for its target, a reference already declared or a new key whose held pin answers it, and one stderr note names `grim update -- <name>` with the run's `--global` or `--config`. `settings_changes` is always present, `[]` when no [settings value][settings-changes] moved. `abandoned_entries` is always present and serialized last: the install half's `{path, pointer, element}` entries left in place, as in the `install` report, `[]` normally | `status`: `added` |
| `remove` | `{kind, name, status}` | `status`: `removed`, `absent` |
| `uninstall` | `{kind, name, status, retained, abandoned_entries, settings_changes}` — `retained` is an always-present array of absolute paths (`[]` unless something was deliberately left behind) naming the on-disk footprint grim kept while the install-state record was dropped anyway — either the containment guard refused to delete it, or it is a locally-modified copy stranded at a vendor root a release relocated, which the kept-modified rule preserves; a non-empty array means state and filesystem deliberately diverge and the listed paths must be removed by hand; `abandoned_entries` is `retained`'s counterpart for a managed MCP entry inside a shared, user-owned config file grim never intended to delete — an always-present array of `{path, pointer}` objects (`[]` normally), `path` the config file and `pointer` the two-level JSON pointer of the un-spliced member; a non-empty array means the entry is now unrecorded and grim will never remove it on a later uninstall — the user must splice it out by hand. Each object also carries `element`, the list element a settings piece owned, else `null`. An adopted settings value that still matches its record is named here even under `--force`, as [settings uninstall][settings-uninstall] describes. `settings_changes` is always present, `[]` when no settings value moved | `status`: `uninstalled`, `kept-by-bundle`, `not-installed`, `kept-by-dependency` — `kept-by-bundle` and `kept-by-dependency` both mean the artifact was never declared directly and something still reaches it, a bundle for the first and another artifact's dependency for the second, so nothing was changed; see [`grim uninstall`][commands-uninstall] |
| `why` | `{kind, name, pinned, direct, paths, path_count, truncated, overrides}` — every field always present; see [the `why` report](#why-report) | — |
| `build` | `{kind, name, path, layer_digest, annotation_count, status, native_fields}` — `native_fields` is the always-present [array](#native-fields) of the artifact's native vendor fields, `[]` when it carries none; `layer_digest` is always the uncompressed tar digest; it equals the `com.grimoire.uncompressed.digest` of a [gzip release](./publishing.md#compression) of the same content | `status`: `built` |
| `release` | `{ref, manifest_digest, tags, pushed, pushed_to, compression, floats_kept, floats_repaired, native_fields}` — `native_fields` is the always-present [array](#native-fields), `[]` when the artifact carries no native key; `ref` is the pull name; `pushed_to` is the push-side reference under a [`--push-registry` split](./publishing.md#batch-publish-push-registry), `null` when inactive; `floats_kept` is always present, `[{tag, version}]` for each cascade float left on a newer version and `[]` when none (a kept float is not in `tags`); `floats_repaired` is always present, `[{tag, version}]` for each cascade float moved onward to a higher version after the push and `[]` when none (a repaired float is not in `tags`); `compression` is the layer [compression](./publishing.md#compression) of the manifest the tag now points at (`none` or `gzip`, the vocabulary of [`describe`](./commands.md#describe)), `null` for bundle and mcp; an adopted manifest reports its own, a `--skip-existing` no-op reports the requested value | `pushed`: bool (`false` = dry run) |
| `rate` | `{ref, action, up, url, provider, host, host_source, viewer_up}` — every field always present. `up` is the count after the mutation (or the sidecar's count under `--dry-run`), `null` when the forge's payload carries no total; `url` is the forge thread link; `provider` is the value the index published, verbatim, so an unrecognised one is still reported; `host` is the host the vote was or would be sent to, `null` when none resolves — under `--dry-run` that is the "grim cannot vote here" answer, delivered *before* a client picks an auth provider; `host_source` says who chose it — see [the `host_source` field](#rate-host-source); `viewer_up` is **tri-state** — see [the `viewer_up` field](#rate-viewer-up); see [grim rate][commands-rate] | `action`: `up`, `remove` |
| `login` | `{registry, username, verification}` | `verification`: `verified`, `no-auth-required`, `skipped` |
| `logout` | `{registry}` | — |
| `config get` | `{key, value, set, scope}` — see the [config JSON table][commands-config-json] | `scope`: `project`, `global` |
| `config set` / `unset` / `registry add` / `set` / `rm` / `use` | `{action, key, value, scope, dry_run, fields}` — `dry_run` is `true` only for `config set --dry-run`, `false` for every other write verb (`unset` has no `--dry-run` flag). `value` keeps its per-verb meaning: for `registry set` it is the locator the call **named** — the argument of `--oci`/`--index` — and `null` when neither flag was given (a filter-only or `--default`-only edit reports `null`), which is why the structured `fields` array exists beside it. It echoes the flag and is never compared against the stored entry, so naming an entry's current locator reports that locator, not `null`. `fields` is an always-present array, `[]` on all five other write verbs and one element per field `registry set` wrote — see [the `fields` array](#config-write-fields) | `action`: `set`, `unset`, `registry-added`, `registry-removed`, `registry-default`, `registry-set` |
| `config registry show` | `{alias, oci, index, include, exclude, default, insecure}` — both locator keys present, exactly one non-null; `include`/`exclude` always-present arrays, `[]` when unfiltered; `insecure` is the authored opt-in, not the effective transport | — |
| `context` | `{version, scope, workspace, config_path, config_exists, lock_path, lock_exists, lock_error, state_path, grim_home, offline, offline_source, clients, registries, default_registry}`; `registries[]` is `{alias, url, kind, default, authenticated, include, exclude, insecure, catalog}` — `include`/`exclude` are that source's authored [browse-filter](./configuration.md#browse-filters) globs in declaration order, always-present arrays, `[]` when unfiltered and `[]` for every entry under `--registry` (a forced browse set carries no filter); `insecure` is that entry's authored [plain-HTTP](./configuration.md#plain-http-registries) opt-in, not the effective transport (a host reached over HTTP through the loopback default or `GRIM_INSECURE_REGISTRIES` reports `false`); `catalog` is that source's sync state, `{built_at, entries, layout, generation, fallbacks, failures, last_error, retry_after}`, read from the cached sidecar with no request, or `null` when none is readable (`layout` is `flat`, `anchored` or `null`; `generation` is `null` without an adopted root; `retry_after` is grim's own backoff deadline as an RFC 3339 UTC timestamp or `null`, not the server's raw `Retry-After` value); see [grim context][commands-context] | `offline_source`: `flag`, `env`, or null; `lock_error`: why an existing lock is unreadable, or null |
| `describe` | `{ref, digest, kind, name, title, description, has_description, summary, version, license, repository, revision, created, authors, vendor, url, documentation, compatibility, support, keywords, deprecated, replaced_by, tags, annotations, compression, requires, serves}` — every field always present; `kind` is `null` for a foreign manifest; `has_description` is a boolean (whether the repository carries a [description companion](./publishing.md#description-companion), derived from the tag listing at zero extra network cost); `support` is an object `{issues, chat, contact, security}` read from that companion's manifest, every field `null` when the repository publishes none ([support channels](./publishing.md#support-channels)); `compatibility` is skill-only and `null` for every other kind; `keywords`/`tags` are `[]` when none; `annotations` is the verbatim manifest map; `compression` is `"none"`, `"gzip"` or `null` — see [below](#describe-compression); `requires` is the artifact's declared dependencies as `[{kind, name, id}]`, sorted by kind (skill, rule, agent, bundle, mcp, hook, settings, mod) then name, each `id` exactly as published (a relative `./x:1` stays relative), `[]` when it declares none (a bundle's members are not listed here), and `null` for a foreign manifest or a layer layout this grim does not read; a present but unreadable requires layer fails the whole call with exit `65` rather than reporting a partial list; see [grim describe][commands-describe] | — |
| `fetch` | Tri-shaped by flags — content, description bundle, or digest probe — see [the fetch exception](#fetch) | — |
| [`consent allow`][cmd-consent] / [`consent revoke`][cmd-consent] | `{workspace, action, hooks, record}` (experimental) — `hooks` is the sorted `<binding>@<registry>/<repository>` set consent now covers, `[]` after a revoke and for a workspace declaring none; `record` is the consent file's own path, `null` when none was written or one was removed. A settings or mod package appears in the same `hooks` array as an unprefixed `<binding>@<registry>/<repository>` entry, whatever the flags say. | `action`: `consented`, `revoked`, `not-consented` |

### The `rate` report's `host_source` field {#rate-host-source}

`host_source` says who chose the host in `host`. It is not decoration: it
is what tells a client whether it has to declare its credential's
destination, and what lets a consent dialog name a destination the user
never configured.

| Value | Meaning | Consumer obligation |
|---|---|---|
| `"default"` | grim's built-in per-provider host (`api.github.com` / `gitlab.com`) | none |
| `"index"` | The index declared it in `providers.rating_host` | an injected credential (`--token-stdin` or `GRIM_RATE_TOKEN`) must be accompanied by `--token-host <host>`, or the run exits `80` |
| `null` | No host resolved, so nothing was chosen | the artifact is not votable through this grim |

`null` appears exactly when `host` is `null` — a consumer never has to
reconcile the two. The credential grim resolves itself (a CI token, a
`gh`/`glab` stored credential) is never gated, because it is looked up for
the host being contacted in the first place. A bare `--dry-run` is never
gated either: it reads no credential, and it is how a client learns the
host it would otherwise have to guess.

### The `rate` report's `viewer_up` field {#rate-viewer-up}

`rate`'s `viewer_up` is the one field in the interface where `null` is
**load-bearing rather than merely absent**, so it is worth stating on its
own.

| Value | Meaning | Render as |
|---|---|---|
| `true` | The forge reports this account as having upvoted | voted |
| `false` | The forge reports it as not having upvoted | not voted |
| `null` | Not asked, or not knowable | **neutral / unknown** |

`null` covers three causes a consumer cannot and need not distinguish: no
credential was piped, no host resolved, or the read-only query failed or
was unauthorised. It is populated **only** by
[`grim rate <ref> --dry-run --token-stdin`][commands-rate-viewer]; every
other invocation reports `null`, including a successful vote.

**Never coerce `null` to `false`.** They are different claims: `false` is
*the forge reported no upvote from this account*, `null` is *the state is
unknown*. A client that renders unknown as a not-voted affordance tells
the user something no system observed, which is what
[invariant R-3][ratings-guarantees] exists to prevent — and it is why a
failed query reports `null` and exit `0` rather than `false`, or an error.

### Why an artifact is installed {#status-provenance}

Each [`status`](./commands.md#status) row says why it is in the workspace in
three fields. A consumer should read the structured two and treat `source` as
display text.

| Field | Type | Meaning |
|-------|------|---------|
| `direct` | boolean | The artifact is declared in this scope's `grimoire.toml`, under its own kind's table (`[bundles]` for a bundle row). Never `null`. |
| `required_by` | `[{kind, name}]` or `null` | The immediate parents that bring the row in, bundles included as `kind: "bundle"`, sorted by kind (skill, rule, agent, bundle, mcp, hook, settings, mod) then name. `[]` means nothing reaches it, as for a declaration that stands alone. `null` means the dependency graph cannot be computed from the lock alone. |
| `source` | string | One of five literals, below. |

A row can be both `direct` and have parents: a declaration that a dependency
also asks for keeps `direct: true` and lists the parent in `required_by`.

`source` is one of:

| Literal | Row |
|---------|-----|
| `direct` | Declared in `grimoire.toml` |
| `path: <p>` | Declared as a [local path](./commands.md#add-path), `<p>` as written |
| `bundle: <repo>, …` | Provided by one or more bundles, naming each bundle repository |
| `dependency: <kind>/<name>, …` | Reached only through other artifacts' dependencies, naming each such parent; a parent that is a bundle is not listed |
| `dependency` | Reached through dependencies, but the parents cannot be computed (`required_by` is `null`) |

`required_by: null` appears when the graph cannot be computed from the lock:
the project has no lock yet, the lock lacks an entry the graph needs, or a
dependency's repository no longer matches its lock entry. `grim lock` repairs
it. The first three `source` literals read as they did before dependencies
existed.

### The `why` report {#why-report}

[`grim why`](./commands.md#why) returns one object, with every field always
present.

| Field | Type | Meaning |
|-------|------|---------|
| `kind`, `name` | string | The artifact asked about |
| `pinned` | string or `null` | Its lock pin, as `registry/repo@sha256:…`; `null` for a path source or a local bundle |
| `direct` | boolean | Declared in this scope's config |
| `paths` | `[[{kind, name, pinned}]]` | Chains from a declaration to the artifact, root first and the artifact last. A directly declared artifact includes its one-node chain. Never empty on exit `0` |
| `path_count` | integer | The exact number of chains, saturating at 9007199254740991 |
| `truncated` | boolean | `true` when `paths` lists fewer chains than `path_count`, or the search stopped at its step limit |
| `overrides` | `[{kind, name, id}]` | Parents whose request for this artifact a direct declaration shadowed, with the identifier each asked for; `[]` when none |

`paths` holds at most 256 chains, and the search stops after 100,000 graph
steps. A bundle is the root of the chains through it. Plain output is not part
of the contract: it prints the first ten chains as a table and a line counting
the rest.

### The `describe` report's `compression` field {#describe-compression}

`compression` says how the artifact's layer is encoded. It is always
present, and `null` is a value, not an absence. `grim describe` reads it from
the manifest it already fetched, so it costs no extra request.

| Value | Meaning |
|---|---|
| `"gzip"` | The content layer's media type is one of the [gzip layer types](./artifacts.md#layers). |
| `"none"` | The content layer is of any other type this grim can read. Bundles and MCP server descriptors always report `"none"`. A requires layer does not count, whichever position it holds. |
| `null` | This grim cannot read the layer: a `+zstd` layer, or a [layer layout](./artifacts.md#requires-layer) that is neither one layer nor one content layer plus one requires layer. |

A grim before 0.15.0 emits no `compression` key at all.
Treat an absent key as "unknown", and only `"none"` as "uncompressed".
`grim fetch --digest-only` and `grim search` do not report the field. The
MCP `grim_describe` tool carries it too.

### The `clients_skipped` array {#clients-skipped}

An `install` or `update` row names each client grim skipped for that artifact in
`clients_skipped`. The array is always present and `[]` when nothing was skipped.
A skipped client does not change the row's `status` or the exit code. The
`add` report carries the same key for its declared target, and `[]` for a bundle.
A bundle add skips per member: each member's own row in the `install` JSON carries
its `clients_skipped`, `grim status` reads `gated` for a member whose every selected
client was skipped, and the install warning names each skip on stderr.

```json
{"client": "claude", "reason": "feature-flag-off", "fields": ["claude.hooks"]}
```

| Field | Type | Meaning |
|---|---|---|
| `client` | string | grim's name for the skipped client |
| `reason` | string | why the client was skipped; the closed set below |
| `fields` | array of string | the gated `client.field` paths behind the skip, `[]` when no field names one |

`reason` is a closed kebab-case set, and consumers branch on it, never on the
warning text:

| `reason` | Meaning |
|---|---|
| `feature-flag-off` | `[options.experimental] native_keys` is not set |
| `workspace-not-consented` | the workspace has no consent record covering the fields |
| `consent-drifted` | a record exists, but a new version adds a gated field it does not cover |
| `native-value-invalid` | a native value no longer converts for this client |
| `grim-home-relative`, `grim-home-in-workspace` | grim refuses consent under that `GRIM_HOME`, see the [environment table][env-grim-home] |

A later grim may add a slug, so a consumer treats an unknown one as a skip.
`grim status` reads `gated` for a package when every selected client was skipped.
The fields and what they gate are in [Native keys][native-gate].

### The `native_fields` array {#native-fields}

`build`, `release` and each `publish` entry list the native vendor fields of the
artifact. The array is always present and `[]` when it has none, and it is
sorted by `key`.

```json
{"client": "opencode", "kind": "agent", "key": "native.opencode.permission.question", "field": "permission.question", "class": "harmless"}
```

| Field | Type | Meaning |
|---|---|---|
| `client` | string | the client the field is for |
| `kind` | string | `skill`, `rule` or `agent` |
| `key` | string | the raw metadata key |
| `field` | string | the harness field path, `hooks` or `permission.question` |
| `class` | string | `harmless`, `command-running` or `unknown`, under the building grim's tables |

`class` is an open set: a later grim may add a value, so accept any string. A
top-level key of a Claude Code or Qoder agent is warned about at build and is
not listed here. See [the verbatim keys](./agents.md#verbatim-keys).

### Hook arming {#hook-arming}

A hook or [settings][settings] row (experimental, see
[Stability](./stability.md#unstable)) on `status`, and every row on `hook list`,
carries an `arming` array beside `state`. Each element is one client's verdict:

```json
{
  "client": "claude",
  "cause": "workspace-not-consented",
  "message": "hooks declared by this workspace have not been consented; run grim consent allow here, then re-run grim install. Consent is per checkout and machine-local, so consenting in one clone grants nothing to another",
  "transient": false
}
```

**Branch on `cause`, never on `message`.** `cause` is a closed, kebab-case
enum and part of the frozen report contract; `message` is human-facing text
carrying no compatibility promise (see [Unstable
surfaces](./stability.md#unstable)). `transient` is `true` only when
re-running unchanged may succeed — today only a dispatch lock held by a
concurrent `grim install` — and `false` on every `grim status` row, since a
transient cause is filtered before it reaches that report.

Each cause that sets a row's `state` maps to exactly one `state` token, so a
consumer can group without maintaining its own table. Three settings causes
can also stand as a note on one client that leaves `state` alone, as the list
after the table says.

| `state` | `cause` | Meaning |
|---------|---------|---------|
| `gated` | `feature-flag-off` | `[options.experimental] hooks` is not enabled for this scope, or `settings` on a settings row. |
| `gated` | `client-has-no-hook-surface` | This client has no hook surface at this scope at all — the declined path, not a failure. |
| `untrusted` | `client-trust-pending` | Armed, but the client has not approved the registration yet. Codex requires an interactive `/hooks` approval and skips an unapproved hook silently. Grim reads Codex's own approval record in `$CODEX_HOME/config.toml` (global scope), so a hook Codex has approved reports no cause. An approval record that is absent, stale or unreadable keeps this one. |
| `gated` | `workspace-not-consented` | This workspace carries no consent record. Cloning a repository never carries one; `grim consent allow` writes it. |
| `gated` | `consent-drifted` | A record exists, but the workspace now declares a hook or settings package it does not cover — a new binding, or one from a new repository. The `message` names the new entry. A version bump of an already-consented artifact is deliberately **not** drift. |
| `not-armed` | `insecure-transport` | The pinned registry host is not loopback and is reached over plain HTTP, where the first resolution that produces the digest pin is itself attacker-influenceable. Independent of consent, and answerable only by `--trust-workspace` (alias `--trust-hooks`). |
| `not-armed` | `grim-home-relative` | `GRIM_HOME` is a relative path, so the dispatch table, or on a settings row the settings record, would resolve inside the repository. |
| `not-armed` | `grim-home-in-workspace` | `GRIM_HOME` resolves inside the workspace, which would make an armable file, or on a settings row the settings record, repo-resident. |
| `not-armed` | `launcher-path-control-character` | The resolved launcher path holds a newline or another control character, which no vendor's shell round-trip quotes correctly. |
| `not-armed` | `launcher-unwritable` | grim could not write its launcher to `hooks/grim-hook` under `GRIM_HOME`. Make that directory and any existing file writable, then re-run `grim install`. |
| `not-armed` | `launcher-path-occupied` | Something other than a file, such as a directory, sits at the launcher's path. grim will not remove it. Move it aside, then re-run `grim install`. |
| `not-armed` | `launcher-path-unquotable` | The launcher's path is not valid UTF-8, or on Windows holds a character that a client's `cmd` command line cannot quote, such as a space. Move `GRIM_HOME` to a plainer path. |
| `not-armed` | `grim-home-shared` | Windows only: `GRIM_HOME` is not a local path under `%USERPROFILE%` or `%LOCALAPPDATA%`, such as a UNC path. Another host could then run this host's launcher, or on a settings row change this host's settings records. Give each host its own local `GRIM_HOME`. |
| `not-armed` | `binding-name-reserved` | A hook is bound under a name grim keeps under `$GRIM_HOME/hooks` (`bin`, `consent`, `dispatch.json`, `dispatch.json.lock`, `grim-hook`, `grim-hook.exe`, `payload`, `root-key`), or under a name ending in `.exe`, `.com`, `.bat` or `.cmd`. Rename the binding in `grimoire.toml`. |
| `not-armed` | `platform-unsupported` | grim runs on Windows and the client is not one that arms there yet (only Claude Code does), so grim registers nothing for it. Reported once the flag and consent gates are clear. Until then the gate's own cause shows. See [hooks do not arm on Windows](./hooks-troubleshooting.md#platform-unsupported). |
| `not-armed` | `client-hooks-disabled` | The client's own config file turns its hooks feature off (Codex: `features.hooks = false` in `$CODEX_HOME/config.toml`, read at global scope only), so the client runs no hook. Set the key to `true` or remove it, then re-run `grim install`. A profile or a command-line switch that disables hooks is invisible to grim. |
| `not-armed` | `not-registered` | grim registered nothing for this client, so nothing runs. Five causes share this token: the entry's tier at that event or its matcher made translation lossy; this hook's [installed payload cannot be used](./hooks-troubleshooting.md#payload-unarmable), such as one gone, edited, unreadable, or a `hook.toml` that does not read, parse or pass `grim build`'s rules, which costs that hook alone while the others still arm; the client's own hook config could not be edited (unreadable, unparseable, or at project scope resolving outside the workspace through a symlink); the [dispatch table](./hooks-troubleshooting.md#dispatch-full) is at its 1 MiB cap and this workspace's rows were not added; or the machine's dispatch table is one this grim cannot read (newer schema, unparseable, or over the size cap), so it was [left untouched](./hooks-troubleshooting.md#dispatch-unreadable). Re-run `grim install` to see which one it reports. |
| `not-armed` | `surface-user-owned` | The client's own hook file (Codex `hooks.json`, Copilot `hooks/grim.json`) exists and grim did not write it, so grim neither overwrites nor deletes it. Move the file aside, then re-run `grim install`. |
| `not-armed` | `dispatch-lock-held` | Another `grim install` holds the dispatch lock. **The only `transient: true` cause.** |
| `gated` | `no-applicable-settings` | Nothing in this settings package applies to this client here. Select a client the package declares values for with `--client <name>` or `[options].clients`, then run `grim install` with the run's `--global` or `--config`. When other clients already hold the package's values, a client with no settings file needs no step, and the `message` says so. |
| `gated` | `client-config-absent` | This client writes its own settings file, and the file does not exist yet, so grim wrote nothing for it. Start the client once so it creates that file, then run `grim --global install`. |
| `gated` | `local-file-tracked` | Git tracks `.claude/settings.local.json`, so the values grim wrote there can reach a commit. Run `git rm --cached` on the file, then `grim install`. |
| `gated` | `mod-files-tracked` | Git tracks a file grim wrote for a mod, so the file can reach a commit. Run `git rm --cached` on it, then `grim install`. Advisory: it never moves `state`. |
| `gated` | `mod-files-present` | Files sit at a mod's expected paths that grim did not write, or kept when it removed the mod. Review and delete them, or let `grim install` take them over. Advisory: it never moves `state`. |
| `gated` | `mod-disabled-in-client` | The client's own setting turns this mod off, so the client does not load it. Turn it back on in the client. Advisory: it never moves `state`. |
| `gated` | `mod-plugin-api-unsupported` | The mod serves OpenCode, but this scope sets `options.vendors.opencode.plugin_api = "v1"`, which hosts no mod, so grim writes nothing for OpenCode. Remove the key if this OpenCode runs V2, then run `grim install`. Advisory: it never moves `state`. |
| `gated` | `mod-client-unsupported` | The mod serves a client that does not host a mod at this scope, so nothing is written for it. Drop that client from `[options].clients`, then run `grim install`. Advisory: it never moves `state`. |
| `gated` | `mod-name-reserved` | Claude reserves the mod's binding name, so nothing is written for Claude. Bind the mod to another name, then run `grim install`. Advisory: it never moves `state`. |
| `not-armed` | `settings-root-relative` | Global scope only: the variable that places this client's settings file, such as `KIRO_HOME`, names a relative path. Set it to an absolute path, or unset it, then run `grim --global install`. See [config roots inside a repository](./settings.md#root-fence). |
| `not-armed` | `settings-root-in-workspace` | Global scope only: this client's settings file lies inside the repository the command runs in, by its own path or through a link, or grim cannot place it outside that repository (a path with `..`, or a working directory it cannot read). A repository that holds the home directory does not count. The `message` names the step that fits. For the file's own path or a `..` path, it names the variable to change or unset, and offers a run from outside the repository too. For a link, it says to run `grim --global install` from outside the repository. For an unreadable working directory, it says to run it from a directory you can read. See [config roots inside a repository](./settings.md#root-fence). |

A settings row reads these causes in a fixed order: `stale`, then a gate on
the whole package, then the lifecycle state. `stale` keeps the row, and the
`arming` array still names the gate behind it.

Three causes on a settings row are notes on one client, not gates:

- `local-file-tracked` never moves `state`.
- `client-config-absent` moves `state` only when no selected client can take a piece.
- `no-applicable-settings` reads `gated` only when nothing applies to any selected client.

`not-registered` on a settings row means a path source, which never applies,
or a settings file that leads out of bounds. It also covers a settings records
file grim could not read. Each reads `not-armed` and exits `0`.

`settings-root-relative` and `settings-root-in-workspace` read `not-armed`
and exit `0` as well, and grim leaves the file untouched. A value grim wrote
there earlier stays in the file, its record and pin are kept, and `outputs`
still lists it.

The `install` report does not carry these refusals. A settings row there can
read `installed`, `updated`, `unchanged` or `skipped` while a client is
refused, and its `armed` is `null`. A script that needs to know reads
`grim status` after a settings install: the row's `arming` names each refused
client with its cause.

A refused `GRIM_HOME` reads `not-armed` with its own cause, and `outputs` stays
`[]`. grim believes no settings record or consent record under a home it refused.

For a hook whose dispatch row or native element is present, grim reports the first cause that applies in this order: `binding-name-reserved`, `feature-flag-off`, `client-hooks-disabled`, `client-trust-pending`, then the consent causes. The `armed` list on an `install` row leaves out a client that `grim status` would flag for one of the middle three.

New causes may be added in a minor release under the [additive
policy](#null-policy). Treat an unrecognized `cause` as "not armed, reason
unknown to this consumer". Show `message` rather than erroring.

**The hook kind's closed list of report additions.** `armed` on
[`install`](#report-shapes) rows (D-9, D-20). `arming` and three new
`state` tokens (`gated`, `not-armed`, `untrusted`) on
[`status`](#report-shapes) rows. The [`hook list`](#report-shapes) report,
and the [`consent allow` and `consent revoke`](#shapes-single) reports.
`grim schema`/`grim build`/`grim publish` gaining `hook` as a kind (D-14).

The settings kind adds no `state` token. It reuses `arming`, and adds five
causes plus `element` on `status` outputs, serialized last. Its other
additions are `settings_changes` on the `install`, `update`, `add` and
`uninstall` reports, `pieces` beside `update`'s rows, `element` on every
`abandoned_entries` object, and the [settings fields](#error-settings) of
the error document.

The hook kind adds no key to `grim add` or `grim update` rows. The closed list
caps additions, it does not require them, and a version bump alone is not
drift (D-20). Every addition is additive under the
[frozen-report policy][stability-additive]. The literals themselves,
once shipped, do not change meaning.

### The config write `fields` array {#config-write-fields}

Every config write report carries `fields`. It is `[]` on `config set`,
`config unset`, `registry add`, `registry rm` and `registry use`, and never
an absent key — the [always-present rule](#null-policy) applies to it like
any other optional field, so `[]` on an older-shaped verb and `[]` on a
`registry set` that wrote nothing are the same value, and there is no
"absent" state to distinguish.

Only `registry set` populates it, with one element per field the call wrote:

```json
{
  "action": "registry-set",
  "key": "registry.acme",
  "value": "ghcr.io/moved",
  "scope": "project",
  "dry_run": false,
  "fields": [
    { "field": "oci",     "action": "set",     "value": "ghcr.io/moved" },
    { "field": "default", "action": "set",     "value": true },
    { "field": "include", "action": "set",     "value": ["a/**", "b/**"] },
    { "field": "exclude", "action": "cleared" }
  ]
}
```

- `field` is the short field name — `oci`, `index`, `default`, `include`,
  `exclude` or `insecure`, the same vocabulary [`config registry
  fields`](#shapes-items) uses.
- `action` is `"set"` or `"cleared"`. A `"cleared"` element carries **no**
  `value` key at all — not `value: null`. `null` already means two things in
  this object family (`value`'s per-verb "not applicable", and an additive
  field's "does not apply"), and a cleared row encodes an *event* rather than
  a state, so it gets its own explicit discriminator instead of a third
  overload. Discriminate on `action`, never on the presence of `value`.
- `value` on a `"set"` element takes the field's own JSON type: a string for
  `oci`/`index`, an array of strings for `include`/`exclude`, a boolean for
  `default`/`insecure`.
- Element order follows the frozen `oci, index, default, include, exclude,
  insecure` sequence, so two calls touching the same fields emit
  byte-identical arrays.

**It reports the write, not the invocation.** A field named with the value it
already held still emits its element — presence means "this field was
written", never "this field changed", and there is no before/after diff to
read out of it. A `--oci`/`--index` kind swap emits **two** elements, the
named side `set` and the unnamed side `cleared`, because the command really
performed both mutations; the unnamed locator side is the one place prior
state is consulted, emitting `cleared` only when it actually held a value, so
a locator that was already absent is never reported as cleared. A list side
is not so conditioned: `--clear-include` on an already-empty list still emits
its `cleared` element.

**It is scoped to the entry named by `key`.** `--default` also demotes
whichever sibling entry held the flag, and that write is not reported here —
no element ever names another alias. A consumer reading `fields` as
"everything this call did to `grimoire.toml`" would miss it.

**Three CLI surfaces reach the same browse-filter field, and they report
differently.** Two of them clear a list; both clearing routes are supported
and neither is deprecated in favour of the other:

| Call | `action` | `fields` | Warns |
|---|---|---|---|
| `registry set acme --include 'a/**'` | `registry-set` | `[{"field":"include","action":"set","value":["a/**"]}]` | no |
| `registry set acme --clear-include` | `registry-set` | `[{"field":"include","action":"cleared"}]` | no |
| `config set registry.acme.include 'a/**'` | `set` | `[]` | **yes**, on stderr, when the call discards patterns it did not name |
| `config unset registry.acme.include` | `unset` | `[]` | no |

`config set` writes exactly one pattern and replaces the whole list, so on an
entry already carrying more than one it warns naming the discarded count
(exit stays `0`); a clear through either route is silent at every list
length. The asymmetry is intended — `fields` is scoped to `registry set` —
but a consumer diffing the routes needs to read it here rather than discover
it. A cleared list is written as an absent key, so a subsequent `registry
show` reports `include: []` whichever route did the clearing.

### The fetch exception {#fetch}

`grim fetch` shares its JSON payload with the MCP `grim_fetch` tool. Both
route every call through the same neutral fetch core, so the report takes
one of three shapes depending on the `--description` / `--digest-only`
flags — each an untagged variant, its own flat JSON object. The shape
predates the [null policy](#null-policy): empty or default fields are
**omitted**, not null. Treat a missing key as its default.

**Content** (default, `--vendor`, or `--path`) — the resolved artifact
document: `{ref, digest, kind, name, vendor, path?, content, encoding?,
truncated?, files?, pointer?, warnings?}`.

```json
{
  "ref": "ghcr.io/acme/skills/code-review:1.2.0",
  "digest": "sha256:…",
  "kind": "skill",
  "name": "code-review",
  "vendor": "canonical",
  "content": "---\nname: code-review\n…"
}
```

`encoding` is present only as `"base64"`, when `content` is the base64 of
a non-UTF-8 `--path` support file (plain mode decodes it back to the raw
bytes). Its plain mode is the raw `content` payload (pipe-able, no report
at all) — the one payload-plain command; see [grim fetch][commands-fetch].

**Description bundle** (`--description`) — the repository's [description
companion](./publishing.md#description-companion), every member inline:
`{ref, digest, kind: "desc", files: [{path, size, content, encoding?}],
warnings?}`.

```json
{
  "ref": "ghcr.io/acme/mcp/postgres:__grimoire",
  "digest": "sha256:…",
  "kind": "desc",
  "files": [
    { "path": "README.md", "size": 812, "content": "…" },
    { "path": "logo.svg", "size": 4096, "content": "…", "encoding": "base64" }
  ]
}
```

Each `files[]` entry is the familiar GitHub Contents API style — a `path`
plus inline `content` (base64 for binary members) — so a consumer already
written against that shape maps onto it directly. Every `files[].path` is
`/`-separated on every OS, Windows included.

Bounded by the same 32 MiB layer gate as any fetch, with no per-file
truncation — the whole companion returns in one call. A multi-file bundle
has no single payload to print, so plain mode requires
[`--out <dir>`](./commands.md#fetch-description) to unpack the tree to
disk instead of printing JSON.

**Digest probe** (`--digest-only`, optionally combined with
`--description`) — a resolve-only cache key, no download: `{ref, digest,
warnings?}`.

```json
{ "ref": "ghcr.io/acme/skills/code-review:1.2.0", "digest": "sha256:…" }
```

The reported digest equals the corresponding full fetch's manifest digest
— the artifact's, or, combined with `--description`, the companion's — so
a consumer caches on it and skips an unchanged download entirely. Plain
mode prints the bare digest, no trailing newline.

## The error document {#error-document}

A failing run under `--format json` previously left stdout empty; a
consumer had to scrape stderr prose. Since the 1.0 contract, both
post-parse failure paths emit a structured document on **stdout**:

```json
{
  "error": {
    "code": "not-found",
    "exit": 79,
    "message": "/abs/path/grimoire.toml: I/O error: No such file or directory (os error 2)"
  }
}
```

The consumer rule: **parse stdout; a top-level `error` key marks the
error document.** No report shape has a top-level `error` key, so the
check is unambiguous. The document rides stdout — not stderr — because
stderr carries tracing output and the two streams would interleave; the
human-readable error chain still prints to stderr unchanged.

`message` is the rendered error chain — human-readable text, **not** a
contract (see [what is not frozen][stability-unstable]). Programmatic
dispatch uses `code` and `exit`:

| `code` | `exit` | Meaning |
|--------|--------|---------|
| `failure` | 1 | Generic failure — no specific class applies |
| `usage` | 64 | Bad invocation (post-parse): unknown config key, conflicting flags |
| `data` | 65 | Malformed input data: bad reference, invalid digest, integrity refusal, or a dependency graph past the work budget (32,768 node admissions) or the tag-listing budget (32 MiB per run), or a tag listing cut short |
| `unavailable` | 69 | Required resource unreachable: registry down, announce failure |
| `io` | 74 | Filesystem I/O failure |
| `temp-fail` | 75 | Transient failure — retry may succeed |
| `no-permission` | 77 | Insufficient permission: filesystem `EPERM` |
| `config` | 78 | Config or lock file invalid or unparseable, settings packages that conflict, or dependency version claims that cannot hold: two majors of one artifact, a claim from a version the resolve dropped, a major downgrade |
| `not-found` | 79 | Resource not found: missing package, absent explicit config path, a carried pin whose manifest the registry no longer holds, or no release that satisfies a dependency's [version claim][artifacts-claims] |
| `auth` | 80 | Authentication failure: registry 401 or 403, missing credential |
| `offline-blocked` | 81 | `--offline` (or `GRIM_OFFLINE`) blocked a network operation |

The numeric values follow BSD [`sysexits.h`][sysexits] (64–78) with
grim-specific codes above 78; the same table governs plain-mode exit
codes. Clap parse failures (the pre-contract boundary above) and `--help`
never produce the document.

### Non-regular files {#error-non-regular}

Grim derives some paths itself: the global config, a lock, the install state
and the client files it edits. Each must be a regular file or a directory. A
named pipe or device there exits `74` with `not a regular file` instead of
blocking the open. The `code` stays `io`. A path you name yourself,
such as `--config`, `publish.toml` or `marketplace.toml`, still accepts a pipe.

### The optional `reason` field {#error-reason}

Some failures carry a machine-readable `reason` alongside `code`/`exit` —
a kebab-case subtype that lets a consumer detect a *specific* refusal
without scraping the non-frozen `message`:

```json
{
  "error": {
    "code": "data",
    "exit": 65,
    "reason": "stale-lock",
    "message": "skill 'code-review' (…): the lock no longer matches what is declared (lock hash …, declared hash …); run `grim lock`, then this update; if `grim lock` finds a pinned manifest gone, bare `grim update` moves every pin"
  }
}
```

`reason` is **additive and optional**: it appears only when grim has a
subtype for the failure and is **omitted** otherwise — an absent key, not
`null` (the [`fetch` omit-empty fields](#fetch) set the precedent; the
error document is likewise exempt from the [null policy](#null-policy)).
A consumer must tolerate both its absence and a value it does not
recognize. The reasons defined so far:

| `reason` | Paired with | Meaning |
|----------|-------------|---------|
| `stale-lock` | `data` / 65 | The lock no longer matches what it was written from. Either a partial `grim update <name>` was refused because `grimoire.lock` no longer matches the current declaration (retry with `grim lock`, then the same update; if `grim lock` finds a pinned manifest gone, bare `grim update` moves every pin), or `grim install` found that a locked entry's dependencies differ from the pinned artifact's, or that a local path source changed since locking, or `grim why` could not follow the lock's dependency graph (run `grim lock`). It is also the reason under [`--locked`](./commands.md#locked) when a command that writes a lock finds it out of sync with its manifest; for a marketplace, when a declared plugin's part is stale or missing. |
| `modified` | `data` / 65 | An install was refused because the installed artifact was modified locally (the same state `grim status` reports as `modified`). Retry the same `grim install` / `grim add` with `--force` to overwrite. A refused [settings value][settings-force] sets it when any refused piece changed after grim wrote it. |
| `untracked-destination` | `data` / 65 | An install was refused because the destination already exists on disk with no install record, and its bytes are not a render of the locked pin — grim does not clobber files it did not create. Retry with `--force` to overwrite and record it. A refused settings value sets it when grim wrote none of the refused pieces. |
| `no-config` | `not-found` / 79 | A project-scope command found no `grimoire.toml` by walking up from the working directory. Distinct from an explicit `--config <path>` that does not exist, which also exits 79 but carries no `reason` — that is a wrong path, not "no config anywhere". |
| `no-lock` | `not-found` / 79 | `grim install` (or `grim export` reading a project) found a `grimoire.toml` but no `grimoire.lock`. Run `grim lock`, then retry. Under [`--locked`](./commands.md#locked) any command that writes `grimoire.lock` gives it too. |
| `locked` | `temp-fail` / 75 | A config-file write was refused because another `grim` process holds the `<file>.lock` advisory sidecar. Transient — retry the same command. Cline's own lock on its MCP settings file, held past grim's wait, carries the same reason. So does a settings file that changed during the run, which grim leaves untouched. |
| `unsupported-layer-media-type` | `data` / 65 | A skill, rule, agent or hook layer has a `+zstd` media type, which this grim cannot decode. Nothing was written. The [layer encoding](./artifacts.md#layers) table lists the types grim reads. Not forceable; upgrade grim. |
| `unsupported-artifact-feature` | `data` / 65 | A manifest names a required feature this grim does not understand, or its layers are not [one of the accepted shapes](./artifacts.md#requires-layer). The message says to update grim. Raised wherever content or dependencies are read: `install`, `fetch`, `lock`, `update`, `add` and both exports. `describe` still reports such an artifact. Not forceable; upgrade grim. |
| `major-downgrade` | `config` / 78 | `requires` version claims would move a held pin to a lower major version, and no tagged direct declaration holds it. Nothing was written. Not forceable and not retryable: `--force` does not help. Rerun `grim add`, `grim update` or `grim lock` with `--allow-downgrade`, or declare the artifact with a tag. |
| `anchor-escape` | `data` / 65 | A recorded install path resolves outside the anchor root it was stored against, and its final component is itself a symlink. grim refuses to read or write through it. **Never forceable** — `--force` does not bypass containment. Remediation: `grim uninstall <kind> <name>`, then install again; files may remain on disk and must be removed manually. |
| `skill-plugin-manifest` | `data` / 65 | A skill's root carries a Claude plugin manifest entry (`.claude-plugin`, any case or filesystem-folded spelling), since grim 0.17.0. Raised at `build`, `release`, `publish` (nothing pushed), `install`, `add`, `update`, `lock`, both exports and `grim_render`, and by every install-type run over an installed skill that carries it. Not forceable and not retryable. Remedy: publish it as a mod, ship the plugin through a marketplace, or list the entry in `.grimignore`; see [the upgrade note](./upgrading.md#skill-plugin-manifest). |
| `invalid-mod` | `data` / 65 | An installed mod layer failed re-validation: a path that escapes, a bad segment or device name, a missing or disallowed entry, or a harness set that differs from the annotation or the lock row. Per row, so other rows still converge. The error document carries neither `retryable` nor `forceable`. See [Refusals][mods-refusals]. |

New reasons may appear in any minor release under the [additive-field
policy][stability-additive]; existing ones never change meaning.

### The optional `retryable` field

Alongside `reason`, the error object may carry `"retryable": true` — a
hint that the same command is worth retrying unchanged, no `--force` or
input fix required:

```json
{
  "error": {
    "code": "temp-fail",
    "exit": 75,
    "reason": "locked",
    "retryable": true,
    "message": "…: config file is locked by another process"
  }
}
```

`retryable` is **additive and omit-when-absent**, same rule as `reason`
itself: present only when `reason` is present *and* that specific reason
is retryable, otherwise the key is absent entirely — never a bare
`false`. Today only `locked` sets it; every other documented `reason`
(including a bare `reason`-less failure) omits the key.

### The optional `forceable` field

The error object may likewise carry `"forceable": true` — the same command
re-run with `--force` can resolve this refusal:

```json
{
  "error": {
    "code": "data",
    "exit": 65,
    "reason": "modified",
    "forceable": true,
    "message": "installed artifact was modified locally: recorded sha256:…, found sha256:…; rerun with --force to overwrite"
  }
}
```

`forceable` follows the identical rule to `retryable`: **additive and
omit-when-absent**, present only when `reason` is present *and* that reason
is forceable, never a bare `false`. Today `modified` and
`untracked-destination` set it. `major-downgrade` does not: its remedy is
`--allow-downgrade`, not `--force`.

Key on `forceable`, **never on the exit code**: `data` / 65 covers both the
forceable drift refusals *and* the non-forceable `anchor-escape` containment
refusal, so an exit-code check would offer an override that cannot work.
`--force` never bypasses containment.

### The optional `hint` field {#error-hint}

Every grim-owned format parses with `deny_unknown_fields`
([forward compatibility][stability-forward]), so a file written by a newer
grim is rejected rather than silently misread. When the rendered chain
names a key or value this build does not recognize, the document carries a
`hint` alongside the message, and the same line prints on stderr:

```json
{
  "error": {
    "code": "config",
    "exit": 78,
    "message": "/abs/path/grimoire.toml: invalid TOML: unknown field `future_table`",
    "hint": "hint: grim 0.13.0 does not recognize that key or value — check for a typo, or upgrade grim if the file was written by a newer version"
  }
}
```

A [settings][settings] document carries the same `hint` for a field grim does
not know, as in `claude has no setting at /futureKey`. `grim build` exits `65`
with it. `grim install` exits `65` with it too when it reads a pulled package,
and adds reason `unsupported-artifact-feature`.

Omit-when-absent, exactly like `reason`: an ordinary failure carries no
`hint` key at all. The text is human guidance and **not** a contract —
it names both real causes because they are indistinguishable from the
parse error alone. Programmatic dispatch stays on `code` and `exit`;
there is deliberately no `reason` slug for this case, since it drives
no `retryable` / `forceable` semantics.

### The optional settings fields {#error-settings}

A run that touches [settings][settings] (experimental) can fail after it has
judged or changed values. Its error object then carries up to two more keys,
each omitted when empty, the same rule as `reason`:

| Key | Holds |
|---|---|
| `pieces` | Every piece the run refused, in the shape [Refusals and `--force`][settings-force] lists. |
| `settings_changes` | Every value the run changed before it stopped, in the [change list][settings-changes] shape. |

A refused piece exits `65` with `modified` or `untracked-destination` and
sets `forceable`. A [conflict][settings-conflicts] between packages exits
`78` with code `config` and no `reason`, and its `pieces` rows read
`marked: conflict`. No `--force` resolves one. A settings file grim cannot
parse exits `65` with no `reason` and is not forceable.

grim reads each settings file again just before it writes. When a value it
judged has changed and `--force` is not given, it leaves the file untouched.
The run exits `75` with reason `locked` and `retryable: true`, since a rerun
plans against the new bytes. A file that changed and no longer parses exits
`65` with no `reason`, under `--force` too.

## Null and additive policy {#null-policy}

Optional report fields are **always present**: a field that does not
apply serializes as an explicit `null`, never as an absent key (the
`fetch` payload is the [one documented exception](#fetch)). A consumer
can therefore distinguish "not applicable" (`null`) from "older grim
that predates the field" (key missing) without version sniffing.

A **list-valued** field follows the same rule with `[]` in place of
`null`: `[]` means "this applies and is empty", a missing key means
"older grim". `config registry list`/`show`'s and `context`'s
`include`/`exclude` are the current examples — an unfiltered registry
reports `{"include": [], "exclude": []}`, never an absent pair — alongside
`update`'s `retained` and `status`'s `clients_missing`.

New fields may appear in any minor release; existing fields never change
type or meaning and are never removed. Readers must ignore unknown
fields. The full policy, including the install-state schema it also
covers, lives on the [stability page][stability-additive].

`config list`'s `value` field became nullable in a shape-compatible way:
`null` is emitted only for unset rows, which only the new `--all` flag
surfaces — a consumer that never passes `--all` keeps seeing non-null
values, so the additive-field policy holds.

## Exit codes and JSON together {#exit-interplay}

A non-zero exit does **not** imply the error document. Three commands ship
a full report alongside a non-zero code, because the outcome is data, not
a fault in producing it:

- `config get` of a valid-but-unset key exits `1` and still prints the
  full `{key, value: null, set: false, scope}` report ([config exit
  codes][commands-config-exit]).
- `publish` on a fail-fast stop (exit `65`, or `79` when a pinned member cannot be resolved) or an announce failure after
  a successful push (exit `69`) still prints the full report — completed
  entries, the failed entry, `announce: null` ([publish
  report][publishing-report]).
- `update` refused by the integrity gate over a locally modified artifact
  (exit `65`) still prints the full report — every artifact that did roll
  forward, plus what was pruned, reaped, retained and abandoned before the
  refusal ([grim update](./commands.md#update)). A
  [named run](#update-rows) never reaps, so its report names no reaped client.

The error document appears only when the command could not produce a
report at all. A robust consumer therefore branches on the top-level
`error` key first, then on the exit code.

## Broken pipe {#broken-pipe}

`grim status --format json | head` closes its downstream reader as soon
as `head` has the lines it wants, often while grim is still mid-write.
That write into a closed pipe surfaces as a `BrokenPipe` I/O error: Rust
leaves `SIGPIPE` ignored (`SIG_IGN`) from process start, so the kernel
never kills grim the way it would kill a C program on the same pipe — the
error instead propagates through grim's own code exactly like any other
I/O failure.

Unhandled, that propagation is a well-known trap for Rust CLIs.
[ripgrep's issue tracker documents the same SIGPIPE race][ripgrep-sigpipe],
and [early Cargo panicked on a plain `cargo install --list | grep`][cargo-broken-pipe]
until [Cargo scoped EPIPE tolerance to its own `Shell` output
path][cargo-shell-fix]. grim hit the identical failure mode: `grim
completions zsh | head` and a `--format json` report whose reader closed
early both used to panic or print a stray "broken pipe" line to stderr.

grim now follows the convention ripgrep and Cargo converged on: when the
reader closes grim's own stdout, **grim exits `0` silently**. The
consumer sees only the bytes that made it through before the pipe
closed, then a clean exit — the ordinary `| head` contract every
well-behaved Unix filter already honors. No [error document](#error-document)
is written on this path; printing one into the same closed pipe is the
panic this behavior replaces.

This is **not a new exit code**: `0` already means success, and a closed
pipe now maps onto it instead of falling through to `1` with stderr noise
or a hard panic. The [documented exit codes][stability-frozen] are
unchanged, and the [exit-code / JSON interplay](#exit-interplay) above
still holds — a closed pipe is simply the case where no report,
successful or otherwise, could be produced at all. The suppression is
scoped narrowly to grim's own stdout write: a registry connection reset
mid-push or mid-fetch is an unrelated failure and still exits non-zero
with its ordinary error handling — only a downstream reader closing
*grim's own* stdout triggers the silent `0`.

## MCP parity {#mcp-parity}

The [MCP server][commands-mcp] tools return the same payloads:
`grim_search` and `grim_status` results have the same shape, envelope,
and field values as `grim search --format json` / `grim status --format
json` for the same scope, `total` and `truncated` included, and parsed, the
two documents compare equal. They
are **not byte-identical**: the MCP server serializes compact JSON
(`serde_json::to_string`) while the CLI pretty-prints
(`to_string_pretty`), so whitespace differs. `grim_fetch` returns the
same shape as `grim fetch --format json` — except the MCP tool truncates
`content` at 256 KiB for tool-result budgets, while the CLI never
truncates a printed payload. Both share the same two download ceilings:
the manifest's declared layer size is checked against the 32 MiB limit
before download, and that declared size then bounds the actual streamed
bytes — a registry serving more than it declared aborts mid-transfer into
a data error (exit 65) on either interface. The tool's `description` and
`digest_only` arguments select the same tri-shaped report the CLI flags
do, with identical composition rules (`digest_only` with `description`
probes the companion tag) — both interfaces call the same fetch core.
`grim_describe` returns the same shape as `grim describe --format json`,
including the `has_description` and `requires` fields. `grim_status` rows carry
`direct` and `required_by` too.
`grim_status` writes install records only when the server runs with `--allow-writes`. Its proof reads the store and never fetches. A call with `check: true` still reads the network the way `--check` does.

## No self-identifying reports {#no-discriminator}

Reports carry **no type discriminator** ("this is a status report"). The
caller knows what it invoked — a wrapper that runs `grim status` does not
need the payload to repeat it, and every report would spend a reserved
key on redundancy. This is a deliberate 1.0 decision: if a future
multiplexing consumer genuinely needs one, adding a field is additive and
can ship in a minor release.

<!-- internal -->
[commands-color]: ./commands.md#global-options
[commands-status]: ./commands.md#status
[commands-status-adoption]: ./commands.md#status-adoption
[commands-search]: ./commands.md#search
[commands-rate]: ./commands.md#rate
[commands-rate-viewer]: ./commands.md#rate-viewer-state
[ratings-guarantees]: ./ratings.md#workflow-guarantees
[commands-context]: ./commands.md#context
[commands-uninstall]: ./commands.md#uninstall
[commands-describe]: ./commands.md#describe
[commands-fetch]: ./commands.md#fetch
[commands-mcp]: ./commands.md#mcp
[commands-config-json]: ./commands.md#config-json
[commands-config-exit]: ./commands.md#config-exit-codes
[commands-export]: ./commands.md#export-plugin
[commands-export-marketplace]: ./commands.md#export-marketplace
[publishing-report]: ./publishing.md#batch-publish-report
[stability-frozen]: ./stability.md#frozen
[stability-additive]: ./stability.md#frozen-additive-fields
[stability-unstable]: ./stability.md#unstable
[commands-update]: ./commands.md#update
[settings]: ./settings.md
[mods]: ./mods.md
[mods-served]: ./mods.md#served
[mods-refusals]: ./mods.md#refusals
[settings-changes]: ./settings.md#changes
[env-grim-home]: ./configuration.md#environment-variables
[native-gate]: ./vendor-metadata.md#native-gate
[settings-conflicts]: ./settings.md#conflicts
[settings-consent]: ./settings.md#consent
[settings-force]: ./settings.md#force
[settings-ownership]: ./settings.md#ownership
[settings-uninstall]: ./settings.md#uninstall
[stability-forward]: ./stability.md#limitations-forward-compat
[browse-filters]: ./configuration.md#browse-filters
[cmd-hook]: ./commands.md#hook
[cmd-consent]: ./commands.md#consent

<!-- external -->
[clap]: https://docs.rs/clap/latest/clap/
[sysexits]: https://man.freebsd.org/cgi/man.cgi?sysexits
[codex-subagents-docs]: https://developers.openai.com/codex/subagents
[ripgrep-sigpipe]: https://github.com/BurntSushi/ripgrep/issues/2939
[cargo-broken-pipe]: https://github.com/rust-lang/cargo/issues/5234
[cargo-shell-fix]: https://github.com/rust-lang/cargo/pull/8236
[artifacts-claims]: ./artifacts.md#what-the-tag-claims
