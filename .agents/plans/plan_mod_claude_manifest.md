# Plan: a Claude mod ships its own `plugin.json` fields

## Status

- **Plan:** plan_mod_claude_manifest
- **Active phase:** 9 — Docs and records
- **Step:** awaiting /hex-review
- **Last update:** 2026-12-03 (docs and records pass)

---

Issue: [#451](https://github.com/grimoire-rs/grimoire/issues/451).
Branch: `feat/mod-claude-manifest`. Amends `.agents/adr/adr_mod_artifact_kind.md`.

## Context

A team distributing Claude mods through grim reported that a mod cannot use
Claude Code's `userConfig`. Claude shows those options under `/config` and
hands them to the module as `register(on, options)`. Grim's generated
`.claude-plugin/plugin.json` carries only `name` and optional `types`
(`src/install/mod_render.rs:72-88`), `mod.toml` has no field for it, and
`grim build` refuses one with exit 65. The module always gets empty options.

The omission was a first-cut choice (`adr_mod_artifact_kind.md`, "Manifest."),
documented in `mods.md#excluded`, with no recorded reason against it.

Owner rulings in this session (2026-12-03):

- The author writes Claude's manifest fields as Claude's own JSON, in a
  sidecar file that `mod.toml` names explicitly. No restating in TOML.
- Every manifest key passes except the ones grim reserves: "a mod should be
  capable of whatever a mod can do".

Outcome: `[claude] manifest = "plugin.json"`; the generated manifest carries
the file's keys; a mod without it is byte-identical to today.

Size: about 250 lines of production Rust, 480 of tests and goldens, 100 of
docs. One branch, one PR, about 3 days.

## The line between hooks and mods

| | Hooks | Mods |
|---|---|---|
| Who owns the contract | Grim: canonical events, envelope, verdict composition | The harness: code and manifest are its own format |
| Portability | One hook runs on every harness | One harness per layer directory, by design |
| What grim adds | Dispatch, composition across hooks, a launcher | Transport and the registration files, nothing at run time |
| Native keys | Open passthrough per client; grim reserves the paths it composes | Open passthrough per harness; grim reserves the keys it writes |
| Lock-in | To grim's contract; only the passthrough part is tied to a harness | To the harness, total; to grim, near zero (the author tree is native source) |

Rule for `mod.toml`: a direct key under `[<harness>]` is grim vocabulary and
grim validates it (`entry`, `manifest`). The file `manifest` names is harness
vocabulary; the harness validates it and grim reads only its top-level key
names.

## Design

```toml
[claude]
entry = "register.tsx"
manifest = "plugin.json"      # relative to claude/, top level, ends in .json
```

```json
{ "userConfig": { "warn_tokens": { "type": "number", "title": "Warn threshold",
                                    "description": "Tokens before the warning", "default": 120000 } } }
```

**The sidecar file**

- It is the one non-code file a harness directory may hold, and only when
  `mod.toml` names it. Every other non-code file still fails with rule
  `extension`. It is packed as written and is not copied into the installed
  `src/` tree.
- It must be one JSON object and pass the existing per-file caps.

**The merge: top level only, no deep merge**

1. Take the author's object.
2. `hooks` present: refuse, exit 65. Grim owns `hooks/hooks.json`, and Claude
   merges a manifest `hooks` with that file.
3. Drop `name` and `types`, then write grim's: `name` is the binding, `types`
   exists when `types/index.d.ts` does. A `name` in the file is allowed
   because Claude's schema requires one; it is replaced.
4. Serialize with sorted keys, as today.

Build and install both run steps 1–2 (the registry is untrusted).

**What follows from "everything except reserved"** (goes into the docs)

- A manifest can add MCP servers, commands, agents, settings and pinned
  binaries. A mod is already publisher code the client runs under workspace
  consent, so this crosses no new trust boundary. Grim's `status`, `describe`
  and consent prompt do not list those additions.
- A path-valued field can only reach files the layer ships: code files, at
  `./src/<path>` in the installed plugin. Inline forms work without files.
- `dependencies` names plugins by the name they have on the consumer's
  machine, which under grim is a binding the consumer chose.
- A manifest Claude rejects leaves the plugin unloaded while grim reports the
  mod installed. `claude plugin validate` on the installed plugin shows why.

**Compatibility**

- `[opencode]` gets no `manifest` key.
- A mod using the key carries the feature token `mod-claude-manifest`, so an
  older grim (0.17.0 included) answers "update grim", exit 65, before it
  parses `mod.toml`. The mod ADR (D2) prescribes this for a new key in a known
  table; the gate already runs before the layer is fetched (`src/fetch.rs:361`,
  `src/install/installer.rs:3087`, `src/resolve/graph.rs:728`).

## Steps (test-first, in this order)

Branch `feat/mod-claude-manifest` from the current tip (`duo` has no commits
ahead of `origin/main`). Commit per step with `git commit -s`. No push.


1. **`mod.toml` key and carry-through** — `src/oci/mod_manifest.rs`, `src/command/build.rs`
   - Split the shared `HarnessTable`: new `ClaudeTable { entry, manifest: Option<String> }`,
     `HarnessTable { entry }` stays for `[opencode]`. The new field skips
     serializing when `None`, so the packed `mod.toml` of existing mods keeps
     its digest.
   - `to_packed_toml` keeps `manifest` (today it rebuilds `[claude]` with
     `entry` only). `from_installed_toml` parses `claude` as `ClaudeTable`;
     `InstalledMod` gains `claude_manifest: Option<String>`.
   - Path rule for the value: one segment, passes `segment_refusal`, ends in
     `.json`. New `ModError` variant for a bad value.
   - `resolve_mod_layout` (`build.rs:368`) pairs the two tables in one typed
     array; adapt it to the two types.
   - Unit tests: accept the key; refuse it under `[opencode]`, a nested path,
     a non-`.json` name; packed round trip is byte-stable; install mode reads
     it. Existing `packed_toml_without_catalog_keys_is_unchanged` and
     `packed_toml_is_stable_across_key_order` pass untouched.

2. **Admit and read the sidecar** — `src/install/mod_validate.rs`, `src/command/build.rs`
   - The extension rule (`mod_validate.rs:~325`, and its build twin in
     `resolve_mod_layout`) exempts exactly `claude/<manifest>`. A named file
     that is absent refuses.
   - One shared function parses it: JSON object or refuse, `hooks` key
     refuses, result stored as `ValidatedMod.claude_manifest:
     Option<serde_json::Map>`. The file leaves the harness file map so it is
     not rendered into `src/`.
   - Tests: a `.json` not named by `mod.toml` still fails `extension`; not an
     object, invalid JSON, `hooks` present each refuse with rule `manifest`.

3. **Render** — `src/install/mod_render.rs`
   - `render_claude` starts from the sidecar map, removes `name` and `types`,
     then writes grim's as today. New golden
     `src/install/testdata/mod_render/plugin_manifest.json`; the two existing
     goldens stay byte-identical.

4. **Feature token** — `src/oci/features.rs`, `src/oci/annotations.rs`
   - `MOD_CLAUDE_MANIFEST_FEATURE = "mod-claude-manifest"`, appended to
     `KNOWN_FEATURES`; `annotations_for_mod` emits it only when the key is used.
   - Fix found on the way: `stamp_mods_feature` (`features.rs:186`) uses
     `insert` and would overwrite the new token on a mod that also requires a
     mod (`release.rs:378`). Change it to merge into the sorted,
     de-duplicated comma list; extend `mods_token_is_stamped_only_on_a_mod_edge`.

5. **Export** — `src/export/family.rs`, `src/export/stage.rs`
   - Export has its own `plugin.json` writer and its own identity. For the
     single staged mod, add the sidecar's keys after the export's own fields;
     a key the export manifest already writes keeps the export's value, with
     one note. Threaded the way `types` is today (`RenderedPlugin.mod_types`,
     `claude_plugin_json_typed`).
   - Unchanged: two or more mods ship no hooks module and no sidecar keys;
     Cursor's manifest never gets them.

6. **Schema golden** — `src/command/testdata/mod.schema.json`, regenerated
   with `grim schema --kind mod`. `manifest` must appear under `[claude]` only.

7. **Acceptance tests** — `test/tests/`
   - `test_mod_build.py`: token stamped only when used; `hooks` in the
     sidecar and an unnamed `.json` each exit 65.
   - `test_mod_install.py`: `HOSTILE` rows for a missing named file and a
     `hooks` key; install matches the new golden; the sidecar is absent from
     the installed `src/`.
   - `test_mod_lifecycle.py`: an update that adds the sidecar rewrites
     `plugin.json` in place, `status` stays clean, a rerun writes nothing
     (`judge` in `mod_phase.rs:255-300` allows it; no test proves it yet).
   - `test_mod_export.py`: one mod with a sidecar is staged with its keys.
   - `test_old_grim_mods.py`: an older grim refuses the token with "update grim".

8. **Load probe (opt-in, gates nothing)** — `test/tests/test_mod_load_probe.py`
   - A mod whose sidecar declares one `userConfig` option with a default and
     one `required` without. Records: does the plugin load when grim enables
     it through settings, do defaults reach `options`, does the unset
     required option block the load. Undocumented upstream. Run once locally
     against the installed Claude 2.1.335; the result decides the docs advice.

9. **Docs and records, one pass after the last code fix**
   - `docs/src/content/docs/mods.md`: the `manifest` key in `#mod-toml` (new
     fence inside a `doc-norun` block; `test_docs_mods_reference.py` pins the
     two bound fences), the sidecar exemption in `#parse-rules`, `#excluded`
     rewritten into "the plugin manifest" with the merge rule and the four
     consequences above, a short "Hooks and mods" section, the minimum grim
     version, advice on `userConfig` defaults per the probe.
   - `catalog/skills/grim-authoring/references/mod-spec.md` key table and tree.
   - `docs/src/content/docs/stability.md`: the new token beside `mods`.
   - `.agents/adr/adr_mod_artifact_kind.md`: amendment — the "Manifest."
     paragraph, the owner ruling and the reserved keys, the token under
     "Frozen at first release".
   - `.claude/rules/subsystem-install-layout-mods.md` if it restates the
     manifest content.
   - Issue #451: edit Scope and Acceptance Criteria to the final shape.
   - No hand edit of `CHANGELOG.md`; it is generated at release.

## Execution

One sonnet worker for steps 1–7 in sequence (the steps share files), with a
strict brief per step; I review each diff. One sonnet docs pass for step 9.
One review pass on the finished branch before reporting.

## Verification

- `cargo test -p grimoire mod_manifest mod_validate mod_render features export::family`
- `task rust:verify`
- `uv run pytest test/tests/test_mod_build.py test/tests/test_mod_install.py
  test/tests/test_mod_export.py test/tests/test_mod_lifecycle.py
  test/tests/test_old_grim_mods.py test/tests/test_docs_mods_reference.py`
  (through the test taskfile's runner)
- `task catalog:verify`, `task docs:check`
- Final gate: `env -u OCX_GLOBAL task verify` with `TMPDIR` outside `/tmp`
- End to end by hand: build a mod with a sidecar, install it at project
  scope, read `.claude-plugin/plugin.json`, then the load probe
  (`-k user_config`) against the local `claude`.

## Risks and follow-ups

- **Indexer ordering.** The indexer reads mods through `grim describe`, which
  runs the same feature gate. Its pinned grim must move to the release that
  knows `mod-claude-manifest` before anyone publishes such a mod. Not
  enforceable from this PR; inferred from the `describe` path, the indexer
  repo was not read.
- **Probe outcome.** If Claude does not surface options for a plugin enabled
  through settings, the manifest is still correct but the docs must say how
  to set values (`/plugin configure`), and the issue stays open on that point.
- **Reports do not show manifest-added components.** Accepted with the
  ruling; a later `describe` field could list the sidecar's top-level keys.
- **Windows.** No path or process code changes; no Windows run planned.
