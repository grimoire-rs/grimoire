# Bundle Spec

You loaded this file because you are authoring or fixing a grim bundle —
a `.toml` file listing member artifacts — for `grim build` or
`grim release`.

Contents: [File Shape](#file-shape) · [Top-Level Keys](#top-level-keys) ·
[Member Tables](#member-tables) · [Floating vs. Pinned](#floating-vs-pinned) ·
[Limits](#limits) · [Publish Order](#publish-order) · [Example](#example) ·
[Validation Pitfalls](#validation-pitfalls)

## File Shape

A bundle is a curated set of references to other artifacts: one `.toml`
file (`.toml` path → bundle, no flag needed), named by its file stem
under the standard name rules. A bundle never materializes files of its
own — installing it expands to installing its members.

## Top-Level Keys

Catalog metadata sits at the **top level** of the TOML, above the member
tables — not in any nested map:

| Key | Notes |
|---|---|
| `summary` | One-line catalog blurb |
| `keywords` | One comma-separated string — a TOML array is rejected |
| `description` | Overrides the automatic `grimoire bundle of N members` |
| `license` | SPDX-style id (e.g. `Apache-2.0`); becomes the OCI license annotation |
| `repository` | `https://` source URL; anything else fails release (exit 65) |
| `deprecated` | Deprecation notice; non-empty marks the bundle deprecated (flagged in search/TUI, warned on `add`) |
| `replaced-by` | Successor reference (independent of `deprecated`); surfaced in search / `grim describe`. Must parse as a reference or the release fails (exit 65) |

The bundle source parser is **strict** (`deny_unknown_fields`): any key
outside this set and the member tables is a hard parse error.
Unlike skill/rule frontmatter, a typo'd bundle key cannot slip through.

## Member Tables

Seven optional tables, each mapping a **config binding name** (the name the
member installs under when a consumer adds the bundle) to a
fully-qualified reference:

```toml
[skills]
code-reviewer = "registry.example.com/grimoire/skills/code-reviewer:1"
[rules]
rust-style = "registry.example.com/grimoire/rules/rust-style:1"
[agents]
reviewer = "registry.example.com/grimoire/agents/reviewer@sha256:8f4b..."
[hooks]
shell-guard = "registry.example.com/grimoire/hooks/shell-guard:1"
[mcp]
docs-search = "registry.example.com/grimoire/mcp/docs-search:1"
[settings]
team-defaults = "registry.example.com/grimoire/settings/team-defaults:1"
[bundles]
web-stack = "registry.example.com/grimoire/bundles/web-stack:1"
```

An `[mcp]` member is a published MCP server descriptor: it materializes no
files, and its binding name is the key the server registers under in each
client's MCP config.

A `[hooks]` member is a **declaration only**. It lands in the consumer's
lock with the bundle as its provenance and keeps its own digest-pinned
source, then meets the same install-time gate a directly declared hook
meets: the experimental feature flag first, then the consumer's workspace
consent — asked once per workspace, never per hook.

`grim add <bundle>` records the **resolved** member set ahead of its install.
Offline it records only members the bundle manifest in the local store lists,
and the consumer runs `grim consent allow` for the rest. So bundling a hook does
not pre-approve one added later: a bundle that gains a hook member drifts and
re-asks. See [hook-spec.md](hook-spec.md).

A `[settings]` member (experimental) is a declaration in the same way: it
locks with the bundle as its provenance, then meets the settings flag and,
at project scope, the same workspace consent before any value is written.
See [Settings][settings-ref].

References are fully qualified — `registry/repo:tag` or
`registry/repo@sha256:…` — or **deployment-relative**: a leading `./`
names the directory of the bundle's own deployed repository, each
leading `../` climbs one directory, and the ref resolves at install time
against wherever the bundle was actually pulled from (so a mirrored or
prefix-published bundle keeps working):

```toml
[skills]
x = "../skills/x:0"   # → <bundle-registry>/<prefix>/skills/x:0
y = "./y:1"           # → …/<bundle-dir>/y:1
```

Relativity is explicit — a bare registry-less ref (`skills/x:0`) still
fails validation. `.`/`..` beyond the leading run is an error, and a
`../` chain past the registry root fails the release (exit 65). `--pin`
resolves relative members against the release target and freezes them
absolute. A `[bundles]` table nests another bundle.

**A bundle can be a bundle member.** A `[bundles]` table lists nested bundles
by reference, like any member table. Installing the outer bundle expands the
inner one, and a member both hold is installed once. Grim refuses a cycle
(exit 65) and has limits on depth and size: see
[Dependencies][dependencies]. A bundle that nests another needs grim 0.16.0
or later to install; an older grim exits 65 on it.

## Floating vs. Pinned

By default the bundle stores members exactly as written: floating tags
stay floating and each consumer's first `grim lock` resolves them. Their lock then
keeps those pins until a bare `grim update` or `grim update <member>`. Digest
members (`@sha256:…`) never move. Add `--pin` at release to
freeze every floating member to a digest in the published bundle — it
then always expands to the same digests, even offline; re-run the
release to roll it forward ([pinning][pin]).

## Limits

- At most **512 members** per bundle (parse-time error beyond that).
- The members document is capped at **512 KiB**.

## Publish Order

Publish **members first, bundle last**. A bundle stores references —
nothing checks at bundle-release time that members exist, so a bundle
pushed first resolves to 404s on the consumer's `grim lock`. `--pin`
enforces the order naturally: pinning must resolve every member.
Batch-publishing from a `publish.toml` manifest gets this for free:
`grim publish` releases in a fixed kind order with bundles last — see
[release-checklist.md](release-checklist.md#batch-publish).

A bundle's layer is a single JSON document with no file tree, so it
carries no in-tree README; a repository-level readme/logo ships as a
description companion instead
([release-checklist.md](release-checklist.md#description-companion)).

## Example

```toml
# starter-pack.toml
summary = "Curated starter pack"
keywords = "starter,review,style"
repository = "https://github.com/acme/starter-pack"

[skills]
code-reviewer = "ghcr.io/acme/code-reviewer:1"
[rules]
rust-style = "ghcr.io/acme/rust-style:2"
[mcp]
docs-search = "ghcr.io/acme/mcp/docs-search:1"
```

## Validation Pitfalls

| Pitfall | Outcome |
|---|---|
| Typo'd top-level key (`sumary = …`) | Hard parse error — strict schema, build fails |
| `keywords` as a TOML array | Hard parse error — must be one string |
| Member ref not fully qualified | Hard error — invalid reference |
| Nested bundle member | Valid via a `[bundles]` table; consumers need grim 0.16.0 or later |
| An unknown member table | Hard parse error — `[skills]`, `[rules]`, `[agents]`, `[hooks]`, `[mcp]`, `[settings]`, `[mods]` and `[bundles]` are the accepted eight |
| More than 512 members, or members document > 512 KiB | Rejected |
| `repository` not `https://` | Hard error, exit 65 |
| Two declared bundles disagreeing on a member | Consumer-side `BundleConflict` at lock time (exit 78, fail-closed) — keep curated sets disjoint |
| Bundle pushed before its members | No publish error — consumers hit 404 at lock |

## Further Reading

- [Bundle schema and example][bundles-ref] — the authoritative key table.
- [Publishing bundles][pub-bundles] — build/release walk-through.
- [Floating or pinned members][pin] — `--pin` semantics.

[bundles-ref]: https://grimoire.rs/artifacts.html#bundles
[pub-bundles]: https://grimoire.rs/publishing.html#bundles
[pin]: https://grimoire.rs/publishing.html#pin
[dependencies]: https://grimoire.rs/concepts.html#dependencies
[settings-ref]: https://grimoire.rs/settings.html
