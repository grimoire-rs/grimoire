// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The Grimoire Authors

//! Claude Code's vendor strategy: the richest native frontmatter surface.
//!
//! Claude reads typed extension fields in `SKILL.md` (booleans, enums) —
//! the registry below maps each `claude.*` metadata key to its native
//! key and type, as the official frontmatter reference documents it
//! (code.claude.com/docs/en/skills; verified 2026-09-27 against CLI
//! 2.1.283). Rules are near-canonical: `paths:`
//! is native (code.claude.com/docs/en/memory), so a plain rule installs
//! verbatim; a rule carrying tool-namespaced metadata is re-rendered to
//! the cleaned canonical shape (foreign vendor keys dropped).

use crate::install::native::RenderContext;
use std::path::{Path, PathBuf};

use crate::config::scope::ConfigScope;
use crate::oci::ArtifactKind;
use crate::oci::hook::{HookCommand, HookRegistration, HookShell, HookSurface};
use crate::skill::agent_frontmatter::ParsedAgent;
use crate::skill::rule_frontmatter::ParsedRule;

use super::claude_config;
use super::hook_command::{CommandForm, HostOs, WindowsShell};
use super::render::{self, RenderError, RenderedDoc};
use super::vendor::MergeClass::{Map, Scalar, Set};
use super::vendor::SettingsScopes::Both;
use super::vendor::SettingsValueType as Ty;
use super::vendor::{
    FieldType, HOOK_MARKER_KEY, HOOK_MARKER_VALUE, HookSpliceShape, KindSupport, KnownField, SettingsField,
    SplicedHandler, Vendor, env_dir, home_dir,
};

/// Claude Code.
pub struct ClaudeVendor;

/// `claude.*` skill fields → native Claude Code `SKILL.md` frontmatter.
///
/// `hooks` (an object) is deliberately absent: it cannot be expressed as a
/// single string metadata value; the separate hooks ADR owns that surface.
pub const CLAUDE_SKILL_FIELDS: &[KnownField] = &[
    KnownField {
        field: "disable-model-invocation",
        native: "disable-model-invocation",
        ty: FieldType::Bool,
    },
    KnownField {
        field: "user-invocable",
        native: "user-invocable",
        ty: FieldType::Bool,
    },
    KnownField {
        field: "model",
        native: "model",
        ty: FieldType::String,
    },
    KnownField {
        field: "effort",
        native: "effort",
        ty: FieldType::Enum(&["low", "medium", "high", "xhigh", "max"]),
    },
    KnownField {
        field: "context",
        native: "context",
        ty: FieldType::Enum(&["fork"]),
    },
    KnownField {
        field: "agent",
        native: "agent",
        ty: FieldType::String,
    },
    KnownField {
        field: "argument-hint",
        native: "argument-hint",
        ty: FieldType::String,
    },
    KnownField {
        // Note the native key uses an underscore — Claude reads
        // `when_to_use`, not `when-to-use`.
        field: "when-to-use",
        native: "when_to_use",
        ty: FieldType::String,
    },
    KnownField {
        field: "arguments",
        native: "arguments",
        ty: FieldType::String,
    },
    KnownField {
        field: "allowed-tools",
        native: "allowed-tools",
        ty: FieldType::String,
    },
    KnownField {
        field: "disallowed-tools",
        native: "disallowed-tools",
        ty: FieldType::String,
    },
    KnownField {
        field: "shell",
        native: "shell",
        ty: FieldType::Enum(&["bash", "powershell"]),
    },
    KnownField {
        field: "paths",
        native: "paths",
        ty: FieldType::String,
    },
    KnownField {
        // Only takes effect with `context: fork` (CLI v2.1.218+); passed
        // through as authored, like every other key.
        field: "background",
        native: "background",
        ty: FieldType::Bool,
    },
];

/// `claude.*` agent fields → native Claude Code subagent frontmatter
/// (code.claude.com/docs/en/sub-agents, "Supported frontmatter fields").
///
/// `model` and `tools` shadow the projected canonical common fields — the
/// documented per-vendor override escape hatch. Object-valued fields
/// (`mcpServers`, `hooks`) are deliberately absent: they cannot be
/// expressed as a single string metadata value.
pub const CLAUDE_AGENT_FIELDS: &[KnownField] = &[
    KnownField {
        field: "model",
        native: "model",
        ty: FieldType::String,
    },
    KnownField {
        field: "tools",
        native: "tools",
        ty: FieldType::String,
    },
    KnownField {
        field: "disallowed-tools",
        native: "disallowedTools",
        ty: FieldType::String,
    },
    KnownField {
        field: "permission-mode",
        native: "permissionMode",
        ty: FieldType::Enum(&[
            "default",
            "acceptEdits",
            "auto",
            "dontAsk",
            "bypassPermissions",
            "plan",
            "manual",
        ]),
    },
    KnownField {
        field: "max-turns",
        native: "maxTurns",
        ty: FieldType::Integer,
    },
    KnownField {
        field: "skills",
        native: "skills",
        ty: FieldType::CommaList,
    },
    KnownField {
        field: "memory",
        native: "memory",
        ty: FieldType::Enum(&["user", "project", "local"]),
    },
    KnownField {
        field: "background",
        native: "background",
        ty: FieldType::Bool,
    },
    KnownField {
        field: "effort",
        native: "effort",
        ty: FieldType::Enum(&["low", "medium", "high", "xhigh", "max"]),
    },
    KnownField {
        field: "isolation",
        native: "isolation",
        ty: FieldType::Enum(&["worktree"]),
    },
    KnownField {
        field: "color",
        native: "color",
        ty: FieldType::Enum(&["red", "blue", "green", "yellow", "purple", "orange", "pink", "cyan"]),
    },
    KnownField {
        field: "initial-prompt",
        native: "initialPrompt",
        ty: FieldType::String,
    },
    KnownField {
        // CLI v2.1.296+; the CLI documents 100000 to 1000000 and ignores a value outside it.
        field: "auto-compact-window",
        native: "autoCompactWindow",
        ty: FieldType::Integer,
    },
    KnownField {
        // CLI v2.1.271+; an older CLI ignores the unknown key.
        field: "omit-claude-md",
        native: "omitClaudeMd",
        ty: FieldType::Bool,
    },
];

/// The common agent fields a lifted `claude.*` key may silently override.
const CLAUDE_AGENT_OVERRIDES: &[&str] = &["model", "tools"];

/// Claude's settings keys, from the list in `adr_settings_artifact_kind.md`.
const CLAUDE_SETTINGS_FIELDS: &[SettingsField] = &[
    SettingsField::new("/model", Ty::String, Scalar, Both),
    SettingsField::new(
        "/effortLevel",
        Ty::Enum(&["low", "medium", "high", "xhigh"]),
        Scalar,
        Both,
    ),
    SettingsField::new("/outputStyle", Ty::String, Scalar, Both),
    SettingsField::new("/language", Ty::String, Scalar, Both),
    SettingsField::new("/spinnerTipsEnabled", Ty::Bool, Scalar, Both),
    SettingsField::new("/alwaysThinkingEnabled", Ty::Bool, Scalar, Both),
    SettingsField::new("/includeGitInstructions", Ty::Bool, Scalar, Both),
    SettingsField::new("/permissions/allow", Ty::StringList, Set, Both),
    SettingsField::new("/permissions/deny", Ty::StringList, Set, Both),
    SettingsField::new("/permissions/ask", Ty::StringList, Set, Both),
    SettingsField {
        // Claude ignores `auto` and `bypassPermissions` from a local file.
        project_values: Some(&["default", "acceptEdits", "plan", "dontAsk", "manual"]),
        ..SettingsField::new(
            "/permissions/defaultMode",
            Ty::Enum(&[
                "default",
                "acceptEdits",
                "plan",
                "auto",
                "dontAsk",
                "bypassPermissions",
                "manual",
            ]),
            Scalar,
            Both,
        )
    },
    SettingsField::new("/sandbox/enabled", Ty::Bool, Scalar, Both),
    SettingsField::new(
        "/extraKnownMarketplaces/<name>",
        Ty::Atomic { keys: &["source"] },
        Map,
        Both,
    ),
    // `custom:` themes name a theme file, which a package cannot ship.
    SettingsField::new(
        "/theme",
        Ty::Enum(&[
            "auto",
            "dark",
            "light",
            "dark-daltonized",
            "light-daltonized",
            "dark-ansi",
            "light-ansi",
        ]),
        Scalar,
        Both,
    ),
    SettingsField::new("/editorMode", Ty::Enum(&["normal", "vim"]), Scalar, Both),
    SettingsField::new("/tui", Ty::Enum(&["default", "fullscreen"]), Scalar, Both),
    // A user's `"attribution": false` is not an object, so a piece below it is
    // refused as any value of another type is, and `false` stays without `--force`.
    SettingsField::new("/attribution/commit", Ty::String, Scalar, Both),
    SettingsField::new("/attribution/pr", Ty::String, Scalar, Both),
    SettingsField::new("/attribution/sessionUrl", Ty::Bool, Scalar, Both),
    // A relative entry resolves against the project root in a project or local
    // file and against `~/.claude` in the user file. An admin-required sandbox
    // ignores a repository file's `allowWrite` entries, and its `allowRead`
    // entries under a path a managed, `--settings` or user file denies. While
    // `permissions.blockReadsOutsideWorkingDirectories` is on, repository
    // settings contribute no `allowWrite` or `allowRead` entries.
    SettingsField::new("/sandbox/filesystem/allowWrite", Ty::StringList, Set, Both),
    SettingsField::new("/sandbox/filesystem/denyWrite", Ty::StringList, Set, Both),
    SettingsField::new("/sandbox/filesystem/denyRead", Ty::StringList, Set, Both),
    SettingsField::new("/sandbox/filesystem/allowRead", Ty::StringList, Set, Both),
];

/// Native hook events claude documents.
const KNOWN_NATIVE_EVENTS: &[&str] = &[
    "SessionStart",
    "Setup",
    "UserPromptSubmit",
    "UserPromptExpansion",
    "PreSkillShellCommand",
    "PreToolUse",
    "PermissionRequest",
    "PermissionDenied",
    "PostToolUse",
    "PostToolUseFailure",
    "PostToolBatch",
    "Notification",
    "MessageDisplay",
    "SubagentStart",
    "SubagentStop",
    "TaskCreated",
    "TaskCompleted",
    "Stop",
    "StopFailure",
    "TeammateIdle",
    "InstructionsLoaded",
    "ConfigChange",
    "CwdChanged",
    "DirectoryAdded",
    "FileChanged",
    "WorktreeCreate",
    "WorktreeRemove",
    "PreCompact",
    "PostCompact",
    "PreModelSwitch",
    "PostModelSwitch",
    "Elicitation",
    "ElicitationResult",
    "SessionEnd",
];

impl Vendor for ClaudeVendor {
    fn known_native_events(&self) -> &'static [&'static str] {
        KNOWN_NATIVE_EVENTS
    }

    fn name(&self) -> &'static str {
        "claude"
    }

    fn root_dir(&self) -> &'static str {
        ".claude"
    }

    /// Claude hosts every kind, a mod included.
    fn kind_support(&self, _kind: ArtifactKind) -> KindSupport {
        KindSupport::Native
    }

    fn skill_fields(&self) -> &'static [KnownField] {
        CLAUDE_SKILL_FIELDS
    }

    /// Claude's hook registrations are a managed member spliced into a config
    /// the **user** owns — `~/.claude/settings.json` at global scope,
    /// `<workspace>/.claude/settings.local.json` at project scope.
    ///
    /// **Claude is the only client grim registers at project scope**, and the
    /// asymmetry is not about the surface's shape: `settings.local.json` is
    /// gitignored by the client itself, so an absolute launcher path written
    /// there is correct by construction and nothing armable is committed (I1,
    /// attacker T3). Codex and copilot have working project surfaces too and
    /// still decline, because theirs are *tracked* files.
    ///
    /// A shell-form command string is run by `/bin/sh` with full expansion, so
    /// Claude is immune because grim writes an absolute literal into a
    /// non-committed file, not because it has no shell. The command carries no
    /// shell guard: the launcher exits 0 itself when it has nothing to do, and a
    /// missing one surfaces as Claude's own non-blocking hook error.
    ///
    /// **Watchlisted, and I1 leans on it:** that Claude Code itself adds
    /// `settings.local.json` to `.gitignore` is documented upstream but was
    /// **not** verified by execution (WP-B row S4 — the probe file was
    /// hand-written). Re-verify before widening anything that depends on it.
    fn hook_surface(&self) -> Option<HookSurface> {
        Some(HookSurface::SpliceConfig)
    }

    fn hook_config_path(&self, workspace: &Path, scope: ConfigScope) -> Option<PathBuf> {
        hook_config_path(workspace, scope)
    }

    /// Exec form only in the user-level `~/.claude/settings.json` on Unix.
    /// Copilot reads the project `.claude/settings.local.json` too and drops
    /// `args`, which would run the launcher with no operands and deny every
    /// Copilot tool call, so the project file keeps the shell string.
    fn hook_command_form(&self, scope: ConfigScope, host_os: HostOs) -> CommandForm {
        match (scope, host_os) {
            (ConfigScope::Global, HostOs::Unix) => CommandForm::Exec,
            _ => CommandForm::Shell(WindowsShell::PowerShell),
        }
    }

    /// Claude's nested address: `hooks.<Event>[].hooks[]`, groups keyed on
    /// `matcher`.
    ///
    /// **`*` is the match-all group value**, which is Claude's own documented
    /// spelling for "every tool". It is deliberately *not* shared with the two
    /// `OwnFile` clients, which omit the field instead — copilot rejects `*` as
    /// an invalid regex, so one shared literal would silently skip every
    /// match-all hook there.
    ///
    /// The element is `{type, command, timeout?, com.grimoire.managed}`. The
    /// marker goes on the **element**, never the enclosing group: the splice
    /// primitives test ownership against elements, so a group-level marker
    /// makes the upsert refuse and the reap own nothing.
    fn hook_splice_shape(&self) -> Option<HookSpliceShape> {
        Some(HookSpliceShape {
            container: "hooks",
            group_key: "matcher",
            elements_key: "hooks",
        })
    }

    fn native_handler_types(&self) -> &'static [&'static str] {
        &["http", "mcp_tool", "prompt", "agent"]
    }

    fn hook_spliced_handler(&self, registration: &HookRegistration) -> Option<SplicedHandler> {
        let mut element = serde_json::Map::new();
        element.insert("type".to_string(), serde_json::Value::String("command".to_string()));
        match &registration.command {
            HookCommand::Native(_) => element = registration.native_element("timeout")?,
            HookCommand::Shell(command) => {
                element.insert("command".to_string(), serde_json::Value::String(command.clone()));
                if registration.shell == Some(HookShell::PowerShell) {
                    element.insert("shell".to_string(), serde_json::Value::String("powershell".to_string()));
                }
            }
            // An empty argv is a caller bug that `converge_splice` treats as a refusal.
            HookCommand::Argv(argv) => {
                let (program, args) = argv.split_first()?;
                element.insert("command".to_string(), serde_json::Value::String(program.clone()));
                element.insert("args".to_string(), serde_json::json!(args));
            }
        }
        if !matches!(registration.command, HookCommand::Native(_)) {
            if let Some(timeout) = registration.timeout {
                element.insert("timeout".to_string(), serde_json::Value::from(timeout));
            }
            element.extend(registration.fields.iter().map(|(k, v)| (k.clone(), v.clone())));
        }
        element.insert(
            HOOK_MARKER_KEY.to_string(),
            serde_json::Value::String(HOOK_MARKER_VALUE.to_string()),
        );
        Some(SplicedHandler {
            shape: self.hook_splice_shape()?,
            member: registration.event.clone(),
            group_value: registration.matcher.clone().unwrap_or_else(|| "*".to_string()),
            element: serde_json::Value::Object(element),
        })
    }

    // Rules: `paths:` is native and authored canonically; Claude defines
    // no vendor-specific rule fields today, so the registry is empty.

    fn agent_fields(&self) -> &'static [KnownField] {
        CLAUDE_AGENT_FIELDS
    }

    fn settings_fields(&self) -> &'static [SettingsField] {
        CLAUDE_SETTINGS_FIELDS
    }

    /// The file hooks register in at project scope, the one no repository
    /// tracks, and `settings.json` under the global root.
    fn settings_config_path(&self, workspace: &Path, scope: ConfigScope) -> Option<PathBuf> {
        match scope {
            ConfigScope::Project => hook_config_path(workspace, scope),
            ConfigScope::Global => global_settings_path(global_root(config_dir_override(), home_dir())),
        }
    }

    fn detect(&self, workspace: &Path, scope: ConfigScope) -> bool {
        // A client whose only footprint is its grim-managed MCP config is
        // still a real Claude user — check that path too (`.mcp.json` for
        // project scope, `.claude.json` for global scope).
        let mcp_present = self.mcp_config_path(workspace, scope).is_some_and(|p| p.is_file());
        match scope {
            ConfigScope::Project => workspace.join(".claude").exists() || mcp_present,
            // Global: the native user-level root Claude actually discovers
            // (or its `$CLAUDE_CONFIG_DIR` override) being present marks
            // Claude as a configured client on this machine.
            ConfigScope::Global => {
                global_root(config_dir_override(), home_dir()).is_some_and(|p| p.exists()) || mcp_present
            }
        }
    }

    fn skills_root(&self, workspace: &Path, scope: ConfigScope) -> PathBuf {
        scope_root(workspace, scope).join("skills")
    }

    fn rule_path(&self, workspace: &Path, scope: ConfigScope, name: &str) -> PathBuf {
        rules_dir(&scope_root(workspace, scope)).join(format!("{name}.md"))
    }

    fn agent_path(&self, workspace: &Path, scope: ConfigScope, name: &str) -> PathBuf {
        scope_root(workspace, scope).join("agents").join(format!("{name}.md"))
    }

    fn mcp_config_path(&self, workspace: &Path, scope: ConfigScope) -> Option<PathBuf> {
        match scope {
            // The team-shared project MCP config at the workspace root.
            ConfigScope::Project => Some(workspace.join(".mcp.json")),
            // Claude Code's user-scope servers live in `.claude.json` — a
            // SIBLING of the `~/.claude` root (inside `$CLAUDE_CONFIG_DIR`
            // when set, which relocates every Claude path). `None` without
            // a resolvable home: never a CWD-relative fallback.
            ConfigScope::Global => Some(user_config_dir(config_dir_override(), home_dir())?.join(".claude.json")),
        }
    }

    /// Register/deregister the `claudeMdExcludes` entry for every rule
    /// that installed a support directory — grim's own copy of that tree
    /// into `rules/` would otherwise auto-load as unconditional context
    /// (grimoire-rs/grimoire#102). See [`claude_config`].
    fn sync_config(
        &self,
        state: &super::install_state::InstallState,
        workspace: &Path,
        scope: ConfigScope,
        retired: &[super::install_state::ClientOutput],
        adds: super::vendor::SyncAdds<'_>,
    ) -> std::io::Result<()> {
        claude_config::sync_for_state(state, workspace, scope, retired, adds)
    }

    fn mcp_entry(
        &self,
        scope: ConfigScope,
        name: &str,
        descriptor: &crate::oci::mcp::McpDescriptor,
    ) -> Option<(String, serde_json::Value)> {
        use crate::oci::mcp::McpTransport;

        // Claude's schema IS the canonical shape and `${VAR}` is native —
        // no env translation, stdio needs no explicit `type`.
        let s = &descriptor.server;
        let mut entry = serde_json::Map::new();
        match s.transport {
            McpTransport::Stdio => {
                entry.insert("command".into(), serde_json::json!(s.command));
                if !s.args.is_empty() {
                    entry.insert("args".into(), serde_json::json!(s.args));
                }
                if !s.env.is_empty() {
                    entry.insert("env".into(), serde_json::json!(s.env));
                }
            }
            McpTransport::Http | McpTransport::Sse | McpTransport::Ws => {
                entry.insert("type".into(), serde_json::json!(s.transport.to_string()));
                entry.insert("url".into(), serde_json::json!(s.url));
                if !s.headers.is_empty() {
                    entry.insert("headers".into(), serde_json::json!(s.headers));
                }
            }
        }
        // Refinement fields — Claude reads all three natively. Descriptor
        // validation guarantees `headers_helper` only appears on remote.
        if let Some(timeout) = s.timeout {
            entry.insert("timeout".into(), serde_json::json!(timeout));
        }
        if let Some(always_load) = s.always_load {
            entry.insert("alwaysLoad".into(), serde_json::json!(always_load));
        }
        if let Some(helper) = &s.headers_helper {
            entry.insert("headersHelper".into(), serde_json::json!(helper));
        }
        if let Some(oauth) = &s.oauth {
            // Claude has no issuer key; dropping it could change which authorization server is trusted.
            if oauth.authorization_server_issuer.is_some() {
                tracing::warn!(
                    "mcp server '{name}' skipped for claude ({scope}): oauth authorization_server_issuer has no Claude mapping"
                );
                return None;
            }
            let mut o = serde_json::Map::new();
            if let Some(client_id) = &oauth.client_id {
                o.insert("clientId".into(), serde_json::json!(client_id));
            }
            if let Some(port) = oauth.callback_port {
                o.insert("callbackPort".into(), serde_json::json!(port));
            }
            if let Some(url) = &oauth.auth_server_metadata_url {
                o.insert("authServerMetadataUrl".into(), serde_json::json!(url));
            }
            if !oauth.scopes.is_empty() {
                o.insert("scopes".into(), serde_json::json!(oauth.scopes));
            }
            entry.insert("oauth".into(), serde_json::Value::Object(o));
        }
        Some((format!("/mcpServers/{name}"), serde_json::Value::Object(entry)))
    }

    fn skill_index(&self, doc: &str, ctx: &RenderContext) -> Result<Option<RenderedDoc>, RenderError> {
        render::render_skill_doc(doc, self, ctx)
    }

    fn rule_index(
        &self,
        parsed: &ParsedRule,
        _scope: ConfigScope,
        _pinned: &str,
        ctx: &RenderContext,
    ) -> Result<Option<RenderedDoc>, RenderError> {
        // A plain rule installs verbatim (`paths:` is native). Only a rule
        // carrying tool-namespaced metadata is re-rendered: own-namespace
        // keys lift (none known today — unknown ones warn), foreign vendor
        // keys drop, plain keys stay.
        render::render_rule_canonical(parsed, self, ctx)
    }

    fn agent_index(
        &self,
        parsed: &ParsedAgent,
        _pinned: &str,
        ctx: &RenderContext,
    ) -> Result<Option<RenderedDoc>, RenderError> {
        // The canonical agent format IS Claude's native subagent format: a
        // plain agent installs verbatim. Only an agent carrying
        // tool-namespaced metadata is re-rendered — own-namespace keys lift
        // (a `claude.model`/`claude.tools` key silently overrides the
        // projected common field), foreign vendor keys drop.
        render::render_agent_canonical(parsed, self, CLAUDE_AGENT_OVERRIDES, ctx)
    }

    // **No `sync_config` override.** Hook convergence deliberately does *not*
    // ride that seam: it needs the resolved hook policy (the feature flag and
    // per-registry trust), the anchor roots, `$GRIM_HOME` and the running
    // binary's path, none of which `sync_config(state, workspace, scope)` can
    // see. It runs instead through `hook_registrar::converge_clients`, called
    // once per mutating command with the policy the command resolved. Claude
    // owns no other vendor config, so the trait default (a no-op) is correct
    // here.
}

/// Claude's layout root for a scope: the project `.claude` dir, or the
/// native user-level config root Claude Code actually discovers (falling
/// back to the workspace layout when neither `$CLAUDE_CONFIG_DIR` nor
/// `$HOME` resolves).
/// The settings file Claude reads hook registrations from, per scope.
///
/// **Two different files, and the difference is the whole reason Claude is the
/// only client grim registers at project scope:**
///
/// - project → `<workspace>/.claude/settings.local.json`, which the client
///   itself treats as per-developer local. That is what lets an **absolute**
///   launcher path live inside a repository without violating I1: the path is
///   correct on this machine only, and nothing armable is committed.
/// - global → `<claude_root>/settings.json` (`$CLAUDE_CONFIG_DIR` when set).
///
/// Never `settings.json` at project scope: that file is tracked in most repos,
/// and a tracked registration is the shape § Launcher rejected outright.
///
/// Always `Some` — [`scope_root`] falls back to the project `.claude` dir rather
/// than failing — so the `Option` exists for signature parity with the two
/// global-only vendors, not because Claude can lack a surface.
fn hook_config_path(workspace: &Path, scope: ConfigScope) -> Option<PathBuf> {
    let file = match scope {
        ConfigScope::Project => "settings.local.json",
        ConfigScope::Global => "settings.json",
    };
    Some(scope_root(workspace, scope).join(file))
}

/// `settings.json` under the resolved global `root`. No root, no file: a
/// workspace stand-in would be the tracked `.claude/settings.json`, which is
/// why this does not share [`hook_config_path`]'s fallback.
fn global_settings_path(root: Option<PathBuf>) -> Option<PathBuf> {
    root.map(|root| root.join("settings.json"))
}

pub(crate) fn scope_root(workspace: &Path, scope: ConfigScope) -> PathBuf {
    match scope {
        ConfigScope::Project => workspace.join(".claude"),
        ConfigScope::Global => {
            global_root(config_dir_override(), home_dir()).unwrap_or_else(|| workspace.join(".claude"))
        }
    }
}

/// The `rules/` directory under an already-resolved Claude layout `root`.
///
/// The one place that segment is spelled. [`claude_config`] names the very
/// same directory inside every `claudeMdExcludes` element it writes, and
/// probes it once more to *decline* removing the exclusion of a support tree
/// still on disk. So a segment move reaching only one of the two makes every
/// element written before the move **unremovable** — removal recomputes the
/// spelling and matches it exactly, and the suppressor would then be probing
/// a directory nothing was ever written to. (The risk is the inverse of the
/// old filesystem-owned reaper's: unremovable, not over-removed.)
/// `claude_config`'s own pin test states the same thing from the other side.
/// Takes a resolved root rather than `(workspace, scope)` because the two
/// callers resolve it differently: rendering falls back to the workspace,
/// the config sync refuses to (see `claude_config::scope_root`).
pub(crate) fn rules_dir(root: &Path) -> PathBuf {
    root.join("rules")
}

/// Claude Code's user-level config root. `$CLAUDE_CONFIG_DIR` replaces the
/// **entire** `~/.claude` tree when set — "every ~/.claude path … lives
/// under that directory instead" (code.claude.com/docs/en/claude-directory)
/// — so skills and rules both follow it; else `~/.claude`. The
/// [`PathAnchor`](super::path_anchor) `ClaudeRoot` anchor is rooted here.
pub(crate) fn global_root(config_dir_override: Option<PathBuf>, home: Option<PathBuf>) -> Option<PathBuf> {
    config_dir_override.or_else(|| home.map(|h| h.join(".claude")))
}

/// The directory holding Claude Code's user config file `.claude.json`:
/// `$CLAUDE_CONFIG_DIR` when set (the file relocates with it), else `$HOME`
/// (the file is a *sibling* of `~/.claude`, not inside it). The
/// [`PathAnchor`](super::path_anchor) `ClaudeUserDir` anchor is rooted here.
pub(crate) fn user_config_dir(config_dir_override: Option<PathBuf>, home: Option<PathBuf>) -> Option<PathBuf> {
    config_dir_override.or(home)
}

/// The `CLAUDE_CONFIG_DIR` Claude Code itself runs with: the value every
/// global Claude path resolves against. Feed it to [`global_root`] and
/// [`user_config_dir`] in place of the raw shell variable.
///
/// Resolved once per process: every Claude path in one run agrees on one root,
/// and the settings files are read once rather than per path. The inputs are
/// process-lifetime anyway — the environment cannot change under grim
/// (`set_var` is `unsafe`, and this crate forbids it).
pub(crate) fn config_dir_override() -> Option<PathBuf> {
    static RESOLVED: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    RESOLVED
        .get_or_init(|| config_dir_from(env_dir("CLAUDE_CONFIG_DIR"), home_dir(), &managed_settings_dir()))
        .clone()
}

/// [`config_dir_override`] with every input injected, so tests never read
/// the system managed-settings directory.
///
/// Claude writes each settings `env` entry into its process environment,
/// replacing the value inherited from the shell
/// (code.claude.com/docs/en/env-vars, "Precedence"), and managed settings
/// outrank user settings. Project and local settings cannot set this variable
/// (Claude ≥ 2.1.251), so they are never read. Order, highest first:
///
/// 1. managed `env` — `managed-settings.json`, then `managed-settings.d/*.json`
///    in name order, a later file replacing an earlier value;
/// 2. user `env` — `settings.json` in the root the shell value alone resolves
///    (`$CLAUDE_CONFIG_DIR` else `~/.claude`), which is where Claude keeps it;
/// 3. the shell value.
///
/// MDM, registry and server-managed policy are not files grim can read.
pub(crate) fn config_dir_from(shell: Option<PathBuf>, home: Option<PathBuf>, managed_dir: &Path) -> Option<PathBuf> {
    let managed = managed_setting_files(managed_dir)
        .iter()
        .rev()
        .find_map(|f| settings_env_config_dir(f));
    managed
        .or_else(|| {
            global_root(shell.clone(), home).and_then(|root| settings_env_config_dir(&root.join("settings.json")))
        })
        .or(shell)
}

/// Claude Code's system managed-settings directory
/// (code.claude.com/docs/en/managed-settings, "Where each mechanism stores
/// the policy").
fn managed_settings_dir() -> PathBuf {
    if cfg!(windows) {
        PathBuf::from(r"C:\Program Files\ClaudeCode")
    } else if cfg!(target_os = "macos") {
        PathBuf::from("/Library/Application Support/ClaudeCode")
    } else {
        PathBuf::from("/etc/claude-code")
    }
}

/// `managed-settings.json`, then every non-hidden `*.json` drop-in under
/// `managed-settings.d/`, in the order Claude merges them.
fn managed_setting_files(dir: &Path) -> Vec<PathBuf> {
    let mut drop_ins: Vec<PathBuf> = std::fs::read_dir(dir.join("managed-settings.d"))
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.extension().is_some_and(|x| x == "json")
                && p.file_name().is_some_and(|n| !n.to_string_lossy().starts_with('.'))
        })
        .collect();
    drop_ins.sort();
    std::iter::once(dir.join("managed-settings.json"))
        .chain(drop_ins)
        .collect()
}

/// `env.CLAUDE_CONFIG_DIR` from one settings file. The file is the user's or
/// an admin's, so its value is untrusted input: a missing or unreadable file,
/// invalid JSON, a non-string value, or anything but an absolute path free of
/// `..` drops the layer (debug log) and never fails the command. Nothing is
/// expanded — not `~`, not `$VAR`.
fn settings_env_config_dir(file: &Path) -> Option<PathBuf> {
    let text = crate::store::read_regular_to_string(file).ok()?;
    // Claude's loader drops one leading BOM before parsing, so a file it reads must read here.
    let json = text.strip_prefix('\u{feff}').unwrap_or(&text);
    let doc: serde_json::Value = match serde_json::from_str(json) {
        Ok(doc) => doc,
        Err(e) => {
            tracing::debug!(file = %file.display(), "ignoring unparseable Claude settings file: {e}");
            return None;
        }
    };
    let value = doc.get("env")?.get("CLAUDE_CONFIG_DIR")?;
    let path = value.as_str().filter(|s| !s.is_empty()).map(PathBuf::from);
    match path {
        Some(p) if p.is_absolute() && !p.components().any(|c| c == std::path::Component::ParentDir) => Some(p),
        _ => {
            tracing::debug!(file = %file.display(), "ignoring env.CLAUDE_CONFIG_DIR: not an absolute path without `..`");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    /// `(managed dir, home)` in a fresh temp tree, neither touching a system path.
    fn settings_env_fixture() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let tmp = tempfile::tempdir().unwrap();
        let managed = tmp.path().join("managed");
        let home = tmp.path().join("home");
        std::fs::create_dir_all(&managed).unwrap();
        std::fs::create_dir_all(home.join(".claude")).unwrap();
        (tmp, managed, home)
    }

    fn write_env(file: &Path, value: &serde_json::Value) {
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(
            file,
            serde_json::json!({ "env": { "CLAUDE_CONFIG_DIR": value } }).to_string(),
        )
        .unwrap();
    }

    #[test]
    fn hook_spliced_handler_writes_an_argv_as_command_and_args() {
        let registration = |command| HookRegistration {
            event: "PreToolUse".to_owned(),
            matcher: Some("Bash".to_owned()),
            command,
            shell: None,
            timeout: Some(5),
            fields: Default::default(),
        };
        let argv = [
            "/h/my dir/grim-hook",
            "claude",
            "PreToolUse",
            "0123456789abcdef0123456789abcdef",
        ];
        let handler = ClaudeVendor
            .hook_spliced_handler(&registration(HookCommand::Argv(argv.map(str::to_owned).to_vec())))
            .unwrap();
        assert_eq!(
            handler.element,
            serde_json::json!({
                "type": "command",
                "command": "/h/my dir/grim-hook",
                "args": ["claude", "PreToolUse", "0123456789abcdef0123456789abcdef"],
                "timeout": 5,
                "com.grimoire.managed": "hook-dispatcher",
            })
        );
        assert!(
            ClaudeVendor
                .hook_spliced_handler(&registration(HookCommand::Argv(Vec::new())))
                .is_none()
        );
    }

    #[test]
    fn hook_spliced_handler_merges_fields_before_the_marker() {
        let registration = crate::oci::hook::HookRegistration {
            event: "PreToolUse".to_owned(),
            matcher: Some("Bash".to_owned()),
            command: crate::oci::hook::HookCommand::Argv(vec!["/h/grim-hook".to_owned(), "claude".to_owned()]),
            shell: None,
            timeout: Some(5),
            fields: [("extra".to_owned(), serde_json::json!({"a": 1}))].into(),
        };
        let handler = ClaudeVendor.hook_spliced_handler(&registration).unwrap();
        assert_eq!(
            handler.element,
            serde_json::json!({
                "type": "command",
                "command": "/h/grim-hook",
                "args": ["claude"],
                "timeout": 5,
                "extra": {"a": 1},
                "com.grimoire.managed": "hook-dispatcher",
            })
        );
    }

    #[test]
    fn config_dir_precedence_is_managed_then_user_then_shell() {
        let (tmp, managed, home) = settings_env_fixture();
        // Absolute in the host's own spelling, so the Windows run sees one too.
        let abs = |tail: &str| tmp.path().join(tail);
        let shell = Some(abs("shell"));
        assert_eq!(
            config_dir_from(None, Some(home.clone()), &managed),
            None,
            "nothing set anywhere"
        );
        assert_eq!(config_dir_from(shell.clone(), Some(home.clone()), &managed), shell);

        write_env(&home.join(".claude/settings.json"), &serde_json::json!(abs("user")));
        assert_eq!(
            config_dir_from(None, Some(home.clone()), &managed),
            Some(abs("user")),
            "user settings env relocates the root"
        );
        // The shell value decides WHERE the user settings file is, and the
        // settings value then replaces it (env-vars "Precedence").
        write_env(
            &abs("shell").join("settings.json"),
            &serde_json::json!(abs("from-shell-root")),
        );
        assert_eq!(
            config_dir_from(shell.clone(), Some(home.clone()), &managed),
            Some(abs("from-shell-root")),
            "a settings env value beats the inherited shell value"
        );

        write_env(
            &managed.join("managed-settings.json"),
            &serde_json::json!(abs("managed")),
        );
        assert_eq!(
            config_dir_from(shell, Some(home.clone()), &managed),
            Some(abs("managed"))
        );

        // Drop-ins merge after the base file, in name order; the last wins.
        write_env(
            &managed.join("managed-settings.d/20-b.json"),
            &serde_json::json!(abs("b")),
        );
        write_env(
            &managed.join("managed-settings.d/10-a.json"),
            &serde_json::json!(abs("a")),
        );
        write_env(
            &managed.join("managed-settings.d/.30-hidden.json"),
            &serde_json::json!(abs("hidden")),
        );
        write_env(
            &managed.join("managed-settings.d/40-c.txt"),
            &serde_json::json!(abs("txt")),
        );
        assert_eq!(config_dir_from(None, Some(home), &managed), Some(abs("b")));
    }

    /// Claude's loader drops one leading BOM before `JSON.parse`, so a settings
    /// file saved by a Windows editor still relocates the root.
    fn write_with_bom(file: &Path, abs: &Path) {
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        let body = serde_json::json!({ "env": { "CLAUDE_CONFIG_DIR": abs } }).to_string();
        std::fs::write(file, format!("\u{feff}{body}")).unwrap();
    }

    #[test]
    fn bom_prefixed_user_settings_still_relocate_the_root() {
        let (tmp, managed, home) = settings_env_fixture();
        let want = tmp.path().join("user");
        write_with_bom(&home.join(".claude/settings.json"), &want);
        assert_eq!(config_dir_from(None, Some(home), &managed), Some(want));
    }

    #[test]
    fn bom_prefixed_managed_settings_still_relocate_the_root() {
        let (tmp, managed, home) = settings_env_fixture();
        let want = tmp.path().join("managed");
        write_with_bom(&managed.join("managed-settings.json"), &want);
        assert_eq!(config_dir_from(None, Some(home), &managed), Some(want));
    }

    #[test]
    fn only_one_leading_bom_is_stripped() {
        let (tmp, managed, home) = settings_env_fixture();
        let settings = home.join(".claude/settings.json");
        write_with_bom(&settings, &tmp.path().join("user"));
        let text = std::fs::read_to_string(&settings).unwrap();
        std::fs::write(&settings, format!("\u{feff}{text}")).unwrap();
        assert_eq!(config_dir_from(None, Some(home), &managed), None);
    }

    #[test]
    fn untrusted_settings_values_are_ignored_never_fatal() {
        let (tmp, managed, home) = settings_env_fixture();
        let abs = |tail: &str| tmp.path().join(tail);
        let settings = home.join(".claude/settings.json");
        for bad in [
            serde_json::json!("relative/dir"),
            serde_json::json!("~/claude"),
            serde_json::json!(""),
            serde_json::json!(42),
            serde_json::json!(null),
            serde_json::json!(abs("x").join("..").join("y")),
        ] {
            write_env(&settings, &bad);
            assert_eq!(config_dir_from(None, Some(home.clone()), &managed), None, "{bad}");
        }
        std::fs::write(&settings, "{ not json").unwrap();
        assert_eq!(config_dir_from(None, Some(home.clone()), &managed), None);
        std::fs::write(&settings, r#"{"env": "flat"}"#).unwrap();
        assert_eq!(config_dir_from(None, Some(home.clone()), &managed), None);
        // A broken managed layer falls through to the next one.
        std::fs::write(managed.join("managed-settings.json"), "[").unwrap();
        write_env(&settings, &serde_json::json!(abs("user")));
        assert_eq!(config_dir_from(None, Some(home), &managed), Some(abs("user")));
    }

    #[test]
    fn global_root_resolution_order() {
        assert_eq!(
            global_root(Some(PathBuf::from("/custom/cc")), Some(PathBuf::from("/home/u"))),
            Some(PathBuf::from("/custom/cc")),
            "CLAUDE_CONFIG_DIR replaces ~/.claude entirely"
        );
        assert_eq!(
            global_root(None, Some(PathBuf::from("/home/u"))),
            Some(PathBuf::from("/home/u/.claude"))
        );
        assert_eq!(
            global_root(None, None),
            None,
            "no override, no home ⇒ caller falls back"
        );
    }

    #[test]
    fn detect_project_scope_follows_dot_claude_dir() {
        let tmp = tempfile::tempdir().unwrap();
        let w = tmp.path();
        assert!(
            !ClaudeVendor.detect(w, ConfigScope::Project),
            "absent .claude ⇒ not detected"
        );
        std::fs::create_dir_all(w.join(".claude")).unwrap();
        assert!(
            ClaudeVendor.detect(w, ConfigScope::Project),
            "present .claude ⇒ detected"
        );
    }

    #[test]
    fn docs_reference_matches_claude_registry() {
        // Doc/registry parity: `docs/src/content/docs/vendor-metadata.md` must document
        // exactly the `claude.*` keys the registries know (the skill ∪
        // agent union), so the reference page cannot silently drift from
        // the renderer.
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/docs/src/content/docs/vendor-metadata.md");
        let doc = std::fs::read_to_string(path)
            .expect("docs/src/content/docs/vendor-metadata.md exists (doc/registry parity)");
        let mut documented = std::collections::BTreeSet::new();
        // Backtick-delimited tokens: odd segments of a backtick split.
        for token in doc.split('`').skip(1).step_by(2) {
            if let Some(field) = token.strip_prefix("claude.")
                && !field.is_empty()
                && field.chars().all(|c| c.is_ascii_lowercase() || c == '-')
            {
                documented.insert(field.to_string());
            }
        }
        let registry: std::collections::BTreeSet<String> = CLAUDE_SKILL_FIELDS
            .iter()
            .chain(CLAUDE_AGENT_FIELDS.iter())
            .map(|f| f.field.to_string())
            .collect();
        assert_eq!(
            documented, registry,
            "vendor-metadata.md must document exactly the claude.* registry fields (skills ∪ agents)"
        );
    }

    #[test]
    fn skill_render_lifts_allowed_tools() {
        // String passthrough — Claude's native `allowed-tools` is a
        // comma-separated string, never comma-split into a YAML list.
        let doc = "---\nname: s\ndescription: d\nmetadata:\n  claude.allowed-tools: \"Bash(git:*), Read\"\n---\nbody\n";
        let out = ClaudeVendor
            .skill_index(doc, &RenderContext::default())
            .unwrap()
            .unwrap();
        assert!(
            out.document.contains("allowed-tools: Bash(git:*), Read"),
            "{}",
            out.document
        );
        assert!(!out.document.contains("- Bash"), "no comma-split: {}", out.document);
    }

    #[test]
    fn mcp_entry_projects_timeout_and_vendor_refinements() {
        let stdio = crate::oci::mcp::McpDescriptor::from_toml_str(
            "description = \"d\"\n[server]\ntransport = \"stdio\"\ncommand = \"grim\"\ntimeout = 30000\nalways_load = true\n",
        )
        .unwrap();
        let (_, value) = ClaudeVendor.mcp_entry(ConfigScope::Project, "m", &stdio).unwrap();
        assert_eq!(value["timeout"], 30000);
        assert_eq!(value["alwaysLoad"], true);

        let remote = crate::oci::mcp::McpDescriptor::from_toml_str(
            "description = \"d\"\n[server]\ntransport = \"http\"\nurl = \"https://x\"\nheaders_helper = \"fresh-token\"\n",
        )
        .unwrap();
        let (_, value) = ClaudeVendor.mcp_entry(ConfigScope::Project, "m", &remote).unwrap();
        assert_eq!(value["headersHelper"], "fresh-token");
        assert!(value.get("timeout").is_none(), "unset refinement must not emit");
    }

    #[test]
    fn mcp_entry_projects_oauth_block() {
        let d = crate::oci::mcp::McpDescriptor::from_toml_str(
            "description = \"d\"\n[server]\ntransport = \"http\"\nurl = \"https://x\"\n[server.oauth]\nclient_id = \"cid\"\nscopes = [\"read\", \"write\"]\ncallback_port = 43110\nauth_server_metadata_url = \"https://auth/.well-known/oauth-authorization-server\"",
        )
        .unwrap();
        let (_, value) = ClaudeVendor.mcp_entry(ConfigScope::Project, "m", &d).unwrap();
        assert_eq!(value["oauth"]["clientId"], "cid");
        assert_eq!(value["oauth"]["scopes"][1], "write");
        assert_eq!(value["oauth"]["callbackPort"], 43110);
        assert_eq!(
            value["oauth"]["authServerMetadataUrl"],
            "https://auth/.well-known/oauth-authorization-server"
        );
    }

    #[test]
    fn mcp_entry_skips_oauth_issuer_claude_cannot_express() {
        let d = crate::oci::mcp::McpDescriptor::from_toml_str(
            "description = \"d\"\n[server]\ntransport = \"http\"\nurl = \"https://x\"\n[server.oauth]\nclient_id = \"cid\"\nauthorization_server_issuer = \"https://auth.example\"",
        )
        .unwrap();
        assert!(ClaudeVendor.mcp_entry(ConfigScope::Project, "m", &d).is_none());
    }

    #[test]
    fn mcp_entry_ws_transport_projects_natively() {
        // Claude reads `type: "ws"` with the same url/headers surface as
        // http (code.claude.com/docs/en/mcp, "Add a remote WebSocket
        // server").
        let d = crate::oci::mcp::McpDescriptor::from_toml_str(
            "description = \"d\"\n[server]\ntransport = \"ws\"\nurl = \"wss://mcp.example.com/socket\"\nheaders = { Authorization = \"Bearer ${T}\" }",
        )
        .unwrap();
        let (_, value) = ClaudeVendor.mcp_entry(ConfigScope::Project, "m", &d).unwrap();
        assert_eq!(value["type"], "ws");
        assert_eq!(value["url"], "wss://mcp.example.com/socket");
        assert_eq!(value["headers"]["Authorization"], "Bearer ${T}");
    }

    fn parsed_agent(doc: &str) -> ParsedAgent {
        crate::skill::AgentFrontmatter::parse_doc(doc, Path::new("code-reviewer.md")).unwrap()
    }

    #[test]
    fn agent_index_plain_agent_is_verbatim() {
        let doc = "---\nname: code-reviewer\ndescription: d\nmodel: sonnet\ntools: Read,Grep\n---\nbody\n";
        let out = ClaudeVendor
            .agent_index(&parsed_agent(doc), "p", &RenderContext::default())
            .unwrap();
        assert!(out.is_none(), "canonical == native ⇒ verbatim fast path");
    }

    #[test]
    fn agent_index_lifts_typed_fields_and_overrides_common() {
        let doc = "---\nname: code-reviewer\ndescription: d\nmodel: sonnet\nmetadata:\n  claude.model: opus\n  claude.max-turns: \"12\"\n  claude.background: \"true\"\n  claude.skills: \"a, b\"\n  opencode.temperature: \"0.2\"\n---\nbody\n";
        let out = ClaudeVendor
            .agent_index(&parsed_agent(doc), "p", &RenderContext::default())
            .unwrap()
            .unwrap();
        // The vendor key overrides the projected common field — silently.
        assert!(out.document.contains("model: opus"), "{}", out.document);
        assert!(!out.document.contains("sonnet"));
        assert!(
            out.warnings.is_empty(),
            "expected override is silent: {:?}",
            out.warnings
        );
        // Typed lifts: native number, bool, sequence.
        assert!(out.document.contains("maxTurns: 12"));
        assert!(out.document.contains("background: true"));
        assert!(out.document.contains("- a"), "{}", out.document);
        assert!(out.document.contains("- b"));
        // Foreign vendor key dropped; body verbatim; no provenance header.
        assert!(!out.document.contains("opencode."));
        assert!(out.document.ends_with("---\nbody\n"));
        assert!(!out.document.contains("generated by grim"));
    }

    #[test]
    fn skill_render_lifts_background_bool() {
        let doc = "---\nname: s\ndescription: d\nmetadata:\n  claude.context: fork\n  claude.background: \"false\"\n---\nbody\n";
        let out = ClaudeVendor
            .skill_index(doc, &RenderContext::default())
            .unwrap()
            .unwrap();
        assert!(out.document.contains("background: false"), "{}", out.document);
        assert!(out.warnings.is_empty(), "known key must not warn: {:?}", out.warnings);
    }

    #[test]
    fn agent_index_lifts_omit_claude_md_and_rejects_bad_bool() {
        let doc = "---\nname: code-reviewer\ndescription: d\nmetadata:\n  claude.omit-claude-md: \"true\"\n---\nbody\n";
        let out = ClaudeVendor
            .agent_index(&parsed_agent(doc), "p", &RenderContext::default())
            .unwrap()
            .unwrap();
        assert!(out.document.contains("omitClaudeMd: true"), "{}", out.document);
        let bad = "---\nname: code-reviewer\ndescription: d\nmetadata:\n  claude.omit-claude-md: sometimes\n---\n";
        assert!(
            ClaudeVendor
                .agent_index(&parsed_agent(bad), "p", &RenderContext::default())
                .is_err()
        );
    }

    #[test]
    fn agent_index_lifts_auto_compact_window_and_rejects_non_integer() {
        let doc = "---\nname: a\ndescription: d\nmetadata:\n  claude.auto-compact-window: \"200000\"\n---\nbody\n";
        let out = ClaudeVendor
            .agent_index(&parsed_agent(doc), "p", &RenderContext::default())
            .unwrap()
            .unwrap();
        assert!(out.document.contains("autoCompactWindow: 200000"), "{}", out.document);
        let bad = "---\nname: a\ndescription: d\nmetadata:\n  claude.auto-compact-window: 200k\n---\n";
        assert!(
            ClaudeVendor
                .agent_index(&parsed_agent(bad), "p", &RenderContext::default())
                .is_err()
        );
    }

    #[test]
    fn agent_index_accepts_manual_permission_mode() {
        // Upstream v2.1.200+ accepts `manual` as an alias for `default`;
        // grim must not hard-fail a value the vendor accepts.
        let doc = "---\nname: a\ndescription: d\nmetadata:\n  claude.permission-mode: manual\n---\nbody\n";
        let parsed = crate::skill::AgentFrontmatter::parse_doc(doc, Path::new("a.md")).unwrap();
        let out = ClaudeVendor
            .agent_index(&parsed, "p", &RenderContext::default())
            .unwrap()
            .unwrap();
        assert!(out.document.contains("permissionMode: manual"), "{}", out.document);
    }

    #[test]
    fn agent_index_rejects_bad_literals() {
        for doc in [
            "---\nname: a\ndescription: d\nmetadata:\n  claude.permission-mode: yolo\n---\n",
            "---\nname: a\ndescription: d\nmetadata:\n  claude.max-turns: many\n---\n",
            "---\nname: a\ndescription: d\nmetadata:\n  claude.color: mauve\n---\n",
        ] {
            let parsed = crate::skill::AgentFrontmatter::parse_doc(doc, Path::new("a.md")).unwrap();
            assert!(
                ClaudeVendor
                    .agent_index(&parsed, "p", &RenderContext::default())
                    .is_err(),
                "{doc}"
            );
        }
    }

    #[test]
    fn agent_path_per_scope() {
        let w = Path::new("/w");
        assert_eq!(
            ClaudeVendor.agent_path(w, ConfigScope::Project, "rev"),
            PathBuf::from("/w/.claude/agents/rev.md")
        );
        // The global arm resolves the ambient `CLAUDE_CONFIG_DIR`, which a
        // host's managed settings can set, so it is not asserted here: the
        // resolution order is covered hermetically by
        // `global_root_resolution_order` and `config_dir_from`'s tests.
    }

    /// Every key by pointer, value type and scope, in the list's order.
    #[test]
    fn settings_rows_match_the_key_list() {
        use crate::install::vendor::SettingsScopes::Both;
        use crate::install::vendor::SettingsValueType as Ty;

        let rows: Vec<_> = ClaudeVendor
            .settings_fields()
            .iter()
            .map(|field| (field.pointer, field.ty, field.scopes))
            .collect();
        let effort = Ty::Enum(&["low", "medium", "high", "xhigh"]);
        let mode = Ty::Enum(&[
            "default",
            "acceptEdits",
            "plan",
            "auto",
            "dontAsk",
            "bypassPermissions",
            "manual",
        ]);
        let theme = Ty::Enum(&[
            "auto",
            "dark",
            "light",
            "dark-daltonized",
            "light-daltonized",
            "dark-ansi",
            "light-ansi",
        ]);
        assert_eq!(
            rows,
            vec![
                ("/model", Ty::String, Both),
                ("/effortLevel", effort, Both),
                ("/outputStyle", Ty::String, Both),
                ("/language", Ty::String, Both),
                ("/spinnerTipsEnabled", Ty::Bool, Both),
                ("/alwaysThinkingEnabled", Ty::Bool, Both),
                ("/includeGitInstructions", Ty::Bool, Both),
                ("/permissions/allow", Ty::StringList, Both),
                ("/permissions/deny", Ty::StringList, Both),
                ("/permissions/ask", Ty::StringList, Both),
                ("/permissions/defaultMode", mode, Both),
                ("/sandbox/enabled", Ty::Bool, Both),
                ("/extraKnownMarketplaces/<name>", Ty::Atomic { keys: &["source"] }, Both),
                ("/theme", theme, Both),
                ("/editorMode", Ty::Enum(&["normal", "vim"]), Both),
                ("/tui", Ty::Enum(&["default", "fullscreen"]), Both),
                ("/attribution/commit", Ty::String, Both),
                ("/attribution/pr", Ty::String, Both),
                ("/attribution/sessionUrl", Ty::Bool, Both),
                ("/sandbox/filesystem/allowWrite", Ty::StringList, Both),
                ("/sandbox/filesystem/denyWrite", Ty::StringList, Both),
                ("/sandbox/filesystem/denyRead", Ty::StringList, Both),
                ("/sandbox/filesystem/allowRead", Ty::StringList, Both),
            ]
        );
    }

    #[test]
    fn settings_document_checks_each_value_type() {
        use crate::oci::settings::SettingsDocument;

        let good = concat!(
            "description = \"d\"\n[claude]\ntheme = \"light-ansi\"\neditorMode = \"vim\"\ntui = \"fullscreen\"\n",
            "[claude.attribution]\ncommit = \"\"\npr = \"Made with care\"\nsessionUrl = false\n",
            "[claude.sandbox.filesystem]\nallowWrite = [\"~/.kube\"]\ndenyRead = [\"~/.aws/credentials\"]\n",
        );
        let (document, _) = SettingsDocument::from_toml_str_with_requires(good).unwrap();
        assert_eq!(
            serde_json::Value::Object(document.vendors["claude"].clone()),
            serde_json::json!({
                "theme": "light-ansi",
                "editorMode": "vim",
                "tui": "fullscreen",
                "attribution": {"commit": "", "pr": "Made with care", "sessionUrl": false},
                "sandbox": {"filesystem": {"allowWrite": ["~/.kube"], "denyRead": ["~/.aws/credentials"]}},
            })
        );
        for bad in [
            "[claude]\ntheme = \"custom:mine\"",
            "[claude]\ntheme = \"Dark\"",
            "[claude]\neditorMode = \"emacs\"",
            "[claude]\ntui = \"windowed\"",
            "[claude]\nattribution = false",
            "[claude.attribution]\ncommit = 5",
            "[claude.attribution]\nsessionUrl = \"no\"",
            "[claude.attribution]\nbogus = \"x\"",
            "[claude.sandbox.filesystem]\nallowRead = \".\"",
            "[claude.sandbox.filesystem]\nallowManagedReadPathsOnly = true",
        ] {
            let text = format!("description = \"d\"\n{bad}\n");
            assert!(SettingsDocument::from_toml_str_with_requires(&text).is_err(), "{bad}");
        }
    }

    /// A user's `"attribution": false` stands where each `/attribution/*` piece
    /// goes, so the piece lands on the type-conflict row and refuses, and a
    /// write without `--force` leaves `false` byte for byte.
    #[test]
    fn settings_attribution_false_refuses_a_piece_beneath_it() {
        use crate::install::install_state::settings_value_hash;
        use crate::install::json_splice::PointerRead;
        use crate::install::settings_phase::{FileValue, Piece, Row, Verdict};
        use crate::install::settings_writer::{SettingsOp, apply, read_pointer};
        use crate::install::vendor::McpConfigFormat;

        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("settings.json");
        let user = "{\n  \"model\": \"opus\",\n  \"attribution\": false\n}\n";
        std::fs::write(&file, user).unwrap();
        for (pointer, value) in [
            ("/attribution/commit", serde_json::json!("")),
            ("/attribution/pr", serde_json::json!("Made with care")),
            ("/attribution/sessionUrl", serde_json::json!(false)),
        ] {
            let path: Vec<String> = pointer.trim_start_matches('/').split('/').map(str::to_string).collect();
            let read = read_pointer(McpConfigFormat::Json, user, &path).unwrap();
            assert_eq!(
                read,
                PointerRead::Blocked {
                    ancestor: vec!["attribution".to_string()]
                },
                "{pointer}"
            );
            let held = FileValue::of(read, &path, Some(&value), None);
            let wanted = settings_value_hash(&value);
            let piece = Piece {
                file: &held,
                wanted: Some(&wanted),
                recorded: None,
            };
            assert_eq!(piece.row(), Row::Blocked, "{pointer}");
            assert_eq!(piece.verdict(false), Verdict::Refuse { forceable: true }, "{pointer}");

            let upsert = SettingsOp::Upsert { path, value };
            assert!(
                apply(&file, McpConfigFormat::Json, &[upsert], &[], false).is_err(),
                "{pointer}"
            );
            assert_eq!(std::fs::read_to_string(&file).unwrap(), user, "{pointer}");
        }
    }

    /// Claude ignores `auto` and `bypassPermissions` from a local file, so the
    /// row says which five apply there.
    #[test]
    fn settings_default_mode_narrows_to_five_values_at_project_scope() {
        let narrowed: Vec<_> = ClaudeVendor
            .settings_fields()
            .iter()
            .filter_map(|field| field.project_values.map(|values| (field.pointer, values)))
            .collect();
        assert_eq!(
            narrowed,
            vec![(
                "/permissions/defaultMode",
                ["default", "acceptEdits", "plan", "dontAsk", "manual"].as_slice()
            )]
        );
    }

    #[test]
    fn settings_rows_close_no_map_and_require_nothing() {
        for field in ClaudeVendor.settings_fields() {
            assert_eq!(field.map_keys, None, "{}", field.pointer);
            assert!(!field.required_by_client, "{}", field.pointer);
        }
    }

    #[test]
    fn settings_path_at_project_scope_is_the_local_file() {
        assert_eq!(
            ClaudeVendor.settings_config_path(Path::new("/w"), ConfigScope::Project),
            Some(PathBuf::from("/w/.claude/settings.local.json"))
        );
    }

    /// `CLAUDE_CONFIG_DIR` moves the file with the rest of the root, and an
    /// unresolved root has no file: `.claude/settings.json` in a workspace is
    /// the tracked one.
    #[test]
    fn settings_path_at_global_scope_follows_the_config_root() {
        let home = || Some(PathBuf::from("/home/u"));
        assert_eq!(
            global_settings_path(global_root(Some(PathBuf::from("/custom/cl")), home())),
            Some(PathBuf::from("/custom/cl/settings.json"))
        );
        assert_eq!(
            global_settings_path(global_root(None, home())),
            Some(PathBuf::from("/home/u/.claude/settings.json"))
        );
        assert_eq!(global_settings_path(global_root(None, None)), None);
    }

    #[test]
    fn settings_format_is_json() {
        assert_eq!(
            ClaudeVendor.settings_config_format(),
            crate::install::vendor::McpConfigFormat::Json
        );
    }
}
