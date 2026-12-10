# Research: Native vendor keys plan, known-pitfall gap check

## Metadata

**Date:** 2026-12-09
**Domain:** cli, packaging, security
**Triggered by:** plan review panel (researcher seat) for `adr_native_vendor_keys.md`, `design_native_vendor_keys.md`, `plan_native_vendor_keys.md`
**Expires:** 2027-03-09 (OpenCode 1.x/2.x and Claude plugin rules move fast)
**Method:** read source of serde_yaml 0.9.34 and toml 1.2.3 in the local cargo registry; fetched public docs and `sst/opencode` v1.19.6 files. Nothing was built or run. Every serde_yaml/toml claim below is from reading source, not from executing it; the plan should pin each with a unit test.

## Direct Answer

No design-breaking gap. Two items need a spec change before tests are written (G1 swallowed serialize error, G5 Codex key order), and three need an owner-visible decision (G6 external_directory, G7 value-sensitive classes, G3 non-string keys). The YAML second parse needs no alias refusal and no mandatory size cap: serde_yaml 0.9 already limits alias expansion.

## Findings

### Pitfall 1: second parse (serde_yaml 0.9.34, `Cargo.toml:48`)

| Topic | Fact | Evidence |
|---|---|---|
| Scalars | Only `true/True/TRUE/false/False/FALSE` are bool; `null/Null/NULL/~` null; `0x`, `0o`, `0b` ints; leading-zero digit strings (`014`) stay strings. `yes/no/on/off/y/n` are strings (YAML 1.2 core). | `serde_yaml-0.9.34/src/de.rs:925-937`, `:940-1030`, `:1092-1096` |
| Alias bomb | Alias jumps are counted; more than `events.len() * 100` returns `RepetitionLimitExceeded`. Nesting depth cap 128. So no billion-laughs; worst case is 100x the event count. | `de.rs:474-482`, `:112` |
| Duplicate keys | Hard error `duplicate entry with key ...` when deserializing a `Mapping`. Already an E3 case. | `src/mapping.rs:812-818`, `:840-853` |
| Multiple documents | `MoreThanOneDocument` error. Matches E3. | `de.rs:105`, `:142` |
| Merge key `<<` | NOT applied on parse into `Value`; stays a literal string key. `Value::apply_merge` is opt-in. | `src/value/mod.rs:621-626` |
| Tags | Parsed into `Value::Tagged`. Serializing a tag nested inside another tag state errors (`SerializeNestedEnum`). | `src/value/de.rs:109-115`, `src/ser.rs:494-515` |
| Size | No size limit in the crate. Only the `features` annotation has a cap (1024 B). No cap found on frontmatter or metadata size. | `src/oci/features.rs:24` |

**G1 (Warn).** `serialize_mapping` swallows every serializer error and returns `{}` (`src/install/render.rs:738-746`, comment calls the arm unreachable). With native values from a parsed `Value` the arm becomes reachable: a `Value::Tagged` anywhere inside, or a tag the E4 scan missed, writes an agent file whose frontmatter is `{}`. Spec C2 says "YAML tag (`!x`)" without saying depth. Fix: C2 states E4 applies at any depth and to `!!` shorthand; the native render path calls `serde_yaml::to_string` and propagates the error (exit 65 at build, `W12` at install) instead of the `{}` fallback.

**G2 (Warn).** Merge key round trip. `native.x.a: |` with `<<: *base` parses to a literal `"<<"` key plus the expanded alias. It is emitted as a plain `<<:` key (plain style is legal for it, `ser.rs:342-348`). js-yaml, PyYAML and go-yaml apply merge keys, so the harness reads something different from what grim validated. Fix: C2 calls `Value::apply_merge()` after the parse (or refuses a `<<` key with E4). Also add a one-line test: anchors are expanded, output has none.

**G3 (Warn).** C3 states "Mapping keys are YAML strings equal to the segment text". A parsed value can hold `1:`, `true:`, `null:` or sequence keys (E5 only checks Codex). Then `native.x.1` does not match the existing `1` key and the output carries both `1` and `'1'`. Fix: C2 rejects non-string mapping keys at any depth for every client (extend E5 to all), or C3 defines lookup for non-string keys. Rejecting is one line.

**G4 (Suggest).** Round trip fidelity. Verified by source: multi-line strings emit as literal blocks (`ser.rs:355-356`), strings that parse as bool/int/float/null are single-quoted (`ser.rs:309-353`), width is unlimited so no folding (`libyaml/emitter.rs:73`), `*`-leading keys such as `*.env` need quoting and libyaml quotes them. The repo already pins one quoting case (`src/install/vendor_opencode.rs:768`). Remaining risk: `yes/no/on/off/y/n` strings are emitted plain, so a YAML 1.1 parser reads them as booleans. Which harness parsers are 1.1 is not established; OpenCode's parser lives in `@opencode-ai/core/config/markdown` and was not read (`config/markdown.ts` in v1.19.6 only delegates). Fix: add golden bytes for `"*.env": ask` and a `no` string to T6/T16; add one docs line telling authors to quote YAML-1.1 booleans. No code change.

**Size (Suggest).** Alias expansion is bounded, so a cap is a hygiene limit, not a defence. If one is wanted, 64 KiB per native value at build with E3 is enough. Not required.

### Pitfall 3: YAML to TOML for Codex

**G5 (Warn).** `toml` 1.2.3 is used without `preserve_order` (`Cargo.toml:62`; crate default features exclude it, `toml-1.2.3/Cargo.toml:98-103`; the repo already relies on a sorted `toml::Table`, `src/telemetry/layer.rs:297`). `toml::Table` is a `BTreeMap` (`toml-1.2.3/src/map.rs:9-11`). Output is deterministic, but alphabetical. The `CodexAgent` struct is deliberately ordered "identity keys first, long body last" (`src/install/vendor_codex.rs:99-112`). Struct to `toml::Table` to `to_string` therefore puts `description`, `developer_instructions`, `model`, `name` in that order, and C3's "position kept, new key appended" has no meaning. Fix: C4/C3 say either "Codex native output is alphabetical" (and T7/T9 golden accordingly) or build the table with `toml_edit::DocumentMut` (`Cargo.toml:67`) so struct order and C3 hold. The writer itself is fine: values go before sub-tables and keys are quoted as needed (`toml-1.2.3/src/ser/document/map.rs:37-75`).

E5 reasons to list: integers outside i64 (YAML `u64` above `i64::MAX` has no TOML form), null, non-string key, tag. NaN and infinity are valid TOML and need no error. Mixed-type arrays are legal in TOML 1.0.

### Pitfall 4: OpenCode V1 `permission` semantics (verified against v1.19.6 source and V1 docs)

- Last matching rule wins; no match means `ask`. `findLast` over the flattened rules; rules keep object key order (`packages/opencode/src/permission/index.ts`, fetched from `sst/opencode` tag v1.19.6).
- Agent permission is appended after defaults and global config, not a replacement: `item.permission = Permission.merge(item.permission, Permission.fromConfig(value.permission ?? {}))` (`src/agent/agent.ts`). V1 docs: "Agent permissions are merged with the global config, and agent rules take precedence" (https://opencode.ai/v1/docs/permissions/). The opencode.ai/docs page now describes V2 (default `external_directory` allow); do not cite it for V1.
- String value gets pattern `*`; object value gets per-pattern rules (`fromConfig`). Default `.env` rules sit under `read`: `*.env: ask`, `*.env.*: ask`, `*.env.example: allow` (`agent.ts` defaults). C7 item 4 matches. This closes part of the C7 NEEDS CLARIFICATION.

**G6 (Warn).** C7 emits `"*": deny` first. The permission-name wildcard `*` matches `external_directory`, so the derived agent denies it. V1 defaults are `external_directory: {"*": ask, <whitelist>: allow}` where the whitelist is the truncate dir, tmp, skill dirs and reference dirs (`agent.ts` `whitelistedDirs`). The agent rules come last, so the whitelist allows are overridden. Only `Truncate.GLOB` is re-allowed (final pass skips only an explicit deny whose pattern equals `Truncate.GLOB`, which `*` is not). Effect: a derived agent cannot read skill resources under skill dirs or any path outside the project, where a Claude subagent with `Read` can. C7 lists `external_directory` in its key order but never says which value it gets. Also `question: allow` widens the V1 default (`question: "deny"` in `agent.ts`) for every derived agent; the spec calls it "always allowed anyway", which holds for the build agent only. Fix: C7 item 3 states `external_directory` explicitly. Recommended: `ask` (V1 default for unlisted paths; whitelisted dirs lose their allow, which is a documented cost) or a documented `deny`; and state why `question: allow`. Add both to T16. The `doom_loop: ask` line is right and necessary, since `*: deny` would otherwise turn loop detection into a hard deny. Kilo (`ConfigPermissionV1`) was not read; its check stays in the plan's first pipeline.

### Pitfall 5: prior art for passthrough with consent

| Source | Lesson | Missed by class-by-first-segment? |
|---|---|---|
| Claude Code docs: "plugin subagents don't support the `hooks`, `mcpServers`, or `permissionMode` frontmatter fields", also `initialPrompt` ignored; project-agent hooks need the workspace trust dialog (https://code.claude.com/docs/en/sub-agents) | The vendor treats `permissionMode` as privilege-bearing. C5 lists `permissionMode` harmless for claude, qoder, junie, and Codex `sandbox_mode`, `approval_policy` harmless. A value such as `bypassPermissions`, `danger-full-access` or `never` removes the per-call check that ADR D5's own definition leans on. A field-name table cannot see the value. | Yes (G7) |
| pnpm `allowBuilds` (https://pnpm.io/settings/build) | Default-deny for unreviewed scripts; entries pinned to exact versions (`nx@21.6.4`); `strictDepBuilds` fails the install with non-zero exit. | Version drift and exit code, see below |
| VS Code Workspace Trust (https://code.visualstudio.com/api/extension-guides/workspace-trust) | An omitted declaration means unsupported, so fail-closed. Per-setting list (`restrictedConfigurations`), not per-extension. | No, supports D5 `unknown` |

**G7 (Warn, owner decision).** Make the three value-sensitive fields command-running when their value is in the escalating set, or classify them command-running outright (Antigravity's `commandExecutionPolicy` is already there, so there is precedent in C5). Smallest change: a per-field value predicate beside `native_class` (one extra `fn(&Value) -> bool`), set for `permissionMode` (`bypassPermissions`, `acceptEdits`, `dontAsk`), `sandbox_mode` (`danger-full-access`), `approval_policy` (`never`). Also review `options` and `request` (OpenCode), `model_provider` and `web_search` (Codex): they can redirect model or network traffic, which the ADR definition counts ("a network endpoint"). Their contents were not verified here.

**G8 (Suggest).** pnpm pins exact versions and fails the install; D5 accepts "a version that adds a second gated field does not ask" (ADR D5, residual I5) and skips with exit 0. For CI, `grim install --format json` already reports `skipped`; add one docs sentence telling pipelines to assert zero `skipped` rows, or give `--locked` a non-zero exit on a gated skip. Not a blocker; hooks behave the same.

## Sources

- `serde_yaml-0.9.34+deprecated` in `~/.cargo/registry/src`: `src/de.rs`, `src/ser.rs`, `src/mapping.rs`, `src/value/mod.rs`, `src/value/de.rs`, `src/libyaml/emitter.rs`
- `toml-1.2.3+spec-1.1.0`: `Cargo.toml`, `src/map.rs`, `src/ser/document/map.rs`
- Repo: `src/install/render.rs:738`, `src/install/vendor_codex.rs:99`, `src/install/vendor_opencode.rs:768`, `src/telemetry/layer.rs:297`, `Cargo.toml:48,62,67`
- https://raw.githubusercontent.com/sst/opencode/v1.19.6/packages/opencode/src/agent/agent.ts
- https://raw.githubusercontent.com/sst/opencode/v1.19.6/packages/opencode/src/permission/index.ts
- https://raw.githubusercontent.com/sst/opencode/v1.19.6/packages/opencode/src/config/config.ts (legacy `tools` to `permission`, explicit `permission` wins)
- https://opencode.ai/v1/docs/permissions/ and https://opencode.ai/docs/permissions/ (V2)
- https://code.claude.com/docs/en/sub-agents, https://pnpm.io/settings/build, https://code.visualstudio.com/api/extension-guides/workspace-trust

## Durable search terms

serde_yaml RepetitionLimitExceeded; serde_yaml apply_merge; YAML 1.1 Norway problem frontmatter; toml preserve_order BTreeMap Table; toml_edit DocumentMut order; opencode Permission.fromConfig findLast; opencode external_directory whitelistedDirs; Claude plugin subagents permissionMode ignored; pnpm allowBuilds strictDepBuilds; VS Code restrictedConfigurations
