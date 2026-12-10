# Publishing Workflow

You loaded this file because you are turning a local skill, rule, agent,
MCP server, hook, settings document, mod, or bundle into a published OCI
artifact — the build → dry-run → release loop, version tagging, and
registry authentication.
(Hook-specific authoring rules live in the `grim-authoring` skill's
`references/hook-spec.md`; everything on this page applies to a hook
unchanged. The experimental settings document is specified on the
[Settings][settings-ref] page.)

Contents: [Build, Then Release](#build-then-release) ·
[Cascade Tags](#cascade-tags) · [Immutability](#immutability) ·
[Scripted Publishing](#scripted-publishing) ·
[Announcing to the Index](#announce) · [Bundles](#bundles) ·
[Catalog Metadata](#catalog-metadata) ·
[Description Companion](#description-companion) ·
[Exporting Without a Registry](#export) · [Authentication](#authentication)

Flags shown here track the release this package ships beside; confirm with
`grim <cmd> --help` before relying on one.

## Build, Then Release

The publishing loop has three steps, each catching mistakes earlier than
the next:

```sh
grim build ./code-review                                        # validate + pack, no push
grim release ./code-review ghcr.io/acme/code-review:1.2.3 --dry-run  # print the push plan
grim release ./code-review ghcr.io/acme/code-review:1.2.3       # validate, pack, push
```

`grim build <path>` detects the kind from the path — a directory packs
as a **skill**, a directory carrying a `hook.toml` as a **hook** (that arm
is checked first), a `.md` file as a **rule**, a `.toml` file as a
**bundle**. An **agent** always needs `--kind agent`: its `.md` shape is
indistinguishable from a rule and grim never guesses from content. This
is the most common publishing mistake — see
[troubleshooting.md](troubleshooting.md). A **settings** document
(`settings/<name>.toml`) always needs `--kind settings` too; without it the
`.toml` is read as a bundle and the build exits 78.

`--dry-run` prints every tag the release would move and the digest each
would point at, and never writes to the registry. A cascading dry run reads
the floats it would move; when it cannot, it warns once and plans every float
moving. Make it a habit before any version release.

A skill or hook directory can drop a `.grimignore` at
its root (gitignore syntax) to keep runtime junk — `__pycache__/`,
`.venv/`, `.DS_Store` — out of the pack; a built-in default list already
covers the common cases, so `.grimignore` is only for exceptions. See
[Artifact Reference § .grimignore][grimignore] for the full default list
and semantics. A rule or agent directory reads no `.grimignore`; one there is
a stray file.

**A skill root may not hold a `.claude-plugin` entry** (grim 0.17.0 and later).
`build`, `release`, `publish` (nothing pushed) and every install path exit 65
with reason `skill-plugin-manifest`; an entry `.grimignore` excludes is not
refused. Fix: ship client-loaded code as a `mod`, the plugin through a
marketplace, or list the entry in `.grimignore`. See
`https://grimoire.rs/upgrading.html#skill-plugin-manifest`.

**A rule or agent is its `.md` alone** (grim 0.16.0 and later). The directory
beside it (`rules/<name>/`, `agents/<name>/`) may hold only `README.md`,
`logo.png` and `logo.svg`, none of them packed; any other file makes `grim
build`, `release` and `publish` exit 65. A rule declared by local path is
refused the same way by `grim lock`, `update`, `add <path>` and `install
<path>`. The rule message starts `a rule can no longer ship a support
directory`, lists up to five files and links
`https://grimoire.rs/upgrading.html#rule-support-dir`; the agent message starts
`an agent's directory may hold only README.md, logo.png and logo.svg` and links
`#agent-companions`. Fix: move the depth files into a skill, require it from the
rule's frontmatter (`grim.requires.skills.<name>`), and name it in the rule
body. Keep the support skill model-invocable (see the `ai-config-authoring`
skill's `skill-design.md`).

### Native keys at build {#native-keys-build}

`grim build` prints one stderr line per native field
(`native field claude 'hooks' (command-running) in agent 'x'`) and lists them in the
report's `native_fields` array (`client`, `kind`, `key`, `field`, `class`).
`release` and `publish` do the same, and `publish` checks every entry before its
first push. A `command-running` or `unknown` field tells you consumers will need
`[options.experimental] native_keys` and workspace consent. A package with a native
key carries the `native-keys` feature token, so a grim that predates the feature refuses it
with "update grim". A top-level key on a Claude Code or Qoder agent that runs
commands draws a build warning but no token and no `native_fields` entry.

## Cascade Tags

Releasing a full semver version moves the floating tags consumers track.
`grim release … :1.2.3` pushes `1.2.3` **and** moves `1.2`, `1`, and
`latest` to the same digest — that is what lets a consumer who declared
`:1` pick up `1.2.3` with a plain `grim update`.

A non-version tag (`canary`, `edge`) publishes only that exact tag, no
cascade. A reference with no tag at all is an error. Two flags make the
cascade explicit: `--cascade` asserts it and rejects a non-semver tag with
exit 65 (a typo guard); `--no-cascade` publishes only the exact tag even for
a full semver.

A cascade never moves a floating tag off a higher release. Before any tag moves,
grim reads each float's manifest version: a float already on a higher version
inside its own span stays, with one stderr line, so a `2.3.7` backport after
`2.9.0` moves `2.3` and keeps `2` and `latest`. The JSON report lists them in
`floats_kept`. After the tags move, grim re-lists the repository and moves any
float a concurrent lower release left below a higher exact release onward to
that release, listed in `floats_repaired`. Run releases one at a time — a CI
concurrency group per repository — with the repair as the safety net, not
the plan: tags have no compare-and-set, two repairs can cross, and a failed
repair only warns. Floats published earlier, or moved
by other tools, are repaired the same way by the next cascading release in
their span, including one held back on purpose: the repair cannot tell a
deliberate hold from a lost race, so publish with `--no-cascade`, or remove
the higher exact tag, to keep a float back. A float stays only while the exact tag of its version still names its
manifest. A float whose current version is a prerelease always moves, whatever
the precedence, because a cascade never leaves one there. A
cascading `--dry-run` reads the registry too and, when it cannot or offline,
warns once and plans every float moving, exit unchanged. A real release that
cannot read a float fails before any tag moves. A repair failure warns and
leaves the float as it is.

## Immutability

An exact-version tag is immutable by default: if `1.2.3` already exists
and points at different content, the release refuses (exit 65) rather than
rewrite history. The guard compares content, not bytes, so for a skill, rule,
agent or hook equal content under a new manifest digest (a flipped
`--compression`) is adopted, not refused; see [Compression](#compression).
Pass `--force` only when you deliberately mean to move it, and note that
`--force` never adopts. Floating tags (`1.2`, `1`, `latest`) move on a cascade unless that would
lower them; see [Cascade Tags](#cascade-tags).

## Compression

`--compression gzip` on `grim release` or `grim publish` (or a top-level
`compression` key in `publish.toml`; the flag wins) publishes a skill, rule,
agent or hook as a gzip layer; a bare `--compression` means `gzip`. Bundles
and MCP servers ignore it. Default is
`none`, byte-identical to earlier releases. Consumers need grim 0.15.0 or
later; an older grim cannot read a gzip layer and fails with exit 65 on
`grim fetch` (verified on 0.14.3; see [upgrading][compression-upgrade]).
The opt-in prints one stderr reminder line. Compress **new versions only**:
re-releasing an existing skill, rule, agent or hook version with the other
setting adopts the published manifest when content is equal (bundle and MCP
releases still refuse), and `--force` converts it with a new digest that
breaks locks pinning the old one. A `--dry-run` preview digest equals a real
push's digest, except when a real run adopts the existing manifest; the same holds for a pinned
entry whose members the same run publishes. A gzip layer grim's own reader would refuse
(tar over 64 MiB and over 100x its gzip size) is refused at release with exit
65; use `--compression none`. The `release` and `publish` JSON reports carry
an always-present `compression` (`none`/`gzip`, `null` for bundle and mcp).
**Registry support:** a probe on 2026-10-21 showed GHCR and the GitLab
Container Registry accept the custom layer type and keep its annotation byte
for byte. Artifactory has **not** been probed, so do not publish compressed
layers there until the docs say otherwise ([registry
compatibility][registry-compat]). Reading a gzip layer needs no registry
support. The safe rollout is skip-existing: compress from the next version and
never `--force` an existing one. Confirm flags with
`grim release --help`; see [Compressing layers][compression].

## Scripted Publishing

For multi-package repositories, `grim publish` supersedes the manual
release loop below. It reads a `publish.toml` manifest, validates every
entry before touching the registry, and releases each package in a fixed
kind order — see [Manifest-Driven Batch Publishing](#manifest-driven-batch-publishing).
The manual loop remains useful for edge cases: per-package divergent flags,
or environments where `grim publish` is not available.

Publishing several packages from one repository? Keep their versions in
a reviewed manifest file (versions change only via commits, so the repo
records exactly what was published), then blanket-rerun the release for
every package with `--skip-existing` (conflicts with `--force`):

```sh
grim release ./skills/code-review reg.example.com/skills/code-review:1.3.0 --skip-existing
```

An already-published version is a success no-op — nothing pushes, no
tags move — so only the packages whose version you bumped go out. The
maintenance loop becomes: change content, bump that package's version,
rerun the whole publish. Two rules keep it sound: bump on every content
change (an unbumped change is silently never published), and release
bundle members before the bundle that references them.

## Manifest-Driven Batch Publishing

`grim publish` is the built-in command for multi-package repositories. It
reads a `publish.toml` manifest that declares every package with a `registry`
and per-entry `version`, validates the whole set before any push, then
releases each entry in a fixed kind order: skills first, then rules, then
agents, then MCP servers, then hooks, then settings (experimental), then
mods (experimental), then bundles — alphabetical within
each kind. Bundle members always land before the bundles that reference
them: the kind sequence is fixed so that a bundle's `mcp` and `hooks`
members are pushed before the bundle that references them.

The manifest format uses per-entry sub-tables keyed by name. A minimal
example:

```toml
registry = "ghcr.io"
version = "0.10.0"   # optional catalog-wide version

[skills.code-review]
version = "1.2.0"    # explicit per-entry version wins

[rules.style]         # no version → inherits 0.10.0 (or `version = "${version}"`)

[hooks.shell-guard]   # conventional source path: hooks/shell-guard/ (a directory)

[bundles.dev-stack]
version = "0.3.0"
pin = true          # freeze floating bundle members, or an artifact's requires, to digests

[skills.dev-stack-core]
announce = false    # publish, but write no index pointer under --announce
```

Each kind's table maps to a conventional source path under the manifest
directory: `skills/<name>/`, `rules/<name>.md`, `agents/<name>.md`,
`mcp/<name>.toml`, `hooks/<name>/`, `settings/<name>.toml`,
`mods/<name>/` (a directory), `bundles/<name>.toml`. Override any entry's source with its own `path`. The
`[hooks]`, `[settings]` and `[mods]` tables are **additive** — a `publish.toml`
written before them parses unchanged.

Key behaviors — confirmed invariants, not subject to minor-release drift:

- **Skip-existing by default.** An already-published exact version is a
  success no-op. Only bumped versions push. Use `--force` to move an
  existing exact-version tag instead (the two modes are mutually exclusive).
- **Fail-fast.** The first failing entry stops the batch. The report shows
  all completed entries plus the failed one. Re-run with `--only <name>` to
  resume from a specific entry.
- **`pin = true` applies to every kind.** It freezes a bundle's members or
  another artifact's declared dependencies, and does nothing for an entry
  with neither. A member that is another entry of the same manifest is
  pinned to the digest this run pushes for the tag it names (bare means
  `latest`), also under `--dry-run`. A tag the run does not write and the
  registry lacks (`latest` under `--no-cascade`, a channel version) exits 79.
  A manifest with a pinned entry is planned in full before anything is
  pushed, so a refusal leaves the registry untouched.
- **Dependency order.** An entry follows the same-manifest entries it
  requires, then the kind order, matching on kind and repository (the tag
  plays no part). A requires cycle exits 65 before any push.
- **Catalog-wide version.** `--version` is the single version source for a
  run. An optional top-level `version` covers every entry that omits its
  own or sets the literal `${version}`; explicit per-entry versions
  always win. A **semver** `--version` overrides the top-level value and
  every entry cascades; a **non-semver** `--version` is a movable channel
  tag applied to every entry uniformly, with no cascade. Every version
  input first has the manifest's `version_prefix` (default `v`) stripped,
  so `--version v1.2.3` publishes `1.2.3`; pushed tags stay plain
  `X.Y.Z`. A prerelease or build-metadata value (`1.2.3-rc.1`), a reserved
  cascade-float shape (`latest`, a bare major, or `major.minor`), or a
  value that is not a legal OCI tag all exit 65 at validation, before any
  push. An entry with no version anywhere also exits 65.
- **Namespace overrides.** By default an entry publishes to
  `{registry}/{kind-subdir}/{name}`. A manifest-level `repository_prefix`
  replaces the `{kind-subdir}` segment (`{prefix}/{name}`); a per-entry
  `repository` is used verbatim (name not appended) and wins over the prefix.
  Needed for registries that require a group/project path, e.g. GitLab.
  Full schema and charset rules: [Batch publishing with a manifest][batch-publish].
- **CLI-enforced prefix.** A `--registry` value carrying a path after the
  host (`--registry registry.example/group/project`) splits at the first
  `/`: the host overrides the manifest `registry`, and the rest is an
  enforced namespace prepended to every entry's resolved repository —
  including a verbatim per-entry `repository`. The manifest `registry`
  field itself stays a plain host (a path inside it exits 65). Lets a CI
  pipeline force a publish run under a namespace without editing the
  manifest.
- **Push vs pull registries.** An optional manifest `push_registry`
  (or `--push-registry <host[/prefix]>`, which wins) pushes every entry
  to a different endpoint — a staging registry, an internal push URL
  mirrored to the public name — while the manifest `registry` stays the
  canonical PULL name baked into every reference, annotation (source
  fallback), pinned bundle member id, announce pointer, and report `ref`.
  The JSON report's always-present `pushed_to` field carries the
  push-side reference (`null` when the split is inactive). A malformed
  value exits 65 before any push. `grim release` takes the same
  `--push-registry` flag.

### Repository Layout: Prefer Flat {#flat-layout}

The default layout puts a kind segment in the path — `registry/skills/x`,
`registry/bundles/y`. That segment is a **namespace partition, not a type
tag**: grim reads an artifact's kind from the `com.grimoire.kind`
annotation on its manifest, never from the path. It buys exactly one
thing — room for a skill and a bundle to share a name.

With names unique across kinds it buys nothing and still costs:

- every reference your users type carries it, and a short reference cannot
  shrink below `skills/x`;
- browsed straight from the registry, the TUI tree nests every artifact
  under a `skills` / `bundles` node. That node restates what the row's
  kind already says. With `options.tui.group_by_type` on, it doubles into
  a `skill` group holding a `skills` group. (Browsed through a package
  index, the tree groups by the index namespace instead.)

Publish flat by naming your namespace as the prefix:

```toml
registry = "ghcr.io"
repository_prefix = "acme"

[skills.code-review]     # → ghcr.io/acme/code-review
[bundles.essentials]     # → ghcr.io/acme/essentials
```

Bundles work unchanged; a flat bundle names its members with the
same-directory form `./code-review:0` instead of `../skills/code-review:0`.

**Decide before the first publish.** A repository path is a public
reference the moment a consumer pins it in a `grimoire.lock`, so moving it
later means publishing under new names and keeping the old ones alive for
everyone already on them.

Common flags — confirm current spelling with `grim publish --help`:

```sh
grim publish --dry-run           # plan without writing (reads the floats)
grim publish --only code-review  # publish one entry
grim publish --version canary    # channel tag on every entry, no cascade
grim publish --version 1.4.0 --no-cascade  # single exact tag, no floats moved
grim publish --manifest staging/publish.toml  # alternate manifest
grim publish --announce          # publish, then announce to the index
```

See [Batch publishing with a manifest][batch-publish] for the full schema,
source layout conventions, and disambiguation from bundle TOML files.

## Announcing to the Index {#announce}

Most registries (GHCR included) cannot answer "what packages exist?" —
`grim search` / the TUI / MCP browse a [package index][package-index]
instead. `--announce` is how a publish makes itself discoverable there.

```sh
grim publish --announce                                    # default index repo
grim publish --announce --announce-repo https://github.com/acme/index  # override
```

`--announce` only runs after every planned entry in the batch is fully
published (freshly pushed or already present via skip-existing) and never
under `--dry-run` (prints `announce: skipped (dry run)` instead). It
writes one `index/<host>/<namespace>/<package>/metadata.json` pointer per
published entry into a clone of the index repository, on a deterministic
topic branch, then opens the pull/merge request via the forge REST API
(GitHub or GitLab — enterprise instances included, no `gh`/`glab` CLI).
A GitLab host without an API token gets the MR via git push options; a
plain git host gets the pushed branch and its URL printed.

The pointer path carries no kind, so a name is claimed by one kind per
namespace. A manifest whose entries share a name — a skill and a bundle
both called `hex` — is refused before any push (exit 65), on a dry run
too; drop `--announce` and the same two entries publish fine, to distinct
OCI repositories — or mark all but one of them `announce = false`.

A per-entry `announce = false` publishes the artifact but writes no
pointer for it: the shape for a bundle member meant to be installed through
its bundle, not found on its own. It only withholds a pointer — one an
earlier run announced stays until a PR removes it. When every entry opts
out, the announce is skipped (`announce: skipped (every entry opted out)`,
JSON `announce: null`).

With an API-capable credential, `--announce` auto-forks: when you lack
push access to the configured index, grim forks it for you and opens the
cross-repo pull/merge request against the upstream automatically.
`[announce] fork` picks the policy — `"auto"` is that default, `"never"`
opts back out to the manual-fork workflow, and `"always"` forks even when
you *can* push, so every announce lands as a reviewable PR. The legacy
booleans still work (`true` = auto, `false` = never). Confirm the current
behavior with `grim publish --help`.

Configure the target and ownership in an optional `[announce]` table in
`publish.toml`:

```toml
[announce]
repository = "https://github.com/grimoire-rs/index"  # default
forge = "github"                 # github | gitlab | plain; default: auto
host = "github.com"              # index/<host>/ segment; default: derived from repository
api_url = "https://api.github.com"  # default: CI env / forge convention
namespace = "your-login"         # full group path on GitLab
owner_id = 12345678              # default: forge API lookup
```

`--announce-repo` overrides `[announce] repository` for one invocation.
In CI, forge / API URL / token / namespace auto-detect from the standard
environment (`GITHUB_*`, `CI_*`/`GITLAB_TOKEN`) — but **only when the CI
server host equals the index host**; a cross-forge announce wires its
token through `GRIM_ANNOUNCE_TOKEN` (which always wins) and sets `forge`
explicitly. `owner_id` is resolved via the forge API (GitHub always,
GitLab with a token) — set it explicitly for hermetic runs, plain git
hosts, or token-less GitLab. On a host-matched GitLab runner the git
*push* additionally falls back to `gitlab-ci-token:$CI_JOB_TOKEN` when no
other git credential answers (transport only — the job token is never
used for the MR API), so a same-instance announce can run with zero
secrets once the index project's job-token permissions allow the push.
Announce also tolerates GitLab's `HOME`-less step environments.

**Announce failure after a successful publish exits 69** (`Unavailable`)
— the publish report stands; only the index write/PR failed. Announce
*misconfiguration* (missing `host`/`namespace`/`owner_id`) exits 64.

The outcome is machine-readable: `grim publish --format json` emits a
wrapper object `{"items": [...], "announce": ...}` where `announce`
carries `{outcome, branch, url, fork}` — `outcome` is `pull-request`,
`branch-pushed`, or `up-to-date`; `branch` (the deterministic topic
branch) is always present, so CI reads it from stdout instead of grepping
stderr; `fork` is `{repo, created}` when the branch landed on a fork grim
created or reused, else `null`. `announce` is `null` when the step did
not complete (no `--announce`, dry run, a fail-fast stop, or failure).

The default index auto-merges an announcement PR when: only your own
namespace's `metadata.json` paths changed, you own that namespace (login
match or public membership in the org), `owner.id` matches your account
(live API check, spoof-proof against login recycling), every changed file
passes the schema, and the `ref` is reachable (the registry lists at
least one tag anonymously — publish before you announce). Anything else
falls to manual maintainer review. Full spec: [The Package Index][package-index].

## Editor schema support {#editor-schema}

`grim schema --kind config|publish|lock|mcp|hook|settings|mod` prints a JSON
Schema for `grimoire.toml`, `publish.toml`, `grimoire.lock`, the MCP server
descriptor (`mcp/<name>.toml`), the hook manifest (`hook.toml`), or a
settings document (`settings/<name>.toml`), or the mod descriptor (`mod.toml`) —
generated from grim's own parser, so it
accepts exactly what grim accepts. The same schemas are published to the docs site; adding a
`#:schema` directive on the first line of a TOML file gives a supporting editor
(Taplo, Even Better TOML) autocomplete and typo-flagging. Confirm the flags
with `grim schema --help`; see the [Editor schema support][editor-schema] docs
for the hosted URLs.

## Bundles

A bundle is a small `.toml` whose `[skills]` / `[rules]` / `[agents]` / `[mcp]` /
`[hooks]` / `[settings]` / `[mods]` / `[bundles]` tables list members by reference — the
same shape as a `grimoire.toml`. A hook or settings member is declared by the
bundle, never armed or applied by it; consent is recorded per member. Build
and release it like any artifact:

```sh
grim build ./python-stack.toml
grim release ./python-stack.toml ghcr.io/acme/python-stack:1.0.0 --pin
```

**Publish members before the bundle.** A bundle holds references to
already-published artifacts; consumers resolve those members at lock
time, so a member that is not on the registry yet breaks every consumer.

By default member tags stay floating and each consumer's first `grim lock`
resolves them. After that the consumer's lock keeps those pins until a bare
`grim update` or `grim update <member>` moves them. `--pin` instead freezes every floating member to
a digest at release time, making the bundle reproducible on its own —
the stronger guarantee for air-gapped or tunneled networks. Re-run the
pinned release to roll members forward. `--pin` also freezes the declared
dependencies of any other kind. A version-shaped tag there (`./shared:2.1`) is
read as a claim, as `grim lock` reads it, and freezes the newest release the
claim allows (exit 79 if none); other tags and bundle members freeze the manifest
the tag names.

An artifact that declares dependencies needs grim 0.16.0 or later to
build, release and install: an older grim leaves the declarations out
when packing. Put the first dependent version under a new major tag
rather than an existing floating one.

## Catalog Metadata

Four optional fields make an artifact findable in `grim search` and the
TUI: `summary`, `keywords`, `description`, `repository`. A fifth field,
`deprecated`, retires a package *without* unpublishing it —
a non-empty notice keeps it resolving and installing while grim flags it
in `grim search`, the TUI, and on `grim add`; an empty or whitespace
value means not deprecated. A sixth, `replaced-by`, names the successor
artifact (authored independently of `deprecated`) — surfaced as
`replaced_by` in `grim search` / `grim describe --format json`; the value
must parse as a reference or the release fails with exit 65. Four more
describe provenance and docs: `authors`, `vendor`, `homepage`, and
`documentation`, each **derived when omitted** (vendor from the release
repository's namespace, homepage from `repository`, documentation from
`<repository>#readme`; authors only under `--git`).

You author them all in the source file itself, so a release always
publishes what the file says. Two invariants hold for every kind:

- `keywords` is a single comma-separated **string** (`rust,lint`), never
  a YAML/TOML list — an OCI annotation value is a string.
- `repository` must be an `https://` URL; anything else fails the
  release with exit 65.

*Where* the fields live differs by kind (skill/agent: the frontmatter
`metadata` map; rule: top-level frontmatter; bundle and mcp: top-level
TOML; hook: **nowhere** — `hook.toml` is strict, so fold the blurb into its
`description`) — see [the per-kind examples][metadata].

Not editing every artifact: each field has a matching flag on `build`,
`release`, and `publish` (`--license`, `--repository`, `--authors`,
`--vendor`, `--url`, `--documentation`), and `publish.toml` takes a
top-level `[metadata]` table plus per-entry overrides. Both are gap-fillers
— precedence is **artifact frontmatter > flag > per-entry `[metadata]` >
top-level `[metadata]` > derived**, merged field by field.

### What to Set by Default {#metadata-defaults}

Grim derives what it can, but a derivation is a guess, and an unset key is
a missing row in `grim describe` and a blank line in the TUI detail pane.
Treat these as required on every package, not optional:

| Field | Why it is not optional in practice |
|---|---|
| `summary` | The single line `grim search` and the TUI show *instead of* the description |
| `keywords` | Matches fuzzy at the same weight as the summary, above the description. An exact or whole-word keyword survives the relevance cutoff beside an exact name match. A partial one does not, such as the query `grim` against the keyword `grimoire` |
| `repository` | Also the source `homepage` and `documentation` derive from — author one key, get three annotations |
| `license` | Never derived. A manifest with no license is one a company's review cannot clear |
| `authors` | **Never derived.** The only automatic source is the commit author under `--git` — which publishes a person's name. A team alias here is what prevents that |
| `vendor` | Derived from the release namespace; author it when that namespace is not your organization's name |

Set them once per catalog in `publish.toml`'s `[metadata]` table rather
than repeating them in every artifact — the table fills only what an
artifact leaves unset, so a package that states its own license still wins.

Two repository-level companions complete the picture, and neither is
artifact metadata: `[description]` (README/CHANGELOG/logo) and the
manifest-level `[support]` table (issues/chat/contact/security). Together with the
table above they are exactly what fills the TUI detail pane's `Overview`,
`Readme`, and `Changelog` panels — see [Description
Companion](#description-companion).

`compatibility` (skills only) and the retirement pair `deprecated` /
`replaced-by` stay opt-in: publish them when they are true, never as
boilerplate.

**A hook has none of them.** `hook.toml` accepts only `schema`, `name`,
`description`, and `[[hooks]]`, and it is strict — so `summary`,
`keywords`, `repository`, `deprecated`, and `replaced-by` each fail the
build with exit 65 rather than being silently dropped. `description` is a
hook's only catalog-facing field; write it to carry the whole blurb. A
repository-level README/logo still works via the description companion
below. A **settings** document carries the catalog keys as top-level TOML
keys, above its harness tables, and requires `description`.

## Description Companion {#description-companion}

The in-tree README convention ([artifacts.md][artifacts-readme]) only
reaches tar-backed kinds — mcp and bundle publish a single JSON layer with
no file tree. For a README/logo/CHANGELOG that reads back uniformly
across **every** kind, `grim publish` can push a repository-level
**description companion**: a small doc bundle stored at an internal tag in
the same repository, read back via `grim fetch <ref> --description` (see
[consume.md](consume.md#inspecting)) — the tag itself is never something
you type.

Author it in `publish.toml` with a top-level `[description]` table (paths
relative to the manifest):

```toml
[description]
readme    = "README.md"
logo      = "assets/logo.png"
changelog = "CHANGELOG.md"
include   = ["docs/img/*.png"]   # extra README-referenced assets
```

- **Fan-out.** The top-level `[description]` publishes to **every**
  entry's repository. Override one entry with its own
  `[<kind>.<name>.description]` table (same schema), or opt it out with
  `description = false`. A manifest-wide `publish = false` inside the
  top-level table disables the shared companion, but an entry with its own
  table still publishes one.
- **Convention fallback.** With no `[description]` table at all, grim
  probes the manifest directory for `README.md`, `CHANGELOG.md`, and
  `assets/logo.svg|png` / `logo.svg|png`; any hit publishes a companion
  automatically (opt out per entry with `description = false`). All
  members are optional — an explicit table that resolves to zero files is
  a data error (exit 65), but a conventional-probe miss is silent.
- **Package README and logo.** By default each entry's own README and logo
  replace the companion's. First hit wins, and README and logo fall back
  independently to the top-level companion (`<path>` is the entry's source,
  explicit `path` included):

  | Kind | README | Logo |
  |---|---|---|
  | skill, hook (directory `P`, named `S`) | `P/README.md`, then `S.README.md` beside `P` | `P/logo.svg`, `P/logo.png`, then `S.svg`, `S.png` beside `P` |
  | rule, agent (`D/S.md`) | `D/S/README.md`, then `D/S.README.md` | `D/S/logo.svg`, `D/S/logo.png`, then `D/S.svg`, `D/S.png` |
  | mcp, bundle, settings (`D/S.toml`) | `D/S.README.md` | `D/S.svg`, `D/S.png` |

  A file inside a skill or hook directory ships with the package; a sibling
  beside it does not. Changelog and included files still come from the
  top-level companion. `[description] entry_readme = false` turns the README
  lookup off (boolean only; the logo lookup has no toggle). A file that
  escapes the manifest directory or is not a regular file is skipped with a
  warning. A repository with package READMEs publishes a
  different companion on its next run, even at an unchanged version.
- **Precedence.** Per-entry table, then top-level table, then the
  conventional files; the package README takes the README slot of the last
  two. A table replaces wholesale and turns the root probe off for the slots
  it omits: a top-level table with files but no `readme`, next to a root
  `README.md`, warns that the README is not published. An entry's `path`
  never changes which top-level companion it gets.
- Companion pushes ride the same `grim publish` batch, after the entry's
  own artifact push, and are idempotent — unchanged content republishes
  to the same digest. `--dry-run` previews the planned companion pushes
  alongside the artifact plan, and the `--format json` report carries a
  `descriptions` section (`{"items": [...], "descriptions": {...}, ...}`)
  beside the usual per-entry `items`.
- There is no separate publish command for it — re-running `grim publish`
  after a docs-only edit re-points the companion; the artifacts themselves
  skip-existing as usual.
- **Support channels.** A manifest-level `[support]` table — sibling of
  `[metadata]`, not part of `[description]` — publishes
  `issues` / `chat` / `contact` / `security` as `com.grimoire.support.*`
  annotations on the companion manifest, read back as `grim describe`'s
  `support` object. They ride the *companion* rather than a version's
  manifest precisely because the companion tag is mutable: change a link,
  re-run `grim publish`, and every already-published version reports the new
  one — no re-release. It fans out to **every** companion the run pushes, so a
  per-entry `[description]` table (which replaces the file set wholesale) never
  disturbs it; there is no per-entry override and no `grim release` flag.
  `grim describe` is the **only** read surface for them:
  `grim search` and the TUI read a disk-cached catalog, and a cached contact
  link is one that may already have moved.
- The companion's tag namespace is machine-owned: `grim release` /
  `grim publish` reject a user-supplied tag colliding with the reserved
  `__grimoire` namespace as a usage error (exit 64), before any network
  work. Companion paths that escape the manifest directory (`..`, absolute,
  or a symlink pointing outside) are a data error (exit 65).

Confirm the current schema with `grim schema --kind publish` and flags
with `grim publish --help`.

## Build Provenance

`build`, `release`, and `publish` stamp the publishing commit (revision and
commit date) onto the manifest as standard OCI annotations **by default**,
surfaced in the TUI detail pane, `grim describe`, and `grim search --format
json`. Re-release stays idempotent because neither value comes from the clock:
`created` is the commit's own date, or a `SOURCE_DATE_EPOCH` instant outside a
repository. Re-releasing the same version from a *different* commit does
change the digest and needs `--force`.

Two flags bound that default:

- `--git` *requires* provenance — a non-git path or a missing `git` fails
  (exit 65) — and additionally publishes the `origin` remote as the source
  annotation and the commit author's **name** (never their email). Those name
  the forge host and a person rather than the artifact, so they stay opt-in.
- `--no-git` suppresses every derived annotation, for publishing where the
  manifest must disclose nothing about the build.

A repo with no `origin` (or no HTTPS-resolvable remote) still succeeds under
`--git` — revision and date are stamped and the source is just omitted.
Confirm the flags with `grim release --help` and see the
[publishing guide][publishing].

## Authentication

grim reads and writes the same Docker-compatible credential store your
container tooling uses, so a prior `docker login` is already enough.
To log in with grim itself:

```sh
grim login ghcr.io -u alice                              # interactive prompt
echo "$GITHUB_TOKEN" | grim login ghcr.io -u alice --password-stdin
grim logout ghcr.io                                      # idempotent, exits 0
```

There is intentionally **no** `--password <value>` flag — a secret on
the command line leaks through the process list and shell history.

Credentials land in `$DOCKER_CONFIG/config.json` (default
`~/.docker/config.json`): a configured credential helper if present,
else grim *refuses* a plaintext write unless you opt in with
`--allow-insecure-store` (base64, not encryption; file mode `0600`).
By default the credential is verified against the registry before it is
stored — a wrong password fails at login time with exit 80 and nothing
persisted, an unreachable registry with exit 69. Verification proves the
registry accepts the credential, not that it grants push access to any
given repository. It can be skipped to store optimistically, and offline
mode skips it with a warning; confirm the flags with `grim login --help`.

The CI recipe — headless runner, no keychain, per-job isolation:

```sh
export DOCKER_CONFIG="$RUNNER_TEMP/docker"
echo "$REGISTRY_TOKEN" | grim login "$REGISTRY" -u "$REGISTRY_USER" \
  --password-stdin --allow-insecure-store
grim release ./code-review "$REGISTRY/acme/code-review:1.2.3"
grim logout "$REGISTRY"
```

With no positional registry, `login`/`logout` resolve `--registry`, then
`GRIM_DEFAULT_REGISTRY` — confirm with `grim login --help`.

## Exporting Without a Registry {#export}

Everything above pushes to an OCI registry, which is the right target
when the consumer runs grim. `grim export plugin` covers the case where
they do not: it packages already-published artifacts as a plugin — a
directory or `--zip` archive a teammate installs directly, no registry
credential or grim binary needed on their end. A positional ref may also be
a local path (`./skills/code-review`), packed as `grim add` packs one, so an
unpublished skill, rule or agent exports too; the plugin is then named after
the packed artifact unless `--name` is given.

```sh
grim export plugin ghcr.io/acme/skills/code-review:1 --client claude --zip -o dist
```

**What an export emits** depends on the client, which falls in one of two
families. The **Claude** family (`claude`, `qoder`, `droid`, `junie`,
`openclaw`) writes `.claude-plugin/plugin.json` (Qoder:
`.qoder-plugin/plugin.json`). The [**Agent Plugins**][agent-plugins] family (`copilot`, `codex`,
`cursor`, `agents`) writes `plugin.json`, and Cursor also writes
`.cursor-plugin/plugin.json` with `${CURSOR_PLUGIN_ROOT}` for MCP paths. A
client outside both families, or a `--client` naming one with no plugin format,
exits 78. From 0.15.0 `--client qoder` succeeds (it exited 78 before), and a
`qoder` entry in `[options].clients` is no longer skipped when `--client` is
omitted.

Admission is a design-level invariant, not a flag. Skills and MCP servers
travel everywhere. **Agents travel only in the Claude family** (and `openclaw`
drops agents and MCP as `client-declined`). **Rules and settings packages
never travel** (`no-format-surface`). **A hook member is always declined**: an exported
plugin runs without grim and a hook needs grim's own runtime. Declining is one
warning per member per plugin, a line in the plugin README and an `omitted[]`
JSON row — exit 0, never an error. If **every** member is omitted for a client,
the export exits 65 (a hook-only plugin included). The per-client table and
reasons: [what each client admits][export-admission].

The plugin `version` is `<base>+<12 hex>`, where the hash covers the **rendered
tree** (every file's path, exec bit and content). Editing the description or
logo, or a grim release that renders a skill differently, moves it, and it can
differ between clients for the same plugin. Compare for equality, never order;
bump `--version` or the declared `version` to change the base. Only the
grammar is frozen, not the hash inputs. Through 0.14 the suffix hashed member
digests, so every plugin gets one new suffix on first re-export from 0.15.0
([upgrading][plugin-version-move]).

Output is `<DIR>/<plugin>.<client>` or `.zip`, and an existing output is
refused with 65 unless `--force`. A `--plugin`/`--marketplace` declared export
reconciles a `marketplace.toml`, keeping the pins of unchanged includes, and
writes a `marketplace.lock` beside it
— a separate file from `grimoire.lock`, never mixed with it. This is a
rendering step, not a release: no version-cascade, no announce, no
skip-existing. The rendered `plugin.json` description is the base text alone,
capped at 500 characters: a `--description` or declared `description` over
500 exits 65, while a publisher's annotation text is cut to fit. A plugin logo
(`--logo` or a declared `logo`, `.png`/`.svg` up to 1 MiB) ships as
`assets/logo.<ext>`. Optional `readme` and `changelog` plugin keys name
Markdown files relative to the manifest (`grimoire.toml` for `[plugin]`), UTF-8,
at most 1 MiB, else 65: `readme` replaces the generated README heading and
`changelog` is copied to `CHANGELOG.md`. The generated README lists omitted
members; it carries no member list. `grim export plugin --project`
exports the project's own `grimoire.lock` as one plugin (name from `--name`
or `grimoire.toml`'s `[plugin].name`, no re-resolution), and a
`marketplace.toml` plugin can declare `project = "<dir>"` instead of `include`
to take a project's pins. The metadata keys (`author`, `homepage`, `license`,
...) and these file keys need grim 0.15.0 or later; limits are in
[plugin metadata][plugin-metadata]. Confirm the current flag set with
`grim export plugin --help`, and see the full walkthrough in [Hand a team
a plugin without grim][team-plugin] and the [command
reference][commands-export].

### Serving a marketplace repository {#export-marketplace}

`grim export marketplace` hands a whole audience one address instead of one
folder: from a `marketplace.toml` carrying a `[marketplace]` table it
regenerates a git repository holding one marketplace file per client and one
plugin tree per plugin and client, plus a root `README.md` with each client's
add commands. Commit the result; a consumer adds it with their own tool, no
grim needed. A manifest carrying `[marketplace]` needs grim 0.15.0 or later on
every machine and CI job that reads it: an older grim rejects it (exit 65).

```sh
grim export marketplace -o ../acme-marketplace
```

Running it, its flags and exit codes, the JSON report, adding the result in
each client, pinning, and rollout live in
[marketplaces.md](marketplaces.md). Creating and hosting one is the
`grim-authoring` skill's marketplace reference and the [curator
guide][hosting-a-marketplace]. See the [command
reference][commands-export-marketplace] for the layout and ownership rules.

## Further Reading

- [Publishing][publishing] — the full workflow: the rule and agent package
  contents, per-kind metadata, dry runs, bundle pinning.
- [The Package Index][package-index] — index spec, auto-merge rules,
  hosting your own.
- [Authentication][auth] — credential resolution, storage tiers, CI.
- [Command reference: build, release, login, logout][commands].
- [Command reference: export plugin][commands-export].
- [Command reference: export marketplace][commands-export-marketplace].
- [Publishing from CI][ci] — wiring publish/announce into GitHub or
  GitLab CI.

[publishing]: https://grimoire.rs/publishing.html
[compression]: https://grimoire.rs/publishing.html#compression
[package-index]: https://grimoire.rs/package-index.html
[metadata]: https://grimoire.rs/publishing.html#metadata
[batch-publish]: https://grimoire.rs/publishing.html#batch-publish
[editor-schema]: https://grimoire.rs/configuration.html#editor-schema
[auth]: https://grimoire.rs/authentication.html
[commands]: https://grimoire.rs/commands.html#build
[commands-export]: https://grimoire.rs/commands.html#export-plugin
[export-admission]: https://grimoire.rs/commands.html#export-plugin-admission
[plugin-version-move]: https://grimoire.rs/upgrading.html#plugin-version-move
[compression-upgrade]: https://grimoire.rs/upgrading.html#compressed-layers-need-new-grim
[registry-compat]: https://grimoire.rs/configuration.html#registry-compatibility
[commands-export-marketplace]: https://grimoire.rs/commands.html#export-marketplace
[plugin-metadata]: https://grimoire.rs/configuration.html#plugin-metadata
[hosting-a-marketplace]: https://grimoire.rs/guides/hosting-a-marketplace.html
[team-plugin]: https://grimoire.rs/guides/team-plugin.html
[agent-plugins]: https://agent-plugins.org/
[artifacts-readme]: https://grimoire.rs/artifacts.html#well-known-assets
[grimignore]: https://grimoire.rs/artifacts.html#grimignore
[ci]: https://grimoire.rs/ci.html
[settings-ref]: https://grimoire.rs/settings.html
