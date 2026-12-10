# Skill Spec

You loaded this file because you are authoring or fixing a grim skill —
a directory with a `SKILL.md` index — for `grim build` or `grim release`.

Contents: [Directory Shape](#directory-shape) · [Frontmatter](#frontmatter) ·
[Catalog Metadata](#catalog-metadata) · [Bundled Directories](#bundled-directories) ·
[Client-Agnostic Content](#client-agnostic-content) · [Companion References](#companion-references) · [Minimal Example](#minimal-example) ·
[Validation Pitfalls](#validation-pitfalls)

## Directory Shape

A skill is a directory whose entrypoint is `SKILL.md`. Everything else in
the tree (scripts, templates, references) packs into one tar layer and
installs **verbatim**, except files a `.grimignore` at the directory root
excludes — a built-in default list already keeps `__pycache__/`, `.venv/`,
`node_modules/`, and similar runtime junk out of the pack and out of
`grim status` drift detection; `.grimignore` extends it (a `!pattern` line re-includes a default), and
`SKILL.md` itself is never ignorable. Only `SKILL.md` is ever re-rendered
per client, and only when its `metadata` map carries vendor-namespaced
keys — a plain skill installs byte-identical to what you published.

The directory name is the skill's identity: `name` in frontmatter must
equal it exactly, subject to the universal name rules.

## Frontmatter

YAML between `---` fences at the top of `SKILL.md`; the fence is
mandatory for skills. The schema follows the [agentskills
specification][agentskills]; unknown top-level keys are preserved
round-trip, never rejected.

| Field | Required | Notes |
|---|---|---|
| `name` | yes | Must equal the directory name |
| `description` | yes | Non-empty, ≤ 1024 chars; what it does + when to use it |
| `license` | no | SPDX-style id (e.g. `Apache-2.0`); becomes the OCI license annotation |
| `compatibility` | no | Free-text environment hint (e.g. `grim>=0.4`), at most 500 characters per the spec — grim warns (never fails) on an empty or oversized value; published as the `com.grimoire.compatibility` annotation |
| `allowed-tools` | no | Space-separated list of pre-approved tools; experimental, support varies by client |
| `metadata` | no | String→string map: catalog keys + vendor extensions |

All `metadata` values are strings — quote anything that YAML would
otherwise type (`"true"`, `"0.2"`).

The top-level `allowed-tools` is the common field every client sees
verbatim. Claude additionally recognizes `claude.allowed-tools` /
`claude.disallowed-tools` inside `metadata` (`disallowed-tools` has no
common top-level field at all — vendor-only). Unlike the agent
`model`/`tools` override, this is **not** a silent escape hatch: setting
both the top-level `allowed-tools` and `claude.allowed-tools` warns on the
collision (metadata wins) — author only the vendor key for a Claude-only
value, skip the top-level field to avoid the redundant warning.

`claude.disallowed-tools` is a limit only on Claude. Every other client draws
a warning that it has no equivalent and installs the skill without the limit.

Any other harness field (Claude's `hooks`, for example) is a native key,
`native.<client>.<path>`, whose value is YAML — see
[vendor-metadata.md](vendor-metadata.md#native-keys). A skill's native field is
dropped, with a warning, on every client that writes the shared
`.agents/skills` pool. A field that runs commands needs the consumer's flag and
workspace consent.

## Catalog Metadata

Skills author catalog metadata **inside the `metadata` map** (unlike
rules and bundles, where these keys are top-level):

| Key | Constraint |
|---|---|
| `metadata.summary` | One-line blurb; shown by `grim search` instead of the description |
| `metadata.keywords` | One comma-separated string — `review,quality`, never a YAML list |
| `metadata.repository` | `https://` URL only; `git@…` or `http://` fails the release (exit 65) |
| `metadata.deprecated` | Deprecation notice; non-empty marks the skill deprecated (flagged in search/TUI, warned on `add`). Empty ⇒ not deprecated |
| `metadata.replaced-by` | Successor reference (independent of `deprecated`); surfaced in search / `grim describe`. Must parse as a reference or the release fails (exit 65) |
| `metadata.authors` | Who maintains it. Prefer a team name or alias — a manifest is readable by anyone who can pull it |
| `metadata.vendor` | Distributing organization; derived from the release repository's namespace when omitted |
| `metadata.homepage` | Project home page; defaults to `metadata.repository` |
| `metadata.documentation` | Docs URL; defaults to `<repository>#readme` |

`vendor`, `homepage`, and `documentation` are derived when omitted;
`authors` is **not** — the only automatic source is the commit author
under `--git`, which publishes a person's name, so author a team alias
instead. Together with the top-level `license`, the set to write on every
skill is [the default six][defaults]. Each has a matching `grim release`
flag and a `publish.toml` `[metadata]` entry — both fill gaps and never
override what the file authors.

Full annotation mapping: [catalog metadata][pub-metadata] and
[annotations][annotations].

## Bundled Directories

Follow the agentskills conventions so consumers' agents navigate the
package predictably:

- `references/` — docs read on demand; one focused topic per file.
- `scripts/` — executable code, run rather than read.
- `assets/` — static resources used in output (templates, schemas).

Keep `SKILL.md` an index that routes into these; relative links from the
skill root, forward slashes only.

Two **well-known assets** beside `SKILL.md` ride the tree at no extra
cost: `README.md` (human-facing readme) and `logo.png`/`logo.svg` (a
catalog/gallery icon). They are ordinary tree files — no frontmatter, no
schema meaning — that catalog UIs look for by convention and consumers
can pull with `grim fetch <ref> --path README.md`
([well-known assets][well-known]). They ship with the package; a
`<name>.README.md` or `<name>.png` *beside* the skill directory feeds the
catalog description instead and is never packed. For a readme at the
*repository* level (uniform across every kind, not installed with the tree), publish
a description companion instead — see
[release-checklist.md](release-checklist.md#description-companion).

## Client-Agnostic Content

One published skill serves every client grim supports — skill is the one
kind no client declines. Only Claude Code carries a *skill* registry; every other
client's is intentionally empty, so they all receive the identical
universal render and read the lifted `claude.*` fields as unknown keys
([empty registries][empty-registries]). Write the body client-neutrally:
never assume one client's tool names or directory layout; put
Claude-only behavior in `claude.*` keys, not prose.

## Companion References

When a skill depends on knowledge in another skill, reference the
companion three ways so any agent can resolve it: by **name**, by
**relative sibling path** (skills install side by side under the
client's `skills/` dir, so `../<name>/SKILL.md` resolves in every
client), and by **fully-qualified grim identifier** as the install
fallback:

```markdown
Read the companion skill `other-skill` at `../other-skill/SKILL.md`.
If that file is missing, install it:
`grim add registry.example.com/skills/other-skill:1` (installs by default)
```

Pin the fallback to a floating major tag (`:1`) so consumers get fixes
without the referencing skill needing a re-release. Shipping companions
together in a bundle makes co-presence the default; the identifier
covers standalone installs.

## Minimal Example

The smallest valid skill — a directory `hello-world/` containing:

```yaml
# hello-world/SKILL.md
---
name: hello-world
description: A minimal smoke-test skill that prints a greeting.
---

# Hello World

Say hello.
```

## Validation Pitfalls

All hard errors exit 65 (DataError) at `grim build` / `grim release`.

| Pitfall | Outcome |
|---|---|
| Directory has no `SKILL.md` | Hard error — missing index |
| No leading `---` fence, or fence never closed | Hard error — missing frontmatter |
| Malformed YAML; `name` or `description` absent | Hard error — frontmatter parse |
| Frontmatter `name` ≠ directory name | Hard error — name mismatch |
| Directory name violates the name charset | Hard error — invalid name |
| A `.claude-plugin` entry at the skill root (any case; grim 0.17.0 and later) | Hard error, reason `skill-plugin-manifest`, also at install. Ship client-loaded code as a `mod`, the plugin through a marketplace, or list the entry in `.grimignore`. Upgrade note: `https://grimoire.rs/upgrading.html#skill-plugin-manifest` |
| `description` empty/whitespace or > 1024 chars | Hard error — rejected at parse |
| `metadata.repository` not `https://` | Hard error — invalid repository URL |
| `keywords` written as a YAML list | Not accepted — must be one comma string |
| Known `claude.*` key with a bad literal (`claude.effort: extreme`) | Hard error — publish stops ([projection][projection]) |
| Typo'd own-namespace key (`claude.efort`) | **Warning + dropped** — silent loss if ignored |
| Any non-`claude.*` vendor key on a skill (`opencode.*`, `codex.*`, `cursor.*`, `kiro.*`, …) | Always unknown → warning + dropped |
| `native.<client>` with no field, an empty segment, invalid YAML or a tag | Hard error, exit 65 — see [vendor-metadata.md](vendor-metadata.md#native-keys) |
| Legacy Claude field at top level (`user-invocable: true`) | Warning only — installs verbatim; migrate to `claude.user-invocable` ([migration][migration]) |
| `summary`/`keywords` at top level (rule-style) | No error — preserved as unknown keys, but the catalog never sees them |

## Further Reading

- [Skill schema and examples][skills-ref] — the authoritative field table.
- [Full skill example][skill-full] — every field in use.
- [Names][names] — the exact character rules.
- [Catalog metadata for skills][pub-metadata] — annotation mapping.
- [Vendor extensions][vendor-ext] — how `claude.*` keys project.
- [agentskills specification][agentskills] — the upstream open standard.

[skills-ref]: https://grimoire.rs/artifacts.html#skills
[names]: https://grimoire.rs/artifacts.html#names
[skill-full]: https://grimoire.rs/artifacts.html#skill-example-full
[pub-metadata]: https://grimoire.rs/publishing.html#metadata-skill
[annotations]: https://grimoire.rs/artifacts.html#annotations
[vendor-ext]: https://grimoire.rs/artifacts.html#vendor-extensions
[empty-registries]: https://grimoire.rs/vendor-metadata.html#empty-registries
[well-known]: https://grimoire.rs/artifacts.html#well-known-assets
[projection]: https://grimoire.rs/vendor-metadata.html#projection-semantics
[migration]: https://grimoire.rs/vendor-metadata.html#migration
[agentskills]: https://agentskills.io/specification
[defaults]: ./release-checklist.md#metadata-defaults
