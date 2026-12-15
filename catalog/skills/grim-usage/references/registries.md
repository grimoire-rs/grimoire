# Registries, Scopes, and Targets

You loaded this file because you need to resolve which registry a short
reference hits, which scope a command edits, which AI clients an install
lands in, how offline mode behaves, or how to search a catalog.

Contents: [Registry Resolution](#registry-resolution) ·
[Multiple Registries](#multiple-registries) ·
[Browse Filters](#browse-filters) ·
[Managing Config](#managing-config) ·
[Qualified References](#qualified-references) ·
[Scopes](#scopes) · [Client Targets](#client-targets) ·
[Offline Mode](#offline-mode) · [Search, TUI, and MCP](#search-tui-and-mcp)

## Registry Resolution

A fully qualified reference (`ghcr.io/acme/code-review:1`) needs no
resolution. A short reference (`code-review:1`) is expanded against the
default registry, resolved with this precedence — first present value
wins:

1. `--registry` flag
2. `GRIM_DEFAULT_REGISTRY` environment variable
3. project config `[[registries]]` primary (or legacy `[options].default_registry` when no `[[registries]]` declared)
4. global config `[[registries]]` primary (or legacy `[options].default_registry`)
5. the built-in fallback registry `ghcr.io/grimoire-rs` (applies only
   when nothing above is set; first-party packages live there)

Whatever default applied, the expanded reference is persisted **fully
qualified** in `grimoire.toml` and the lock — so a config never depends
on the environment that wrote it.

`grim login` / `grim logout` resolve their registry from the positional
argument, then `--registry`, then `GRIM_DEFAULT_REGISTRY`, then the
configured `[[registries]]` (aliases resolve, the default entry wins) —
but unlike other commands they never fall back to the built-in registry:
with nothing configured anywhere they error (78) rather than silently
storing a credential for a registry you never named. Confirm with
`grim login --help`.

Environment variables that matter here (full table:
[Configuration][envvars]):

| Variable | Purpose |
|---|---|
| `GRIM_HOME` | Data root: cache, catalog, global config (default `~/.grimoire`) |
| `GRIM_DEFAULT_REGISTRY` | Default registry for short references |
| `GRIM_OFFLINE` | Same as `--offline` |
| `GRIM_LOCKED` | Same as `--locked`: a command that writes `grimoire.lock` or `marketplace.lock` refuses an out-of-sync lock (65, or 79 when no lock exists) instead of repairing it |
| `GRIM_TELEMETRY` | Opt in to anonymous usage telemetry to the OTLP collector named by `OTEL_EXPORTER_OTLP_ENDPOINT` or a `GRIM_CONFIG` file (off by default, no default endpoint; `DO_NOT_TRACK`, `OTEL_SDK_DISABLED` and offline disarm it; unstable until 1.0). Procedure: [telemetry.md](telemetry.md) |
| `GRIM_TELEMETRY_REPOSITORY` | When telemetry is armed, add the redacted project `origin` remote as `vcs.*` |
| `GRIM_CONFIG` | Absolute TOML files whose `[telemetry]` table can arm telemetry and name its collector. Procedure: [telemetry.md](telemetry.md) |
| `GRIM_TELEMETRY_OTLP_HEADERS` | Auth header for a collector named by a `GRIM_CONFIG` file. Procedure: [telemetry.md](telemetry.md) |
| `GRIM_INSECURE_REGISTRIES` | Comma-separated plain-HTTP registries, for a host no `[[registries]]` entry declares — adds to the `insecure` field, never overrides it |
| `DOCKER_CONFIG` | Directory of the Docker-compatible credential `config.json` |

Separately, grim honors each **client's own** directory-override variable
(`CLAUDE_CONFIG_DIR`, `CODEX_HOME`, `KIRO_HOME`, `QODER_CONFIG_DIR`, `GEMINI_CLI_HOME`,
`JUNIE_HOME`, `OPENCLAW_STATE_DIR`, `OPENCLAW_HOME`,
`COPILOT_HOME`, `OPENCODE_CONFIG_DIR`, …) so a global-scope install lands
where that client actually reads. Their shapes are **not** uniform — some
replace the client's config dir outright, others replace the home
directory with the vendor segment still appended — so read the exact one
you set in [Configuration][envvars] rather than reasoning by analogy.
Two things follow. Setting one relocates that client's render root, and
grim reaps the copy stranded at the old root on the next `install`,
`update`, or `uninstall` (a copy you hand-edited is kept and warned about,
never deleted). And they drive global-scope client *detection*: a client
counts as present when its overridden root exists.

grim reads these from the process environment, with one exception:
`CLAUDE_CONFIG_DIR` is also read from the `env` block of Claude Code's
managed settings file and your user `settings.json`, and a value there wins
over the shell export, as it does in Claude itself. Project and local
settings cannot set it (Claude Code 2.1.251+), and a value delivered by MDM
or server-managed settings stays invisible to grim.

## Multiple Registries {#multiple-registries}

When a project draws from more than one registry, declare them in a
`[[registries]]` array in `grimoire.toml` (or the global config). When
the array is present it replaces the single-registry path: `grim search`,
`grim tui`, and the MCP server browse **all declared registries at once**
instead of one. In the TUI each registry becomes its own collapsible tree
root, with the registry prefix shown only when more than one registry
resolves.

Each entry declares **exactly one** of `oci` (a plain OCI registry) or
`index` (a package index) — never both (`url` is accepted as a pre-0.7.0
parse-time alias for `oci`):

| Field | Required | Purpose |
|-------|----------|---------|
| `oci` | one of `oci`/`index` | Registry host and optional namespace — same form as `[options].default_registry`; browsed via `_catalog` |
| `index` | one of `oci`/`index` | Package index locator (see [Index Sources](#index-sources)) |
| `alias` | no | Short name for qualified `alias/repo` references |
| `default` | no | Marks the primary registry for short-id expansion; first entry is primary when none set it |
| `include` | no | Glob patterns narrowing what this source **shows** when browsed; unset or `[]` shows everything — see [Browse Filters](#browse-filters) |
| `exclude` | no | Glob patterns hiding matching repositories from this source's browse; combines with `include` and wins where both match |
| `insecure` | no | Contact this registry over plain HTTP instead of HTTPS — see [Plain HTTP](#plain-http); `oci` entries only |

```toml
[[registries]]
alias = "acme"
oci = "ghcr.io/acme"
default = true

[[registries]]
alias = "internal"
oci = "registry.corp.example/team"
```

Project entries take precedence over global entries. Deduplication keys on
the **locator *and* the alias together** (trailing slashes and host case
ignored), first occurrence wins — so only a genuine repeat collapses, which
is how a project entry shadows its global twin. One locator declared twice
under two different aliases is **two** browse sources on purpose: they are
two filtered views of one registry, and collapsing them would silently
discard one entry's `include`/`exclude`. An entry with no alias keys on the
locator alone.

Browse-set precedence (what `grim search`, `grim tui`, and `grim mcp`
browse):

1. `--registry` flag — collapses browse to exactly the registries it names.
   Repeatable and comma-separated (`--registry a,b` or `--registry a
   --registry b`); the first value is the primary (short-id default).
2. `[[registries]]` (project, then global) — authoritative when present;
   `GRIM_DEFAULT_REGISTRY` does **not** collapse or restrict this set.
3. Single-default fallback (no `[[registries]]` declared): `GRIM_DEFAULT_REGISTRY`
   → project `[options].default_registry` → global `[options].default_registry`
   → built-in browse fallback: the public package index at
   `https://index.grimoire.rs` (a bare registry fallback would browse
   empty — GHCR gates `_catalog`).

The same precedence applies outside a project — with no `grimoire.toml`
resolvable the project tiers are simply absent, so a search run from a
bare directory still browses the global `[[registries]]` and otherwise
falls through to the built-in public index.

A config with no `[[registries]]` behaves exactly as before — the
`[options].default_registry` / `GRIM_DEFAULT_REGISTRY` / `--registry` /
built-in fallback chain still applies (see [Registry Resolution](#registry-resolution)).
Confirm with `grim --help` and `grim search --help`.

### Index Sources {#index-sources}

A **package index** is a phone book, not a catalog: it stores pointers
(name, kind, OCI ref, description, ownership) for packages that live on
possibly many different registries, and it never stores versions — `grim`
still resolves tags live from each pointer's registry at install time, so
a stale index can never serve a stale version. Registries such as GHCR,
Docker Hub, and GitLab SaaS gate the `_catalog` endpoint `oci` entries
need; an `index` entry sidesteps that gap. The default public index is
`https://index.grimoire.rs` ([grimoire-rs/index][index-repo] on GitHub).

Two transports, chosen by the locator's shape:

| Locator shape | Transport |
|---|---|
| `http://…`, `https://…` | Static files — reads the index root `<base>/c/root.json` and the blob it names, else `<base>/all.json` |
| `git+…`, `ssh://…`, `git@…`, or ending in `.git` | Git — shallow-clones (hardened, see below) and walks `index/**/metadata.json` |

```toml
[[registries]]
alias = "hub"
index = "https://index.grimoire.rs"      # static-file transport
default = true

[[registries]]
alias = "team"
index = "https://gitlab.com/acme/index.git"  # git transport
```

CLI equivalent:

```sh
grim config registry add hub --index https://index.grimoire.rs --default
```

Running your own index is one command: `npx @grimoire-rs/indexer init`
scaffolds an index repository — pointer tree, site config, and CI that
builds the catalog site and gates contributions — served from GitHub or
GitLab Pages. A plain git repository holding `index/**/metadata.json`
also works as-is, with no build step. Full walkthrough:
[Host Your Own Index][hosting]. An operator who wants the whole path (the
contribution gate, branding, sync layout, ratings, a private index) should use
the `grim-authoring` skill's index-hosting reference and the [hosting
page][hosting]; [Publish a skill to your own index][own-index-tutorial] is the end-to-end
walkthrough (author, publish, stand up, announce, install). This skill stays
the consumer view. The same repository can also hold `marketplace.toml` and
`marketplace.lock` beside the package pointers and deploy an export to a
sibling marketplace repository, so a platform team's index can serve plugins
too ([department index][mk-department]; see [marketplaces.md](marketplaces.md)).

`oci` and `index` set together on one entry is a config error (exit 78);
a locator that matches neither transport shape is a data error (exit 65).
Both transports share the regular catalog cache (`$GRIM_HOME/catalog/`,
1-hour TTL, `--refresh`, offline degradation) and browse exactly like an
`oci` entry — search, TUI, and MCP treat index and registry sources
alike. Neither is windowed to a fixed row count: an index lists every entry
and an `oci` source every repository. An index is bounded instead, in entry
count and decoded size, and an oversized one fails its fetch rather than
truncating. A refresh that fails serves the cached listing. The static
transport decodes a gzip response for the index data files, and nothing is
required of the host. Limits and timeouts:
[Consuming an Index][package-index-consuming].
`grim publish --announce` is the write side: it publishes pointers into an
index repository rather than reading them — see
[references/publish.md](publish.md#announce).

**How a static index refresh works.** Nothing here needs configuring, and the
exact limits live on the docs page, not in this skill.

- **Root first.** Each refresh asks the index for its root, `c/root.json`, with
  one small plain request derived from the locator. A locator naming some other
  `.json` file, or carrying a query or fragment, is never probed. A valid root
  names the catalog by digest, and a catalog already held is not downloaded
  again. A `404`, a root with `flat: null`, or any answer that is not a valid
  root sends grim to `all.json`. Once a root has been adopted, a transport
  failure fails the refresh and serves the cache instead of trying `all.json`.
- **Blobs.** When the root names a changed flat blob
  (`c/f/sha256/<digest>.json.gz`), grim downloads it, inflates it itself and
  verifies its SHA-256 and size before parsing. A missing or bad blob falls
  back to `all.json` for that refresh. A host or CDN that already decoded the
  gzip in transit is fine.
- **Ratings.** An index with a root advertises a stats blob. grim fetches it
  once per advertised digest, with no timer. A missing or bad blob leaves the
  ratings grim has. `--refresh` (and `grim rate` on an unrated row) forces the
  fetch, and an `all.json`-only index still has `stats.json` fetched on every
  refresh.
- **The sync sidecar.** `$GRIM_HOME/catalog/<hash>.sync.json` sits beside each
  cache file and is private to grim: digests, the adopted root's generation,
  check time and backoff state, never a URL. If an older grim rewrote the
  cache, or the file is deleted, the next refresh simply syncs from scratch.
- **Backoff.** A failed refresh serves the cache and starts a wait that grows
  with each consecutive failure up to a cap, honouring `Retry-After`. While it
  runs grim makes no request to that source. `grim search` reports
  `sources[].ok: false` with an `error` containing
  `refresh deferred until <timestamp>` plus the redacted last error. `--refresh`
  bypasses the wait, and `--offline` never makes a request.
- **The git clone is hardened.** A git index is cloned with `--depth 1
  --no-local`. Only the `file`, `http`, `https`, `ssh` and `git` protocols are
  allowed (an `ext::` URL fails), terminal and askpass prompts are off, and a
  stalled clone is killed at the refresh deadline. A private repository
  therefore needs an ambient credential helper or ssh agent, and credentials
  never appear in an error.

**Consumer-visible effects of the 0.15 sync layout.** An index that publishes
only `c/` (`legacy: false`) cannot be read by a grim older than 0.15: that
consumer sees refresh failures and should upgrade. An operator rollback reaches
a consumer on its next refresh (`grim search --refresh` forces one); grim does
not compare generations. `grim context` reports a per-source fallback counter
in the sync sidecar, which counts times an index answered the root probe with
something that was not a root, a diagnostic for a misconfigured host. Limits
and timings stay on the docs page ([consuming an index][package-index-consuming]).

**Self-hosted GitLab.** The [self-hosted GitLab walkthrough][gitlab-setup] is
the corporate-instance path. Facts a GitLab user trips on: the git transport is
the private-instance path and carries **no ratings** (every row reads unrated,
by design); grim binaries reach runners through a release mirror, and `latest`
does not resolve through a mirror, so pin an exact version; the index validate
job needs a masked `GRIM_INDEX_BOT_TOKEN` with `api` scope, because the job
token cannot merge MRs or read members; publishing projects on the same
instance announce with only `repository` and `namespace` set; a Pages site on a
separate domain needs `providers.rating_host` so voting targets the forge host.
The variable tables (`GRIM_INDEX_MIN_ACCESS_LEVEL`, `GRIM_INDEX_REGISTRY_AUTH`,
`GRIM_RATINGS_TOKEN`) are on that page.

### Plain HTTP {#plain-http}

grim uses HTTPS for every registry except the loopback forms `localhost` and
`127.0.0.1` (bare and on port `5000`), which are always plain HTTP. Opt any
other host in per entry:

```toml
[[registries]]
alias = "local"
oci = "localhost:5050/grimoire"
insecure = true
```

The host is matched **exactly, including its port** — `localhost:5050` and
`localhost` are different hosts — and the opt-in covers every reference to
that host for the invocation, `grim login`'s verification ping included.
`--registry` narrows what is *browsed*, never what may be reached over
plain HTTP, so it never disarms the opt-in.
`GRIM_INSECURE_REGISTRIES` still reaches a host no entry declares (a
`grim login` against an undeclared host, a one-off `grim fetch`); the two
**add up**, so there is no config-versus-environment conflict.

It does not widen where a credential may go: a registry reached over HTTPS
must keep the credential on HTTPS, so a `Bearer realm="http://…"` challenge
from it is refused regardless of what any entry declared.

A stored credential is also withheld from a host that only the project's
`grimoire.toml` marks `insecure = true`: a cloned repository could otherwise
point grim's credential at a plain-HTTP host. grim sends it only where
`GRIM_INSECURE_REGISTRIES` or your global config also declares the host. The
pull runs anonymously with one stderr warning per host, and a registry that
needs the credential then fails with exit 80. Details:
[Plain-HTTP registries](https://grimoire.rs/configuration.html#plain-http-registries).

Two things to say out loud when recommending it. `grimoire.toml` is
normally committed, so the downgrade applies to every collaborator and CI
job — unlike the environment variable, which is per-shell. And it is `oci`
entries only: pairing it with `index` is an error (`65` from `grim config`,
`78` at load), because an index locator already spells its own scheme.

`grim context --format json` reports each entry's `insecure`, so a UI can
show which sources are HTTP. It echoes the authored field, not the effective
transport — a host reached over HTTP through the loopback default or the
environment variable still reports `false`.

## Browse Filters {#browse-filters}

A `[[registries]]` entry may carry two glob lists, `include` and `exclude`,
that narrow what that source shows in `grim search`, the TUI, and the MCP
`grim_search` tool. They let one shared index serve several teams without
splitting it into several indices.

```toml
[[registries]]
alias = "acme"
index = "https://index.acme.internal"
include = ["acme/platform/**", "acme/tools/**"]
exclude = ["ghcr.io/acme/platform/legacy/**"]
```

Both spellings work, and they mean different things. Every pattern is tested
against **two** strings — the repository path (`acme/tools`) and the
fully-qualified reference (`ghcr.io/acme/tools`) — and a hit on either
counts. So the bare `include` patterns above admit those namespaces on
whatever host the index serves them from, while the host-qualified `exclude`
hides the legacy subtree on `ghcr.io` only. Same rule for an `oci` entry and
an `index` entry; see [Pattern rules](#pattern-rules).

A repository is shown when the `include` list is empty **or** an `include`
pattern matches it, **and** no `exclude` pattern matches. The two lists
combine on one entry (unlike Cargo's mutually exclusive pair) and `exclude`
wins where both match. An entry setting neither is unfiltered.

Exclude-wins is applied **once**, to the combined verdicts — not as two
whole-filter answers OR-ed together. `include = ["acme/tools"]` with
`exclude = ["quay.io/acme/tools"]` therefore hides exactly the `quay.io` row
and keeps every other host's; the host-qualified `exclude` does not disarm
the bare `include` everywhere.

### Not access control {#not-access-control}

**A browse filter is not access control. Never present it to a user as
one.** `include`/`exclude` govern browse and search *rendering* — nothing
else:

- A direct reference to an excluded package still **resolves, locks, and
  installs**. `grim add ghcr.io/acme/internal/thing` succeeds against an
  entry excluding `acme/internal/**`, and so do `grim lock`, `grim
  install`, `grim fetch`, and `grim release`. If you are asked to keep
  someone from *installing* a package, a filter does not do it.
- `grim status --check` ignores every filter, so a deprecation notice on an
  artifact the project already declares can never be hidden by one.
- **The filtered source controls the string its own filter is matched
  against.** Patterns are tested against the candidate derived from the row
  the source served — for an index entry, the `ref` the index itself
  published. The same artifact re-published under a differently-spelled
  pointer yields a row the pattern no longer matches, and nothing checks
  that a source's string describes what it points at. This is the sharpest
  reason a filter can never be a privacy boundary: it is the reader's own
  view setting, not a control over what a source may show.
- A filter that reaches the browse path uncompilable **fails open**: grim
  warns and drops **that entry's whole filter — `include` and `exclude`
  both** — browsing the source unfiltered, at exit `0`. It does not skip
  one list and keep the other. An `exclude` you wrote therefore stops
  hiding anything; `grim context` then shows that entry with no filter,
  which is the signal to look for. A filter never empties a catalog by
  failing — but never rely on it to keep something hidden either.
- The only mechanism that restricts what a user can actually pull is the
  **registry's own pull authorization**. Say so when a filter is proposed
  as a privacy or permission boundary.
- **An invalid pattern is a config error like any other, not a browse-only
  failure.** A malformed pattern is rejected at write time (`grim config
  set` / `registry add`, exit `65`, nothing written) or at load time (a
  hand-edited `grimoire.toml`, exit `78`) — before any command runs, browse
  or otherwise. "Nothing else" above describes a *compiled* filter's reach
  at runtime, never a bad pattern's blast radius, which blocks the whole
  invocation.

### Pattern rules {#pattern-rules}

- `*` and `?` stop at a `/`; only `**` crosses one (the gitignore dialect).
  `acme/*` matches `acme/foo`, not `acme/foo/bar`. Matching is
  case-sensitive. `acme/**` is everything below `acme` but **not** `acme`
  itself, so to hide a whole subtree and its root repository put the bare
  `acme` in `exclude`. A backslash escapes the next metacharacter (`acme\*x`
  matches the literal `acme*x`), and does so identically on every platform
  including Windows — a committed `grimoire.toml` means one thing on every
  checkout.
- A pattern containing none of `* ? [ ] { } \` auto-expands to also match
  everything beneath it: `acme/platform` behaves as `acme/platform{,/**}`.
  Every other pattern is used verbatim. Brace alternation is one pattern:
  `acme/{platform,tools}/**`. The expansion is a **suffix**, so every
  pattern still anchors at the first segment of whichever candidate it is
  tested against — `hex` matches neither `acme/arcana/hex` nor
  `ghcr.io/acme/arcana/hex`; write `**/hex` for "wherever it sits".
- **Two candidates, a hit on either counts.** Every pattern is tested
  against the row's repository path **and** its fully-qualified
  `registry/repository` reference. For the row `ghcr.io/acme/tools` those
  are `acme/tools` and `ghcr.io/acme/tools`. One rule for an `oci` entry
  and an `index` entry alike — there is no per-kind branch and no
  host-detection heuristic.
- Consequently a **bare** pattern is host-agnostic (`acme/tools` admits
  that repository from every host a source serves) and a **host-qualified**
  pattern selects one host (`ghcr.io/acme/tools` admits it only from
  `ghcr.io`). That is how an index spanning several registries is filtered
  per host.
- **The entry's own `oci`/`index` locator is part of neither candidate.**
  Editing the locator cannot re-aim a pattern written against it, and a
  pattern copied between two entries — at different depths, or from an
  `oci` entry to an `index` one — means the same thing in both. Never tell
  a user to write a pattern relative to their locator; that rule was
  removed.
- Neither candidate is what the TUI tree shows beneath the source's root.
  The tree strips the *longest* locator across **all** entries; a pattern
  strips nothing. With both `ghcr.io` and `ghcr.io/acme` declared,
  `ghcr.io/acme/tools/foo` displays as `tools/foo` yet a filter matches it
  as `acme/tools/foo` or `ghcr.io/acme/tools/foo`. Write patterns from the
  reference, never from the tree.
- **A mixed-case registry host does not match a lowercase pattern.** An
  entry declared `oci = "GHCR.io/acme"` keeps that spelling into the
  qualified candidate, and matching is case-sensitive, so
  `include = ["ghcr.io/**"]` admits nothing (warns) and
  `exclude = ["QUAY.IO/**"]` hides nothing (**silently**). Documented
  caveat, not a fixed one: spell a host in a pattern exactly as the entry's
  locator spells it. Only the host half is affected — OCI repository paths
  are lowercase by spec.
- A pattern that matches nothing is legal. The one signal is a stderr
  warning; the exit code stays `0` and the source's tree root still renders
  at a `0/0` rollup:

  ```text
  registry 'acme': filter admitted 0 of 148 repositories; patterns match either the repository path or the fully-qualified reference, and anchor at the candidate's first segment — see https://grimoire.rs/configuration.html#browse-filters
  ```

  Emitted once per affected source per browse, for one shape only: a
  non-empty `include` list that admitted **nothing** from a group that had
  rows. The count is the rows the filter was asked about — under `grim
  search <query>`, what the query already matched, so the warning is silent
  under a non-empty query (a search for a deliberately-hidden term looks
  identical to a mis-aimed filter, and a warning that fires on the ordinary
  path stops being read on the rare one). A non-empty `exclude` that removes
  **nothing** has no warning at all — a correct `exclude` waiting for a
  repository that does not exist yet (`exclude = ["archive/**"]` before
  anything under `archive/` is published) looks identical to one copied off
  a displayed row, and the counts alone cannot tell them apart, so that
  trigger would cry wolf on every correct config forever. An
  **exclude-only** filter that empties a source stays silent too: that is
  intent, not a mistake.
- **The filter narrows the view, never the listing.** Each source's listing
  is built first; the patterns run afterwards. An `index` source lists every
  entry and an `oci` source every repository its `_catalog` returns, so a
  filter reaches every row of either. While an `oci` build is still running
  (or was interrupted) the listing is incomplete and the source reads
  `capped: true`; a filter cannot change that. Narrowing the `oci` locator
  (`ghcr.io/acme/platform`, not `ghcr.io`) reads less of the registry in the
  first place.

### Writing filters {#writing-filters}

```sh
grim config registry add acme --oci ghcr.io/acme \
  --include 'acme/platform/**' --include 'acme/tools/**' \
  --exclude 'acme/platform/legacy/**'

grim config registry set acme \
  --include 'acme/platform/**' --include 'acme/tools/**'   # edit in place
grim config registry set acme --clear-exclude              # empty one list
grim config set registry.acme.include 'acme/{platform,tools}/**'
grim config get registry.acme.include --format json
```

`--include`/`--exclude` are repeatable and accumulate; **neither is ever
comma-split**, because a comma is glob alternation syntax. `add` (new entry)
and `set` (existing entry) are the only CLI paths that write a multi-pattern
list — `grim config set registry.<alias>.include` replaces the whole list
with **exactly one** pattern, and warns naming the discarded count when the
entry carried more than one. Confirm the current flags with `grim config
registry set --help`.

Growing a filter on an existing entry is `grim config registry set`, **not**
a second `add` and no longer a re-create: `grim config registry add acme …`
on an alias that already exists is a usage error (`64`). `set` applies only
the flags it is given, leaving the entry's locator, default flag, and
position untouched — position matters, because when no entry declares
`default` the *first* one wins, so the old `rm` + re-`add` round trip could
silently move the default.

Emptying a list has **two** supported routes, and a list flag given zero
times is neither of them (that means "leave this field alone"):

```sh
grim config registry set acme --clear-include      # flag route
grim config unset registry.acme.include            # dotted-key route
```

Both are silent at every list length — including an already-empty list, which
exits `0` and leaves the rest of the entry untouched — and both remove the
list's key, so the entry reads exactly like one that was never filtered (an
already-empty `include = []` is left as written). Nothing else in the file
moves (below). `--clear-include` conflicts with `--include` on the same call
(`64`); a `set` naming no field at all is also `64`. The two differ only in
their JSON report: the flag route is `action: "registry-set"` with a
`{"field":"include","action":"cleared"}` element in `fields`, the dotted-key
route is `action: "unset"` with `fields: []`.

`registry set`'s write report carries an always-present `fields` array — one
element per field the call wrote, in the frozen `oci, index, default,
include, exclude, insecure` order (append-only — positions never move), each `{"field":…,"action":"set","value":…}` or
`{"field":…,"action":"cleared"}` (a cleared element has no `value` key).
Every other write verb reports `fields: []`. It describes the write, not a
diff: a field named with the value it already held still emits its element,
and a `--oci`/`--index` kind swap emits two (the named side `set`, the
emptied side `cleared`).

`grim config get` comma-joins a multi-pattern list for display and is
**not round-trippable**: feeding that string back to `set` stores it as one
literal glob. It does **not** fail — a comma outside `{…}` is a valid glob,
so the value validates, is written, and the command exits `0` with a warning
that it was stored as one pattern. Never treat that round trip as safe
because it "would error"; it does not. Use `--format json` for the true
array (`get` on an empty list exits `1`).

A pattern that is empty, whitespace-only, carries a control character,
exceeds 1024 bytes, nests `{` more than 32 levels deep, or fails to compile
is rejected: exit `78` when read from a config file — project or global, at
either scope — and `65` through `grim config set` / `registry add`, which
then write nothing. A sixth cap bounds the **list** rather than one
pattern — an entry's `include`/`exclude` list, summed as compiled, must not
exceed 64 KiB — invisible to the five caps above since no single pattern
can trip it alone. It is exit `78` from a config file too, but at the CLI
write boundary it is reachable only through `registry add`'s accumulated
flags (also exit `65`): `grim config set` writes exactly one pattern per
call, capped well under the list budget, and can never trip it by itself.
Every cap accepts exactly the same set on both paths, because both compile
the pattern the way the browse filter itself is built. Exact validation
messages live in the [command reference][config-cmd]; never quote them from
memory.

Full reference, including the `grim context` reporting: [Browse
filters][browse-filters].

## Managing Config {#managing-config}

`grim config` reads and writes `grimoire.toml`, modeled on `git
config`, so you rarely hand-edit the file. It covers **settings**
(`[options]`, `[options.tui]`, `[options.vendors.<name>]`) and **named
registries** (`[[registries]]`) —
but **not declarations** (`[skills]` / `[rules]` / `[agents]` / `[mcp]` /
`[bundles]`),
which stay under `grim add` / `grim remove` because those keep the lock in
step with every change.

- **Settings** use dotted keys — `grim config get|set|unset <key>` and
  `grim config list`:

  ```sh
  grim config set   options.clients claude,opencode
  grim config set   options.tui.default_view tree
  grim config set   options.show_deprecated true   # show deprecated artifacts by default
  grim config set   options.vendors.cursor.shared_skills true  # per-client: always install this client's skills into the shared .agents/skills pool (false = always native; unset = auto)
  grim config set   options.clients claude,opencode --dry-run  # validate + report, write nothing
  grim config get   options.clients          # bare value on one line; exit 1 if unset
  grim config list                           # every explicitly-set key in this scope
  grim config list --all                     # every supported key, incl. unset — JSON carries type/title/description/default metadata for tooling, plus a constraints object for list keys with a shape rule beyond closed-set membership, and section/advanced for settings-UI grouping
  ```

  `set` accepts `--dry-run`: it validates the key and value and reports
  the same confirmation shape a real `set` would, without acquiring the
  write lock or touching `grimoire.toml` (`unset` has no such flag).

- **Registries** use lifecycle verbs under `grim config registry`:

  ```sh
  grim config registry add acme --oci ghcr.io/acme        # registry entry (needs --oci XOR --index)
  grim config registry add hub --index https://index.grimoire.rs  # index entry — see Index Sources
  grim config registry set acme --oci ghcr.io/acme2   # edit in place; unnamed fields keep their value
  grim config registry set acme --clear-include       # empty a browse-filter list
  grim config registry use acme                       # set default, clearing all others atomically
  grim config registry show acme                      # one entry's fields
  grim config registry list                           # all entries in this scope
  grim config registry rm  acme
  grim config registry set local --insecure            # plain HTTP for this entry; --no-insecure turns it back off
  grim config registry fields                         # per-field metadata (oci/index/default/include/exclude/insecure) — works with no config at all
  ```

  `registry set` edits an **existing** entry, applying only the flags it is
  given and keeping the entry's position; `add` refuses an alias that
  already exists (`64`). It takes `add`'s `--oci` / `--index` /
  `--include` / `--exclude` / `--default` / `--insecure` plus
  `--clear-include` / `--clear-exclude` / `--no-insecure`, which `add` does
  not have. `--oci` and `--index` swap the entry's kind, clearing the other
  side. `--default` sets the flag and clears every other entry's; it cannot
  *unset* one — move the default by naming another entry. `--insecure`
  **can** be turned back off, with `--no-insecure`.

  `registry use` is the correct way to change the default registry.

Scope follows the usual rule — project by default, `--global` for the global
config, `--config <path>` for an explicit file; each invocation reads or
writes exactly one scope (never merged). `get` prints the bare value so it
scripts cleanly (`$(grim config get options.clients)`), exiting `1` when the
key is valid but unset. Add `--format json` to any subcommand for
machine-readable output.

**Every grim write edits `grimoire.toml` in place**: `grim config` / `grim add` /
`grim remove` move only the lines whose meaning changed. Comments, blank lines
and key order survive, and a new entry is appended at the end of its table. The full dotted-key list, JSON shapes, and exit codes live in the
[command reference][config-cmd] — never memorize them; confirm with `grim
config --help`.

## Qualified References {#qualified-references}

A `[[registries]]` alias enables the `alias/repo[:tag]` qualified form:

```sh
# with alias "acme" → "ghcr.io/acme"
grim add acme/code-review:1.2
# expands to: ghcr.io/acme/code-review:1.2

# with alias "internal" → "registry.corp.example/team"
grim add internal/lint-rules:stable
# expands to: registry.corp.example/team/lint-rules:stable
```

The separator is `/`, not `:` — the colon form (`alias:repo`) is not
treated as a qualified reference because it is indistinguishable from a
bare `repo:tag`. A leading segment that does not match any configured alias
is treated as a repository path component under the primary registry:
`acme/x:1` where `acme` is not an alias expands to
`<primary-registry>/acme/x:1`.

Short references (no `/`-prefix alias, no explicit registry) still expand
against the primary registry unchanged.

The `alias/repo` expansion only works for an `oci`-type entry. An
index-type alias has no single registry host, so the same form fails.
It exits 65: `invalid identifier '...': repository must match the OCI
name grammar`. The refusal is intended. Use the fully-qualified
reference from the index instead. `grim search` prints it in the
`Repo` column.

## Scopes

grim works in two scopes. The **project** scope is the `grimoire.toml`
discovered upward from the working directory — per-repository config
beside the code. The **global** scope is a single config at
`$GRIM_HOME/grimoire.toml` for artifacts you want everywhere.

Commands operate on the discovered project by default; `--global`
switches to the global scope (and `grim init --global` creates it).
Global-scope installs land in each client's *native* user-level
directory (for example `~/.claude/skills/`), so clients find them with
no extra configuration. The TUI flips scope at runtime with `g`; outside
any project it opens in global scope, and `g` offers to create the project
`grimoire.toml` (at the git repository root, else the working directory).

## Client Targets

An installed artifact lands in a **client target** — `claude`, `opencode`,
`copilot`, `codex`, `cursor`, `kiro`, `junie`, `gemini`, `zed`, `amp`,
`antigravity`, `cline`, `droid`, `goose`, `warp`, `openclaw`, `kilo`,
`qoder`, or
the vendor-neutral `agents` — each receiving the artifact in its native
layout. The set grows; `grim context` reports the names that resolve for
your scope, and the [Client Compatibility matrix][clients-matrix] is
authoritative.
`grim install` and `grim update` choose targets by precedence:

1. `--client <list>` flag (comma-separated: `--client claude,copilot`)
2. config `[options].clients` (TOML array of client names; in a project,
   the project's own list)
3. auto-detection — every client whose marker exists for the active
   scope (e.g. a `.claude/` directory in the project), **plus**, at
   project scope, the clients in the global `[options].clients`
4. the generic `agents` client when nothing is detected and no global list
   is set — one copy into the cross-vendor `.agents/skills` pool that
   several clients already read, instead of a copy into every vendor
   directory grim knows about

`grim install` prints `clients: <name> (<source>), …` on stderr to say
which clients it chose and why (`--client`, `project`, `detected`,
`global`, `fallback`), except under `--progress json` or `none`, and
`grim status` prints it as a note. The global list is read each run, so
`grim update` never reaps a client under the union. A global config that
does not load is warned about and read as an empty list. A project that
names its own clients does not read the list at all.

`agents` renders **skills only**; it has no vendor-neutral surface for
rules, agents, or MCP servers. So if nothing is detected and your lock
holds *only* those kinds, the install has nothing it can write: `grim
install` — and `grim add` on such an artifact — exits **78** and tells you
to name a client with `--client` or `[options].clients`. `grim add` still
writes the declaration and the lock entry first, so a follow-up `grim
install --client <name>` completes without re-adding.

The detected set is recomputed each run and never written back to config —
except by `grim init`, which seeds `[options].clients` with what it detects
at the moment you create the file. Pin `[options].clients` when you want
deterministic targets in CI — set it with `grim config set options.clients
claude,opencode` (see [Managing Config](#managing-config)).

Several clients (Cursor, Copilot, OpenCode, Warp, Droid, Kilo, Cline) also
read that shared `.agents/skills` pool. When one of them is targeted
together with a client that writes the pool (Codex, Gemini, Zed, Amp,
Goose, or one set to `shared_skills = true`), its skills go to the pool
too, so each skill exists once on disk. On its own it keeps its native
directory. `grim install` moves an existing native copy for you and keeps
one you edited. `options.vendors.<name>.shared_skills` pins the choice:
`true` always uses the pool, `false` always the native directory.

## Offline Mode

grim is **online by default**: every floating-tag lookup resolves fresh
against the registry, and the result is cached write-through. A lookup
therefore never answers from a stale cache, and there is no "cache first"
mode to surprise you. A lookup is not a refresh: a pin stays in the lock
until `grim update` moves it.

`--offline` (or `GRIM_OFFLINE`) flips to **cache-only**: all network
access is forbidden, and an operation that would need the registry fails
with exit 81 instead of silently degrading. Use it in sealed CI or
air-gapped networks. Warm the cache first with a normal online run:

```sh
grim install           # online: fetch + cache everything locked
grim install --offline # later: cache-only, no network
```

`grim lock` downloads no content, so an offline run after only a lock exits
81. A resolve is the exception to 81. An offline `grim lock`, `add` or
`update` whose resolve needs a tag or manifest the cache lacks exits 69. Its
message says offline mode blocked it.

Two offline runs exit 81 instead. `grim update --marketplace` exits 81
where it needs the network, a recorded bundle digest the store lacks
included, and `grim add` without `--kind` exits 81 on an uncached
reference: offline mode blocks the fetch the kind inference needs, so it
never reaches the kind-inference error (exit 65). The flag or env var are
the only switches — there is no config-file counterpart for offline.

## Search, TUI, and MCP {#search-tui-and-mcp}

`grim search [query]` splits the query on whitespace and ANDs the terms —
each must match somewhere. The artifact's name (repo leaf) and its keywords
match fuzzy (case-insensitive) — subsequence, as in fzf: the letters must
appear in order but need not be adjacent, so `kubctl` finds `kube-control`
(a mistyped letter is not forgiven — only a missing one), and a match must
be tight — letters scattered across a long name do not count. A name or
keyword that equals the term, or carries it as a whole word, scores higher
still. The summary, description, and namespace match a different way — a
term must be the *prefix of a word* in that field (`rev` finds "code
review"; a term with its own separator like `code-review` must appear
contiguously). The registry host is never searched by a plain word, but a
term containing `/`, `.`, or `:` matches the full reference, host included.
Results are ranked by relevance, best first, across all browsed registries,
and hits scoring below `options.search_min_relevance` percent of the best
one are dropped (default 50, `0` off, max 100) — so a name match hides
description-only mentions; when nothing matches by name, the cutoff is
measured against the best remaining hit instead. Hidden rows are reported on
stderr (`N weaker matches hidden; set options.search_min_relevance to 0 to
list all`); `grim config set options.search_min_relevance 0` (or
`grim config --global set options.search_min_relevance 0` outside a
project) turns the cutoff off for good. The unqueried browse is unranked
and lists registry by registry. A bare kind keyword
(`skill`/`rule`/`bundle`/`agent`/`mcp`/`hook`/`settings`/`mod`, singular or plural)
filters by kind
instead of matching as text; an empty query lists the whole catalog.
`--kind <KIND>` / `-k` (repeatable, comma-separated; singular kind names only,
unknown exits 64) shows only those kinds and makes every query word text, so
`grim search --kind skill settings` finds a skill named `vscode-settings`.
Confirm the match fields and kind-filter keywords with `grim search --help`.
When `[[registries]]` are configured, all of them are browsed and flattened
into one table. The catalog is cached under `$GRIM_HOME` — pass `--refresh`
to rebuild it from the registry, `--registry` to collapse the browse to
exactly the registries it names (repeatable / comma-separated for several at
once), and `--limit <N>` to print only N rows after ranking and
`--sort` (a positive integer; `--limit 0` is a usage error, exit 64).
`--offset <N>` skips the first N rows before `--limit` applies. It takes 0 or
more; a negative or non-numeric value is a usage error, exit 64. Past the end
it prints only the table header, warns on stderr and exits 0. Plain output shows the one-line summary (truncated to the terminal);
piped output and `--format json` keep the full description, and JSON adds a
`repository` URL field for tooling.

When a TUI action fails (install, update, uninstall, catalog load, lock
update), an error dialog opens with the cause chain and, only where grim's
error class allows a fix, a `Retry`, `Relock` or `Set up project` button; `e`
reopens the last error. Confirm in [the TUI error dialog][tui-errors].

Each JSON item also carries a `source` object — `{alias, locator}` — naming
the `[[registries]]` entry it was browsed from, the same attribution the TUI
roots its tree by. Group a flat result set by its source with
`jq '.items | group_by(.source.alias // .source.locator)'`. `alias` is `null` when the
entry declares none (and under `--registry`); `locator` is the configured
value verbatim, which `repo` does not carry — `repo` names the artifact's own
registry host, and one index source serves rows from many hosts.

Beside `items`, the JSON document carries a `sources` array — one
`{alias, locator, ok, error, capped}` object per browsed source, in declaration
order. A source whose refresh fails (unreachable, 5xx, a body over the size
cap, an unparsable file) serves its cached catalog when one exists, and
degrades to an empty group when none does, so the reachable ones still
answer. The browse exits `0` whether one source failed or all of them did,
and `sources` is the only place in the document that says so: the failed
source reads `ok: false` with `error` set even when its cached rows are in
`items`. Check it before treating a short or empty `items` as the catalog:

```sh
grim search review
grim search --refresh --registry ghcr.io/acme --format json
grim search --format json | jq '.items | group_by(.source.alias // .source.locator)'
# which sources did not load, and why
grim search --format json | jq '.sources[] | select(.ok | not)'
```

`ok: true` on a source whose rows are missing is not a contradiction: that
source answered and had nothing, or a browse filter hid what it had. The
same failure is still logged on stderr as `catalog for source '<locator>'
unavailable: <error>`, naming the source by its locator rather than its alias.
When cached rows were served it ends with
`; serving the cached catalog built <built_at>`. A failed refresh does not
restamp the cache, so the next command retries only once the cache has
expired, and an index or registry source that keeps failing is also held back
by a backoff: until it ends, `grim search` makes no request and reports
`ok: false` with an `error` that contains `refresh deferred until <timestamp>`
and the last failure. Pass `--refresh` to retry at once. A still-fresh cache is
served with `ok: true`.

Two more siblings of `items` are always present. `total` counts every
matching row (after the browse filter, deprecated visibility, the query and
the relevance cutoff) before `--offset` and `--limit` cut the list, and
`truncated` is `true` when `items` is not the complete answer. That happens
when `--offset` or `--limit` removed rows, or when a source's listing is
incomplete and `total` is only a lower bound. `items.length < total` means the
page is partial, and an incomplete listing may apply as well. Branch on
`truncated` before treating `items` as the whole answer. `truncated` is also
true on every page past the first, so tell an incomplete listing from an
ordinary page with `sources[].capped`, a boolean on every source that is
`true` when its listing is incomplete, whatever the offset. An `oci` listing
is incomplete while its build is still running or was interrupted (any grim
serves the rows built so far, `--offline` too, and the next online command
resumes), and when the `_catalog` walk could not finish. To wait for a long
build, run `grim search --format json --limit 1` and read pages with
`--offline` while it lives. It builds only if no other grim holds the build
lock; otherwise it serves the checkpoint and exits at once with `capped: true`,
so repeat it until `capped` is `false`.

To read every page, loop `offset += items.length` while `offset < total`
(and stop on an empty `items`). No field echoes the offset. Pages of any
size concatenate to the unpaged list, because ties break deterministically.
Add `--offline` to every call after the first so a cache refresh cannot shift
rows between pages; the MCP tool has no such flag, so page promptly there. A plain partial page also prints `showing 101-200 of 600; next
page: --offset 200` on stderr; JSON prints no such line. An index past the
abuse bounds fails its fetch instead of truncating. A queried search over an
incomplete listing warns once per source on stderr: `catalog for source
'<name>' is incomplete: its listing has not finished, so results and the
total are a lower bound; the next online grim search retries it`. Run the search
again later, not with a narrower query.

A registry declaring a [browse filter](#browse-filters) contributes only the
repositories its patterns admit — to `grim search`, the TUI, and
`grim_search` alike. A filtered source that contributes nothing logs
`registry '<name>': filter admitted 0 of <N> repositories` on stderr and
still exits `0`; in the TUI its root stays visible at a `0/0` rollup.
`--registry` browses **unfiltered**: a forced browse set is exactly what the
flag names. `grim status --check` is never filtered either. If a search
comes back thinner than expected, there are two things to check before
blaming the registry: the entry's `include`/`exclude` (`grim context
--format json` reports the resolved patterns per source), and the relevance
cutoff (`options.search_min_relevance`, default 50) — set it to `0` to rule
it out. In JSON, `truncated: true` says an `--offset`, a `--limit` or an incomplete
listing cut the list.

A package the publisher has marked deprecated is **hidden by default** from
both `grim search` and the TUI — unless it is installed in the active scope
(directly or via a bundle), so a deprecated dependency you already rely on
stays visible. Reveal the rest with `grim search --show-deprecated`, the TUI
`h` key (toggles live), or by defaulting `options.show_deprecated = true`
(`grim config set options.show_deprecated true` — seeds both). A shown
deprecated entry is flagged in `grim search` output (a `deprecated` marker on
the entry, and a `deprecated` field under `--format json`, which the
`grim_search` MCP tool inherits) and the TUI (a yellow `⚠` on the entry, with
the notice in the detail pane), so you can avoid pinning it. The MCP
`grim_search` tool has no deprecated toggle of its own — it follows the
resolved scope's `options.show_deprecated`.

`grim tui` browses your declared registries' catalogs interactively: kind-grouped list,
live install state, multi-select with batch install/update/delete, and a
detail pane per entry. That pane is always live for the selection — there is no
focus to enter, so `esc` quits on the first press. It carries a fixed
three-panel strip in its top border: `tab` / `shift-tab` cycle
`Overview` / `Readme` / `Changelog` on every row, and a panel the repository
did not publish is greyed and reads `not available` rather than disappearing.
grim fetches the entry's
[description companion](publish.md#description-companion) once per repository
per session as soon as the selection holds still, filling the document panels
and adding a `Support:` section to Overview with the repository's issue
tracker, chat, contact, and security links. Those channels are deliberately
absent from `grim search` and from the cached catalog row — they are
repository-level and mutable, so only a live read is trustworthy. Press `t` to
toggle between the flat list and a
grouped collapsible tree view. Browsing through a package index, the flat
list, a search and the detail header name each row by the index placement
rather than its OCI path (the `OCI:` row of the detail Metadata still shows
the reference). The tree's opening mode, opening depth, and
path-splitting characters are configurable via `[options.tui]` in
`grimoire.toml` (`default_view`, `group_by_type`, `tree_separators`,
`expand_levels` — how many tree levels open expanded; the `z` key folds
between that depth and fully-expanded at runtime — and `sort` /
`sort_order`, the order and direction the browse opens in; `--sort`
overrides the order per run, `s`/`S` change both live — and `theme`,
a built-in theme name (`terminal` by default);
`--theme` overrides it per run. Set them with `grim
config set options.tui.<key>`, see [Managing Config](#managing-config)).
Declared local path sources and dev-installs have no registry to root
under — they group under a top-level **Local** tree root, where install/
update/delete route to the local seams (re-pack and re-materialize)
instead of the registry ones.
When `[[registries]]`
are configured, the TUI browses all of them, one collapsible root per
registry; with exactly one it elides that root. A `--registry` flag collapses
the browse to exactly the registries it names (repeatable /
comma-separated). `GRIM_DEFAULT_REGISTRY` does **not**
collapse the browse set — it is only the short-id resolution default and the
single-registry fallback when no `[[registries]]` is declared. When the active
scope has no `grimoire.toml` yet it offers to create one before starting via
popup dialogs (the registry input is pre-filled with the effective default
registry and the accepted value is persisted as a `[[registries]]` entry with
`default = true`; cancelling closes the TUI). Press `?` inside for the full
key map.

Its install, update, and delete actions go through the same seams as
`grim add`/`install`/`uninstall`. Install on a row that `grim lock`'s relock
reaches at the row's repository writes nothing to `grimoire.toml`: it repairs
the row. Update is `grim update <name>` on the binding that holds the row, and
only a version you picked writes a line. It also prunes what that command
prunes.

A catalog row whose guessed name is bound elsewhere is refused, as `grim add`
refuses it. So is a name another artifact brings in from another repository.
Delete refuses the same way before it changes anything.

Three row states are worth knowing before you press anything, because each
one changes what the action keys do:

- **`+ pending`** marks an artifact that is installed but does not yet cover
  every client it should — the same materialization drift `grim status`
  reports as `outputs_pending`. Nothing is broken and nothing is out of
  date: `i` writes the missing outputs and clears the badge. `u` and `d`
  work on a pending row too, making it the one state both action sets share.
  A member no selected client can host, or a hook the install gate refuses,
  is not pending: nothing is left for `i` to write.
- **The Overwrite dialog** is the integrity gate seen from the TUI. `i` and
  `u` both refuse an artifact whose bytes drifted from the hash grim
  recorded — `u` included, since 0.13.0 — and the refusal opens a modal
  offering the forced retry. Answering that modal is what supplies
  `--force`; the key you pressed does not. Only a single-artifact action
  offers it. One answer cannot speak for several artifacts, so a batch
  leaves its refusals in the status line instead. The dialog's first line
  names every artifact the retry changes and the retry forces only those, so
  nothing you were not shown changes.
  A refusal it did not list re-opens the dialog with that artifact added. The
  list only grows, so there is no confirm loop to get stuck in.

  A dialog taller than the screen scrolls with `j`/`k` or `pgdn`/`pgup`.
  Overwrite can be chosen only once its last line has been on screen. A
  terminal 21 columns wide or narrower shows the dialog no text, and so does a
  dialog whose text wraps to more than 65,535 lines. Overwrite cannot be chosen
  there, and the key hint reads `widen terminal` or `enlarge terminal`. A key
  pressed before the dialog opened is dropped. The width count measures U+FF9E
  and U+FF9F as one column each, as drawn.

  An Install's dialog lists only refusals `grim add --force` covers: the
  artifact, or a bundle's members, nested bundles' included, but not a member
  you also declared directly. It never lists a dependency, so a refused
  dependency opens no dialog. The status line names it instead. An Update's
  dialog lists what `grim update --force <name>` covers, its dependencies
  included. It also names each edited artifact the new lock dropped, for the
  retry to remove.
- **A settings row** (experimental) can read `gated`, `not-armed` or
  `stale`. On a single-artifact action a refused settings value opens the
  Overwrite dialog, which names every refused package and up to six refused
  values. With no dialog open, the changes and refusals show in a Settings
  panel whose only button is Close. The panel names `grim install --force`,
  which overwrites what it marks overwrite. The status line reads `refused
  (settings set or changed outside grim)`.
- **A refused settings delete** names `grim uninstall --force settings
  <name>` in that panel, which removes the values. When a bundle or another
  artifact still holds the refused package, or a bundle member's changed MCP
  entry, `grim uninstall` keeps it. A single-artifact delete then checks
  everything first and opens a dialog with nothing removed, listing every
  refusal at once. Its
  Uninstall button repeats the delete and forces only the packages and MCP
  servers it names, and Cancel removes nothing. In a batch, the panel says to
  delete that row on its own.

  That dialog scrolls the same way, and Uninstall can be chosen only once its
  last line has been on screen. On a terminal 21 columns wide or narrower it
  shows no text, and so does a dialog whose text wraps to more than 65,535
  lines. Uninstall cannot be chosen there.
- **`d` removes dependencies** only the deleted artifact needed, exactly as
  `grim uninstall` does. One another artifact still needs is kept.
- **The batch confirmation** guards `i`/`u`/`d` on more than one artifact —
  a marked set, or a group selected in tree view. It opens a prompt naming
  the count and the source before anything runs, then lists the first few
  artifact names. Cancel is preselected and there is no `y` shortcut:
  `→`/`←` or `h`/`l` switch between Cancel and the action button, `enter`
  confirms only on the action button, and `↑`/`↓`, `j`/`k` or `pgup`/`pgdn`
  scroll a prompt taller than the screen. A terminal narrower than the buttons
  offers no action. Any other key cancels and keeps the marks.
- **A bundle row folds in its members' health.** Declaration is the gate — a
  bundle absent from `[bundles]` reads `not installed` whatever its members
  look like — but past it the row shows the *worst* member state, at the
  precedence `integrity-missing > modified > outdated > pending >
  installed`. A member that was never materialized folds in as `pending`,
  not `not installed` (unless no client can host it, or the install gate holds
  it), so no member can drag the row back across the line
  declaration owns, and the bundle stays actionable as a unit.

`grim mcp` runs a local [Model Context Protocol][mcp-spec] server over
STDIO. An AI agent host such as [Claude Code][claude-code] connects to it
and can call these tools:

| Tool | What it returns | Gate |
|------|-----------------|------|
| `grim_search` | Same JSON as `grim search --format json`, over the resolved scope's registries (no registry override), `total` and `truncated` included. Args: `query?`, `kind?` (a list of kinds, as `--kind`), `refresh?`, `limit?` (positive integer, as `--limit`), `offset?` (non-negative integer, as `--offset`), scope | always |
| `grim_status` | Same JSON as `grim status --format json` for the requested scope. Optional `check` forwards to the same live catalog re-check as CLI `--check` (deprecated/replaced_by/update_available/moved_nested_bundles, covering bundle members and dependencies too; the report's `checked` field says whether it ran). Under `--allow-writes` it also records the install records it proves (store only). Args: `check?`, scope | always |
| `grim_fetch` | An artifact's content in the tool result — no install. Canonical bytes, or a `vendor` (claude/opencode/copilot) projection, or one support file via `path` (binary → base64 with `encoding: "base64"`); a `files` listing is always included. `description` fetches the repository's description companion instead (every member inline); `digest_only` resolves `{ref, digest}` with no download and composes with `description`. Content caps at 256 KiB (marked truncation); needs network. Args: `ref`, `vendor?`, `path?`, `description?`, `digest_only?`, scope | always |
| `grim_describe` | Same JSON as `grim describe --format json` — manifest-level metadata (kind, curated annotations, tags, `has_description`) without downloading content. Args: `ref`, scope | always |
| `grim_render` | Writes an artifact's vendor-native files into `dest_dir` (created if absent) — no install state. Honours the scope's `[options.vendors.<name>]` table. Refuses a package with a command-running or unclassified native field (such as an agent `hooks:` key). Args: `ref`, `vendor`, `dest_dir`, scope | `--allow-writes` |

The install scope is chosen **per tool call**: optional `global` /
`config` / `workspace` arguments on each tool (precedence in that order;
all omitted = project walk-up from the server's working directory).
`grim mcp` takes no scope flags — `--global`/`--config` at launch exit 64.
The server is read-only by default; `--allow-writes` (the only flag)
enables `grim_render` and lets `grim_status` write the install records it proves. Leave it off for a browse-only server.
Diagnostics go to stderr; stdout is the JSON-RPC channel. Register it
in a project `.mcp.json`:

```json
{ "mcpServers": { "grimoire": { "command": "grim", "args": ["mcp"] } } }
```

Confirm current flags with `grim mcp --help`.

> **Registry note**: catalog browse (`grim search` / TUI) depends on
> the registry exposing the `_catalog` endpoint. Registries such as GHCR,
> Docker Hub, and the GitLab Container Registry (SaaS) gate this endpoint
> — an empty browse result there is expected, not an error. Explicit-ref
> operations (install, add, release, publish) work on all registries. An
> [`index` source](#index-sources) sidesteps the gap entirely — that is
> why the built-in browse fallback is the public index, not a bare
> registry. See [Registry compatibility][registry-compat] for the full
> table.

## Ratings and Voting {#ratings}

Some indexes publish community ratings — a `stats.json` sidecar served
beside `all.json` (or a stats blob the index root advertises), tallied from
upvotes on the index operator's own forge threads. There is no Grimoire
service holding them; the forge *is* the database. When the browsed index publishes them, `grim search --format
json` carries a `rating` object per row (`{up, url}`, or `null` when
unrated), the TUI detail pane gains a `Rating:` row, and `--sort rating`
orders the browse by upvotes.

Two facts decide whether you see any rating at all, and neither is an
error condition:

- **Ratings ride the HTTP index transport only.** A git-transport index
  and an OCI registry browsed by `_catalog` read unrated, permanently.
- **Absence is never an error.** No sidecar, no entry for a ref, or a
  document from a newer schema all mean *unrated*, logged at `debug`. A
  browse never fails over ratings, and `null` never means `0`.

### Download counts {#downloads}

The same sidecar carries a second, independent signal. When the browsed
index publishes it, `grim search --format json` carries a `downloads`
object per row — `{total, as_of, versions}`, or `null` when the count is
unknown. `total` is the pull count; `as_of` is when the producer read it and
may itself be `null`; `versions` is the per-release breakdown, ordered highest
release first, `[]` when the producer published none.

`total` is **not** the sum of `versions` — a channel tag carries traffic that
names no release — so never derive one from the other.

`null` is the **common** case here, not the exception: no OCI
distribution-spec endpoint exposes a per-artifact download counter, and
neither GHCR nor the GitLab registry publishes one in any API. Read absence
as *unknown* — never as zero pulls. A `total` of `0` is a real measurement
and means something different.

The two signals are independent: an artifact may be rated and uncounted,
counted and unrated, or neither. Neither implies the other.

`--sort <name|updated|rating|downloads>` applies to `grim search` and
`grim tui` alike (`downloads` orders by `total` descending, then date).
Unrated, uncounted and undated artifacts sort into a bucket of their own at
the *end* rather than as zero votes, zero pulls or epoch 0, and every mode is total —
two runs over the same catalog render identically. Given together with a
query, `--sort` **replaces** relevance ranking rather than composing with
it — but it only reorders the rows the relevance cutoff already kept, it
never widens the result set back to what the cutoff dropped; omitted,
ordering is exactly what it was before the flag existed.
Inside the TUI the `s` key cycles the same orders live and `S` flips the
direction; the Catalog title names the active one. Confirm with
`grim search --help`.

`grim rate <ref>` casts a vote. It posts publicly under **your own** forge
account, so an interactive run confirms first and a non-interactive one
must pass `--yes` (it exits 64 rather than hanging or voting unconfirmed).
`--remove` retracts your own upvote — it is not a downvote. It uses its
own narrow credential ladder, deliberately **not** the publishing or
announce token: `--token-stdin`, else `GRIM_RATE_TOKEN`, else a
host-matched CI token, else `gh`/`glab auth token`, else a refusal. There
is no `--token <value>` flag, because argv is world-readable.

Voting against a GitHub Enterprise Server or self-managed GitLab needs no
per-machine setup: the index declares the host in its `stats.json`
(`providers.rating_host`), and grim uses it in place of the built-in
`api.github.com` / `gitlab.com` default. Comparison is exact, with no
suffix matching. `grim rate <ref> --dry-run --format json` reports the
resolved host and a `host_source` of `default` or `index` — without a
credential, a forge request, or a mutation — which is how a client learns
where a vote would go before it authenticates.

Because that host comes from fetched content, the two credentials grim
does **not** look up itself are bound to it: against an index-declared
host, `--token-stdin` and `GRIM_RATE_TOKEN` must be paired with
`--token-host <host>` naming it, or the run exits 80 before the credential
is read. A CI token or a `gh`/`glab` stored credential needs nothing — grim
only ever resolves those for the host it is about to contact.

Piping a credential into that same dry run (`--dry-run --token-stdin`,
which needs no `--yes` because it posts nothing) adds one read-only query
and reports `viewer_up` — whether *this* account has already voted. It is
tri-state: `true`, `false`, or `null` for **not asked, or not knowable**.
Never read `null` as "not voted"; a query that failed observed nothing,
and saying otherwise is the one claim the design refuses to make. Full
surface, every flag, and all seven exit codes: [command reference:
rate][rate] and [Artifact Ratings][ratings-doc].

## Further Reading

- [Concepts: scopes][scopes], [clients][clients], and
  [online-by-default][online] — the semantics behind each section above.
- [Configuration][envvars] — environment variables, `[[registries]]`
  schema, precedence rules, data layout under `GRIM_HOME`.
- [The Package Index][package-index] — index spec, auto-merge rules.
- [Host Your Own Index][hosting] — scaffold, deploy, and gate your own.
- [Artifact Ratings][ratings-doc] — how an index collects them, per forge.
- [Command reference: search][search], [tui][tui], [rate][rate], and
  [mcp][mcp].

[scopes]: https://grimoire.rs/concepts.html#scopes
[clients]: https://grimoire.rs/concepts.html#clients
[clients-matrix]: https://grimoire.rs/clients.html#matrix
[online]: https://grimoire.rs/concepts.html#online-by-default-offline-on-demand
[envvars]: https://grimoire.rs/configuration.html#environment-variables
[registry-compat]: https://grimoire.rs/configuration.html#registry-compatibility
[browse-filters]: https://grimoire.rs/configuration.html#browse-filters
[package-index]: https://grimoire.rs/package-index.html
[package-index-consuming]: https://grimoire.rs/package-index.html#consuming
[hosting]: https://grimoire.rs/hosting-an-index.html
[own-index-tutorial]: https://grimoire.rs/tutorials/own-index.html
[mk-department]: https://grimoire.rs/guides/hosting-a-marketplace.html#department
[gitlab-setup]: https://grimoire.rs/self-hosted-gitlab.html
[index-repo]: https://github.com/grimoire-rs/index
[config-cmd]: https://grimoire.rs/commands.html#config
[search]: https://grimoire.rs/commands.html#search
[rate]: https://grimoire.rs/commands.html#rate
[ratings-doc]: https://grimoire.rs/ratings.html
[tui]: https://grimoire.rs/commands.html#tui
[tui-errors]: https://grimoire.rs/commands.html#tui-errors
[mcp]: https://grimoire.rs/commands.html#mcp
[mcp-spec]: https://modelcontextprotocol.io/specification/latest
[claude-code]: https://docs.anthropic.com/en/docs/claude-code
