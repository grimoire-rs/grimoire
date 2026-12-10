// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The Grimoire Authors

//! GitHub Copilot's vendor strategy: universal skills, instructions rules.
//!
//! Copilot agent skills read only the universal agentskills `SKILL.md`
//! fields (docs.github.com → "about agent skills"; the universal
//! `allowed-tools` field passes through canonically), so the skill
//! registry is empty and the render matches OpenCode's universal
//! shape. Rules become `.github/instructions/<name>.instructions.md`:
//! the canonical `paths` globs comma-join into the single `applyTo:`
//! string Copilot reads, and the vendor-unique `copilot.exclude-agent`
//! metadata key lifts to `excludeAgent:` (enum `code-review` /
//! `cloud-agent`, per docs.github.com "add repository instructions").
//!
//! Skills, rules, agents and the global MCP entry live-verified 2026-09-27
//! against Copilot CLI 1.0.88 (`research_upstream_copilot_20260927.md`).

use crate::install::native::RenderContext;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use crate::config::scope::ConfigScope;
use crate::oci::ArtifactKind;
use crate::oci::hook::{HookCommand, HookRegistration, HookSurface};
use crate::skill::agent_frontmatter::ParsedAgent;
use crate::skill::rule_frontmatter::ParsedRule;

use super::hook_command::{CommandForm, HostOs};
use super::render::{self, RenderError, RenderedDoc};
use super::vendor::MergeClass::{Map, Scalar, Set};
use super::vendor::SettingsScopes::GlobalOnly;
use super::vendor::SettingsValueType as Ty;
use super::vendor::{FieldType, KnownField, SettingsField, Vendor, env_dir, home_dir, provenance};

/// GitHub Copilot.
pub struct CopilotVendor;

/// `copilot.*` rule metadata fields → instructions-file frontmatter.
pub const COPILOT_RULE_FIELDS: &[KnownField] = &[KnownField {
    field: "exclude-agent",
    native: "excludeAgent",
    ty: FieldType::Enum(&["code-review", "cloud-agent"]),
}];

/// `copilot.*` agent fields → custom-agent frontmatter
/// (docs.github.com → Copilot CLI custom agents). `tools` shadows the
/// projected canonical common field (Copilot reads a YAML list, so the
/// override is also comma-split). `disable-model-invocation`,
/// `user-invocable` and `target` add no common-field collision — they
/// project straight through, appended after the natives (verified
/// 2026-09-27 against docs.github.com/en/copilot/reference/custom-agents-configuration:
/// `infer` is retired in favor of the first two; `target` selects `vscode`
/// or `github-copilot`, defaulting to both when unset). The object-valued
/// `mcp-servers` is deliberately absent: it cannot be expressed as a
/// single string metadata value.
pub const COPILOT_AGENT_FIELDS: &[KnownField] = &[
    KnownField {
        field: "tools",
        native: "tools",
        ty: FieldType::CommaList,
    },
    KnownField {
        field: "model",
        native: "model",
        ty: FieldType::String,
    },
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
        field: "target",
        native: "target",
        ty: FieldType::Enum(&["vscode", "github-copilot"]),
    },
    KnownField {
        field: "include-custom-instructions",
        native: "include-custom-instructions",
        ty: FieldType::Bool,
    },
    KnownField {
        // The page gives examples, not a closed set: pass through.
        field: "reasoning-effort",
        native: "reasoningEffort",
        ty: FieldType::String,
    },
    KnownField {
        field: "models",
        native: "models",
        ty: FieldType::CommaList,
    },
    KnownField {
        field: "model-policy",
        native: "modelPolicy",
        ty: FieldType::Enum(&["preferred", "required"]),
    },
];

/// The common agent fields a lifted `copilot.*` key may silently override.
const COPILOT_AGENT_OVERRIDES: &[&str] = &["tools", "model"];

/// [`Vendor::reads_pool`] for Copilot, with the root divergence injected.
fn reads_pool_from(scope: ConfigScope, home_diverges: bool) -> bool {
    scope == ConfigScope::Project || !home_diverges
}

/// Copilot's settings keys, from the list in `adr_settings_artifact_kind.md`.
const COPILOT_SETTINGS_FIELDS: &[SettingsField] = &[
    SettingsField::new("/model", Ty::String, Scalar, GlobalOnly),
    SettingsField::new(
        "/effortLevel",
        Ty::Enum(&["none", "minimal", "low", "medium", "high", "xhigh", "max"]),
        Scalar,
        GlobalOnly,
    ),
    SettingsField::new(
        "/theme",
        Ty::Enum(&["default", "github", "dim", "high-contrast", "colorblind"]),
        Scalar,
        GlobalOnly,
    ),
    SettingsField::new(
        "/defaultMode",
        Ty::Enum(&["interactive", "plan", "autopilot"]),
        Scalar,
        GlobalOnly,
    ),
    SettingsField::new(
        "/defaultPermissionMode",
        Ty::Enum(&["manual", "assisted", "allow-all"]),
        Scalar,
        GlobalOnly,
    ),
    SettingsField::new(
        "/permissions/disableBypassPermissionsMode",
        Ty::Enum(&["disable"]),
        Scalar,
        GlobalOnly,
    ),
    SettingsField::new("/allowedUrls", Ty::StringList, Set, GlobalOnly),
    SettingsField::new("/deniedUrls", Ty::StringList, Set, GlobalOnly),
    SettingsField::new("/disabledMcpServers", Ty::StringList, Set, GlobalOnly),
    SettingsField::new("/disabledSkills", Ty::StringList, Set, GlobalOnly),
    SettingsField::new("/askUser", Ty::Bool, Scalar, GlobalOnly),
    SettingsField::new("/includeCoAuthoredBy", Ty::Bool, Scalar, GlobalOnly),
    SettingsField::new("/respectGitignore", Ty::Bool, Scalar, GlobalOnly),
    SettingsField::new("/renderMarkdown", Ty::Bool, Scalar, GlobalOnly),
    SettingsField::new("/stream", Ty::Bool, Scalar, GlobalOnly),
    SettingsField::new("/transcriptView", Ty::Enum(&["default", "concise"]), Scalar, GlobalOnly),
    SettingsField::new("/mergeStrategy", Ty::Enum(&["rebase", "merge"]), Scalar, GlobalOnly),
    SettingsField::new("/sandbox/enabled", Ty::Bool, Scalar, GlobalOnly),
    SettingsField::new(
        "/extraKnownMarketplaces/<name>",
        Ty::Atomic {
            keys: &["source", "autoUpdate"],
        },
        Map,
        GlobalOnly,
    ),
    SettingsField::new("/editorMode", Ty::Enum(&["normal", "vim"]), Scalar, GlobalOnly),
    // Copilot also accepts server-advertised tiers, so a user's value outside
    // the three stays valid; a package can only set one of the three.
    SettingsField::new(
        "/autoTier",
        Ty::Enum(&["efficiency", "balance", "intelligence"]),
        Scalar,
        GlobalOnly,
    ),
    SettingsField::new("/banner", Ty::Enum(&["always", "once", "never"]), Scalar, GlobalOnly),
    SettingsField::new("/keepAlive", Ty::Enum(&["on", "off", "busy"]), Scalar, GlobalOnly),
    SettingsField::new(
        "/worktreeBaseRef",
        Ty::Enum(&["head", "defaultBranch"]),
        Scalar,
        GlobalOnly,
    ),
    SettingsField::new(
        "/autoUpdatesChannel",
        Ty::Enum(&["stable", "prerelease"]),
        Scalar,
        GlobalOnly,
    ),
    SettingsField::new(
        "/logLevel",
        Ty::Enum(&["none", "error", "warning", "info", "debug", "all", "default"]),
        Scalar,
        GlobalOnly,
    ),
    SettingsField::new("/stayInAutopilot", Ty::Bool, Scalar, GlobalOnly),
    SettingsField::new("/continueOnAutoMode", Ty::Bool, Scalar, GlobalOnly),
    SettingsField::new("/showReasoning", Ty::Bool, Scalar, GlobalOnly),
    SettingsField::new("/experimental", Ty::Bool, Scalar, GlobalOnly),
    SettingsField::new("/toolSearch", Ty::Bool, Scalar, GlobalOnly),
    SettingsField::new("/connectors", Ty::Bool, Scalar, GlobalOnly),
    SettingsField::new("/customAgents/defaultLocalOnly", Ty::Bool, Scalar, GlobalOnly),
    SettingsField::new("/autoUpdate", Ty::Bool, Scalar, GlobalOnly),
    SettingsField::new("/beep", Ty::Bool, Scalar, GlobalOnly),
    SettingsField::new("/beepOnSchedule", Ty::Bool, Scalar, GlobalOnly),
    SettingsField::new("/compactPaste", Ty::Bool, Scalar, GlobalOnly),
    SettingsField::new("/copyOnSelect", Ty::Bool, Scalar, GlobalOnly),
    SettingsField::new("/inlineImages", Ty::Bool, Scalar, GlobalOnly),
    SettingsField::new("/mouse", Ty::Bool, Scalar, GlobalOnly),
    SettingsField::new("/pinnedPrompts", Ty::Bool, Scalar, GlobalOnly),
    SettingsField::new("/renderHexColors", Ty::Bool, Scalar, GlobalOnly),
    SettingsField::new("/screenReader", Ty::Bool, Scalar, GlobalOnly),
    SettingsField::new("/scrollbar", Ty::Bool, Scalar, GlobalOnly),
    SettingsField::new("/shellShortcut", Ty::Bool, Scalar, GlobalOnly),
    SettingsField::new("/showTimestamps", Ty::Bool, Scalar, GlobalOnly),
    SettingsField::new("/showTipsOnStartup", Ty::Bool, Scalar, GlobalOnly),
    SettingsField::new("/sidebar", Ty::Bool, Scalar, GlobalOnly),
    SettingsField::new("/streamerMode", Ty::Bool, Scalar, GlobalOnly),
    SettingsField::new("/terminalNotifications", Ty::Bool, Scalar, GlobalOnly),
    SettingsField::new("/terminalProgress", Ty::Bool, Scalar, GlobalOnly),
    SettingsField::new("/updateTerminalTitle", Ty::Bool, Scalar, GlobalOnly),
    SettingsField::new("/taskbarPresence", Ty::Bool, Scalar, GlobalOnly),
    SettingsField::new("/ide/autoConnect", Ty::Bool, Scalar, GlobalOnly),
    SettingsField::new("/ide/openDiffOnEdit", Ty::Bool, Scalar, GlobalOnly),
    SettingsField::new("/dynamicRetrieval/skills", Ty::Bool, Scalar, GlobalOnly),
    SettingsField::new("/tabs/enabled", Ty::Bool, Scalar, GlobalOnly),
    SettingsField::new("/subagents/agents/rubber-duck/autoInvoke", Ty::Bool, Scalar, GlobalOnly),
    SettingsField::new("/subagents/disabledSubagents", Ty::StringList, Set, GlobalOnly),
    SettingsField::new("/enabledMcpServers", Ty::StringList, Set, GlobalOnly),
    SettingsField::new("/sandbox/allowBypass", Ty::Bool, Scalar, GlobalOnly),
];

/// Native hook events copilot documents.
const KNOWN_NATIVE_EVENTS: &[&str] = &[
    "sessionStart",
    "SessionEnd",
    "sessionEnd",
    "userPromptSubmitted",
    "UserPromptSubmit",
    "userPromptTransformed",
    "preToolUse",
    "permissionRequest",
    "PermissionRequest",
    "postToolUse",
    "postToolUseFailure",
    "PostToolUseFailure",
    "agentStop",
    "subagentStart",
    "subagentStop",
    "SubagentStop",
    "preCompact",
    "PreCompact",
    "notification",
    "errorOccurred",
    "ErrorOccurred",
];

impl Vendor for CopilotVendor {
    fn native_handler_types(&self) -> &'static [&'static str] {
        &["http", "prompt"]
    }

    fn native_handler_at(&self, handler: &str, event_name: &str) -> bool {
        handler != "prompt" || matches!(event_name, "SessionStart" | "sessionStart")
    }

    fn known_native_events(&self) -> &'static [&'static str] {
        KNOWN_NATIVE_EVENTS
    }

    fn name(&self) -> &'static str {
        "copilot"
    }

    /// Copilot CLI stops scanning `~/.agents/skills` once `COPILOT_HOME`
    /// diverges from `$HOME/.copilot`; the project pool is unaffected.
    fn reads_pool(&self, scope: ConfigScope) -> bool {
        reads_pool_from(
            scope,
            copilot_home_diverges_from_default(env_dir("COPILOT_HOME"), home_dir()),
        )
    }

    fn root_dir(&self) -> &'static str {
        ".github"
    }

    /// Copilot hooks: grim owns one file in a directory Copilot globs —
    /// `$COPILOT_HOME|~/.copilot/hooks/grim.json`.
    ///
    /// [`HookSurface::OwnFile`] with no collision risk: the surface is a
    /// *directory* glob, so grim's own file sits beside the user's without
    /// grim ever parsing or rewriting theirs.
    ///
    /// # Three executed facts, each a silent failure if undone
    ///
    /// From WP-B (`research_hooks_launcher_verification.md` § 2.3, § 3, § 6.2),
    /// run against Copilot CLI 1.0.80:
    ///
    /// 1. **Event keys must be PascalCase.** Copilot has two matcher dialects
    ///    selected by the *casing of the event key*, and they see different tool
    ///    names (`bash` vs `Bash`). Under camelCase `preToolUse`, grim's
    ///    `matcher = "Bash"` never fires and `matcher = "*"` is rejected as an
    ///    invalid regex and the hook is **skipped** — installed, reported,
    ///    inert. Under PascalCase the Claude-style dialect translates 1:1 and
    ///    the payload arrives in the same snake_case shape as claude and codex.
    ///    Enforced structurally: [`Vendor::hook_event_name`]'s derived default
    ///    emits the canonical PascalCase spelling and this vendor does not
    ///    override it.
    /// 2. **`preToolUse` is fail-CLOSED** — the only one of the three v1 clients
    ///    that blocks. grim never masks that policy: a missing launcher is a
    ///    spawn failure the client reports, and the native launcher exits 0
    ///    itself for every case it controls (unknown root, nothing armed).
    ///    Registered in exec form because Copilot CLI 1.0.91 drops `args` on a
    ///    Claude-format row — see [`Self::hook_command_form`].
    /// 3. **`mutator` is supported, not declined** (ADR Open Question 2, settled
    ///    by execution) in the PascalCase dialect. The field it ships as is the
    ///    `mutation` column of this client's `PreToolUse` row in
    ///    [`RESPONSE_PROJECTION`](crate::oci::hook::RESPONSE_PROJECTION) — read it
    ///    there, never restated here: C-021 keeps one instance of that table, and
    ///    a name copied into prose goes stale silently. **Accepted, disclosed residual:** with the
    ///    mutation applied, Copilot's own transcript still displays the
    ///    *original* command while executing the rewritten one — a real observed
    ///    vendor behaviour, and precisely what mutator control 5 (S-016) exists
    ///    to compensate for.
    ///
    /// Global scope only — see [`Self::kind_surface`].
    fn hook_surface(&self) -> Option<HookSurface> {
        Some(HookSurface::OwnFile)
    }

    fn hook_config_path(&self, workspace: &Path, scope: ConfigScope) -> Option<PathBuf> {
        hook_config_path(workspace, scope)
    }

    /// Exec form: Copilot CLI 1.0.91 drops `args` on a Claude-format row, so the
    /// shell form cannot carry the operands. The native launcher exits 0 itself
    /// when it has nothing to do, so no shell guard is needed.
    fn hook_command_form(&self, _scope: ConfigScope, _host_os: HostOs) -> CommandForm {
        CommandForm::Exec
    }

    /// Copilot's own hook file: `{"version": 1, "hooks": {"<Event>": [{"type":
    /// "command", "command": …}]}}` — a **flat** per-event array with the matcher
    /// on each entry, *not* codex's and claude's nested matcher groups.
    ///
    /// Four vendor facts drive the shape, three of them inert-by-default traps:
    ///
    /// - **Event keys are PascalCase.** The camelCase dialect makes
    ///   `matcher = "Bash"` never fire — a hook that reports installed and does
    ///   nothing.
    /// - **Match-all omits `matcher` entirely.** Copilot treats `*` as a regex,
    ///   where it is invalid, and skips the entry. This is why the match-all
    ///   literal cannot be shared with claude's `*` group value.
    /// - **Exec form: `exec` plus `args`, never `command`.** Copilot CLI 1.0.91
    ///   drops `args` on a Claude-format row, so only the exec form carries the
    ///   operands. A missing launcher is a spawn failure that `preToolUse` fails
    ///   closed on; the registrar's launcher check is what prevents it.
    /// - **`timeoutSec`**, Copilot's own spelling (`timeout` is an accepted alias
    ///   since 1.0.2; the documented name is used).
    ///
    /// `version: 1` is *required* here and *forbidden* on codex — grim owns the
    /// whole file on both, and that is exactly the difference a shared writer
    /// would flatten.
    fn hook_file_document(&self, registrations: &[HookRegistration]) -> Option<serde_json::Value> {
        let mut events: serde_json::Map<String, serde_json::Value> = serde_json::Map::new();
        for registration in registrations {
            if let Some(mut native) = registration.native_element("timeoutSec") {
                if let Some(matcher) = &registration.matcher {
                    native.insert("matcher".to_string(), serde_json::Value::String(matcher.clone()));
                }
                events
                    .entry(registration.event.clone())
                    .or_insert_with(|| serde_json::Value::Array(Vec::new()))
                    .as_array_mut()?
                    .push(serde_json::Value::Object(native));
                continue;
            }
            let HookCommand::Argv(argv) = &registration.command else {
                debug_assert!(false, "copilot takes exec-form commands only");
                continue;
            };
            let Some((launcher, args)) = argv.split_first() else {
                continue;
            };
            let mut entry = serde_json::Map::new();
            entry.insert("type".to_string(), serde_json::Value::String("command".to_string()));
            entry.insert("exec".to_string(), serde_json::Value::String(launcher.clone()));
            entry.insert(
                "args".to_string(),
                serde_json::Value::Array(args.iter().cloned().map(serde_json::Value::String).collect()),
            );
            if let Some(matcher) = &registration.matcher {
                entry.insert("matcher".to_string(), serde_json::Value::String(matcher.clone()));
            }
            if let Some(timeout) = registration.timeout {
                entry.insert("timeoutSec".to_string(), serde_json::Value::from(timeout));
            }
            entry.extend(registration.fields.iter().map(|(k, v)| (k.clone(), v.clone())));
            events
                .entry(registration.event.clone())
                .or_insert_with(|| serde_json::Value::Array(Vec::new()))
                .as_array_mut()?
                .push(serde_json::Value::Object(entry));
        }
        let mut document = serde_json::Map::new();
        document.insert("version".to_string(), serde_json::Value::from(1));
        document.insert("hooks".to_string(), serde_json::Value::Object(events));
        Some(serde_json::Value::Object(document))
    }

    fn kind_surface(&self, kind: ArtifactKind, scope: ConfigScope) -> bool {
        // ADR amendment A1, the same reasoning as codex: `.github/hooks/*.json`
        // is a TRACKED repository file. WP-B additionally verified that Copilot
        // interpolates NOTHING into a plain (non-plugin) repo-level hook command
        // — `{{project_dir}}` arrives as literal braces — so even the one
        // mechanism that might have made `--root` portable does not apply, and
        // the launcher path could never be anything but environment-derived.
        !matches!((kind, scope), (ArtifactKind::Hook, ConfigScope::Project))
    }

    // Skill registry empty: Copilot skills are agentskills-universal.

    fn rule_fields(&self) -> &'static [KnownField] {
        COPILOT_RULE_FIELDS
    }

    fn agent_fields(&self) -> &'static [KnownField] {
        COPILOT_AGENT_FIELDS
    }

    fn settings_fields(&self) -> &'static [SettingsField] {
        COPILOT_SETTINGS_FIELDS
    }

    fn settings_config_path(&self, _workspace: &Path, scope: ConfigScope) -> Option<PathBuf> {
        settings_config_path(scope, global_native_root(env_dir("COPILOT_HOME"), home_dir()))
    }

    fn detect(&self, workspace: &Path, scope: ConfigScope) -> bool {
        // A client whose only footprint is its grim-managed MCP config is
        // still a real Copilot user — check those paths too (`.vscode/mcp.json`
        // and `.github/mcp.json` for project scope, `mcp-config.json` for
        // global scope). `.github/mcp.json` is the CLI's own project file, as
        // Copilot-specific as `.vscode/mcp.json`, so it counts where bare
        // `.github` does not.
        let mcp_present = self.mcp_config_paths(workspace, scope).iter().any(|p| p.is_file());
        match scope {
            // Project: a Copilot-SPECIFIC marker, NOT bare `.github` —
            // nearly every repo carries `.github/` for CI with nothing to
            // do with Copilot, so detection requires a
            // `.github/copilot-instructions.md` file or a
            // `.github/instructions/` directory.
            ConfigScope::Project => {
                let github = workspace.join(".github");
                github.join("copilot-instructions.md").is_file() || github.join("instructions").is_dir() || mcp_present
            }
            // Global: the native `~/.copilot` skills root (or its
            // `$COPILOT_HOME` override) being present marks Copilot CLI as a
            // configured client on this machine.
            ConfigScope::Global => {
                global_skills_root(env_dir("COPILOT_HOME"), home_dir()).is_some_and(|p| p.exists()) || mcp_present
            }
        }
    }

    fn skills_root(&self, workspace: &Path, scope: ConfigScope) -> PathBuf {
        match scope {
            ConfigScope::Project => workspace.join(".github").join("skills"),
            ConfigScope::Global => global_skills_root(env_dir("COPILOT_HOME"), home_dir())
                .unwrap_or_else(|| workspace.join(".github").join("skills")),
        }
    }

    fn rule_path(&self, workspace: &Path, scope: ConfigScope, name: &str) -> PathBuf {
        match scope {
            ConfigScope::Project => workspace
                .join(".github")
                .join("instructions")
                .join(format!("{name}.instructions.md")),
            // Global: Copilot CLI's native user-level instructions dir
            // under `$COPILOT_HOME|~/.copilot`. Falls back to the (inert)
            // workspace layout only when no root resolves — on such a host
            // the path does not move, so no orphan is created.
            ConfigScope::Global => global_native_root(env_dir("COPILOT_HOME"), home_dir())
                .map(|root| root.join("instructions").join(format!("{name}.instructions.md")))
                .unwrap_or_else(|| {
                    workspace
                        .join(".github")
                        .join("instructions")
                        .join(format!("{name}.instructions.md"))
                }),
        }
    }

    fn mcp_config_path(&self, workspace: &Path, scope: ConfigScope) -> Option<PathBuf> {
        match scope {
            // The first project surface, VS Code's workspace config
            // (`servers` key), used by Copilot Chat. The CLI's own file
            // follows in `mcp_config_paths`.
            ConfigScope::Project => Some(workspace.join(".vscode").join("mcp.json")),
            ConfigScope::Global => Some(
                env_dir("COPILOT_HOME")
                    .or_else(|| home_dir().map(|h| h.join(".copilot")))?
                    .join("mcp-config.json"),
            ),
        }
    }

    fn mcp_config_paths(&self, workspace: &Path, scope: ConfigScope) -> Vec<PathBuf> {
        match scope {
            // Two clients, two files: VS Code Chat reads `.vscode/mcp.json`,
            // Copilot CLI reads `.github/mcp.json` and never the VS Code file
            // (docs.github.com "add MCP servers", CLI 1.0.61+). The VS Code
            // file stays first, so a record written before the CLI file
            // existed keeps its first surface and heals by gaining the second.
            ConfigScope::Project => vec![
                workspace.join(".vscode").join("mcp.json"),
                workspace.join(".github").join("mcp.json"),
            ],
            ConfigScope::Global => self.mcp_config_path(workspace, scope).into_iter().collect(),
        }
    }

    fn mcp_entry(
        &self,
        scope: ConfigScope,
        name: &str,
        descriptor: &crate::oci::mcp::McpDescriptor,
    ) -> Option<(String, serde_json::Value)> {
        match scope {
            ConfigScope::Project => vscode_entry(name, descriptor),
            ConfigScope::Global => cli_entry("global", name, descriptor),
        }
    }

    fn mcp_entry_for(
        &self,
        scope: ConfigScope,
        config_path: &Path,
        name: &str,
        descriptor: &crate::oci::mcp::McpDescriptor,
    ) -> Option<(String, serde_json::Value)> {
        if scope == ConfigScope::Project && config_path.ends_with(".github/mcp.json") {
            return cli_entry("project, .github/mcp.json", name, descriptor);
        }
        self.mcp_entry(scope, name, descriptor)
    }

    fn agent_path(&self, workspace: &Path, scope: ConfigScope, name: &str) -> PathBuf {
        let root = match scope {
            ConfigScope::Project => workspace.join(".github").join("agents"),
            // Unlike rules, Copilot agents DO have a native user-level
            // home: `$COPILOT_HOME|~/.copilot` + `agents/` (Copilot CLI
            // custom-agent discovery).
            ConfigScope::Global => global_agents_root(env_dir("COPILOT_HOME"), home_dir())
                .unwrap_or_else(|| workspace.join(".github").join("agents")),
        };
        root.join(format!("{name}.md"))
    }

    fn skill_index(&self, doc: &str, ctx: &RenderContext) -> Result<Option<RenderedDoc>, RenderError> {
        render::render_skill_doc(doc, self, ctx)
    }

    fn rule_index(
        &self,
        parsed: &ParsedRule,
        _scope: ConfigScope,
        pinned: &str,
        ctx: &RenderContext,
    ) -> Result<Option<RenderedDoc>, RenderError> {
        let projection = render::project_rule_with(&parsed.frontmatter, self, ctx)?;

        let mut document = String::new();
        let apply_to = parsed.frontmatter.paths.join(",");
        let mut warnings = projection.warnings;
        if !projection.native.is_empty() {
            // Native keys leave the hand-written block: serialize the merged mapping.
            let mut mapping = serde_yaml::Mapping::new();
            if !apply_to.is_empty() {
                mapping.insert("applyTo".into(), apply_to.into());
            }
            for (native, value) in projection.lifted {
                mapping.insert(native.into(), value);
            }
            projection.native.merge_into(&mut mapping, &mut warnings);
            document.push_str("---\n");
            document.push_str(&projection.native.serialize(&mapping)?);
            document.push_str("---\n");
        } else if !apply_to.is_empty() || !projection.lifted.is_empty() {
            document.push_str("---\n");
            if !apply_to.is_empty() {
                // Quoted: a glob's leading `*` would otherwise read as a
                // YAML alias indicator.
                let _ = writeln!(document, "applyTo: \"{}\"", apply_to.replace('"', "\\\""));
            }
            for (native, value) in &projection.lifted {
                if let serde_yaml::Value::String(s) = value {
                    let _ = writeln!(document, "{native}: \"{s}\"");
                }
            }
            document.push_str("---\n");
        }
        document.push_str(&provenance(pinned));
        document.push_str(&parsed.body);
        Ok(Some(RenderedDoc { document, warnings }))
    }

    fn agent_index(
        &self,
        parsed: &ParsedAgent,
        pinned: &str,
        ctx: &RenderContext,
    ) -> Result<Option<RenderedDoc>, RenderError> {
        // Copilot agents are always a transform: `name` + `description` +
        // `model` emit natively (custom-agent frontmatter documents
        // `model`; a `copilot.model` key overrides it — the escape hatch
        // for non-Copilot-shaped model strings), and the common `tools`
        // comma string becomes the YAML list Copilot reads (a
        // `copilot.tools` key overrides it). Emit order is deterministic:
        // name, description, model, tools.
        let projection = render::project_agent_with(&parsed.frontmatter, self, ctx)?;
        let mut warnings = projection.warnings;

        let mut natives: Vec<(&'static str, serde_yaml::Value)> = vec![
            ("name", serde_yaml::Value::String(projection.cleaned.name.to_string())),
            (
                "description",
                serde_yaml::Value::String(projection.cleaned.description.to_string()),
            ),
        ];
        if let Some(model) = &projection.cleaned.model {
            natives.push(("model", serde_yaml::Value::String(model.to_string())));
        }
        if let Some(tools) = &projection.cleaned.tools {
            if !projection.lifted.iter().any(|(key, _)| *key == "tools") {
                warnings.push(render::tools_unverified_warning(
                    projection.cleaned.name.as_str(),
                    self.name(),
                ));
            }
            natives.push(("tools", render::comma_list_value(tools)));
        }

        let mut document = render::agent_frontmatter_block(
            natives,
            projection.lifted,
            &projection.native,
            self.name(),
            COPILOT_AGENT_OVERRIDES,
            &mut warnings,
        )?;
        document.push_str(&provenance(pinned));
        document.push_str(&parsed.body);
        Ok(Some(RenderedDoc { document, warnings }))
    }

    // Hook convergence: **global scope only** (A1), and the one client where the
    // guard string is a hard requirement rather than a courtesy — Copilot's
    // `preToolUse` is **fail-closed on a non-zero hook exit**, so every state the
    // guard fails to exclude means grim *denies every tool call in the session*
    // (WP-B section 2.3, executed). grim owns
    // `$COPILOT_HOME|~/.copilot/hooks/grim.json` — a directory Copilot globs, so
    // a dedicated file collides with nothing and needs no marker. The shape is
    // `hook_file_document` above; the location is `hook_config_path`.
    //
    // **No `sync_config` override** — see `vendor_claude`'s note: hook
    // convergence runs through `hook_registrar::converge_clients`, which
    // receives the resolved hook policy that seam cannot see.
}

/// The client id to write for `descriptor`'s oauth block, `Some(None)` when
/// there is no block (or an empty one), `None` when the server must be
/// skipped (warned). Lossless-or-skip (`adr_mcp_oauth_projection.md`):
/// Copilot's oauth fields (`oauthClientId`, `oauthPublicClient`,
/// `oauthGrantType`, `oidc`; VS Code's `oauth.clientId`) give only
/// `client_id` a target — dropping `scopes` or a metadata URL on an auth
/// surface could widen the grant. Neither client documents `${VAR}`
/// expansion inside the client id, so a reference there skips too.
fn oauth_client_id<'a>(
    surface: &str,
    name: &str,
    descriptor: &'a crate::oci::mcp::McpDescriptor,
    scopes_mapped: bool,
) -> Option<Option<&'a str>> {
    use crate::oci::mcp::OAuthField;

    let Some(oauth) = &descriptor.server.oauth else {
        return Some(None);
    };
    // Copilot CLI's `oauthScopes` requires `oauthClientId`; scopes alone stay unmapped.
    let mut supported = vec![OAuthField::ClientId];
    if scopes_mapped && oauth.client_id.is_some() {
        supported.push(OAuthField::Scopes);
    }
    let unmapped = oauth.unmapped(&supported);
    if !unmapped.is_empty() {
        tracing::warn!(
            "mcp server '{name}' skipped for copilot ({surface}): oauth field(s) {} have no Copilot target",
            unmapped.join(", ")
        );
        return None;
    }
    let client_id = oauth.client_id.as_deref();
    if client_id.is_some_and(|id| crate::oci::mcp::env_ref_names(id).next().is_some()) {
        tracing::warn!(
            "mcp server '{name}' skipped for copilot ({surface}): oauth client_id references an environment \
             variable, which Copilot does not document expanding there"
        );
        return None;
    }
    Some(client_id)
}

/// VS Code's workspace `mcp.json` entry (`servers` key, `type:
/// stdio|http|sse`, env references as `${env:VAR}`), read by Copilot Chat.
fn vscode_entry(name: &str, descriptor: &crate::oci::mcp::McpDescriptor) -> Option<(String, serde_json::Value)> {
    use crate::oci::mcp::McpTransport;

    // Refinement fields (`timeout`/`always_load`/`headers_helper`/`cwd`)
    // have no documented Copilot target — dropped (pure refinements,
    // nothing auth-critical is lost).
    let s = &descriptor.server;
    let client_id = oauth_client_id("project", name, descriptor, false)?;
    let mut entry = serde_json::Map::new();
    match s.transport {
        McpTransport::Stdio => {
            entry.insert("type".into(), serde_json::json!("stdio"));
            entry.insert("command".into(), serde_json::json!(s.command));
            if !s.args.is_empty() {
                entry.insert("args".into(), serde_json::json!(s.args));
            }
            if !s.env.is_empty() {
                entry.insert("env".into(), serde_json::json!(s.env));
            }
        }
        // WebSocket transport has no VS Code `servers` schema mapping — skip
        // with a warning.
        McpTransport::Ws => {
            tracing::warn!("mcp server '{name}' skipped for copilot (project): no ws transport in the servers schema");
            return None;
        }
        McpTransport::Http | McpTransport::Sse => {
            entry.insert("type".into(), serde_json::json!(s.transport.to_string()));
            entry.insert("url".into(), serde_json::json!(s.url));
            if !s.headers.is_empty() {
                entry.insert("headers".into(), serde_json::json!(s.headers));
            }
            // VS Code: `oauth: { clientId }` on http/sse servers
            // (code.visualstudio.com MCP configuration reference).
            if let Some(id) = client_id {
                entry.insert("oauth".into(), serde_json::json!({ "clientId": id }));
            }
        }
    }
    let mut value = serde_json::Value::Object(entry);
    super::mcp_config::translate_env_refs(&mut value, &|var| format!("${{env:{var}}}"));
    Some((format!("/servers/{name}"), value))
}

/// A Copilot CLI entry (`mcpServers` key) — the shape of both the global
/// `mcp-config.json` and the project `.github/mcp.json`. Copilot expands
/// `${VAR}` itself in `command`, `args`, `env`, `url` and `headers` in both
/// (live-verified against CLI 1.0.88), which is grim's canonical syntax, so
/// references are written as authored — never their values. An unset
/// variable stays literal upstream. `surface` names the file in warnings.
fn cli_entry(
    surface: &str,
    name: &str,
    descriptor: &crate::oci::mcp::McpDescriptor,
) -> Option<(String, serde_json::Value)> {
    use crate::oci::mcp::McpTransport;

    let s = &descriptor.server;
    let client_id = oauth_client_id(surface, name, descriptor, true)?;
    let mut entry = serde_json::Map::new();
    match s.transport {
        McpTransport::Stdio => {
            entry.insert("type".into(), serde_json::json!("local"));
            entry.insert("command".into(), serde_json::json!(s.command));
            if !s.args.is_empty() {
                entry.insert("args".into(), serde_json::json!(s.args));
            }
            if !s.env.is_empty() {
                entry.insert("env".into(), serde_json::json!(s.env));
            }
        }
        // WebSocket transport has no Copilot CLI mapping — skip with a
        // warning.
        McpTransport::Ws => {
            tracing::warn!("mcp server '{name}' skipped for copilot ({surface}): no ws transport in mcp-config.json");
            return None;
        }
        McpTransport::Http | McpTransport::Sse => {
            // Copilot validates `url` before expanding it and silently drops
            // an entry whose raw text is not a URL (a `${VAR}` in the port) —
            // skip it here so grim never reports a dead entry as installed.
            // Same WHATWG parser as Copilot's `new URL()`. Scoped to URLs
            // carrying a reference, so an env-free descriptor renders
            // exactly as before.
            if s.url
                .as_deref()
                .is_some_and(|u| u.contains("${") && reqwest::Url::parse(u).is_err())
            {
                tracing::warn!(
                    "mcp server '{name}' skipped for copilot ({surface}): its url is not a valid URL \
                     before ${{VAR}} expansion, which Copilot CLI rejects"
                );
                return None;
            }
            entry.insert("type".into(), serde_json::json!(s.transport.to_string()));
            entry.insert("url".into(), serde_json::json!(s.url));
            if !s.headers.is_empty() {
                entry.insert("headers".into(), serde_json::json!(s.headers));
            }
            if let Some(id) = client_id {
                entry.insert("oauthClientId".into(), serde_json::json!(id));
                if let Some(o) = s.oauth.as_ref().filter(|o| !o.scopes.is_empty()) {
                    entry.insert("oauthScopes".into(), serde_json::json!(o.scopes));
                }
            }
        }
    }
    // Explicit tool allowlist: everything (the user curates in Copilot
    // itself; grim manages presence, not policy).
    entry.insert("tools".into(), serde_json::json!(["*"]));
    Some((format!("/mcpServers/{name}"), serde_json::Value::Object(entry)))
}

/// Copilot CLI's personal config root. `$COPILOT_HOME` "replaces the entire
/// ~/.copilot path" (docs.github.com → Copilot CLI config-dir reference),
/// else `~/.copilot`. This is the bare native root — the [`PathAnchor`]
/// (`super::path_anchor`) `CopilotRoot` anchor whose `skills/<name>`
/// remainder is rooted here. `$XDG_CONFIG_HOME` interplay is undocumented
/// and inconsistent upstream (github/copilot-cli#1750) — not honored here.
pub(crate) fn global_native_root(copilot_home: Option<PathBuf>, home: Option<PathBuf>) -> Option<PathBuf> {
    copilot_home.or_else(|| home.map(|h| h.join(".copilot")))
}

/// The file Copilot reads grim's hook registrations from — **global scope only**.
///
/// `$COPILOT_HOME|~/.copilot/hooks/grim.json`. Copilot **globs** that directory,
/// so a grim-named file collides with nothing a user or another tool put there —
/// which is why this surface needs no ownership marker: ownership is the path.
///
/// `None` at project scope (A1): `.github/hooks/*.json` is a tracked repository
/// file, and `{{project_dir}}` does not rescue it — WP-B executed the
/// interpolation question and found plain (non-plugin) repo-level hook commands
/// get the literal braces, and in any case interpolation addresses `--root`, not
/// the executed binary.
fn hook_config_path(_workspace: &Path, scope: ConfigScope) -> Option<PathBuf> {
    match scope {
        ConfigScope::Project => None,
        ConfigScope::Global => {
            global_native_root(env_dir("COPILOT_HOME"), home_dir()).map(|root| root.join("hooks").join("grim.json"))
        }
    }
}

/// `settings.json` under the resolved global `root`.
///
/// `None` at project scope: `.github/copilot/settings.json` is tracked, and
/// nothing ignores the local file beside it, so a value there could reach every
/// cloner. `None` with no root: never a workspace fallback.
fn settings_config_path(scope: ConfigScope, root: Option<PathBuf>) -> Option<PathBuf> {
    match scope {
        ConfigScope::Project => None,
        ConfigScope::Global => root.map(|root| root.join("settings.json")),
    }
}

/// Copilot CLI's personal skills dir: the native root + `skills/`.
fn global_skills_root(copilot_home: Option<PathBuf>, home: Option<PathBuf>) -> Option<PathBuf> {
    global_native_root(copilot_home, home).map(|d| d.join("skills"))
}

/// Copilot CLI's personal agents dir — same resolution order as
/// [`global_skills_root`], with the native `agents/` subdirectory
/// (`~/.copilot/agents/` per the custom-agents reference).
fn global_agents_root(copilot_home: Option<PathBuf>, home: Option<PathBuf>) -> Option<PathBuf> {
    global_native_root(copilot_home, home).map(|d| d.join("agents"))
}

/// Whether `$COPILOT_HOME` (or `--config-dir`) is set to anything other than
/// the default `$HOME/.copilot` root.
///
/// Copilot CLI stops scanning the shared `~/.agents/skills` pool once
/// `COPILOT_HOME`/`--config-dir` is set to a non-default root (changelog
/// 1.0.66, "COPILOT_HOME and --config-dir stop loading skills from
/// ~/.agents/skills"; live-checked 2026-09-27 against CLI 1.0.88,
/// github.com/github/copilot-cli/blob/main/changelog.md). A global skill
/// routed into that pool via `[options.vendors.copilot].shared_skills` is
/// then invisible to Copilot on such a host — the installer warns using
/// this predicate. No default to compare against (`home` unresolved) still
/// counts as a divergence, since an explicit override is in effect either
/// way.
pub(crate) fn copilot_home_diverges_from_default(copilot_home: Option<PathBuf>, home: Option<PathBuf>) -> bool {
    match (copilot_home, home) {
        (Some(copilot_home), Some(home)) => copilot_home != home.join(".copilot"),
        (Some(_), None) => true,
        (None, _) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hook_file_document_merges_fields_into_the_entry() {
        let registration = crate::oci::hook::HookRegistration {
            event: "PreToolUse".to_owned(),
            matcher: Some("Bash".to_owned()),
            command: crate::oci::hook::HookCommand::Argv(vec!["/h/grim-hook".to_owned(), "copilot".to_owned()]),
            shell: None,
            timeout: Some(5),
            fields: [("extra".to_owned(), serde_json::json!({"a": 1}))].into(),
        };
        assert_eq!(
            CopilotVendor.hook_file_document(&[registration]).unwrap(),
            serde_json::json!({"version": 1, "hooks": {"PreToolUse": [{
                "type": "command",
                "exec": "/h/grim-hook",
                "args": ["copilot"],
                "matcher": "Bash",
                "timeoutSec": 5,
                "extra": {"a": 1},
            }]}})
        );
    }
    use crate::skill::RuleFrontmatter;
    use std::path::Path;

    #[test]
    fn copilot_home_diverges_from_default_detects_override() {
        // Unset COPILOT_HOME: always the default, never diverges.
        assert!(!copilot_home_diverges_from_default(
            None,
            Some(PathBuf::from("/home/u"))
        ));
        assert!(!copilot_home_diverges_from_default(None, None));
        // Set to exactly the default root: not a divergence.
        assert!(!copilot_home_diverges_from_default(
            Some(PathBuf::from("/home/u/.copilot")),
            Some(PathBuf::from("/home/u"))
        ));
        // Set to a custom root: diverges — this is the pool-skills gap.
        assert!(copilot_home_diverges_from_default(
            Some(PathBuf::from("/custom/cop")),
            Some(PathBuf::from("/home/u"))
        ));
        // Set with no HOME to compare against: still a divergence (there is
        // no default to be equal to).
        assert!(copilot_home_diverges_from_default(
            Some(PathBuf::from("/custom/cop")),
            None
        ));
    }

    #[test]
    fn global_skills_root_resolution_order() {
        assert_eq!(
            global_skills_root(Some(PathBuf::from("/custom/cop")), Some(PathBuf::from("/home/u"))),
            Some(PathBuf::from("/custom/cop/skills")),
            "COPILOT_HOME replaces ~/.copilot entirely"
        );
        assert_eq!(
            global_skills_root(None, Some(PathBuf::from("/home/u"))),
            Some(PathBuf::from("/home/u/.copilot/skills"))
        );
        assert_eq!(global_skills_root(None, None), None);
    }

    #[test]
    fn docs_reference_matches_copilot_registry() {
        // Doc/registry parity: `docs/src/content/docs/vendor-metadata.md` must document
        // exactly the `copilot.*` keys the registries know (rule ∪ agent —
        // the skill registry is empty), so the reference page cannot silently
        // drift from the renderer. Mirrors
        // vendor_claude.rs::docs_reference_matches_claude_registry.
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/docs/src/content/docs/vendor-metadata.md");
        let doc = std::fs::read_to_string(path)
            .expect("docs/src/content/docs/vendor-metadata.md exists (doc/registry parity)");
        let mut documented = std::collections::BTreeSet::new();
        // Backtick-delimited tokens: odd segments of a backtick split.
        for token in doc.split('`').skip(1).step_by(2) {
            if let Some(field) = token.strip_prefix("copilot.")
                && !field.is_empty()
                && field.chars().all(|c| c.is_ascii_lowercase() || c == '-')
            {
                documented.insert(field.to_string());
            }
        }
        let registry: std::collections::BTreeSet<String> = COPILOT_RULE_FIELDS
            .iter()
            .chain(COPILOT_AGENT_FIELDS.iter())
            .map(|f| f.field.to_string())
            .collect();
        assert_eq!(
            documented, registry,
            "vendor-metadata.md must document exactly the copilot.* registry fields (rules ∪ agents)"
        );
    }

    fn parsed(doc: &str) -> ParsedRule {
        RuleFrontmatter::parse_doc(doc, Path::new("rust-style.md")).unwrap()
    }

    #[test]
    fn detect_project_needs_tighter_marker_than_bare_github() {
        let tmp = tempfile::tempdir().unwrap();
        let w = tmp.path();
        // A bare `.github` dir (CI workflows) must NOT count as Copilot.
        std::fs::create_dir_all(w.join(".github").join("workflows")).unwrap();
        assert!(
            !CopilotVendor.detect(w, ConfigScope::Project),
            "bare .github is not a Copilot signal"
        );
        // The instructions dir IS a Copilot signal.
        std::fs::create_dir_all(w.join(".github").join("instructions")).unwrap();
        assert!(CopilotVendor.detect(w, ConfigScope::Project));
    }

    #[test]
    fn detect_project_by_copilot_instructions_file() {
        let tmp = tempfile::tempdir().unwrap();
        let w = tmp.path();
        std::fs::create_dir_all(w.join(".github")).unwrap();
        std::fs::write(w.join(".github").join("copilot-instructions.md"), "# x\n").unwrap();
        assert!(CopilotVendor.detect(w, ConfigScope::Project));
    }

    #[test]
    fn rule_index_maps_paths_to_apply_to() {
        let doc = "---\npaths:\n  - \"**/*.rs\"\n  - \"Cargo.toml\"\n---\n# Rust Style\n\nUse 4 spaces.\n";
        let out = CopilotVendor
            .rule_index(
                &parsed(doc),
                ConfigScope::Project,
                "ghcr.io/acme/rust-style@sha256:abc",
                &RenderContext::default(),
            )
            .unwrap()
            .unwrap();
        let expected = "---\napplyTo: \"**/*.rs,Cargo.toml\"\n---\n<!-- generated by grim from ghcr.io/acme/rust-style@sha256:abc; edits will be overwritten -->\n# Rust Style\n\nUse 4 spaces.\n";
        assert_eq!(out.document, expected);
        assert!(!out.document.contains("paths:"), "canonical frontmatter must not leak");
    }

    #[test]
    fn rule_index_emits_exclude_agent_from_metadata() {
        let doc = "---\npaths: [\"a\"]\nmetadata:\n  copilot.exclude-agent: code-review\n---\nbody\n";
        let out = CopilotVendor
            .rule_index(&parsed(doc), ConfigScope::Project, "p", &RenderContext::default())
            .unwrap()
            .unwrap();
        assert!(
            out.document
                .starts_with("---\napplyTo: \"a\"\nexcludeAgent: \"code-review\"\n---\n")
        );
        assert!(out.warnings.is_empty());
    }

    #[test]
    fn rule_path_global_routes_to_copilot_root() {
        let w = Path::new("/w");
        assert_eq!(
            CopilotVendor.rule_path(w, ConfigScope::Project, "style"),
            PathBuf::from("/w/.github/instructions/style.instructions.md")
        );
        // No COPILOT_HOME manipulation here (env is process-global); the
        // override order is covered by `global_skills_root_resolution_order`.
        if let Some(home) = home_dir()
            && env_dir("COPILOT_HOME").is_none()
        {
            assert_eq!(
                CopilotVendor.rule_path(w, ConfigScope::Global, "style"),
                home.join(".copilot/instructions/style.instructions.md")
            );
        }
        // Unresolvable root ⇒ the caller falls back to the workspace layout
        // (the path does not move on such hosts — no orphan).
        assert_eq!(global_native_root(None, None), None);
    }

    #[test]
    fn rule_index_rejects_bad_exclude_agent() {
        let doc = "---\nmetadata:\n  copilot.exclude-agent: everything\n---\nbody\n";
        let err = CopilotVendor
            .rule_index(&parsed(doc), ConfigScope::Project, "p", &RenderContext::default())
            .unwrap_err();
        assert!(err.to_string().contains("copilot.exclude-agent"), "{err}");
    }

    #[test]
    fn bare_rule_has_no_frontmatter_block() {
        let doc = "# Just A Rule\nguidance\n";
        let out = CopilotVendor
            .rule_index(
                &parsed(doc),
                ConfigScope::Project,
                "r@sha256:d",
                &RenderContext::default(),
            )
            .unwrap()
            .unwrap();
        assert_eq!(
            out.document,
            "<!-- generated by grim from r@sha256:d; edits will be overwritten -->\n# Just A Rule\nguidance\n"
        );
    }

    fn parsed_agent(doc: &str) -> ParsedAgent {
        crate::skill::AgentFrontmatter::parse_doc(doc, Path::new("code-reviewer.md")).unwrap()
    }

    #[test]
    fn agent_index_emits_name_description_tools_and_model() {
        let doc = "---\nname: code-reviewer\ndescription: Reviews diffs.\nmodel: sonnet\ntools: Read, Grep,Bash\n---\nYou review.\n";
        let out = CopilotVendor
            .agent_index(&parsed_agent(doc), "r@sha256:d", &RenderContext::default())
            .unwrap()
            .unwrap();
        assert!(out.document.contains("name: code-reviewer"));
        assert!(out.document.contains("description: Reviews diffs."));
        // Copilot custom-agent frontmatter documents `model` — projected,
        // emitted between description and tools (deterministic order).
        assert!(
            out.document
                .contains("description: Reviews diffs.\nmodel: sonnet\ntools:"),
            "{}",
            out.document
        );
        // Comma string → YAML sequence, trimmed.
        assert!(out.document.contains("- Read\n- Grep\n- Bash"), "{}", out.document);
        assert!(out.document.contains("<!-- generated by grim from r@sha256:d"));
        assert!(out.document.ends_with("You review.\n"));
        assert_eq!(
            out.warnings,
            vec!["agent 'code-reviewer' for copilot: tool names are passed as written; copilot may not limit them"]
        );
    }

    #[test]
    fn agent_index_vendor_model_overrides_common_silently() {
        // The escape hatch for non-Copilot-shaped model strings — parity
        // with claude.model / opencode.model / codex.model.
        let doc =
            "---\nname: code-reviewer\ndescription: d\nmodel: sonnet\nmetadata:\n  copilot.model: gpt-5\n---\nbody\n";
        let out = CopilotVendor
            .agent_index(&parsed_agent(doc), "p", &RenderContext::default())
            .unwrap()
            .unwrap();
        assert!(out.document.contains("model: gpt-5"), "{}", out.document);
        assert!(!out.document.contains("sonnet"));
        assert!(
            out.warnings.is_empty(),
            "expected override is silent: {:?}",
            out.warnings
        );
    }

    #[test]
    fn agent_index_vendor_tools_overrides_common_silently() {
        let doc = "---\nname: code-reviewer\ndescription: d\ntools: Read\nmetadata:\n  copilot.tools: \"shell, edit\"\n---\nbody\n";
        let out = CopilotVendor
            .agent_index(&parsed_agent(doc), "p", &RenderContext::default())
            .unwrap()
            .unwrap();
        assert!(out.document.contains("- shell\n- edit"), "{}", out.document);
        assert!(!out.document.contains("- Read"));
        assert!(
            out.warnings.is_empty(),
            "expected override is silent: {:?}",
            out.warnings
        );
    }

    #[test]
    fn agent_index_emits_disable_model_invocation_user_invocable_and_target() {
        let doc = "---\nname: code-reviewer\ndescription: d\nmetadata:\n  copilot.disable-model-invocation: \"true\"\n  copilot.user-invocable: \"false\"\n  copilot.target: vscode\n---\nbody\n";
        let out = CopilotVendor
            .agent_index(&parsed_agent(doc), "p", &RenderContext::default())
            .unwrap()
            .unwrap();
        assert!(
            out.document.contains("disable-model-invocation: true"),
            "{}",
            out.document
        );
        assert!(out.document.contains("user-invocable: false"), "{}", out.document);
        assert!(out.document.contains("target: vscode"), "{}", out.document);
        assert!(out.warnings.is_empty(), "{:?}", out.warnings);
    }

    #[test]
    fn agent_index_lifts_model_and_instruction_keys() {
        let doc = "---\nname: code-reviewer\ndescription: d\nmetadata:\n  copilot.include-custom-instructions: \"true\"\n  copilot.reasoning-effort: high\n  copilot.models: \"a, b\"\n  copilot.model-policy: required\n---\nbody\n";
        let out = CopilotVendor
            .agent_index(&parsed_agent(doc), "p", &RenderContext::default())
            .unwrap()
            .unwrap();
        for want in [
            "include-custom-instructions: true",
            "reasoningEffort: high",
            "models:\n- a\n- b",
            "modelPolicy: required",
        ] {
            assert!(out.document.contains(want), "{want}: {}", out.document);
        }
        assert!(out.warnings.is_empty(), "{:?}", out.warnings);
        let bad = "---\nname: c\ndescription: d\nmetadata:\n  copilot.model-policy: always\n---\nb\n";
        assert!(
            CopilotVendor
                .agent_index(&parsed_agent(bad), "p", &RenderContext::default())
                .is_err()
        );
    }

    #[test]
    fn agent_index_without_new_keys_is_unchanged() {
        let doc = "---\nname: code-reviewer\ndescription: d\n---\nbody\n";
        let out = CopilotVendor
            .agent_index(&parsed_agent(doc), "p", &RenderContext::default())
            .unwrap()
            .unwrap();
        assert!(
            out.document
                .starts_with("---\nname: code-reviewer\ndescription: d\n---\n"),
            "{}",
            out.document
        );
    }

    #[test]
    fn agent_index_rejects_bad_target_literal() {
        let doc = "---\nname: code-reviewer\ndescription: d\nmetadata:\n  copilot.target: everywhere\n---\nbody\n";
        let err = CopilotVendor
            .agent_index(&parsed_agent(doc), "p", &RenderContext::default())
            .unwrap_err();
        assert!(err.to_string().contains("copilot.target"), "{err}");
    }

    fn cli_without_scopes_key(d: &crate::oci::mcp::McpDescriptor, github: &Path) -> bool {
        let (_, cli) = CopilotVendor
            .mcp_entry_for(ConfigScope::Project, github, "m", d)
            .unwrap();
        cli.get("oauthScopes").is_none()
    }

    fn oauth_descriptor(oauth: &str) -> crate::oci::mcp::McpDescriptor {
        crate::oci::mcp::McpDescriptor::from_toml_str(&format!(
            "description = \"d\"\n[server]\ntransport = \"http\"\nurl = \"https://x\"\n[server.oauth]\n{oauth}"
        ))
        .unwrap()
    }

    /// Lossless-or-skip (`adr_mcp_oauth_projection.md`): a client id alone
    /// maps onto every Copilot file; any other oauth field skips the server.
    #[test]
    fn mcp_entry_oauth_client_id_is_written_other_fields_skip() {
        let ws = Path::new("/w");
        let github = ws.join(".github/mcp.json");
        let client_only = oauth_descriptor("client_id = \"cid\"");
        let (_, vscode) = CopilotVendor
            .mcp_entry(ConfigScope::Project, "m", &client_only)
            .unwrap();
        assert_eq!(vscode["oauth"], serde_json::json!({"clientId": "cid"}));
        let (_, cli) = CopilotVendor
            .mcp_entry_for(ConfigScope::Project, &github, "m", &client_only)
            .unwrap();
        assert_eq!(cli["oauthClientId"], "cid");
        assert!(cli.get("oauth").is_none(), "{cli}");
        let (_, global) = CopilotVendor.mcp_entry(ConfigScope::Global, "m", &client_only).unwrap();
        assert_eq!(global["oauthClientId"], "cid");

        // Scopes with a client id reach the CLI files as `oauthScopes`; VS Code has no target.
        let scoped = oauth_descriptor("client_id = \"cid\"\nscopes = [\"read\", \"write\"]");
        let (_, cli) = CopilotVendor
            .mcp_entry_for(ConfigScope::Project, &github, "m", &scoped)
            .unwrap();
        assert_eq!(cli["oauthScopes"], serde_json::json!(["read", "write"]));
        let (_, global) = CopilotVendor.mcp_entry(ConfigScope::Global, "m", &scoped).unwrap();
        assert_eq!(global["oauthScopes"], serde_json::json!(["read", "write"]));
        assert!(CopilotVendor.mcp_entry(ConfigScope::Project, "m", &scoped).is_none());
        assert!(cli_without_scopes_key(&client_only, &github));

        for lossy in [
            "scopes = [\"read\"]",
            "client_id = \"cid\"\nauthorization_server_issuer = \"https://a.example\"",
            "client_id = \"cid\"\ncallback_port = 8080",
            "auth_server_metadata_url = \"https://a/.well-known\"",
            // Copilot documents no expansion inside its oauth client id.
            "client_id = \"${CID}\"",
        ] {
            let d = oauth_descriptor(lossy);
            assert!(
                CopilotVendor.mcp_entry(ConfigScope::Project, "m", &d).is_none(),
                "{lossy}"
            );
            assert!(
                CopilotVendor
                    .mcp_entry_for(ConfigScope::Project, &github, "m", &d)
                    .is_none(),
                "{lossy}"
            );
            assert!(
                CopilotVendor.mcp_entry(ConfigScope::Global, "m", &d).is_none(),
                "{lossy}"
            );
        }

        let plain = crate::oci::mcp::McpDescriptor::from_toml_str(
            "description = \"d\"\n[server]\ntransport = \"http\"\nurl = \"https://x\"",
        )
        .unwrap();
        let (_, value) = CopilotVendor.mcp_entry(ConfigScope::Project, "m", &plain).unwrap();
        assert!(value.get("oauth").is_none(), "no oauth block, no oauth key: {value}");
    }

    /// Project scope has two files: VS Code Chat's `.vscode/mcp.json` first
    /// (unchanged, so every pre-existing record keeps its first surface),
    /// then the Copilot CLI's `.github/mcp.json`.
    #[test]
    fn mcp_config_paths_project_lists_vscode_then_github() {
        let ws = Path::new("/w");
        assert_eq!(
            CopilotVendor.mcp_config_paths(ws, ConfigScope::Project),
            vec![ws.join(".vscode/mcp.json"), ws.join(".github/mcp.json")]
        );
        assert_eq!(
            CopilotVendor.mcp_config_paths(ws, ConfigScope::Global).len(),
            usize::from(CopilotVendor.mcp_config_path(ws, ConfigScope::Global).is_some()),
            "global keeps its single mcp-config.json"
        );
    }

    /// `.github/mcp.json` takes the CLI's `mcpServers` shape with `${VAR}`
    /// verbatim (live-verified, CLI 1.0.88); `.vscode/mcp.json` keeps its
    /// `servers` shape.
    #[test]
    fn mcp_entry_for_github_file_uses_the_cli_shape() {
        let ws = Path::new("/w");
        let d = crate::oci::mcp::McpDescriptor::from_toml_str(
            "description = \"d\"\n[server]\ntransport = \"stdio\"\ncommand = \"srv\"\nargs = [\"${TOKEN}\"]\n[server.env]\nKEY = \"${API_KEY}\"",
        )
        .unwrap();
        let (pointer, value) = CopilotVendor
            .mcp_entry_for(ConfigScope::Project, &ws.join(".github/mcp.json"), "m", &d)
            .unwrap();
        assert_eq!(pointer, "/mcpServers/m");
        assert_eq!(value["type"], "local");
        assert_eq!(value["args"], serde_json::json!(["${TOKEN}"]));
        assert_eq!(value["env"]["KEY"], "${API_KEY}");
        assert_eq!(value["tools"], serde_json::json!(["*"]));

        assert_eq!(
            CopilotVendor.mcp_entry_for(ConfigScope::Project, &ws.join(".vscode/mcp.json"), "m", &d),
            CopilotVendor.mcp_entry(ConfigScope::Project, "m", &d),
            "the VS Code file renders exactly as before"
        );
        let (pointer, value) = CopilotVendor.mcp_entry(ConfigScope::Project, "m", &d).unwrap();
        assert_eq!(pointer, "/servers/m");
        assert_eq!(value["env"]["KEY"], "${env:API_KEY}");

        // The CLI rejects a url invalid before expansion in its project
        // files too; VS Code's file still takes it.
        let port = crate::oci::mcp::McpDescriptor::from_toml_str(
            "description = \"d\"\n[server]\ntransport = \"http\"\nurl = \"http://h:${PORT}/x\"",
        )
        .unwrap();
        assert!(
            CopilotVendor
                .mcp_entry_for(ConfigScope::Project, &ws.join(".github/mcp.json"), "m", &port)
                .is_none()
        );
        assert!(
            CopilotVendor
                .mcp_entry_for(ConfigScope::Project, &ws.join(".vscode/mcp.json"), "m", &port)
                .is_some()
        );
    }

    /// A grim-managed `.github/mcp.json` is a Copilot footprint, the same
    /// way `.vscode/mcp.json` is — unlike bare `.github`.
    #[test]
    fn detect_project_by_github_mcp_json() {
        let tmp = tempfile::tempdir().unwrap();
        let w = tmp.path();
        std::fs::create_dir_all(w.join(".github")).unwrap();
        assert!(!CopilotVendor.detect(w, ConfigScope::Project));
        std::fs::write(w.join(".github").join("mcp.json"), "{}").unwrap();
        assert!(CopilotVendor.detect(w, ConfigScope::Project));
    }

    #[test]
    fn mcp_entry_global_writes_env_refs_verbatim() {
        // Copilot CLI expands `${VAR}` in its global config itself
        // (live-verified, CLI 1.0.88): the reference is written as authored,
        // never translated and never resolved to a value.
        let stdio = crate::oci::mcp::McpDescriptor::from_toml_str(
            "description = \"d\"\n[server]\ntransport = \"stdio\"\ncommand = \"srv\"\nargs = [\"--t\", \"${TOKEN}\"]\n[server.env]\nKEY = \"${API_KEY}\"",
        )
        .unwrap();
        let (pointer, value) = CopilotVendor.mcp_entry(ConfigScope::Global, "m", &stdio).unwrap();
        assert_eq!(pointer, "/mcpServers/m");
        assert_eq!(value["type"], "local");
        assert_eq!(value["args"], serde_json::json!(["--t", "${TOKEN}"]));
        assert_eq!(value["env"]["KEY"], "${API_KEY}");

        let http = crate::oci::mcp::McpDescriptor::from_toml_str(
            "description = \"d\"\n[server]\ntransport = \"http\"\nurl = \"https://${HOST}/mcp\"\n[server.headers]\nAuthorization = \"Bearer ${TOKEN}\"",
        )
        .unwrap();
        let (_, value) = CopilotVendor.mcp_entry(ConfigScope::Global, "m", &http).unwrap();
        assert_eq!(value["url"], "https://${HOST}/mcp");
        assert_eq!(value["headers"]["Authorization"], "Bearer ${TOKEN}");
        assert_eq!(value["tools"], serde_json::json!(["*"]));

        // Copilot rejects a url that is invalid before expansion (live:
        // "url: Invalid url") and drops the entry, so grim skips it. A
        // whole-URL reference never gets here: descriptor validation
        // already rejects it.
        for url in ["http://h:${PORT}/x", "https://${H}:${P}/x"] {
            let d = crate::oci::mcp::McpDescriptor::from_toml_str(&format!(
                "description = \"d\"\n[server]\ntransport = \"http\"\nurl = \"{url}\""
            ))
            .unwrap();
            assert!(CopilotVendor.mcp_entry(ConfigScope::Global, "m", &d).is_none(), "{url}");
            assert!(
                CopilotVendor.mcp_entry(ConfigScope::Project, "m", &d).is_some(),
                "{url}"
            );
        }
        // Written: a reference outside the port parses; an env-free url
        // renders exactly as before this guard existed.
        for url in ["https://u:${P}@h/x", "https://h:99999/x"] {
            let d = crate::oci::mcp::McpDescriptor::from_toml_str(&format!(
                "description = \"d\"\n[server]\ntransport = \"http\"\nurl = \"{url}\""
            ))
            .unwrap();
            let (_, value) = CopilotVendor.mcp_entry(ConfigScope::Global, "m", &d).expect(url);
            assert_eq!(value["url"], url);
        }
    }

    #[test]
    fn mcp_entry_ws_transport_is_declined_both_scopes() {
        let d = crate::oci::mcp::McpDescriptor::from_toml_str(
            "description = \"d\"\n[server]\ntransport = \"ws\"\nurl = \"wss://x/socket\"",
        )
        .unwrap();
        assert!(CopilotVendor.mcp_entry(ConfigScope::Project, "m", &d).is_none());
        assert!(CopilotVendor.mcp_entry(ConfigScope::Global, "m", &d).is_none());
    }

    #[test]
    fn mcp_entry_drops_refinement_fields() {
        let d = crate::oci::mcp::McpDescriptor::from_toml_str(
            "description = \"d\"\n[server]\ntransport = \"stdio\"\ncommand = \"grim\"\ntimeout = 7000\ncwd = \"./srv\"\nalways_load = true\n",
        )
        .unwrap();
        let (_, value) = CopilotVendor.mcp_entry(ConfigScope::Project, "m", &d).unwrap();
        for key in ["timeout", "cwd", "always_load", "alwaysLoad", "headersHelper"] {
            assert!(value.get(key).is_none(), "no Copilot target for '{key}': {value}");
        }
    }

    #[test]
    fn agent_index_is_deterministic() {
        let doc = "---\nname: code-reviewer\ndescription: d\ntools: a,b\n---\nbody\n";
        let a = CopilotVendor
            .agent_index(&parsed_agent(doc), "p", &RenderContext::default())
            .unwrap()
            .unwrap();
        let b = CopilotVendor
            .agent_index(&parsed_agent(doc), "p", &RenderContext::default())
            .unwrap()
            .unwrap();
        assert_eq!(a.document, b.document, "regeneration must be byte-identical");
    }

    #[test]
    fn agent_path_per_scope_and_global_agents_root_order() {
        assert_eq!(
            CopilotVendor.agent_path(Path::new("/w"), ConfigScope::Project, "rev"),
            PathBuf::from("/w/.github/agents/rev.md")
        );
        assert_eq!(
            global_agents_root(Some(PathBuf::from("/custom/cop")), Some(PathBuf::from("/home/u"))),
            Some(PathBuf::from("/custom/cop/agents")),
            "COPILOT_HOME replaces ~/.copilot entirely"
        );
        assert_eq!(
            global_agents_root(None, Some(PathBuf::from("/home/u"))),
            Some(PathBuf::from("/home/u/.copilot/agents"))
        );
        assert_eq!(global_agents_root(None, None), None);
    }

    #[test]
    fn rule_index_is_deterministic() {
        let doc = "---\npaths: [\"a\"]\n---\nbody line\n";
        let a = CopilotVendor
            .rule_index(
                &parsed(doc),
                ConfigScope::Project,
                "r@sha256:d",
                &RenderContext::default(),
            )
            .unwrap()
            .unwrap();
        let b = CopilotVendor
            .rule_index(
                &parsed(doc),
                ConfigScope::Project,
                "r@sha256:d",
                &RenderContext::default(),
            )
            .unwrap()
            .unwrap();
        assert_eq!(a.document, b.document, "regeneration must be byte-identical");
    }

    #[test]
    fn a_diverging_copilot_home_stops_only_the_global_pool_scan() {
        assert!(reads_pool_from(ConfigScope::Global, false));
        assert!(!reads_pool_from(ConfigScope::Global, true));
        assert!(
            reads_pool_from(ConfigScope::Project, true),
            "the project pool is unaffected"
        );
    }

    /// Every key by pointer, value type and scope, in the list's order.
    #[test]
    fn settings_rows_match_the_key_list() {
        use crate::install::vendor::SettingsScopes::GlobalOnly;
        use crate::install::vendor::SettingsValueType as Ty;

        let rows: Vec<_> = CopilotVendor
            .settings_fields()
            .iter()
            .map(|field| (field.pointer, field.ty, field.scopes))
            .collect();
        assert_eq!(
            rows,
            vec![
                ("/model", Ty::String, GlobalOnly),
                (
                    "/effortLevel",
                    Ty::Enum(&["none", "minimal", "low", "medium", "high", "xhigh", "max"]),
                    GlobalOnly
                ),
                (
                    "/theme",
                    Ty::Enum(&["default", "github", "dim", "high-contrast", "colorblind"]),
                    GlobalOnly
                ),
                (
                    "/defaultMode",
                    Ty::Enum(&["interactive", "plan", "autopilot"]),
                    GlobalOnly
                ),
                (
                    "/defaultPermissionMode",
                    Ty::Enum(&["manual", "assisted", "allow-all"]),
                    GlobalOnly
                ),
                (
                    "/permissions/disableBypassPermissionsMode",
                    Ty::Enum(&["disable"]),
                    GlobalOnly
                ),
                ("/allowedUrls", Ty::StringList, GlobalOnly),
                ("/deniedUrls", Ty::StringList, GlobalOnly),
                ("/disabledMcpServers", Ty::StringList, GlobalOnly),
                ("/disabledSkills", Ty::StringList, GlobalOnly),
                ("/askUser", Ty::Bool, GlobalOnly),
                ("/includeCoAuthoredBy", Ty::Bool, GlobalOnly),
                ("/respectGitignore", Ty::Bool, GlobalOnly),
                ("/renderMarkdown", Ty::Bool, GlobalOnly),
                ("/stream", Ty::Bool, GlobalOnly),
                ("/transcriptView", Ty::Enum(&["default", "concise"]), GlobalOnly),
                ("/mergeStrategy", Ty::Enum(&["rebase", "merge"]), GlobalOnly),
                ("/sandbox/enabled", Ty::Bool, GlobalOnly),
                (
                    "/extraKnownMarketplaces/<name>",
                    Ty::Atomic {
                        keys: &["source", "autoUpdate"]
                    },
                    GlobalOnly
                ),
                ("/editorMode", Ty::Enum(&["normal", "vim"]), GlobalOnly),
                (
                    "/autoTier",
                    Ty::Enum(&["efficiency", "balance", "intelligence"]),
                    GlobalOnly
                ),
                ("/banner", Ty::Enum(&["always", "once", "never"]), GlobalOnly),
                ("/keepAlive", Ty::Enum(&["on", "off", "busy"]), GlobalOnly),
                ("/worktreeBaseRef", Ty::Enum(&["head", "defaultBranch"]), GlobalOnly),
                ("/autoUpdatesChannel", Ty::Enum(&["stable", "prerelease"]), GlobalOnly),
                (
                    "/logLevel",
                    Ty::Enum(&["none", "error", "warning", "info", "debug", "all", "default"]),
                    GlobalOnly
                ),
                ("/stayInAutopilot", Ty::Bool, GlobalOnly),
                ("/continueOnAutoMode", Ty::Bool, GlobalOnly),
                ("/showReasoning", Ty::Bool, GlobalOnly),
                ("/experimental", Ty::Bool, GlobalOnly),
                ("/toolSearch", Ty::Bool, GlobalOnly),
                ("/connectors", Ty::Bool, GlobalOnly),
                ("/customAgents/defaultLocalOnly", Ty::Bool, GlobalOnly),
                ("/autoUpdate", Ty::Bool, GlobalOnly),
                ("/beep", Ty::Bool, GlobalOnly),
                ("/beepOnSchedule", Ty::Bool, GlobalOnly),
                ("/compactPaste", Ty::Bool, GlobalOnly),
                ("/copyOnSelect", Ty::Bool, GlobalOnly),
                ("/inlineImages", Ty::Bool, GlobalOnly),
                ("/mouse", Ty::Bool, GlobalOnly),
                ("/pinnedPrompts", Ty::Bool, GlobalOnly),
                ("/renderHexColors", Ty::Bool, GlobalOnly),
                ("/screenReader", Ty::Bool, GlobalOnly),
                ("/scrollbar", Ty::Bool, GlobalOnly),
                ("/shellShortcut", Ty::Bool, GlobalOnly),
                ("/showTimestamps", Ty::Bool, GlobalOnly),
                ("/showTipsOnStartup", Ty::Bool, GlobalOnly),
                ("/sidebar", Ty::Bool, GlobalOnly),
                ("/streamerMode", Ty::Bool, GlobalOnly),
                ("/terminalNotifications", Ty::Bool, GlobalOnly),
                ("/terminalProgress", Ty::Bool, GlobalOnly),
                ("/updateTerminalTitle", Ty::Bool, GlobalOnly),
                ("/taskbarPresence", Ty::Bool, GlobalOnly),
                ("/ide/autoConnect", Ty::Bool, GlobalOnly),
                ("/ide/openDiffOnEdit", Ty::Bool, GlobalOnly),
                ("/dynamicRetrieval/skills", Ty::Bool, GlobalOnly),
                ("/tabs/enabled", Ty::Bool, GlobalOnly),
                ("/subagents/agents/rubber-duck/autoInvoke", Ty::Bool, GlobalOnly),
                ("/subagents/disabledSubagents", Ty::StringList, GlobalOnly),
                ("/enabledMcpServers", Ty::StringList, GlobalOnly),
                ("/sandbox/allowBypass", Ty::Bool, GlobalOnly),
            ]
        );
    }

    /// One document carries a value for every row, and each enum refuses a
    /// value off its list, another case, or another type.
    #[test]
    fn settings_document_checks_each_value_type() {
        use crate::oci::settings::SettingsDocument;

        let good = concat!(
            "description = \"d\"\n[copilot]\n",
            "editorMode = \"vim\"\nautoTier = \"balance\"\nbanner = \"never\"\nkeepAlive = \"busy\"\n",
            "worktreeBaseRef = \"defaultBranch\"\nautoUpdatesChannel = \"prerelease\"\nlogLevel = \"warning\"\n",
            "stayInAutopilot = false\ncontinueOnAutoMode = true\nshowReasoning = true\nexperimental = false\n",
            "toolSearch = false\nconnectors = false\nautoUpdate = false\nbeep = false\nbeepOnSchedule = false\n",
            "compactPaste = false\ncopyOnSelect = true\ninlineImages = false\nmouse = false\n",
            "pinnedPrompts = false\nrenderHexColors = false\nscreenReader = true\nscrollbar = false\n",
            "shellShortcut = false\nshowTimestamps = false\nshowTipsOnStartup = false\nsidebar = false\n",
            "streamerMode = true\nterminalNotifications = true\nterminalProgress = false\n",
            "updateTerminalTitle = false\ntaskbarPresence = false\n",
            "enabledMcpServers = [\"github-mcp-server\"]\n",
            "[copilot.customAgents]\ndefaultLocalOnly = true\n",
            "[copilot.ide]\nautoConnect = false\nopenDiffOnEdit = false\n",
            "[copilot.dynamicRetrieval]\nskills = false\n",
            "[copilot.tabs]\nenabled = false\n",
            "[copilot.subagents]\ndisabledSubagents = [\"explore\"]\n",
            "[copilot.subagents.agents.rubber-duck]\nautoInvoke = true\n",
            "[copilot.sandbox]\nallowBypass = false\n",
        );
        let (document, _) = SettingsDocument::from_toml_str_with_requires(good).unwrap();
        let copilot = serde_json::Value::Object(document.vendors["copilot"].clone());
        assert_eq!(copilot["autoTier"], "balance");
        assert_eq!(copilot["subagents"]["agents"]["rubber-duck"]["autoInvoke"], true);
        assert_eq!(
            copilot["subagents"]["disabledSubagents"],
            serde_json::json!(["explore"])
        );
        assert_eq!(copilot["sandbox"], serde_json::json!({"allowBypass": false}));
        for bad in [
            "[copilot]\neditorMode = \"emacs\"",
            "[copilot]\nautoTier = \"fast\"",
            "[copilot]\nautoTier = \"Balance\"",
            "[copilot]\nbanner = \"sometimes\"",
            "[copilot]\nkeepAlive = \"maybe\"",
            "[copilot]\nworktreeBaseRef = \"main\"",
            "[copilot]\nautoUpdatesChannel = \"beta\"",
            "[copilot]\nlogLevel = \"trace\"",
            "[copilot]\nstayInAutopilot = \"off\"",
            "[copilot]\nenabledMcpServers = \"github-mcp-server\"",
            "[copilot.sandbox]\nallowBypass = \"sometimes\"",
            "[copilot.subagents]\nmaxDepth = 3",
            "[copilot.subagents.agents.explore]\nautoInvoke = true",
            "[copilot.tabs]\nhide = [\"issues\"]",
            "[copilot.sandbox.userPolicy.network]\nallowedHosts = [\"example.com\"]",
        ] {
            let text = format!("description = \"d\"\n{bad}\n");
            assert!(SettingsDocument::from_toml_str_with_requires(&text).is_err(), "{bad}");
        }
    }

    #[test]
    fn settings_rows_narrow_nothing_and_require_nothing() {
        for field in CopilotVendor.settings_fields() {
            assert_eq!(field.map_keys, None, "{}", field.pointer);
            assert_eq!(field.project_values, None, "{}", field.pointer);
            assert!(!field.required_by_client, "{}", field.pointer);
        }
    }

    #[test]
    fn settings_path_has_no_answer_at_project_scope() {
        let root = Some(PathBuf::from("/home/u/.copilot"));
        assert_eq!(settings_config_path(ConfigScope::Project, root), None);
        assert_eq!(
            CopilotVendor.settings_config_path(Path::new("/w"), ConfigScope::Project),
            None
        );
    }

    /// `COPILOT_HOME` moves the file with the root; an unresolved root has none.
    #[test]
    fn settings_path_at_global_scope_follows_copilot_home() {
        let home = || Some(PathBuf::from("/home/u"));
        assert_eq!(
            settings_config_path(
                ConfigScope::Global,
                global_native_root(Some(PathBuf::from("/custom/cop")), home())
            ),
            Some(PathBuf::from("/custom/cop/settings.json"))
        );
        assert_eq!(
            settings_config_path(ConfigScope::Global, global_native_root(None, home())),
            Some(PathBuf::from("/home/u/.copilot/settings.json"))
        );
        assert_eq!(
            settings_config_path(ConfigScope::Global, global_native_root(None, None)),
            None
        );
    }

    /// One root resolution: the trait answers beside what MCP registers in.
    #[test]
    fn settings_sit_beside_the_global_mcp_file() {
        let w = Path::new("/w");
        let settings = CopilotVendor.settings_config_path(w, ConfigScope::Global);
        let mcp = CopilotVendor.mcp_config_path(w, ConfigScope::Global);
        assert_eq!(settings, mcp.map(|file| file.with_file_name("settings.json")));
    }

    #[test]
    fn settings_format_is_json() {
        assert_eq!(
            CopilotVendor.settings_config_format(),
            crate::install::vendor::McpConfigFormat::Json
        );
    }
}
