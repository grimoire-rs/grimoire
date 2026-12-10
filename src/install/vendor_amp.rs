// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The Grimoire Authors

//! Amp's vendor strategy: shared-pool skills + MCP; rules and agents declined.
//!
//! Amp mapping (`adr_vendor_wave_expansion.md`; live-verified 2026-07-19, re-verified 2026-09-27,
//! `research_vendor_verification_zed_amp.md`):
//!
//! - **Skills**: the shared `.agents/skills` pool (project
//!   `<ws>/.agents/skills`, global `$HOME/.agents/skills`). Amp scans three
//!   global skill dirs in precedence order — `~/.config/agents/skills`
//!   (highest), `~/.agents/skills`, `~/.config/amp/skills` — and grim writes
//!   the **middle** one. That directory is genuinely read; this is not a
//!   visibility gap. It loses only a *name collision* against a skill the
//!   user placed in `~/.config/agents/skills` by hand.
//!
//!   Deliberately **not** moved up. `~/.config/agents/skills` is a distinct
//!   physical path, so writing there would take Amp out of the one shared
//!   pool tree that Codex/Gemini/Zed/Amp dedup onto — breaking the
//!   one-path/N-outputs shape the prune refcount guard depends on, and
//!   needing a per-vendor pool root the `AnchorRoots` table has no field for.
//!   It would also relocate every already-installed Amp skill to win a tie
//!   that only a hand-placed duplicate can trigger. Documented instead;
//!   revisit with the `shared_skills` opt-in, which is where a per-vendor
//!   pool root belongs.
//! - **Rules**: **declined**. AGENTS.md (→AGENT.md→CLAUDE.md) only; wave-2
//!   adds `@`-mention + `globs:` frontmatter scoped injection.
//! - **Agents**: **declined**. Subagents are runtime-spawned, no file format.
//! - **MCP**: project `.amp/settings.json` (workspace tier, merged over
//!   global) / global `~/.config/amp/settings.json`, key **`"amp.mcpServers"`**
//!   (literal dotted JSON key, pointer-safe); env refs `${VAR_NAME}`;
//!   `json_splice`.
//! - **Settings**: global only, the same `settings.json[c]` the global MCP
//!   entry edits. Every key is one flat dotted member (`/amp.showCosts`), and
//!   which of `settings.json` and `settings.jsonc` wins upstream is unstated,
//!   so grim edits the `.jsonc` when one exists, as for MCP.
//!
//! `$AMP_SETTINGS_FILE` is **contested, not confirmed wrong** (wave-0 V1,
//! 2026-07-26). grim does not honor it, and that stays unchanged — but the
//! statement above this line is "unresolved", NOT "the variable does not
//! exist". Amp's Owner's Manual (ampcode.com/manual) omits it and gives
//! `--settings-file <path>` as the documented mechanism, while documenting
//! `AMP_SKIP_UPDATE_CHECK`, `AMP_FORCE_BEL`, `AMP_REMOTE_CONTROL_TERMINAL` and
//! the proxy vars — so the silence carries weight. Against that, a third-party
//! **string extraction from Amp's real shipped bundle** (`ben-vargas/ai-amp-cli`,
//! build `0.0.1777185893-gae6d40`, 2026-04-26) lists `AMP_SETTINGS_FILE` among
//! its env vars. That is existence-only evidence from the binary, not a doc
//! claim, and it outranks the community guides.
//!
//! Not implemented because **no source addresses precedence** against
//! `.amp/settings.json` and the global file, and file-vs-directory semantics
//! are unaddressed everywhere — shipping a behaviour change on that is a coin
//! flip. Two community sources (`ampcode/amp-examples-and-guides`,
//! `lfglabs-dev/awesome-amp-code`) also assert it; two verification agents
//! independently hit the same `export AMP_SETTINGS_FILE=…` line, which is one
//! source found twice, not corroboration. Settling this needs a real `amp` run.
//!
//! Global settings honor `$XDG_CONFIG_HOME` (falling back to `~/.config`) on
//! every platform — that describes **grim's** resolution, not a documented Amp
//! behaviour. [`amp_root`] has no `%APPDATA%` arm, so on Windows the root is
//! `$XDG_CONFIG_HOME|%USERPROFILE%\.config\amp` rather than a native Windows
//! location. Pre-existing and untouched here.
//!
//! Whether Amp reads `$XDG_CONFIG_HOME` **at all, on any platform**, is
//! **unresolved at every evidence tier** (wave-0 V3). Source-tier verification
//! is *unachievable*: the CLI ships as a compiled binary, the npm package is a
//! stub, and there is no public repo. The full 1724-line manual was grepped for
//! "XDG" — zero matches — and it documents `~/.config/amp/` identically for
//! macOS and Linux. Zed's macOS divergence is source-confirmed and fixed in
//! [`super::vendor_zed::zed_root`]; Amp is deliberately left on the shared
//! [`xdg_config_dir`](super::vendor::xdg_config_dir), because making that
//! helper platform-aware would move Amp's macOS resolution on zero evidence.
//! Settling it needs `XDG_CONFIG_HOME=/tmp/x amp …` on a Mac.
//!
//! **Noise flag:** search summaries circulate a phrase reading "(or
//! `$XDG_CONFIG_HOME/amp/settings.json` if defined)" as though quoting Amp's
//! docs. It appears in neither the raw manual nor the community README. Do not
//! cite it as evidence.

use crate::install::native::RenderContext;
use std::path::{Path, PathBuf};

use crate::config::scope::ConfigScope;
use crate::oci::ArtifactKind;
use crate::skill::agent_frontmatter::ParsedAgent;
use crate::skill::rule_frontmatter::ParsedRule;

use super::render::{self, RenderError, RenderedDoc};
use super::vendor::MergeClass::Scalar;
use super::vendor::SettingsScopes::GlobalOnly;
use super::vendor::SettingsValueType as Ty;
use super::vendor::{KindSupport, SettingsField, Vendor, global_skills_root, home_dir, xdg_config_dir};

/// Amp.
pub struct AmpVendor;

/// Amp's settings keys, from `research_upstream_other_harnesses_settings_20261105.md`.
/// Each pointer has one segment: the dot is part of the member's name.
const AMP_SETTINGS_FIELDS: &[SettingsField] = &[
    SettingsField::new("/amp.showCosts", Ty::Bool, Scalar, GlobalOnly),
    SettingsField::new("/amp.notifications.enabled", Ty::Bool, Scalar, GlobalOnly),
    SettingsField::new("/amp.terminal.copyOnSelect", Ty::Bool, Scalar, GlobalOnly),
    SettingsField::new("/amp.terminal.detailsExpandedByDefault", Ty::Bool, Scalar, GlobalOnly),
    SettingsField::new("/amp.thread.autoArchiveOnQuit", Ty::Bool, Scalar, GlobalOnly),
    SettingsField::new(
        "/amp.updates.mode",
        Ty::Enum(&["auto", "warn", "disabled"]),
        Scalar,
        GlobalOnly,
    ),
    SettingsField::new("/amp.git.commit.ampThread.enabled", Ty::Bool, Scalar, GlobalOnly),
    SettingsField::new("/amp.git.commit.coauthor.enabled", Ty::Bool, Scalar, GlobalOnly),
];

impl Vendor for AmpVendor {
    fn name(&self) -> &'static str {
        "amp"
    }

    fn root_dir(&self) -> &'static str {
        ".amp"
    }

    fn kind_support(&self, kind: ArtifactKind) -> KindSupport {
        // Rules declined (AGENTS.md; `globs` frontmatter scopes only @-mentioned
        // files, re-verified 2026-11-16, no rule-file target); agents declined
        // (runtime-spawned, no file format).
        match kind {
            ArtifactKind::Rule | ArtifactKind::Agent => KindSupport::Declined,
            // Only Claude and OpenCode host a mod.
            ArtifactKind::Mod => KindSupport::Declined,
            _ => KindSupport::Native,
        }
    }

    fn detect(&self, workspace: &Path, scope: ConfigScope) -> bool {
        match scope {
            ConfigScope::Project => workspace.join(".amp").exists(),
            ConfigScope::Global => amp_root(xdg_config_dir()).is_some_and(|p| p.exists()),
        }
    }

    fn skills_root(&self, workspace: &Path, scope: ConfigScope) -> PathBuf {
        match scope {
            ConfigScope::Project => workspace.join(".agents").join("skills"),
            ConfigScope::Global => {
                global_skills_root(home_dir()).unwrap_or_else(|| workspace.join(".agents").join("skills"))
            }
        }
    }

    fn rule_path(&self, workspace: &Path, scope: ConfigScope, name: &str) -> PathBuf {
        // Dead path: `kind_support` declines `Rule`. Defensive location.
        amp_scope_root(workspace, scope)
            .join("rules")
            .join(format!("{name}.md"))
    }

    fn agent_path(&self, workspace: &Path, scope: ConfigScope, name: &str) -> PathBuf {
        // Dead path: `kind_support` declines `Agent`. Defensive location.
        amp_scope_root(workspace, scope)
            .join("agents")
            .join(format!("{name}.md"))
    }

    fn mcp_config_path(&self, workspace: &Path, scope: ConfigScope) -> Option<PathBuf> {
        // Amp reads both `settings.json` and `settings.jsonc`
        // (`research_vendor_verification_zed_amp.md:43`) — the same
        // dual-spelling shape as OpenCode, so both go through one helper.
        Some(super::json_config::prefer_jsonc(
            &amp_scope_root(workspace, scope),
            "settings",
        ))
    }

    fn mcp_entry(
        &self,
        scope: ConfigScope,
        name: &str,
        descriptor: &crate::oci::mcp::McpDescriptor,
    ) -> Option<(String, serde_json::Value)> {
        use crate::oci::mcp::McpTransport;

        // Amp's `settings.json` reads `${VAR_NAME}` natively — identical to
        // grim's canonical `${VAR}`, so every string value passes through
        // verbatim. A structured oauth block is auth-critical and has no
        // `amp.mcpServers` target (its shape ≠ grim's `McpOAuth`), so the
        // whole descriptor is skipped with a warning rather than writing an
        // entry that silently drops the auth.
        let s = &descriptor.server;
        if s.oauth.is_some() {
            tracing::warn!("mcp server '{name}' skipped for amp ({scope}): amp.mcpServers has no oauth surface");
            return None;
        }
        let mut entry = serde_json::Map::new();
        match s.transport {
            // stdio → `command` (+`args`, +`env`). A `${VAR}` in `env` is a
            // native OS environment reference the launched subprocess
            // resolves — passed through verbatim.
            McpTransport::Stdio => {
                entry.insert("command".into(), serde_json::json!(s.command));
                if !s.args.is_empty() {
                    entry.insert("args".into(), serde_json::json!(s.args));
                }
                if !s.env.is_empty() {
                    entry.insert("env".into(), serde_json::json!(s.env));
                }
            }
            // WebSocket transport has no `amp.mcpServers` mapping — skip with
            // a warning (the installer records zero outputs for a `None`).
            McpTransport::Ws => {
                tracing::warn!("mcp server '{name}' skipped for amp ({scope}): amp.mcpServers has no ws transport");
                return None;
            }
            // Both remote transports use a single `url` key (no sse/http
            // split); `headers` carry through with native `${VAR_NAME}` refs.
            McpTransport::Http | McpTransport::Sse => {
                entry.insert("url".into(), serde_json::json!(s.url));
                if !s.headers.is_empty() {
                    entry.insert("headers".into(), serde_json::json!(s.headers));
                }
            }
        }
        // Refinements (`timeout`/`always_load`/`headers_helper`/`cwd`) are
        // dropped — pure refinements with nothing auth-critical, per the
        // sibling shared-pool conventions. The container is the literal
        // single dotted key `amp.mcpServers` (a `.` is not a JSON Pointer
        // separator, so this is one key, not a nested `amp` → `mcpServers`).
        Some((format!("/amp.mcpServers/{name}"), serde_json::Value::Object(entry)))
    }

    fn settings_fields(&self) -> &'static [SettingsField] {
        AMP_SETTINGS_FIELDS
    }

    fn settings_config_path(&self, _workspace: &Path, scope: ConfigScope) -> Option<PathBuf> {
        global_settings_path(scope, amp_root(xdg_config_dir()))
    }

    fn skill_index(&self, doc: &str, ctx: &RenderContext) -> Result<Option<RenderedDoc>, RenderError> {
        // Vendor-aware renderer against an EMPTY registry: byte-identical to
        // the vendor-less universal render, so the shared `.agents/skills` file
        // stays vendor-independent (pinned by
        // `pool_vendors_render_byte_identical_skill_bytes`, which compares
        // `.document`). What the universal renderer cannot do is warn: it
        // returns `warnings: Vec::new()` unconditionally, so an unknown `amp.*`
        // key would vanish with no diagnostic. Warnings never reach disk.
        render::render_skill_doc(doc, self, ctx)
    }

    fn rule_index(
        &self,
        _parsed: &ParsedRule,
        _scope: ConfigScope,
        _pinned: &str,
        _ctx: &RenderContext,
    ) -> Result<Option<RenderedDoc>, RenderError> {
        // Never called: rules are skipped at the `kind_support` gate.
        Ok(None)
    }

    fn agent_index(
        &self,
        _parsed: &ParsedAgent,
        _pinned: &str,
        _ctx: &RenderContext,
    ) -> Result<Option<RenderedDoc>, RenderError> {
        // Never called: agents are skipped at the `kind_support` gate.
        Ok(None)
    }
}

/// Amp's config root for a scope (hosts `settings.json`): the project `.amp`
/// dir (workspace tier, merged over global), or the native
/// `$XDG_CONFIG_HOME|~/.config/amp` root (falling back to the workspace
/// layout when neither resolves). Skills do NOT root here — they follow the
/// shared `.agents/skills`.
fn amp_scope_root(workspace: &Path, scope: ConfigScope) -> PathBuf {
    match scope {
        ConfigScope::Project => workspace.join(".amp"),
        ConfigScope::Global => amp_root(xdg_config_dir()).unwrap_or_else(|| workspace.join(".amp")),
    }
}

/// Amp's user-level config root `$XDG_CONFIG_HOME|~/.config/amp`.
/// `$AMP_SETTINGS_FILE` does not exist upstream. The
/// [`PathAnchor`](super::path_anchor) `AmpRoot` anchor is rooted here. Skills
/// follow the shared `$HOME/.agents/skills`.
pub(crate) fn amp_root(xdg_config: Option<PathBuf>) -> Option<PathBuf> {
    xdg_config.map(|c| c.join("amp"))
}

/// The global MCP file under the resolved `root`, by the same `.jsonc`-first
/// choice. `None` at project scope, where `.amp/settings.json` is a
/// repository file, and `None` with no root: never the workspace stand-in
/// [`amp_scope_root`] falls back to.
fn global_settings_path(scope: ConfigScope, root: Option<PathBuf>) -> Option<PathBuf> {
    match scope {
        ConfigScope::Project => None,
        ConfigScope::Global => root.map(|root| super::json_config::prefer_jsonc(&root, "settings")),
    }
}

#[cfg(test)]
mod tests {
    //! Specification tests for Amp — skills + MCP only; rules and agents
    //! declined (`adr_vendor_wave_expansion.md` +
    //! `research_vendor_verification_zed_amp.md`).
    use super::*;
    use crate::oci::mcp::McpDescriptor;

    // ── kind_support: rules + agents declined ──

    #[test]
    fn kind_support_declines_rule_and_agent() {
        assert_eq!(AmpVendor.kind_support(ArtifactKind::Skill), KindSupport::Native);
        assert_eq!(AmpVendor.kind_support(ArtifactKind::Mcp), KindSupport::Native);
        assert_eq!(
            AmpVendor.kind_support(ArtifactKind::Rule),
            KindSupport::Declined,
            "AGENTS.md only, no scoping"
        );
        assert_eq!(
            AmpVendor.kind_support(ArtifactKind::Agent),
            KindSupport::Declined,
            "runtime-spawned, no file format"
        );
    }

    // ── detect: project scope follows `.amp`; global scope follows amp_root ──

    #[test]
    fn detect_project_scope_follows_dot_amp_dir() {
        let tmp = tempfile::tempdir().unwrap();
        let w = tmp.path();
        assert!(!AmpVendor.detect(w, ConfigScope::Project), "absent .amp ⇒ not detected");
        std::fs::create_dir_all(w.join(".amp")).unwrap();
        assert!(AmpVendor.detect(w, ConfigScope::Project), "present .amp ⇒ detected");
    }

    #[test]
    fn detect_global_scope_existence_permutations_via_amp_root() {
        // `AmpVendor::detect`'s Global arm is exactly
        // `amp_root(xdg_config_dir()).is_some_and(|p| p.exists())`. Fabricating
        // `XDG_CONFIG_HOME`/`HOME` permutations in-process is not possible
        // here: Rust 2024 makes `std::env::set_var` `unsafe`, and this crate
        // `forbid`s `unsafe_code` crate-wide (see `vendor_codex.rs`'s
        // `detect_global_scope_existence_permutations_via_codex_root` for the
        // same precedent). This proves the piece the pure `amp_root`
        // resolution does not: the trailing `.exists()` dir-presence check,
        // across both an XDG_CONFIG_HOME-unset (`~/.config` fallback value)
        // and an XDG_CONFIG_HOME-set (custom dir) resolved value — the most
        // error-prone root among the wave-1 vendors.
        let tmp = tempfile::tempdir().unwrap();
        let fallback = tmp.path().join("home").join(".config"); // unset ⇒ ~/.config fallback
        let custom = tmp.path().join("custom-xdg"); // set ⇒ a custom XDG_CONFIG_HOME

        // Unset: fallback root absent ⇒ not detected yet.
        let root = amp_root(Some(fallback.clone())).unwrap();
        assert!(!root.exists(), "absent ~/.config/amp must not exist yet: {root:?}");
        std::fs::create_dir_all(&root).unwrap();
        assert!(root.exists(), "present ~/.config/amp now exists");

        // Set: a custom XDG_CONFIG_HOME root absent ⇒ not detected yet,
        // independent of the fallback resolved above.
        let overridden = amp_root(Some(custom.clone())).unwrap();
        assert!(
            !overridden.exists(),
            "absent custom XDG_CONFIG_HOME/amp must not exist yet: {overridden:?}"
        );
        std::fs::create_dir_all(&overridden).unwrap();
        assert!(overridden.exists());

        // Neither XDG_CONFIG_HOME nor $HOME resolvable ⇒ no root at all.
        assert_eq!(amp_root(None), None);
    }

    // ── mcp_entry: literal dotted `"amp.mcpServers"` key ──

    #[test]
    fn mcp_entry_uses_literal_dotted_amp_mcp_servers_key() {
        // The container is the literal single dotted JSON key
        // `"amp.mcpServers"` (pointer-safe: a `.` is not a JSON Pointer
        // separator), NOT a nested `amp` → `mcpServers` object.
        let d = McpDescriptor::from_toml_str(
            "description = \"d\"\n[server]\ntransport = \"stdio\"\ncommand = \"grim\"\nargs = [\"mcp\"]",
        )
        .unwrap();
        let (pointer, value) = AmpVendor
            .mcp_entry(ConfigScope::Project, "grim", &d)
            .expect("stdio registers");
        assert_eq!(
            pointer, "/amp.mcpServers/grim",
            "single dotted key, not a nested `/amp/mcpServers/` pointer"
        );
        assert_eq!(value["command"], "grim");
        assert_eq!(value["args"][0], "mcp");
    }

    #[test]
    fn mcp_entry_passes_env_refs_through_unchanged() {
        // Amp reads `${VAR_NAME}` natively — passthrough, no translation.
        let d = McpDescriptor::from_toml_str(
            "description = \"d\"\n[server]\ntransport = \"stdio\"\ncommand = \"grim\"\nenv = { TOKEN = \"${GITHUB_TOKEN}\" }",
        )
        .unwrap();
        let (_, value) = AmpVendor
            .mcp_entry(ConfigScope::Project, "grim", &d)
            .expect("stdio registers");
        assert_eq!(
            value["env"]["TOKEN"], "${GITHUB_TOKEN}",
            "`${{VAR_NAME}}` passthrough, not translated: {value}"
        );
    }

    #[test]
    fn mcp_entry_declines_oauth_and_ws() {
        let oauth = McpDescriptor::from_toml_str(
            "description = \"d\"\n[server]\ntransport = \"http\"\nurl = \"https://x\"\n[server.oauth]\nclient_id = \"c\"",
        )
        .unwrap();
        assert!(
            AmpVendor.mcp_entry(ConfigScope::Project, "m", &oauth).is_none(),
            "oauth skipped"
        );
        let ws =
            McpDescriptor::from_toml_str("description = \"d\"\n[server]\ntransport = \"ws\"\nurl = \"wss://x/socket\"")
                .unwrap();
        assert!(
            AmpVendor.mcp_entry(ConfigScope::Project, "m", &ws).is_none(),
            "ws skipped"
        );
    }

    #[test]
    fn mcp_entry_drops_refinement_fields() {
        // Refinements (`timeout`/`always_load`/`headers_helper`/`cwd`) are
        // dropped — nothing auth-critical is lost. Mirrors
        // vendor_copilot.rs::mcp_entry_drops_refinement_fields.
        let d = McpDescriptor::from_toml_str(
            "description = \"d\"\n[server]\ntransport = \"stdio\"\ncommand = \"grim\"\ntimeout = 7000\ncwd = \"./srv\"\nalways_load = true\n",
        )
        .unwrap();
        let (_, value) = AmpVendor.mcp_entry(ConfigScope::Project, "m", &d).unwrap();
        for key in ["timeout", "cwd", "always_load", "alwaysLoad", "headersHelper"] {
            assert!(value.get(key).is_none(), "no Amp target for '{key}': {value}");
        }
    }

    #[test]
    fn mcp_entry_is_deterministic() {
        let d =
            McpDescriptor::from_toml_str("description = \"d\"\n[server]\ntransport = \"stdio\"\ncommand = \"grim\"")
                .unwrap();
        let a = AmpVendor.mcp_entry(ConfigScope::Project, "m", &d).unwrap();
        let b = AmpVendor.mcp_entry(ConfigScope::Project, "m", &d).unwrap();
        assert_eq!(a, b, "regeneration must be byte-identical");
    }

    // ── mcp_config_path: existing settings.jsonc is honored ──
    //
    // Amp reads both `.amp/settings.json` and `.amp/settings.jsonc`
    // (`research_vendor_verification_zed_amp.md:43`). Hardcoding `settings.json`
    // writes a competing sibling beside a user's `.jsonc`; the path must select
    // an existing `.jsonc` (preferring it when both exist), else `settings.json`.

    #[test]
    fn mcp_config_path_defaults_to_settings_json_for_fresh_install() {
        let dir = tempfile::tempdir().unwrap();
        let got = AmpVendor
            .mcp_config_path(dir.path(), ConfigScope::Project)
            .expect("amp always has an mcp config path");
        assert_eq!(
            got,
            dir.path().join(".amp").join("settings.json"),
            "with neither file present, a fresh install lands settings.json"
        );
    }

    #[test]
    fn mcp_config_path_selects_existing_jsonc() {
        let dir = tempfile::tempdir().unwrap();
        let amp = dir.path().join(".amp");
        std::fs::create_dir_all(&amp).unwrap();
        std::fs::write(amp.join("settings.jsonc"), "{\n  // user comment\n}\n").unwrap();
        let got = AmpVendor.mcp_config_path(dir.path(), ConfigScope::Project).unwrap();
        assert_eq!(
            got,
            amp.join("settings.jsonc"),
            "an existing settings.jsonc is edited in place, not shadowed by a settings.json sibling"
        );
    }

    #[test]
    fn mcp_config_path_uses_json_when_only_json_exists() {
        let dir = tempfile::tempdir().unwrap();
        let amp = dir.path().join(".amp");
        std::fs::create_dir_all(&amp).unwrap();
        std::fs::write(amp.join("settings.json"), "{}\n").unwrap();
        let got = AmpVendor.mcp_config_path(dir.path(), ConfigScope::Project).unwrap();
        assert_eq!(got, amp.join("settings.json"));
    }

    #[test]
    fn mcp_config_path_prefers_jsonc_when_both_exist() {
        let dir = tempfile::tempdir().unwrap();
        let amp = dir.path().join(".amp");
        std::fs::create_dir_all(&amp).unwrap();
        std::fs::write(amp.join("settings.json"), "{}\n").unwrap();
        std::fs::write(amp.join("settings.jsonc"), "{\n  // comment\n}\n").unwrap();
        let got = AmpVendor.mcp_config_path(dir.path(), ConfigScope::Project).unwrap();
        assert_eq!(
            got,
            amp.join("settings.jsonc"),
            "when both spellings exist the comment-bearing .jsonc wins (documented policy)"
        );
    }

    // ── settings: global only, flat dotted members ──

    #[test]
    fn settings_rows_match_the_key_list() {
        use crate::install::vendor::MergeClass::Scalar;
        use crate::install::vendor::SettingsScopes::GlobalOnly;
        use crate::install::vendor::SettingsValueType as Ty;

        let rows: Vec<_> = AmpVendor
            .settings_fields()
            .iter()
            .map(|field| (field.pointer, field.ty, field.merge, field.scopes))
            .collect();
        assert_eq!(
            rows,
            vec![
                ("/amp.showCosts", Ty::Bool, Scalar, GlobalOnly),
                ("/amp.notifications.enabled", Ty::Bool, Scalar, GlobalOnly),
                ("/amp.terminal.copyOnSelect", Ty::Bool, Scalar, GlobalOnly),
                ("/amp.terminal.detailsExpandedByDefault", Ty::Bool, Scalar, GlobalOnly),
                ("/amp.thread.autoArchiveOnQuit", Ty::Bool, Scalar, GlobalOnly),
                (
                    "/amp.updates.mode",
                    Ty::Enum(&["auto", "warn", "disabled"]),
                    Scalar,
                    GlobalOnly
                ),
                ("/amp.git.commit.ampThread.enabled", Ty::Bool, Scalar, GlobalOnly),
                ("/amp.git.commit.coauthor.enabled", Ty::Bool, Scalar, GlobalOnly),
            ]
        );
    }

    #[test]
    fn settings_rows_narrow_nothing_and_require_nothing() {
        for field in AmpVendor.settings_fields() {
            assert_eq!(field.map_keys, None, "{}", field.pointer);
            assert_eq!(field.project_values, None, "{}", field.pointer);
            assert!(!field.required_by_client, "{}", field.pointer);
        }
    }

    /// A dot is not an RFC 6901 separator: each pointer names one member whose
    /// name keeps its dots, never a nested `amp` object.
    #[test]
    fn settings_pointer_keeps_the_dot_inside_one_segment() {
        for field in AmpVendor.settings_fields() {
            let name = field.pointer.trim_start_matches('/');
            assert_eq!(
                crate::install::json_splice::split_pointer_path(field.pointer),
                Some(vec![name.to_string()]),
                "{}",
                field.pointer
            );
            assert_eq!(crate::oci::settings::segment_at(field, 0), Some(name));
            assert_eq!(crate::oci::settings::segment_at(field, 1), None);
        }
        let path = crate::install::json_splice::split_pointer_path("/amp.showCosts").unwrap();
        let spliced = crate::install::json_splice::upsert_member_at("{}\n", &path, &serde_json::json!(false)).unwrap();
        let crate::install::json_splice::Splice::Changed(text) = spliced else {
            panic!("an empty object gains the member");
        };
        let doc: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(doc, serde_json::json!({"amp.showCosts": false}));
    }

    /// The author quotes the dotted key; a bare one is TOML's nested table,
    /// which names no Amp key and is refused.
    #[test]
    fn settings_document_takes_the_quoted_dotted_key_only() {
        use crate::oci::settings::SettingsDocument;

        let quoted = "description = \"d\"\n[amp]\n\"amp.showCosts\" = false\n\"amp.updates.mode\" = \"warn\"\n";
        let (document, _) = SettingsDocument::from_toml_str_with_requires(quoted).unwrap();
        assert_eq!(
            serde_json::Value::Object(document.vendors["amp"].clone()),
            serde_json::json!({"amp.showCosts": false, "amp.updates.mode": "warn"})
        );
        let nested = "description = \"d\"\n[amp]\namp.showCosts = false\n";
        assert!(SettingsDocument::from_toml_str_with_requires(nested).is_err());
        let off_list = "description = \"d\"\n[amp]\n\"amp.updates.mode\" = \"never\"\n";
        assert!(SettingsDocument::from_toml_str_with_requires(off_list).is_err());
    }

    #[test]
    fn settings_path_has_no_answer_at_project_scope() {
        let root = Some(PathBuf::from("/xdg/amp"));
        assert_eq!(global_settings_path(ConfigScope::Project, root), None);
        assert_eq!(
            AmpVendor.settings_config_path(Path::new("/w"), ConfigScope::Project),
            None
        );
    }

    /// The global MCP file, chosen the same way, and no file when no root
    /// resolves: the workspace stand-in MCP falls back to is a tracked file.
    #[test]
    fn settings_path_at_global_scope_is_the_global_mcp_file() {
        let dir = tempfile::tempdir().unwrap();
        let root = amp_root(Some(dir.path().to_path_buf())).unwrap();
        assert_eq!(
            global_settings_path(ConfigScope::Global, Some(root.clone())),
            Some(root.join("settings.json"))
        );
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("settings.jsonc"), "{\n  // user comment\n}\n").unwrap();
        assert_eq!(
            global_settings_path(ConfigScope::Global, Some(root.clone())),
            Some(root.join("settings.jsonc"))
        );
        assert_eq!(global_settings_path(ConfigScope::Global, amp_root(None)), None);
    }

    #[test]
    fn settings_format_is_json() {
        assert_eq!(
            AmpVendor.settings_config_format(),
            crate::install::vendor::McpConfigFormat::Json
        );
    }
}
