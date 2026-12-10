// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The Grimoire Authors

//! OpenAI Codex's vendor strategy: universal skills, TOML agents, no rules.
//! Mapping verified 2026-09-27 against Codex CLI 0.157.1 (`rust-v0.157.1`); re-checked
//! 2026-11-16, 0.158 to 0.169 touch no skill, agent, MCP or rules key.
//!
//! Codex reads only the universal agentskills `SKILL.md` fields and
//! auto-discovers skills from the cross-vendor open standard directory
//! (`.agents/skills/<name>/` — project `<repo>/.agents/skills`, global
//! `$HOME/.agents/skills`, **independent of `$CODEX_HOME`**), so its skill
//! registry is empty and the render matches OpenCode's universal shape
//! (developers.openai.com/codex/skills).
//!
//! Codex subagents are auto-discovered TOML files at `.codex/agents/<name>.toml`
//! — the **first TOML-emitting vendor**. The native keys are `name`,
//! `description`, `developer_instructions` (= the grim agent body) and an
//! optional `model` (developers.openai.com/codex/subagents).
//!
//! Codex has **no native rule target**: AGENTS.md is always-on and
//! directory-granular with no path-glob / `applyTo` scoping anywhere
//! (upstream hooks now accept `additionalContext` — openai/codex#20692 —
//! but that still cannot express path-glob-scoped rules).
//! So [`CodexVendor::kind_support`] declines [`ArtifactKind::Rule`] and the
//! installer warns + skips rather than writing an inert file.
//!
//! MCP registration writes into `config.toml` under [`Self::mcp_config_path`]
//! — project `<workspace>/.codex/config.toml`, global `$CODEX_HOME|~/.codex`
//! — the first TOML-formatted vendor MCP config (see
//! [`super::toml_splice`]). [`Vendor::mcp_entry`] maps stdio →
//! `command`/`args`/`env` and HTTP/SSE → `url` under `mcp_servers.<name>`,
//! and the descriptor's millisecond `timeout` → `startup_timeout_ms` on both.
//! A stdio `env` value is written **verbatim** — a literal `${VAR}` is the
//! launched subprocess's OS environment assignment (the same passthrough
//! Claude/OpenCode give it), not something grim or Codex substitutes.
//! HTTP/SSE `headers` map onto Codex's three upstream header surfaces:
//! a plain value → `http_headers`, a whole-value `${VAR}` →
//! `env_http_headers`, and `Authorization: Bearer ${VAR}` →
//! `bearer_token_env_var`. A header embedding an env ref in surrounding
//! text (or carrying several refs) has no faithful target, so that
//! descriptor is skipped with a warning — grim never writes a broken
//! literal and never inlines a secret.

use crate::install::native::RenderContext;
use std::path::{Path, PathBuf};

use crate::config::scope::ConfigScope;
use crate::oci::ArtifactKind;
use crate::oci::hook::{HookCommand, HookRegistration, HookSurface};
use crate::skill::agent_frontmatter::ParsedAgent;
use crate::skill::rule_frontmatter::ParsedRule;

use super::hook_command::{CommandForm, HostOs, WindowsShell};
use super::render::{self, RenderError, RenderedDoc};
use super::vendor::MergeClass::{Map, OwnFile, Scalar, Set};
use super::vendor::SettingsScopes::GlobalOnly;
use super::vendor::SettingsValueType as Ty;
use super::vendor::{
    FieldType, KindSupport, KnownField, McpConfigFormat, SettingsField, Vendor, env_dir, global_skills_root, home_dir,
    toml_provenance,
};

/// OpenAI Codex CLI.
pub struct CodexVendor;

/// `codex.*` agent fields → native Codex subagent TOML keys
/// (developers.openai.com/codex/config — model knobs). `model` shadows the
/// projected canonical common field — the per-vendor override escape hatch.
/// Object-valued fields are deliberately absent: they cannot be expressed
/// as a single string metadata value.
pub const CODEX_AGENT_FIELDS: &[KnownField] = &[
    KnownField {
        field: "model",
        native: "model",
        ty: FieldType::String,
    },
    KnownField {
        field: "reasoning-effort",
        native: "model_reasoning_effort",
        ty: FieldType::Enum(&[
            "ultra",
            "max",
            "xhigh",
            "high",
            "medium",
            "low",
            "minimal",
            "none",
            "persistent",
        ]),
    },
    KnownField {
        field: "sandbox-mode",
        native: "sandbox_mode",
        ty: FieldType::Enum(&["read-only", "workspace-write", "danger-full-access"]),
    },
];

/// A Codex subagent TOML table. Field order is the emitted key order
/// (`toml` serializes a struct in declaration order, deterministically):
/// the identity keys first, the long free-form body last.
#[derive(serde::Serialize)]
struct CodexAgent {
    name: String,
    description: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    model_reasoning_effort: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sandbox_mode: Option<String>,
    developer_instructions: String,
}

/// Codex's settings keys, from the list in `adr_settings_artifact_kind.md`.
const CODEX_SETTINGS_FIELDS: &[SettingsField] = &[
    SettingsField::new("/model", Ty::String, Scalar, GlobalOnly),
    SettingsField::new("/model_reasoning_effort", Ty::String, Scalar, GlobalOnly),
    SettingsField::new(
        "/approval_policy",
        Ty::Enum(&["on-request", "never"]),
        Scalar,
        GlobalOnly,
    ),
    SettingsField::new(
        "/sandbox_mode",
        Ty::Enum(&["read-only", "workspace-write", "danger-full-access"]),
        Scalar,
        GlobalOnly,
    ),
    SettingsField::new("/sandbox_workspace_write/network_access", Ty::Bool, Scalar, GlobalOnly),
    SettingsField::new(
        "/sandbox_workspace_write/writable_roots",
        Ty::StringList,
        Set,
        GlobalOnly,
    ),
    SettingsField::new(
        "/sandbox_workspace_write/exclude_slash_tmp",
        Ty::Bool,
        Scalar,
        GlobalOnly,
    ),
    SettingsField::new(
        "/sandbox_workspace_write/exclude_tmpdir_env_var",
        Ty::Bool,
        Scalar,
        GlobalOnly,
    ),
    SettingsField::new("/default_permissions", Ty::String, Scalar, GlobalOnly),
    SettingsField::new(
        "/permissions/<name>",
        Ty::Atomic {
            keys: &["description", "extends", "filesystem", "network", "workspace_roots"],
        },
        Map,
        GlobalOnly,
    ),
    SettingsField::new(
        "/tui/alternate_screen",
        Ty::Enum(&["auto", "always", "never"]),
        Scalar,
        GlobalOnly,
    ),
    SettingsField::new("/tui/animations", Ty::Bool, Scalar, GlobalOnly),
    SettingsField::new("/tui/auto_recap", Ty::Bool, Scalar, GlobalOnly),
    SettingsField::new("/tui/raw_output_mode", Ty::Bool, Scalar, GlobalOnly),
    SettingsField::new(
        "/history/persistence",
        Ty::Enum(&["save-all", "none"]),
        Scalar,
        GlobalOnly,
    ),
    SettingsField::new("/hide_agent_reasoning", Ty::Bool, Scalar, GlobalOnly),
    SettingsField::new(
        "/marketplaces/<name>",
        Ty::Atomic {
            keys: &["source", "source_type", "ref", "sparse_paths"],
        },
        Map,
        GlobalOnly,
    ),
    // A file grim owns, not a `config.toml` key, so deliberately no pointer a
    // splice could address. `ty` describes one entry of the list.
    SettingsField::new(
        "rules",
        Ty::Atomic {
            keys: &["pattern", "decision", "justification"],
        },
        OwnFile,
        GlobalOnly,
    ),
    SettingsField::new(
        "/file_opener",
        Ty::Enum(&["vscode", "vscode-insiders", "windsurf", "cursor", "none"]),
        Scalar,
        GlobalOnly,
    ),
    SettingsField::new(
        "/tui/notification_method",
        Ty::Enum(&["auto", "osc9", "osc777", "bel"]),
        Scalar,
        GlobalOnly,
    ),
    SettingsField::new(
        "/tui/notification_condition",
        Ty::Enum(&["unfocused", "always"]),
        Scalar,
        GlobalOnly,
    ),
    SettingsField::new(
        "/web_search",
        Ty::Enum(&["disabled", "cached", "indexed", "live"]),
        Scalar,
        GlobalOnly,
    ),
];

/// Native hook events codex documents.
const KNOWN_NATIVE_EVENTS: &[&str] = &[
    "SessionStart",
    "SessionEnd",
    "SubagentStart",
    "PreToolUse",
    "PermissionRequest",
    "PostToolUse",
    "PreModelRequest",
    "PostModelRequest",
    "PreCompact",
    "PostCompact",
    "UserPromptSubmit",
    "SubagentStop",
    "Stop",
    "Interrupt",
];

impl Vendor for CodexVendor {
    fn native_handler_types(&self) -> &'static [&'static str] {
        &["mcp_tool"]
    }

    fn known_native_events(&self) -> &'static [&'static str] {
        KNOWN_NATIVE_EVENTS
    }

    fn name(&self) -> &'static str {
        "codex"
    }

    fn root_dir(&self) -> &'static str {
        ".codex"
    }

    fn kind_support(&self, kind: ArtifactKind) -> KindSupport {
        // Codex has no path-scoped instruction mechanism (no globs/applyTo
        // anywhere; hooks cannot supply file-aware context). Rules are
        // declined — skipped rather than materialized as inert files.
        match kind {
            ArtifactKind::Rule => KindSupport::Declined,
            // Only Claude and OpenCode host a mod.
            ArtifactKind::Mod => KindSupport::Declined,
            _ => KindSupport::Native,
        }
    }

    /// Codex hooks: grim owns `$CODEX_HOME|~/.codex/hooks.json` outright.
    ///
    /// [`HookSurface::OwnFile`] rather than a splice, and that is forced rather
    /// than chosen: Codex's `load_hooks_json` reads **one fixed path with no
    /// glob**, so the file is grim's entirely or not at all. WP-B also executed
    /// what a shared file would cost — one unknown *top-level* key anywhere in
    /// it drops **every** hook in the file, with a single warning line — which
    /// makes co-tenancy a silent-disarm hazard rather than an inconvenience.
    /// (Codex's second surface, an inline `[hooks]` table in `config.toml`, is
    /// deliberately unused for the same reason: grim already splices MCP entries
    /// into that file and must not own the rest of it.)
    ///
    /// Two facts a later reader needs before touching this:
    ///
    /// - **Global scope only** — see [`Self::kind_surface`]. The project surface
    ///   `<cwd>/.codex/hooks.json` *does* load (WP-B verified it; the plan's
    ///   earlier "no surface" phrasing was wrong), and grim still declines it
    ///   because the file is tracked and a committed registration makes the
    ///   executed binary path environment-derived (I1, CWE-426).
    /// - **A correct registration is not yet an armed hook.** Codex requires a
    ///   human to approve hooks in its interactive `/hooks` TUI, there is no
    ///   scripted verb to grant it, and an unapproved hook is skipped
    ///   **silently** — no warning, session looks normal. C-017 models that as a
    ///   distinct state, and the message must tell the user to run `/hooks`;
    ///   reporting it as armed would be the most misleading thing this feature
    ///   could do.
    fn hook_surface(&self) -> Option<HookSurface> {
        Some(HookSurface::OwnFile)
    }

    fn hook_config_path(&self, workspace: &Path, scope: ConfigScope) -> Option<PathBuf> {
        hook_config_path(workspace, scope)
    }

    fn hooks_disabled(&self, scope: ConfigScope) -> Option<bool> {
        let config = settings_config_path(scope, codex_root(env_dir("CODEX_HOME"), home_dir()))?;
        let text = std::fs::read_to_string(config).ok()?;
        super::codex_trust::hooks_feature_disabled(&text)
    }

    /// Shell form through `cmd /C` on Windows, which cannot carry an embedded quote.
    fn hook_command_form(&self, _scope: ConfigScope, _host_os: HostOs) -> CommandForm {
        CommandForm::Shell(WindowsShell::Cmd)
    }

    /// Codex's `hooks.json`: `{"hooks": {"<Event>": [{"matcher": …, "hooks":
    /// [{"type": "command", …}]}]}}` — per-event **matcher groups**, the same
    /// nesting Claude uses, and *not* copilot's flat shape.
    ///
    /// Two constraints from `codex-rs/config/src/hook_config.rs`, both
    /// load-bearing:
    ///
    /// - `HooksFile` is `deny_unknown_fields` at the **top level** and only
    ///   admits `description` and `hooks`, so there is no `version` key and no
    ///   grim marker. One unknown top-level key drops **every** hook in the
    ///   file.
    /// - the authored timeout key is `timeout` (seconds), not `timeoutSec` —
    ///   that spelling exists only in the generated app-server RPC view, a
    ///   different serialization boundary.
    ///
    /// Match-all is the **absent** `matcher` key rather than `*`: `matcher` is
    /// `Option<String>` upstream, and absence is the shape that cannot be
    /// mis-read as a regex.
    ///
    /// One group per registration rather than a merged group per matcher. Codex
    /// keys its *persisted trust* on the positional
    /// `<file>:<event>:<group_index>:<handler_index>`, so any grouping choice is
    /// equally fragile under an edit above grim's entry; one-group-per-row keeps
    /// the document a direct projection of the desired set, which is what makes
    /// a no-change rewrite byte-identical.
    fn hook_file_document(&self, registrations: &[HookRegistration]) -> Option<serde_json::Value> {
        let mut events: serde_json::Map<String, serde_json::Value> = serde_json::Map::new();
        for registration in registrations {
            let handler = if let Some(native) = registration.native_element("timeout") {
                native
            } else if let HookCommand::Shell(command) = &registration.command {
                let mut handler = serde_json::Map::new();
                handler.insert("type".to_string(), serde_json::Value::String("command".to_string()));
                handler.insert("command".to_string(), serde_json::Value::String(command.clone()));
                if let Some(timeout) = registration.timeout {
                    handler.insert("timeout".to_string(), serde_json::Value::from(timeout));
                }
                handler.extend(registration.fields.iter().map(|(k, v)| (k.clone(), v.clone())));
                handler
            } else {
                debug_assert!(false, "codex takes shell-form commands only");
                continue;
            };
            let mut group = serde_json::Map::new();
            if let Some(matcher) = &registration.matcher {
                group.insert("matcher".to_string(), serde_json::Value::String(matcher.clone()));
            }
            group.insert(
                "hooks".to_string(),
                serde_json::Value::Array(vec![serde_json::Value::Object(handler)]),
            );
            events
                .entry(registration.event.clone())
                .or_insert_with(|| serde_json::Value::Array(Vec::new()))
                .as_array_mut()?
                .push(serde_json::Value::Object(group));
        }
        let mut document = serde_json::Map::new();
        document.insert("hooks".to_string(), serde_json::Value::Object(events));
        Some(serde_json::Value::Object(document))
    }

    fn kind_surface(&self, kind: ArtifactKind, scope: ConfigScope) -> bool {
        // ADR amendment A1: hooks are global-scope only here. `.codex/hooks.json`
        // is a TRACKED repository file, so a project registration would put
        // something armable inside a repository (invariant I1, attacker T3) and
        // would name a launcher path the repo's own environment can choose.
        // Expressed through this scope-aware seam — the Junie-rules-at-global
        // mechanism — never by widening `kind_support`, which `Hook` does not
        // resolve through at all (ADR decision A).
        !matches!((kind, scope), (ArtifactKind::Hook, ConfigScope::Project))
    }

    // Skill registry empty: Codex skills are agentskills-universal.

    fn agent_fields(&self) -> &'static [KnownField] {
        CODEX_AGENT_FIELDS
    }

    fn detect(&self, workspace: &Path, scope: ConfigScope) -> bool {
        match scope {
            // Project: a real Codex-user signal is `<ws>/.codex`. The shared
            // `.agents/skills` dir is a weak/cross-vendor marker (like
            // Copilot's bare `.github` caveat), so it does NOT count alone.
            ConfigScope::Project => workspace.join(".codex").exists(),
            // Global: the native `$CODEX_HOME|~/.codex` config root being
            // present marks Codex as a configured client on this machine.
            ConfigScope::Global => codex_root(env_dir("CODEX_HOME"), home_dir()).is_some_and(|p| p.exists()),
        }
    }

    fn skills_root(&self, workspace: &Path, scope: ConfigScope) -> PathBuf {
        match scope {
            // The cross-vendor open standard: project skills live at
            // `<repo>/.agents/skills`, NOT under `.codex`.
            ConfigScope::Project => workspace.join(".agents").join("skills"),
            // Global skills live at `$HOME/.agents/skills` — independent of
            // `$CODEX_HOME` (the standard is keyed on `$HOME`).
            ConfigScope::Global => {
                global_skills_root(home_dir()).unwrap_or_else(|| workspace.join(".agents").join("skills"))
            }
        }
    }

    fn rule_path(&self, workspace: &Path, _scope: ConfigScope, name: &str) -> PathBuf {
        // Dead path: [`Self::kind_support`] declines `Rule`, so the
        // installer skips Codex before `path_for` ever calls this. Returns a
        // defensive in-workspace location so the trait stays total.
        workspace.join(".codex").join("rules").join(format!("{name}.md"))
    }

    fn mcp_config_path(&self, workspace: &Path, scope: ConfigScope) -> Option<PathBuf> {
        match scope {
            // Codex only honors `.codex/config.toml` for trusted projects
            // (upstream trust gate); grim writes it regardless — an
            // untrusted project simply won't have it read.
            ConfigScope::Project => Some(workspace.join(".codex").join("config.toml")),
            ConfigScope::Global => codex_root(env_dir("CODEX_HOME"), home_dir()).map(|root| root.join("config.toml")),
        }
    }

    fn mcp_config_format(&self) -> McpConfigFormat {
        // Codex's `config.toml` is the first TOML-formatted vendor MCP
        // config — every other vendor writes JSON/JSONC.
        McpConfigFormat::Toml
    }

    fn settings_fields(&self) -> &'static [SettingsField] {
        CODEX_SETTINGS_FIELDS
    }

    fn settings_config_path(&self, _workspace: &Path, scope: ConfigScope) -> Option<PathBuf> {
        settings_config_path(scope, codex_root(env_dir("CODEX_HOME"), home_dir()))
    }

    fn settings_config_format(&self) -> McpConfigFormat {
        McpConfigFormat::Toml
    }

    fn mcp_entry(
        &self,
        scope: ConfigScope,
        name: &str,
        descriptor: &crate::oci::mcp::McpDescriptor,
    ) -> Option<(String, serde_json::Value)> {
        use crate::oci::mcp::McpTransport;

        // `timeout` (startup, ms) maps onto Codex's `startup_timeout_ms`,
        // valid on both transports. The other refinements are dropped (pure
        // refinements, nothing auth-critical is lost): `always_load` has no
        // Codex key; Codex's `cwd` resolves a relative path against the
        // directory Codex was launched from, not the config file, so it is
        // not faithful; `http_headers_helper` differs from Claude's
        // `headersHelper` contract (vendor-capability-watchlist.md). A
        // structured oauth block, by contrast, IS auth-critical: Codex
        // documents its own `auth` enum plus an `oauth` table (`client_id`,
        // `client_secret`, `callback_url`, `callback_port`,
        // `authorization_server_issuer`), but the shape differs from grim's
        // `McpOAuth`, so the whole descriptor is skipped with a warning.
        let s = &descriptor.server;
        if s.oauth.is_some() {
            tracing::warn!("mcp server '{name}' skipped for codex ({scope}): config.toml oauth shape differs");
            return None;
        }
        let mut entry = serde_json::Map::new();
        match s.transport {
            // A stdio `env` entry is a literal OS environment assignment for
            // the launched subprocess — the same passthrough Claude and
            // OpenCode already give it, `${VAR}` included; no vendor
            // translation or skip needed (the subprocess, not Codex, decides
            // what to do with the literal string).
            McpTransport::Stdio => {
                entry.insert("command".into(), serde_json::json!(s.command));
                if !s.args.is_empty() {
                    entry.insert("args".into(), serde_json::json!(s.args));
                }
                if !s.env.is_empty() {
                    entry.insert("env".into(), serde_json::json!(s.env));
                }
            }
            // WebSocket transport has no Codex mapping at all — skip with
            // a warning (established decline precedent; the installer
            // records zero outputs for a `None`).
            McpTransport::Ws => {
                tracing::warn!("mcp server '{name}' skipped for codex ({scope}): config.toml has no ws transport");
                return None;
            }
            // `sse` has no dedicated Codex mapping upstream; treated like
            // `http` (both are `url`-shaped remote transports).
            McpTransport::Http | McpTransport::Sse => {
                // Codex's upstream `RawMcpServerConfig` carries three header
                // surfaces: `http_headers` (static name → value),
                // `env_http_headers` (name → env var whose value is sent),
                // and `bearer_token_env_var` (Authorization: Bearer from an
                // env var). Each canonical header maps onto exactly one of
                // them; a header grim cannot represent faithfully (an env
                // ref embedded in surrounding text, or multiple refs) skips
                // the whole descriptor with a warning — never a broken
                // literal, never an inlined secret (fail-closed residual).
                let CodexHeaders {
                    http_headers,
                    env_http_headers,
                    bearer_token_env_var,
                } = classify_codex_headers(&s.headers, name, scope)?;
                entry.insert("url".into(), serde_json::json!(s.url));
                if let Some(var) = bearer_token_env_var {
                    entry.insert("bearer_token_env_var".into(), serde_json::json!(var));
                }
                if !http_headers.is_empty() {
                    entry.insert("http_headers".into(), serde_json::Value::Object(http_headers));
                }
                if !env_http_headers.is_empty() {
                    entry.insert("env_http_headers".into(), serde_json::Value::Object(env_http_headers));
                }
            }
        }
        if let Some(timeout) = s.timeout {
            entry.insert("startup_timeout_ms".into(), serde_json::json!(timeout));
        }
        Some((format!("/mcp_servers/{name}"), serde_json::Value::Object(entry)))
    }

    fn agent_path(&self, workspace: &Path, scope: ConfigScope, name: &str) -> PathBuf {
        let root = match scope {
            ConfigScope::Project => workspace.join(".codex").join("agents"),
            // Codex discovers user-level subagents from `$CODEX_HOME|~/.codex`
            // + `agents/` (developers.openai.com/codex/subagents).
            ConfigScope::Global => codex_root(env_dir("CODEX_HOME"), home_dir())
                .map(|r| r.join("agents"))
                .unwrap_or_else(|| workspace.join(".codex").join("agents")),
        };
        root.join(format!("{name}.toml"))
    }

    fn skill_index(&self, doc: &str, ctx: &RenderContext) -> Result<Option<RenderedDoc>, RenderError> {
        // Vendor-aware renderer against an EMPTY registry: byte-identical to
        // the vendor-less universal render, so the shared `.agents/skills` file
        // stays vendor-independent (pinned by
        // `pool_vendors_render_byte_identical_skill_bytes`, which compares
        // `.document`). What the universal renderer cannot do is warn: it
        // returns `warnings: Vec::new()` unconditionally, so an unknown
        // `codex.*` key would vanish with no diagnostic. Warnings never reach
        // disk.
        render::render_skill_doc(doc, self, ctx)
    }

    fn rule_index(
        &self,
        _parsed: &ParsedRule,
        _scope: ConfigScope,
        _pinned: &str,
        _ctx: &RenderContext,
    ) -> Result<Option<RenderedDoc>, RenderError> {
        // Never called: rules are skipped at the installer's `kind_support`
        // gate. Defensive `None` (would install verbatim) keeps the trait total.
        Ok(None)
    }

    fn agent_index(
        &self,
        parsed: &ParsedAgent,
        pinned: &str,
        ctx: &RenderContext,
    ) -> Result<Option<RenderedDoc>, RenderError> {
        // Codex agents are always a transform: the canonical Markdown agent
        // becomes a TOML subagent. The filename carries identity but Codex
        // also reads a `name` key; `description` and the body
        // (`developer_instructions`) are required; `model` and the optional
        // `codex.*` knobs are emitted when present. `tools` has no Codex
        // equivalent — it installs with every tool, with a warning.
        let projection = render::project_agent_with(&parsed.frontmatter, self, ctx)?;
        let mut warnings = projection.warnings;

        if projection.cleaned.tools.is_some() {
            warnings.push(render::tools_cannot_limit_warning(
                projection.cleaned.name.as_str(),
                self.name(),
            ));
        }

        // Start from the projected common `model`; a lifted `codex.*` key
        // (registry order) overrides it silently — the documented escape
        // hatch. All `CODEX_AGENT_FIELDS` are String/Enum ⇒ `Value::String`.
        let mut model = projection.cleaned.model.clone();
        let mut model_reasoning_effort = None;
        let mut sandbox_mode = None;
        for (native, value) in &projection.lifted {
            if let serde_yaml::Value::String(s) = value {
                match *native {
                    "model" => model = Some(s.clone()),
                    "model_reasoning_effort" => model_reasoning_effort = Some(s.clone()),
                    "sandbox_mode" => sandbox_mode = Some(s.clone()),
                    _ => {}
                }
            }
        }

        let agent = CodexAgent {
            name: projection.cleaned.name.to_string(),
            description: projection.cleaned.description.to_string(),
            model,
            model_reasoning_effort,
            sandbox_mode,
            developer_instructions: parsed.body.clone(),
        };

        // A flat table of string scalars always serializes to TOML — there
        // is no nested table or non-string key that could fail. The error is
        // surfaced (not `.expect()`-panicked) to keep this path panic-free.
        let table = toml::to_string(&agent).map_err(|e| RenderError::Serialization {
            format: "TOML",
            source: Box::new(e),
        })?;

        let table = if projection.native.is_empty() {
            table
        } else {
            let mut doc = table
                .parse::<toml_edit::DocumentMut>()
                .map_err(|e| RenderError::Serialization {
                    format: "TOML",
                    source: Box::new(e),
                })?;
            projection.native.merge_into_toml(&mut doc, &mut warnings)?;
            doc.to_string()
        };

        let mut document = toml_provenance(pinned);
        document.push_str(&table);
        Ok(Some(RenderedDoc { document, warnings }))
    }

    // Hook convergence: **global scope only** (A1). `.codex/hooks.json` loads at
    // project scope (WP-B verified it) and is a *tracked* repository file, so
    // registering there would put something armable inside a repo (I1, T3). At
    // global scope grim owns `$CODEX_HOME|~/.codex/hooks.json` **outright** —
    // Codex reads one fixed path with no glob, and one unknown top-level key
    // drops **every** hook in the file with a single warning line, so partial
    // ownership is not an option and no grim marker goes in this file. The shape
    // is `hook_file_document` above; the location is `hook_config_path`.
    //
    // A written registration is not yet an armed hook: Codex requires a human to
    // approve hooks in its interactive `/hooks` TUI, and an unapproved hook is
    // skipped **silently**. That third state is `grim status`'s to report; it is
    // not an `hook_registrar::ArmRefusal`, because grim converged correctly.
    //
    // **No `sync_config` override** — see `vendor_claude`'s note: hook
    // convergence runs through `hook_registrar::converge_clients`, which
    // receives the resolved hook policy that seam cannot see.
}

/// Codex's three upstream HTTP/SSE header surfaces, classified from a
/// canonical header map by [`classify_codex_headers`].
struct CodexHeaders {
    http_headers: serde_json::Map<String, serde_json::Value>,
    env_http_headers: serde_json::Map<String, serde_json::Value>,
    bearer_token_env_var: Option<String>,
}

/// Classifies a canonical HTTP/SSE header map onto Codex's three upstream
/// header surfaces (`http_headers`/`env_http_headers`/`bearer_token_env_var`).
/// Returns `None` — descriptor unrepresentable, warning already emitted —
/// when two header names collide case-insensitively (HTTP header names are
/// case-insensitive, and so are Codex's three header slots, but `headers` is
/// a `BTreeMap` keyed on the raw name — so ANY pair of names differing only
/// in case is two distinct keys that Codex cannot tell apart, regardless of
/// which slot they land in. The sharpest instance is the bearer slot:
/// `Authorization` and `authorization` both hit the bearer branch and
/// contend for the single `bearer_token_env_var`, but `X-Trace`/`x-trace`
/// in `http_headers` is just as unrepresentable) or when a header value
/// embeds an env reference Codex cannot represent faithfully (in surrounding
/// text, or multiple refs).
fn classify_codex_headers(
    headers: &std::collections::BTreeMap<String, String>,
    name: &str,
    scope: ConfigScope,
) -> Option<CodexHeaders> {
    let mut seen: std::collections::HashMap<String, &String> = std::collections::HashMap::new();
    for header in headers.keys() {
        if let Some(prev) = seen.insert(header.to_ascii_lowercase(), header) {
            tracing::warn!(
                "mcp server '{name}' skipped for codex ({scope}): header names '{prev}' \
                 and '{header}' collide case-insensitively — Codex's header slots \
                 (http_headers/env_http_headers/bearer_token_env_var) are \
                 case-insensitive and cannot represent the duplicate"
            );
            return None;
        }
    }
    let mut http_headers = serde_json::Map::new();
    let mut env_http_headers = serde_json::Map::new();
    let mut bearer_token_env_var: Option<String> = None;
    for (header, value) in headers {
        let refs: Vec<&str> = crate::oci::mcp::env_ref_names(value).collect();
        if refs.is_empty() {
            http_headers.insert(header.clone(), serde_json::json!(value));
        } else if refs.len() == 1 && *value == format!("${{{}}}", refs[0]) {
            env_http_headers.insert(header.clone(), serde_json::json!(refs[0]));
        } else if refs.len() == 1
            && header.eq_ignore_ascii_case("authorization")
            && *value == format!("Bearer ${{{}}}", refs[0])
        {
            bearer_token_env_var = Some(refs[0].to_string());
        } else {
            tracing::warn!(
                "mcp server '{name}' skipped for codex ({scope}): header '{header}' embeds an \
                 env reference Codex cannot represent (http_headers is literal-only, \
                 env_http_headers is whole-value) and grim never inlines secrets"
            );
            return None;
        }
    }
    Some(CodexHeaders {
        http_headers,
        env_http_headers,
        bearer_token_env_var,
    })
}

/// Codex's user-level config root. `$CODEX_HOME` replaces `~/.codex` when
/// set, else `~/.codex` (developers.openai.com/codex/config). Hosts the
/// `agents/` subdir; the [`PathAnchor`](super::path_anchor) `CodexRoot`
/// anchor is rooted here. Note: this does **not** relocate Codex skills —
/// those follow `$HOME/.agents/skills` (see
/// [`global_skills_root`](super::vendor::global_skills_root)).
/// The file Codex reads hook registrations from — **global scope only**.
///
/// `$CODEX_HOME|~/.codex/hooks.json`, which grim owns **outright**: Codex's
/// `load_hooks_json` reads one fixed path with no glob, so "one file, full
/// ownership or none" is upstream's shape, not grim's choice.
///
/// `None` at project scope, and that is A1 rather than an absent surface —
/// `<cwd>/.codex/hooks.json` does load (WP-B verified it), but it is a *tracked*
/// repository file, so registering there would put something armable inside a
/// repo (I1, attacker T3). It is `None` at global scope too when no root
/// resolves (no `$CODEX_HOME`, no home): never a CWD-relative fallback, the same
/// rule [`CodexVendor::mcp_config_path`] follows.
fn hook_config_path(_workspace: &Path, scope: ConfigScope) -> Option<PathBuf> {
    match scope {
        ConfigScope::Project => None,
        ConfigScope::Global => codex_root(env_dir("CODEX_HOME"), home_dir()).map(|root| root.join("hooks.json")),
    }
}

/// `config.toml` under the resolved global `root`, the file MCP registers in.
///
/// `None` at project scope: `.codex/config.toml` is tracked, so a value there
/// would reach every cloner. `None` with no root: never a CWD-relative fallback.
fn settings_config_path(scope: ConfigScope, root: Option<PathBuf>) -> Option<PathBuf> {
    match scope {
        ConfigScope::Project => None,
        ConfigScope::Global => root.map(|root| root.join("config.toml")),
    }
}

pub(crate) fn codex_root(codex_home: Option<PathBuf>, home: Option<PathBuf>) -> Option<PathBuf> {
    codex_home.or_else(|| home.map(|h| h.join(".codex")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hook_file_document_merges_fields_into_the_handler() {
        let registration = crate::oci::hook::HookRegistration {
            event: "PreToolUse".to_owned(),
            matcher: Some("Bash".to_owned()),
            command: crate::oci::hook::HookCommand::Shell("/h/grim-hook codex".to_owned()),
            shell: None,
            timeout: Some(5),
            fields: [("extra".to_owned(), serde_json::json!({"a": 1}))].into(),
        };
        assert_eq!(
            CodexVendor.hook_file_document(&[registration]).unwrap(),
            serde_json::json!({"hooks": {"PreToolUse": [{
                "matcher": "Bash",
                "hooks": [{"type": "command", "command": "/h/grim-hook codex", "timeout": 5, "extra": {"a": 1}}],
            }]}})
        );
    }
    use std::path::Path;

    #[test]
    fn kind_support_declines_only_rule() {
        assert_eq!(CodexVendor.kind_support(ArtifactKind::Skill), KindSupport::Native);
        assert_eq!(CodexVendor.kind_support(ArtifactKind::Agent), KindSupport::Native);
        assert_eq!(
            CodexVendor.kind_support(ArtifactKind::Rule),
            KindSupport::Declined,
            "Codex has no rule target"
        );
    }

    #[test]
    fn codex_root_resolution_order() {
        assert_eq!(
            codex_root(Some(PathBuf::from("/custom/cx")), Some(PathBuf::from("/home/u"))),
            Some(PathBuf::from("/custom/cx")),
            "CODEX_HOME replaces ~/.codex"
        );
        assert_eq!(
            codex_root(None, Some(PathBuf::from("/home/u"))),
            Some(PathBuf::from("/home/u/.codex"))
        );
        assert_eq!(codex_root(None, None), None);
    }

    /// Every key by pointer, value type and scope, in the list's order.
    #[test]
    fn settings_rows_match_the_key_list() {
        use crate::install::vendor::SettingsScopes::GlobalOnly;
        use crate::install::vendor::SettingsValueType as Ty;

        let rows: Vec<_> = CodexVendor
            .settings_fields()
            .iter()
            .map(|field| (field.pointer, field.ty, field.scopes))
            .collect();
        assert_eq!(
            rows,
            vec![
                ("/model", Ty::String, GlobalOnly),
                ("/model_reasoning_effort", Ty::String, GlobalOnly),
                ("/approval_policy", Ty::Enum(&["on-request", "never"]), GlobalOnly),
                (
                    "/sandbox_mode",
                    Ty::Enum(&["read-only", "workspace-write", "danger-full-access"]),
                    GlobalOnly
                ),
                ("/sandbox_workspace_write/network_access", Ty::Bool, GlobalOnly),
                ("/sandbox_workspace_write/writable_roots", Ty::StringList, GlobalOnly),
                ("/sandbox_workspace_write/exclude_slash_tmp", Ty::Bool, GlobalOnly),
                ("/sandbox_workspace_write/exclude_tmpdir_env_var", Ty::Bool, GlobalOnly),
                ("/default_permissions", Ty::String, GlobalOnly),
                (
                    "/permissions/<name>",
                    Ty::Atomic {
                        keys: &["description", "extends", "filesystem", "network", "workspace_roots"]
                    },
                    GlobalOnly
                ),
                (
                    "/tui/alternate_screen",
                    Ty::Enum(&["auto", "always", "never"]),
                    GlobalOnly
                ),
                ("/tui/animations", Ty::Bool, GlobalOnly),
                ("/tui/auto_recap", Ty::Bool, GlobalOnly),
                ("/tui/raw_output_mode", Ty::Bool, GlobalOnly),
                ("/history/persistence", Ty::Enum(&["save-all", "none"]), GlobalOnly),
                ("/hide_agent_reasoning", Ty::Bool, GlobalOnly),
                (
                    "/marketplaces/<name>",
                    Ty::Atomic {
                        keys: &["source", "source_type", "ref", "sparse_paths"]
                    },
                    GlobalOnly
                ),
                (
                    "rules",
                    Ty::Atomic {
                        keys: &["pattern", "decision", "justification"]
                    },
                    GlobalOnly
                ),
                (
                    "/file_opener",
                    Ty::Enum(&["vscode", "vscode-insiders", "windsurf", "cursor", "none"]),
                    GlobalOnly
                ),
                (
                    "/tui/notification_method",
                    Ty::Enum(&["auto", "osc9", "osc777", "bel"]),
                    GlobalOnly
                ),
                (
                    "/tui/notification_condition",
                    Ty::Enum(&["unfocused", "always"]),
                    GlobalOnly
                ),
                (
                    "/web_search",
                    Ty::Enum(&["disabled", "cached", "indexed", "live"]),
                    GlobalOnly
                ),
            ]
        );
    }

    #[test]
    fn settings_document_checks_each_value_type() {
        use crate::oci::settings::SettingsDocument;

        let good = concat!(
            "description = \"d\"\n[codex]\nfile_opener = \"vscode-insiders\"\nweb_search = \"cached\"\n",
            "[codex.tui]\nnotification_method = \"osc9\"\nnotification_condition = \"always\"\n",
        );
        let (document, _) = SettingsDocument::from_toml_str_with_requires(good).unwrap();
        assert_eq!(
            serde_json::Value::Object(document.vendors["codex"].clone()),
            serde_json::json!({
                "file_opener": "vscode-insiders",
                "web_search": "cached",
                "tui": {"notification_method": "osc9", "notification_condition": "always"},
            })
        );
        for bad in [
            "[codex]\nfile_opener = \"VSCode\"",
            "[codex]\nfile_opener = \"zed\"",
            "[codex]\nweb_search = \"Live\"",
            "[codex]\nweb_search = true",
            "[codex.tui]\nnotification_method = \"desktop\"",
            "[codex.tui]\nnotification_condition = \"never\"",
        ] {
            let text = format!("description = \"d\"\n{bad}\n");
            assert!(SettingsDocument::from_toml_str_with_requires(&text).is_err(), "{bad}");
        }
    }

    #[test]
    fn settings_rows_narrow_nothing_and_require_nothing() {
        for field in CodexVendor.settings_fields() {
            assert_eq!(field.map_keys, None, "{}", field.pointer);
            assert_eq!(field.project_values, None, "{}", field.pointer);
            assert!(!field.required_by_client, "{}", field.pointer);
        }
    }

    /// `rules` is a file grim owns, so no splice may ever take it for a
    /// `config.toml` key: unlike every other row it is no pointer at all.
    #[test]
    fn settings_own_file_row_is_the_only_one_outside_config_toml() {
        use crate::install::vendor::MergeClass;

        let outside: Vec<_> = CodexVendor
            .settings_fields()
            .iter()
            .filter(|field| !field.pointer.starts_with('/'))
            .map(|field| (field.pointer, field.merge))
            .collect();
        assert_eq!(outside, vec![("rules", MergeClass::OwnFile)]);
    }

    #[test]
    fn settings_path_has_no_answer_at_project_scope() {
        let root = Some(PathBuf::from("/home/u/.codex"));
        assert_eq!(settings_config_path(ConfigScope::Project, root), None);
        assert_eq!(
            CodexVendor.settings_config_path(Path::new("/w"), ConfigScope::Project),
            None
        );
    }

    /// `CODEX_HOME` moves the file with the root; an unresolved root has none.
    #[test]
    fn settings_path_at_global_scope_follows_codex_home() {
        let home = || Some(PathBuf::from("/home/u"));
        assert_eq!(
            settings_config_path(
                ConfigScope::Global,
                codex_root(Some(PathBuf::from("/custom/cx")), home())
            ),
            Some(PathBuf::from("/custom/cx/config.toml"))
        );
        assert_eq!(
            settings_config_path(ConfigScope::Global, codex_root(None, home())),
            Some(PathBuf::from("/home/u/.codex/config.toml"))
        );
        assert_eq!(settings_config_path(ConfigScope::Global, codex_root(None, None)), None);
    }

    /// One file, one root resolution: the trait answers what MCP registers in.
    #[test]
    fn settings_share_the_global_mcp_file() {
        let w = Path::new("/w");
        assert_eq!(
            CodexVendor.settings_config_path(w, ConfigScope::Global),
            CodexVendor.mcp_config_path(w, ConfigScope::Global)
        );
    }

    #[test]
    fn settings_format_is_toml() {
        assert_eq!(CodexVendor.settings_config_format(), McpConfigFormat::Toml);
    }

    #[test]
    fn detect_global_scope_existence_permutations_via_codex_root() {
        // `CodexVendor::detect`'s Global arm is exactly
        // `codex_root(env_dir("CODEX_HOME"), home_dir()).is_some_and(|p| p.exists())`.
        // Calling `.detect(_, ConfigScope::Global)` itself with fabricated
        // `CODEX_HOME`/`HOME` permutations is not possible here: Rust 2024
        // makes `std::env::set_var` `unsafe`, and this crate `forbid`s
        // `unsafe_code` crate-wide (see `src/env.rs`'s test module for the
        // same precedent). Global-scope detection permutations are instead
        // proven end-to-end at the acceptance layer, which isolates
        // `$HOME`/`$CODEX_HOME` per subprocess (see
        // `test_global_no_client_flag_installs_to_detected_clients_only` in
        // test/tests/test_global.py). This test proves the piece a pure
        // `codex_root` resolution test (`codex_root_resolution_order` above)
        // does not: the trailing `.exists()` dir-presence check.
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        let codex_home = tmp.path().join("custom-codex");

        // CODEX_HOME unset, ~/.codex absent ⇒ resolved root does not exist.
        let root = codex_root(None, Some(home.clone())).unwrap();
        assert!(!root.exists(), "absent ~/.codex must not exist yet: {root:?}");

        // CODEX_HOME unset, ~/.codex now present ⇒ resolved root exists.
        std::fs::create_dir_all(&root).unwrap();
        assert!(root.exists());

        // CODEX_HOME set to an absent dir ⇒ overrides ~/.codex, still absent.
        let overridden = codex_root(Some(codex_home.clone()), Some(home)).unwrap();
        assert_eq!(overridden, codex_home);
        assert!(!overridden.exists());

        // CODEX_HOME set to a now-present dir ⇒ resolved root exists.
        std::fs::create_dir_all(&codex_home).unwrap();
        assert!(overridden.exists());

        // Neither CODEX_HOME nor $HOME resolvable ⇒ no root at all.
        assert_eq!(codex_root(None, None), None);
    }

    #[test]
    fn skills_root_project_is_agents_skills_not_dot_codex() {
        assert_eq!(
            CodexVendor.skills_root(Path::new("/w"), ConfigScope::Project),
            PathBuf::from("/w/.agents/skills")
        );
    }

    #[test]
    fn agent_path_project_is_dot_codex_toml() {
        assert_eq!(
            CodexVendor.agent_path(Path::new("/w"), ConfigScope::Project, "rev"),
            PathBuf::from("/w/.codex/agents/rev.toml")
        );
    }

    #[test]
    fn detect_project_scope_follows_dot_codex_dir() {
        let tmp = tempfile::tempdir().unwrap();
        let w = tmp.path();
        assert!(
            !CodexVendor.detect(w, ConfigScope::Project),
            "absent .codex ⇒ not detected"
        );
        // The shared `.agents/skills` dir alone must NOT mark Codex present.
        std::fs::create_dir_all(w.join(".agents").join("skills")).unwrap();
        assert!(
            !CodexVendor.detect(w, ConfigScope::Project),
            ".agents/skills is a weak cross-vendor marker, not a Codex signal"
        );
        std::fs::create_dir_all(w.join(".codex")).unwrap();
        assert!(CodexVendor.detect(w, ConfigScope::Project));
    }

    fn parsed_agent(doc: &str) -> ParsedAgent {
        crate::skill::AgentFrontmatter::parse_doc(doc, Path::new("code-reviewer.md")).unwrap()
    }

    #[test]
    fn agent_index_emits_toml_with_developer_instructions_and_drops_tools() {
        let doc =
            "---\nname: code-reviewer\ndescription: Reviews diffs.\nmodel: gpt-5\ntools: Read,Grep\n---\nYou review.\n";
        let out = CodexVendor
            .agent_index(&parsed_agent(doc), "r@sha256:d", &RenderContext::default())
            .unwrap()
            .unwrap();

        // Provenance is a TOML comment, not an HTML comment.
        assert!(
            out.document
                .starts_with("# generated by grim from r@sha256:d; edits will be overwritten\n"),
            "{}",
            out.document
        );
        assert!(!out.document.contains("<!--"), "HTML comment is invalid in TOML");
        // Parses as TOML and carries the native keys.
        // toml 1.x: `.parse::<Value>()` deserializes a single value; a whole
        // document (our comment + table) goes through `toml::from_str`.
        let value: toml::Value = toml::from_str(&out.document).expect("valid TOML");
        let table = value.as_table().unwrap();
        assert_eq!(table["name"].as_str(), Some("code-reviewer"));
        assert_eq!(table["description"].as_str(), Some("Reviews diffs."));
        assert_eq!(table["model"].as_str(), Some("gpt-5"));
        assert_eq!(table["developer_instructions"].as_str(), Some("You review.\n"));
        assert!(!table.contains_key("tools"), "tools has no Codex equivalent");
        // The drop is surfaced as a warning.
        assert_eq!(
            out.warnings,
            vec!["agent 'code-reviewer' for codex: cannot limit tools; installed with every tool"]
        );
    }

    #[test]
    fn agent_index_is_deterministic() {
        let doc = "---\nname: rev\ndescription: d\nmodel: gpt-5\n---\nbody line\n";
        let a = CodexVendor
            .agent_index(&parsed_agent(doc), "p", &RenderContext::default())
            .unwrap()
            .unwrap();
        let b = CodexVendor
            .agent_index(&parsed_agent(doc), "p", &RenderContext::default())
            .unwrap()
            .unwrap();
        assert_eq!(a.document, b.document, "regeneration must be byte-identical");
    }

    #[test]
    fn agent_index_lifts_codex_knobs_and_overrides_model() {
        let doc = "---\nname: rev\ndescription: d\nmodel: gpt-5\nmetadata:\n  codex.model: gpt-5-codex\n  codex.reasoning-effort: high\n  codex.sandbox-mode: workspace-write\n---\nbody\n";
        let out = CodexVendor
            .agent_index(&parsed_agent(doc), "p", &RenderContext::default())
            .unwrap()
            .unwrap();
        // toml 1.x: `.parse::<Value>()` deserializes a single value; a whole
        // document (our comment + table) goes through `toml::from_str`.
        let value: toml::Value = toml::from_str(&out.document).expect("valid TOML");
        let table = value.as_table().unwrap();
        assert_eq!(table["model"].as_str(), Some("gpt-5-codex"), "codex.model overrides");
        assert_eq!(table["model_reasoning_effort"].as_str(), Some("high"));
        assert_eq!(table["sandbox_mode"].as_str(), Some("workspace-write"));
        assert!(out.warnings.is_empty(), "override is silent: {:?}", out.warnings);
    }

    #[test]
    fn agent_index_rejects_bad_codex_literal() {
        let doc = "---\nname: rev\ndescription: d\nmetadata:\n  codex.reasoning-effort: turbo\n---\nbody\n";
        assert!(
            CodexVendor
                .agent_index(&parsed_agent(doc), "p", &RenderContext::default())
                .is_err()
        );
    }

    #[test]
    fn agent_index_model_absent_omits_optional_fields() {
        // A frontmatter with only `name` and `description` — no `model`,
        // no `codex.*` knobs — exercises the `skip_serializing_if = "Option::is_none"`
        // paths for `model`, `model_reasoning_effort`, and `sandbox_mode`.
        let doc = "---\nname: minimal-agent\ndescription: Does the bare minimum.\n---\nKeep it simple.\n";
        let out = CodexVendor
            .agent_index(&parsed_agent(doc), "<pinned>", &RenderContext::default())
            .unwrap()
            .unwrap();

        // toml 1.x: `.parse::<Value>()` deserializes a single value; a whole
        // document (our comment + table) goes through `toml::from_str`.
        let value: toml::Value = toml::from_str(&out.document).expect("valid TOML");
        let table = value.as_table().unwrap();

        // Required fields must be present.
        assert_eq!(table["name"].as_str(), Some("minimal-agent"));
        assert_eq!(table["description"].as_str(), Some("Does the bare minimum."));
        assert_eq!(table["developer_instructions"].as_str(), Some("Keep it simple.\n"));

        // Optional fields must be absent when not supplied.
        assert!(
            !table.contains_key("model"),
            "model must be absent when not set in frontmatter"
        );
        assert!(
            !table.contains_key("model_reasoning_effort"),
            "model_reasoning_effort must be absent when not set"
        );
        assert!(
            !table.contains_key("sandbox_mode"),
            "sandbox_mode must be absent when not set"
        );

        // No warnings expected for a clean minimal agent.
        assert!(out.warnings.is_empty(), "unexpected warnings: {:?}", out.warnings);
    }

    #[test]
    fn rule_index_is_none_defensive() {
        let parsed =
            crate::skill::RuleFrontmatter::parse_doc("---\npaths: [\"a\"]\n---\nbody\n", Path::new("r.md")).unwrap();
        assert!(
            CodexVendor
                .rule_index(&parsed, ConfigScope::Project, "p", &RenderContext::default())
                .unwrap()
                .is_none()
        );
    }

    // ── C1: CodexVendor::mcp_entry field mapping (plan C1) ────────────────

    fn stdio_descriptor(env: &[(&str, &str)]) -> crate::oci::mcp::McpDescriptor {
        crate::oci::mcp::McpDescriptor {
            description: "d".to_string(),
            summary: None,
            keywords: None,
            license: None,
            repository: None,
            deprecated: None,
            replaced_by: None,
            authors: None,
            vendor: None,
            homepage: None,
            documentation: None,
            server: crate::oci::mcp::McpServer {
                transport: crate::oci::mcp::McpTransport::Stdio,
                command: Some("grim".to_string()),
                args: vec!["mcp".to_string()],
                env: env.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
                url: None,
                headers: Default::default(),
                timeout: None,
                always_load: None,
                headers_helper: None,
                cwd: None,
                oauth: None,
            },
        }
    }

    fn http_descriptor(url: &str) -> crate::oci::mcp::McpDescriptor {
        crate::oci::mcp::McpDescriptor {
            description: "d".to_string(),
            summary: None,
            keywords: None,
            license: None,
            repository: None,
            deprecated: None,
            replaced_by: None,
            authors: None,
            vendor: None,
            homepage: None,
            documentation: None,
            server: crate::oci::mcp::McpServer {
                transport: crate::oci::mcp::McpTransport::Http,
                command: None,
                args: Vec::new(),
                env: Default::default(),
                url: Some(url.to_string()),
                headers: Default::default(),
                timeout: None,
                always_load: None,
                headers_helper: None,
                cwd: None,
                oauth: None,
            },
        }
    }

    #[test]
    fn mcp_entry_stdio_maps_command_args_env_under_mcp_servers_pointer() {
        let descriptor = stdio_descriptor(&[("GRIM_TOKEN", "${GITHUB_TOKEN}")]);
        let (pointer, value) = CodexVendor
            .mcp_entry(ConfigScope::Global, "grim-mcp", &descriptor)
            .expect("Codex must register a stdio server per plan C1's field mapping");
        assert_eq!(pointer, "/mcp_servers/grim-mcp");
        assert_eq!(value["command"], "grim");
        assert_eq!(value["args"][0], "mcp");
        assert_eq!(value["env"]["GRIM_TOKEN"], "${GITHUB_TOKEN}");
    }

    #[test]
    fn mcp_entry_stdio_omits_empty_args_and_env() {
        let mut descriptor = stdio_descriptor(&[]);
        descriptor.server.args = Vec::new();
        let (_, value) = CodexVendor
            .mcp_entry(ConfigScope::Global, "grim-mcp", &descriptor)
            .expect("Codex must register a stdio server");
        assert!(
            value.get("args").is_none(),
            "empty args must not render an empty array: {value}"
        );
        assert!(
            value.get("env").is_none(),
            "empty env must not render an empty table: {value}"
        );
    }

    #[test]
    fn mcp_entry_project_scope_also_registers() {
        let descriptor = stdio_descriptor(&[]);
        assert!(
            CodexVendor
                .mcp_entry(ConfigScope::Project, "grim-mcp", &descriptor)
                .is_some(),
            "project-scope Codex MCP registration must also be supported (plan C1)"
        );
    }

    #[test]
    fn mcp_entry_http_maps_url() {
        let descriptor = http_descriptor("https://api.example.com/mcp");
        let (pointer, value) = CodexVendor
            .mcp_entry(ConfigScope::Global, "grim-mcp", &descriptor)
            .expect("Codex must register an HTTP server per plan C1 (HTTP → url)");
        assert_eq!(pointer, "/mcp_servers/grim-mcp");
        assert_eq!(value["url"], "https://api.example.com/mcp");
    }

    // HTTP/SSE headers map onto Codex's three upstream header surfaces
    // (`http_headers` / `env_http_headers` / `bearer_token_env_var`); only
    // an unrepresentable header (env ref embedded in text, multiple refs)
    // still skips the descriptor — fail-closed, never a broken literal.
    #[test]
    fn mcp_entry_http_static_header_maps_to_http_headers() {
        let mut descriptor = http_descriptor("https://api.example.com/mcp");
        descriptor
            .server
            .headers
            .insert("X-Api-Version".to_string(), "2026-07".to_string());
        let (_, value) = CodexVendor
            .mcp_entry(ConfigScope::Global, "grim-mcp", &descriptor)
            .expect("static header is representable");
        assert_eq!(value["http_headers"]["X-Api-Version"], "2026-07");
        assert!(value.get("env_http_headers").is_none());
        assert!(value.get("bearer_token_env_var").is_none());
    }

    #[test]
    fn mcp_entry_http_bearer_header_maps_to_bearer_token_env_var() {
        let mut descriptor = http_descriptor("https://api.example.com/mcp");
        descriptor
            .server
            .headers
            .insert("Authorization".to_string(), "Bearer ${API_TOKEN}".to_string());
        let (_, value) = CodexVendor
            .mcp_entry(ConfigScope::Global, "grim-mcp", &descriptor)
            .expect("Bearer ${VAR} maps to bearer_token_env_var");
        assert_eq!(value["bearer_token_env_var"], "API_TOKEN");
        assert!(value.get("http_headers").is_none());
        assert!(value.get("env_http_headers").is_none());
    }

    #[test]
    fn mcp_entry_http_bare_ref_header_maps_to_env_http_headers() {
        let mut descriptor = http_descriptor("https://api.example.com/mcp");
        descriptor
            .server
            .headers
            .insert("X-Api-Key".to_string(), "${API_KEY}".to_string());
        let (_, value) = CodexVendor
            .mcp_entry(ConfigScope::Global, "grim-mcp", &descriptor)
            .expect("whole-value ${VAR} maps to env_http_headers");
        assert_eq!(value["env_http_headers"]["X-Api-Key"], "API_KEY");
        assert!(value.get("http_headers").is_none());
    }

    #[test]
    fn mcp_entry_oauth_descriptor_is_declined_plain_is_not() {
        let with_oauth = crate::oci::mcp::McpDescriptor::from_toml_str(
            "description = \"d\"\n[server]\ntransport = \"http\"\nurl = \"https://x\"\n[server.oauth]\nclient_id = \"c\"",
        )
        .unwrap();
        assert!(CodexVendor.mcp_entry(ConfigScope::Global, "m", &with_oauth).is_none());
        let plain = crate::oci::mcp::McpDescriptor::from_toml_str(
            "description = \"d\"\n[server]\ntransport = \"http\"\nurl = \"https://x\"",
        )
        .unwrap();
        assert!(CodexVendor.mcp_entry(ConfigScope::Global, "m", &plain).is_some());
    }

    #[test]
    fn mcp_entry_ws_transport_is_declined() {
        let d = crate::oci::mcp::McpDescriptor::from_toml_str(
            "description = \"d\"\n[server]\ntransport = \"ws\"\nurl = \"wss://x/socket\"",
        )
        .unwrap();
        assert!(
            CodexVendor.mcp_entry(ConfigScope::Global, "m", &d).is_none(),
            "config.toml has no ws transport — decline"
        );
    }

    #[test]
    fn mcp_entry_maps_timeout_and_drops_other_refinements() {
        let d = crate::oci::mcp::McpDescriptor::from_toml_str(
            "description = \"d\"\n[server]\ntransport = \"stdio\"\ncommand = \"grim\"\ntimeout = 7000\ncwd = \"./srv\"\nalways_load = true\n",
        )
        .unwrap();
        let (_, value) = CodexVendor.mcp_entry(ConfigScope::Project, "m", &d).unwrap();
        assert_eq!(value["startup_timeout_ms"], 7000, "startup timeout is native, in ms");
        for key in [
            "timeout",
            "cwd",
            "always_load",
            "alwaysLoad",
            "headers_helper",
            "http_headers_helper",
        ] {
            assert!(
                value.get(key).is_none(),
                "no faithful Codex target for '{key}': {value}"
            );
        }
    }

    #[test]
    fn mcp_entry_http_maps_timeout_and_drops_headers_helper() {
        let d = crate::oci::mcp::McpDescriptor::from_toml_str(
            "description = \"d\"\n[server]\ntransport = \"http\"\nurl = \"https://mcp.example.com/mcp\"\ntimeout = 2500\nheaders_helper = \"/usr/local/bin/tok\"\n",
        )
        .unwrap();
        let (_, value) = CodexVendor.mcp_entry(ConfigScope::Global, "m", &d).unwrap();
        assert_eq!(value["startup_timeout_ms"], 2500);
        assert!(value.get("http_headers_helper").is_none(), "{value}");
        assert!(value.get("headers_helper").is_none(), "{value}");
    }

    #[test]
    fn mcp_entry_without_timeout_emits_no_startup_timeout() {
        let d = crate::oci::mcp::McpDescriptor::from_toml_str(
            "description = \"d\"\n[server]\ntransport = \"stdio\"\ncommand = \"grim\"\n",
        )
        .unwrap();
        let (_, value) = CodexVendor.mcp_entry(ConfigScope::Project, "m", &d).unwrap();
        assert!(value.get("startup_timeout_ms").is_none(), "{value}");
    }

    #[test]
    fn mcp_entry_http_unrepresentable_header_is_skipped() {
        // An env ref embedded in surrounding text has no faithful target:
        // http_headers is literal-only, env_http_headers is whole-value.
        for value in ["token ${API_TOKEN} extra", "${A}${B}"] {
            let mut descriptor = http_descriptor("https://api.example.com/mcp");
            descriptor
                .server
                .headers
                .insert("X-Auth".to_string(), value.to_string());
            assert!(
                CodexVendor
                    .mcp_entry(ConfigScope::Global, "grim-mcp", &descriptor)
                    .is_none(),
                "unrepresentable header value '{value}' must skip the descriptor"
            );
        }
    }

    // W7: HTTP header names are case-insensitive, but `s.headers` is a
    // `BTreeMap<String, String>` keyed on the raw (case-sensitive) name — so
    // `Authorization` and `authorization` are two distinct keys that BOTH
    // match the `eq_ignore_ascii_case("authorization")` bearer branch. Codex's
    // `config.toml` has a single `bearer_token_env_var` slot, so two colliding
    // Authorization headers are unrepresentable: the descriptor must fail
    // closed (decline) rather than silently emit one BTreeMap-order winner.
    #[test]
    fn mcp_entry_http_case_insensitive_duplicate_authorization_headers_are_declined() {
        let mut descriptor = http_descriptor("https://api.example.com/mcp");
        descriptor
            .server
            .headers
            .insert("Authorization".to_string(), "Bearer ${TOKEN_A}".to_string());
        descriptor
            .server
            .headers
            .insert("authorization".to_string(), "Bearer ${TOKEN_B}".to_string());
        assert!(
            CodexVendor
                .mcp_entry(ConfigScope::Global, "grim-mcp", &descriptor)
                .is_none(),
            "two case-insensitively-colliding Authorization headers are unrepresentable \
             for Codex (single bearer_token_env_var slot) — must decline, not pick a winner"
        );
    }

    // The case-insensitive collision guard fires on ANY duplicate header name,
    // not just the bearer slot: Codex's `http_headers`/`env_http_headers` maps
    // are themselves case-insensitive, so two names that differ only in case
    // (`X-Trace`/`x-trace`) are also unrepresentable — decline, don't emit a
    // BTreeMap-order winner.
    #[test]
    fn mcp_entry_http_case_insensitive_duplicate_nonauth_headers_are_declined() {
        let mut descriptor = http_descriptor("https://api.example.com/mcp");
        descriptor
            .server
            .headers
            .insert("X-Trace".to_string(), "on".to_string());
        descriptor
            .server
            .headers
            .insert("x-trace".to_string(), "off".to_string());
        assert!(
            CodexVendor
                .mcp_entry(ConfigScope::Global, "grim-mcp", &descriptor)
                .is_none(),
            "two case-insensitively-colliding non-auth headers are unrepresentable for Codex \
             (case-insensitive header slots) — must decline, not pick a winner"
        );
    }

    // S1: the bearer branch keys on `eq_ignore_ascii_case("authorization")`,
    // so a lowercase `authorization` header alone maps to `bearer_token_env_var`
    // exactly like the canonical `Authorization` — this guards against a
    // regression to a case-sensitive `==` comparison.
    #[test]
    fn mcp_entry_http_lowercase_authorization_maps_to_bearer_token_env_var() {
        let mut descriptor = http_descriptor("https://api.example.com/mcp");
        descriptor
            .server
            .headers
            .insert("authorization".to_string(), "Bearer ${API_TOKEN}".to_string());
        let (_, value) = CodexVendor
            .mcp_entry(ConfigScope::Global, "grim-mcp", &descriptor)
            .expect("lowercase authorization Bearer ${VAR} maps to bearer_token_env_var");
        assert_eq!(value["bearer_token_env_var"], "API_TOKEN");
        assert!(value.get("http_headers").is_none());
        assert!(value.get("env_http_headers").is_none());
    }

    // ── codex.reasoning-effort enum tracks the upstream native
    // `ReasoningEffort` set, including `xhigh` (a native variant — the
    // C3.6 drop was based on a refuted premise and was a regression) ──────

    #[test]
    fn agent_index_accepts_updated_reasoning_effort_literals() {
        for accepted in [
            "ultra",
            "max",
            "xhigh",
            "high",
            "medium",
            "low",
            "minimal",
            "none",
            "persistent",
        ] {
            let doc =
                format!("---\nname: rev\ndescription: d\nmetadata:\n  codex.reasoning-effort: {accepted}\n---\nbody\n");
            let out = CodexVendor
                .agent_index(&parsed_agent(&doc), "p", &RenderContext::default())
                .unwrap_or_else(|e| panic!("'{accepted}' must be an accepted reasoning-effort literal: {e}"))
                .unwrap();
            let value: toml::Value = toml::from_str(&out.document).expect("valid TOML");
            assert_eq!(
                value.as_table().unwrap()["model_reasoning_effort"].as_str(),
                Some(accepted)
            );
        }
    }

    #[test]
    fn agent_index_accepts_xhigh_reasoning_effort() {
        // `xhigh` is a native upstream `ReasoningEffort` variant; the C3.6
        // drop hard-failed a valid value (regression, now restored).
        let doc = "---\nname: rev\ndescription: d\nmetadata:\n  codex.reasoning-effort: xhigh\n---\nbody\n";
        let out = CodexVendor
            .agent_index(&parsed_agent(doc), "p", &RenderContext::default())
            .unwrap()
            .unwrap();
        let value: toml::Value = toml::from_str(&out.document).expect("valid TOML");
        assert_eq!(
            value.as_table().unwrap()["model_reasoning_effort"].as_str(),
            Some("xhigh")
        );
    }

    // ── C3.6: registry↔docs parity, extended to codex.* (mirrors
    // vendor_claude.rs::docs_reference_matches_claude_registry) ───────────

    #[test]
    fn docs_reference_matches_codex_registry() {
        // Doc/registry parity: `docs/src/content/docs/vendor-metadata.md` must document
        // exactly the `codex.*` keys the registry knows (CODEX_AGENT_FIELDS
        // — the skill registry is empty, see the module doc comment), so
        // the reference page cannot silently drift from the renderer.
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/docs/src/content/docs/vendor-metadata.md");
        let doc = std::fs::read_to_string(path)
            .expect("docs/src/content/docs/vendor-metadata.md exists (doc/registry parity)");
        let mut documented = std::collections::BTreeSet::new();
        for token in doc.split('`').skip(1).step_by(2) {
            if let Some(field) = token.strip_prefix("codex.")
                && !field.is_empty()
                && field.chars().all(|c| c.is_ascii_lowercase() || c == '-')
            {
                documented.insert(field.to_string());
            }
        }
        let registry: std::collections::BTreeSet<String> =
            CODEX_AGENT_FIELDS.iter().map(|f| f.field.to_string()).collect();
        assert_eq!(
            documented, registry,
            "vendor-metadata.md must document exactly the codex.* registry fields"
        );
    }

    // ── C3.9: Codex agent TOML escaping matrix ─────────────────────────────

    fn agent_with_body(name: &str, body: &str) -> ParsedAgent {
        ParsedAgent {
            frontmatter: crate::skill::AgentFrontmatter {
                name: crate::skill::SkillName::parse(name).unwrap(),
                description: crate::skill::SkillDescription::parse("Escaping case.").unwrap(),
                model: None,
                tools: None,
                metadata: Default::default(),
                extra: Default::default(),
            },
            body: body.to_string(),
        }
    }

    #[test]
    fn agent_index_toml_escaping_matrix_round_trips_and_is_deterministic() {
        let cases: &[(&str, &str)] = &[
            ("has-quotes", "She said \"hello\" to a \"friend\"."),
            ("has-backslashes", "C:\\Users\\test\\path and a literal \\n"),
            ("has-multiline", "line one\nline two\nline three"),
            ("has-crlf", "line one\r\nline two\r\n"),
            ("is-empty", ""),
        ];
        for (name, body) in cases {
            let agent = agent_with_body(name, body);
            let out = CodexVendor
                .agent_index(&agent, "p", &RenderContext::default())
                .unwrap_or_else(|e| panic!("{name}: must render: {e}"))
                .expect("Codex agents always transform");

            let value: toml::Value = toml::from_str(&out.document)
                .unwrap_or_else(|e| panic!("{name}: must produce valid TOML: {e}\n---\n{}", out.document));
            let table = value.as_table().unwrap();
            assert_eq!(
                table["developer_instructions"].as_str(),
                Some(*body),
                "{name}: round-tripped body must equal the source body exactly"
            );

            // Determinism: regenerating from the same input is byte-identical.
            let again = CodexVendor
                .agent_index(&agent, "p", &RenderContext::default())
                .unwrap()
                .unwrap();
            assert_eq!(
                out.document, again.document,
                "{name}: regeneration must be byte-identical"
            );
        }
    }
}
