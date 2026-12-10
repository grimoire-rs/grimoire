// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The Grimoire Authors

//! Droid's vendor strategy: own-directory skills (pool-eligible), custom
//! droids, MCP; rules declined.
//!
//! Droid is Factory's agent (<https://docs.factory.ai>), verified 2026-07-27, re-verified 2026-09-27
//! against Factory's own skills and settings pages plus its sitemap. Both
//! directory claims below are raw-text confidence — the strongest evidence in
//! this batch.
//!
//! **The client is named `droid`, but its directory is `.factory`.** That
//! mismatch is deliberate and correct: grim names the *client*, not the vendor
//! org — `claude`, not `anthropic` — and `droid` is both the CLI binary and
//! the agent product, while `.factory` is what the tool actually reads. Do not
//! "fix" either one to match the other; both are frozen contracts, the name in
//! `--client` and the directory on disk.
//!
//! - **Skills**: `.factory/skills/<name>/SKILL.md` (project),
//!   `~/.factory/skills/<name>/` (global).
//! - **Pool-capable at both scopes**, verified 2026-09-27 against Factory CLI
//!   v0.228.0. The skills page lists "Compatibility |
//!   `<repo>/.agents/skills/**/SKILL.md`, `<repo>/.agent/skills/**/SKILL.md`"
//!   and "Personal compatibility | `~/.agents/skills/**/SKILL.md`,
//!   `~/.agent/skills/**/SKILL.md`"
//!   (<https://docs.factory.ai/cli/configuration/skills>). So Droid is on
//!   [`POOL_CAPABLE_VENDORS`](super::vendor): its skills join the pool beside
//!   a pool writer, or as `[options.vendors.droid].shared_skills` pins it.
//!   Alone, `.factory/skills/` is the first-class location grim writes. The
//!   singular `.agent/skills/` is a different convention; grim never writes it.
//!   On a name clash "Droid keeps one effective version and shows the others
//!   as overridden".
//! - **Rules**: **declined**. Factory's rules are `AGENTS.md`-style and
//!   hierarchical *by file location*, with no in-file scoping key — so a
//!   rule's `paths` would have nowhere to land. Same class as Codex.
//! - **Agents**: custom droids, `.factory/droids/<name>.md` (project) and
//!   `~/.factory/droids/<name>.md` (global), "Markdown with YAML frontmatter
//!   followed by the system prompt body"
//!   (<https://docs.factory.ai/cli/configuration/custom-droids>, re-verified
//!   2026-09-27). `name`/`description`/`model` project natively (`inherit`,
//!   Droid's default, passes through like any other model string); the common
//!   `tools` comma string becomes a YAML list of tool ids; `droid.reasoning-effort`
//!   lifts to `reasoningEffort`. Droid's name grammar is `^[a-z0-9-_]+$`,
//!   narrower than grim's only by the `.`, so a dotted name is skipped for
//!   Droid with a warning ([`NameGrammar::NoDot`]). "When a project droid and
//!   a personal droid share the same name, the project definition wins."
//! - **MCP**: `.factory/mcp.json` (project) and `~/.factory/mcp.json` (user),
//!   key `mcpServers`, `type` `stdio` | `http` | `sse`
//!   (<https://docs.factory.ai/cli/configuration/mcp>, re-verified
//!   2026-09-27). Droid expands `${NAME}` **only** in `env` values, `headers`
//!   values and `oauth.clientId`/`clientSecret` — never in `command`, `args`
//!   or `url` — so grim writes a reference verbatim where Droid expands it and
//!   skips the server where it would reach Droid as a literal. Oauth is
//!   lossless-or-skip (`adr_mcp_oauth_projection.md`): `client_id` →
//!   `oauth.clientId`, `authorization_server_issuer` →
//!   `oauth.authorizationServerIssuer`, anything else set skips the server. Toggling a
//!   *project* server in Droid's UI "writes a copy to your user config", so
//!   the same name then sits in `~/.factory/mcp.json` untracked by grim and a
//!   later global install of it refuses with exit 65 (`--force` replaces it).
//! - **Settings**: global only, `~/.factory/settings.json` (JSON; Droid 1.3.0
//!   takes `//` comments and refuses a trailing comma, which the JSONC splice
//!   never writes). An org value wins over a grim value for a hard control, a
//!   project or folder value wins for a session default, and
//!   `~/.factory/settings.local.json` merges on top of the file grim reads, so
//!   a local override can mask a grim value without changing the file. Droid
//!   writes its defaults into the file on first run, so a key may already hold
//!   a value grim did not write.
//!
//! **No environment override was found.** Neither a `FACTORY_HOME` nor a
//! `DROID_HOME` appears on the settings or skills pages checked; both are
//! silent, so the roots below are keyed on `$HOME` alone. Recorded as "not
//! found on the pages checked", never as "does not exist".

use crate::install::native::RenderContext;
use std::path::{Path, PathBuf};

use crate::config::scope::ConfigScope;
use crate::oci::ArtifactKind;
use crate::skill::agent_frontmatter::ParsedAgent;
use crate::skill::rule_frontmatter::ParsedRule;

use super::render::{self, NameGrammar, RenderError, RenderedDoc};
use super::vendor::MergeClass::{Map, Scalar, Set};
use super::vendor::SettingsScopes::GlobalOnly;
use super::vendor::SettingsValueType as Ty;
use crate::oci::hook::{HookRegistration, HookSurface};

use super::vendor::{
    FieldType, HookSpliceShape, KindSupport, KnownField, SettingsField, SplicedHandler, Vendor, home_dir, provenance,
};
use super::vendor_claude::ClaudeVendor;

/// `droid.*` agent fields → custom-droid frontmatter
/// (<https://docs.factory.ai/cli/configuration/custom-droids>). Droid ignores
/// `reasoningEffort` when `model` is `inherit`.
pub const DROID_AGENT_FIELDS: &[KnownField] = &[KnownField {
    field: "reasoning-effort",
    native: "reasoningEffort",
    ty: FieldType::Enum(&["low", "medium", "high"]),
}];

/// Droid (Factory).
pub struct DroidVendor;

/// The focus modes the three sound-focus keys share.
const SOUND_FOCUS: Ty = Ty::Enum(&["always", "focused", "unfocused"]);

/// Droid's settings keys, from `research_upstream_droid_settings_20261105.md`.
const DROID_SETTINGS_FIELDS: &[SettingsField] = &[
    SettingsField::new(
        "/sessionDefaultSettings/autonomyLevel",
        Ty::Enum(&["off", "low", "medium", "high"]),
        Scalar,
        GlobalOnly,
    ),
    SettingsField::new(
        "/sessionDefaultSettings/interactionMode",
        Ty::Enum(&["auto", "spec", "agi"]),
        Scalar,
        GlobalOnly,
    ),
    SettingsField::new("/sessionDefaultSettings/model", Ty::String, Scalar, GlobalOnly),
    // Each model accepts its own subset of these levels.
    SettingsField::new(
        "/sessionDefaultSettings/reasoningEffort",
        Ty::Enum(&[
            "none", "dynamic", "off", "minimal", "low", "medium", "high", "xhigh", "max",
        ]),
        Scalar,
        GlobalOnly,
    ),
    SettingsField::new("/outputStyle", Ty::String, Scalar, GlobalOnly),
    SettingsField::new("/diffMode", Ty::Enum(&["github", "unified"]), Scalar, GlobalOnly),
    SettingsField::new("/soundFocusMode", SOUND_FOCUS, Scalar, GlobalOnly),
    SettingsField::new("/completionSoundFocusMode", SOUND_FOCUS, Scalar, GlobalOnly),
    SettingsField::new("/awaitingInputSoundFocusMode", SOUND_FOCUS, Scalar, GlobalOnly),
    SettingsField::new(
        "/toolResultDisplay",
        Ty::Enum(&["expanded", "compact"]),
        Scalar,
        GlobalOnly,
    ),
    SettingsField::new(
        "/logoAnimation",
        Ty::Enum(&["once", "always", "off"]),
        Scalar,
        GlobalOnly,
    ),
    SettingsField::new(
        "/subagentAutonomyLevel",
        Ty::Enum(&["inherit", "off", "low", "medium", "high"]),
        Scalar,
        GlobalOnly,
    ),
    SettingsField::new("/includeCoAuthoredByDroid", Ty::Bool, Scalar, GlobalOnly),
    SettingsField::new("/enableDroidShield", Ty::Bool, Scalar, GlobalOnly),
    SettingsField::new("/ideAutoConnect", Ty::Bool, Scalar, GlobalOnly),
    SettingsField::new("/showThinkingInMainView", Ty::Bool, Scalar, GlobalOnly),
    SettingsField::new("/streamAssistantResponses", Ty::Bool, Scalar, GlobalOnly),
    SettingsField::new("/vimMode", Ty::Bool, Scalar, GlobalOnly),
    SettingsField::new("/blockOnMcpLoad", Ty::Bool, Scalar, GlobalOnly),
    SettingsField::new("/showTokenUsageIndicator", Ty::Bool, Scalar, GlobalOnly),
    SettingsField::new("/overrideTerminalColors", Ty::Bool, Scalar, GlobalOnly),
    SettingsField::new("/nerdFont", Ty::Bool, Scalar, GlobalOnly),
    SettingsField::new("/disabledSkills", Ty::StringList, Set, GlobalOnly),
    SettingsField::new("/sandbox/enabled", Ty::Bool, Scalar, GlobalOnly),
    SettingsField::new(
        "/sandbox/mode",
        Ty::Enum(&["per-command", "whole-process"]),
        Scalar,
        GlobalOnly,
    ),
    SettingsField::new("/sandbox/filesystem/denyRead", Ty::StringList, Set, GlobalOnly),
    SettingsField::new("/sandbox/filesystem/denyWrite", Ty::StringList, Set, GlobalOnly),
    // These two union by Droid's general array rule; no per-key statement.
    SettingsField::new("/sandbox/filesystem/allowWrite", Ty::StringList, Set, GlobalOnly),
    SettingsField::new("/sandbox/network/allowedDomains", Ty::StringList, Set, GlobalOnly),
    // Claude's row: the pointer puts it on the marketplace credential check.
    SettingsField::new(
        "/extraKnownMarketplaces/<name>",
        Ty::Atomic { keys: &["source"] },
        Map,
        GlobalOnly,
    ),
];

/// Native hook events droid documents.
const KNOWN_NATIVE_EVENTS: &[&str] = &[
    "PreToolUse",
    "PostToolUse",
    "UserPromptSubmit",
    "Notification",
    "Stop",
    "SubagentStop",
    "PreCompact",
    "SessionStart",
    "SessionEnd",
];

impl Vendor for DroidVendor {
    fn hook_surface(&self) -> Option<HookSurface> {
        Some(HookSurface::SpliceConfig)
    }

    fn hook_config_path(&self, workspace: &Path, scope: ConfigScope) -> Option<PathBuf> {
        self.settings_config_path(workspace, scope)
    }

    fn hook_splice_shape(&self) -> Option<HookSpliceShape> {
        ClaudeVendor.hook_splice_shape()
    }

    fn kind_surface(&self, kind: ArtifactKind, scope: ConfigScope) -> bool {
        // The project settings file is a tracked repository file, so a project
        // registration would put something armable in a repository (I1, T3).
        !matches!((kind, scope), (ArtifactKind::Hook, ConfigScope::Project))
    }

    /// Droid reads Claude's element shape and takes `timeout` in seconds.
    fn hook_spliced_handler(&self, registration: &HookRegistration) -> Option<SplicedHandler> {
        ClaudeVendor.hook_spliced_handler(registration)
    }

    fn known_native_events(&self) -> &'static [&'static str] {
        KNOWN_NATIVE_EVENTS
    }

    fn name(&self) -> &'static str {
        // The CLIENT name. Its on-disk directory is `.factory` — see the
        // module doc; the mismatch is intentional.
        "droid"
    }

    fn root_dir(&self) -> &'static str {
        ".factory"
    }

    fn kind_support(&self, kind: ArtifactKind) -> KindSupport {
        match kind {
            ArtifactKind::Rule => KindSupport::Declined,
            // Only Claude and OpenCode host a mod.
            ArtifactKind::Mod => KindSupport::Declined,
            _ => KindSupport::Native,
        }
    }

    fn detect(&self, workspace: &Path, scope: ConfigScope) -> bool {
        match scope {
            // `.factory` is product-specific and raw-text confirmed. NEVER key
            // on `.agents/` (shared marker) or `.agent/` (Factory's own compat
            // dir, which other tools also write).
            ConfigScope::Project => workspace.join(".factory").exists(),
            ConfigScope::Global => droid_root(home_dir()).is_some_and(|p| p.exists()),
        }
    }

    fn skills_root(&self, workspace: &Path, scope: ConfigScope) -> PathBuf {
        scope_root(workspace, scope).join("skills")
    }

    fn rule_path(&self, workspace: &Path, scope: ConfigScope, name: &str) -> PathBuf {
        // Dead path: `kind_support` declines `Rule`. Defensive location.
        scope_root(workspace, scope).join("rules").join(format!("{name}.md"))
    }

    fn agent_path(&self, workspace: &Path, scope: ConfigScope, name: &str) -> PathBuf {
        scope_root(workspace, scope).join("droids").join(format!("{name}.md"))
    }

    fn agent_fields(&self) -> &'static [KnownField] {
        DROID_AGENT_FIELDS
    }

    fn mcp_entry_vendor_owned_keys(&self) -> &'static [&'static str] {
        // Droid's UI and `/mcp` toggles write these into a server entry,
        // grim's included ([mcp](https://docs.factory.ai/cli/configuration/mcp)).
        &["disabled", "disabledTools"]
    }

    fn agent_name_grammar(&self) -> Option<NameGrammar> {
        Some(NameGrammar::NoDot)
    }

    fn mcp_config_path(&self, workspace: &Path, scope: ConfigScope) -> Option<PathBuf> {
        Some(scope_root(workspace, scope).join("mcp.json"))
    }

    fn settings_fields(&self) -> &'static [SettingsField] {
        DROID_SETTINGS_FIELDS
    }

    fn settings_config_path(&self, _workspace: &Path, scope: ConfigScope) -> Option<PathBuf> {
        global_settings_path(scope, droid_root(home_dir()))
    }

    fn mcp_entry(
        &self,
        scope: ConfigScope,
        name: &str,
        descriptor: &crate::oci::mcp::McpDescriptor,
    ) -> Option<(String, serde_json::Value)> {
        use crate::oci::mcp::{McpTransport, OAuthField, env_ref_names};

        let s = &descriptor.server;
        // Droid resolves `${NAME}` in `env`, `headers` and `oauth.clientId`
        // only. A reference anywhere Droid does not expand it would launch or
        // dial a literal `${…}`, and grim never inlines the value instead.
        let has_ref = |v: &str| env_ref_names(v).next().is_some();
        if s.command.as_deref().is_some_and(has_ref)
            || s.args.iter().any(|a| has_ref(a))
            || s.url.as_deref().is_some_and(has_ref)
        {
            tracing::warn!(
                "mcp server '{name}' skipped for droid ({scope}): Droid expands ${{VAR}} only in env, headers \
                 and oauth.clientId, not in command, args or url"
            );
            return None;
        }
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
            McpTransport::Ws => {
                tracing::warn!("mcp server '{name}' skipped for droid ({scope}): mcp.json has no ws transport");
                return None;
            }
            McpTransport::Http | McpTransport::Sse => {
                let ty = if s.transport == McpTransport::Http {
                    "http"
                } else {
                    "sse"
                };
                entry.insert("type".into(), serde_json::json!(ty));
                entry.insert("url".into(), serde_json::json!(s.url));
                if !s.headers.is_empty() {
                    entry.insert("headers".into(), serde_json::json!(s.headers));
                }
            }
        }
        if let Some(oauth) = &s.oauth {
            // Lossless or skip: a dropped scope or metadata URL could widen
            // what the client is granted (`adr_mcp_oauth_projection.md`).
            let unmapped = oauth.unmapped(&[OAuthField::ClientId, OAuthField::AuthorizationServerIssuer]);
            if !unmapped.is_empty() {
                tracing::warn!(
                    "mcp server '{name}' skipped for droid ({scope}): oauth {} has no Droid mapping",
                    unmapped.join(", ")
                );
                return None;
            }
            let mut o = serde_json::Map::new();
            if let Some(client_id) = &oauth.client_id {
                o.insert("clientId".into(), serde_json::json!(client_id));
                // Droid documents clientId as requiring the issuer; write what grim has and warn.
                if oauth.authorization_server_issuer.is_none() {
                    tracing::warn!(
                        "mcp server '{name}' for droid ({scope}): oauth client_id without authorization_server_issuer; \
                         Droid requires the issuer with a client id, so the server may refuse the block"
                    );
                }
            }
            if let Some(issuer) = &oauth.authorization_server_issuer {
                o.insert("authorizationServerIssuer".into(), serde_json::json!(issuer));
            }
            if !o.is_empty() {
                entry.insert("oauth".into(), serde_json::Value::Object(o));
            }
        }
        // Refinement fields (`timeout`, `always_load`, `headers_helper`, `cwd`)
        // are dropped — the sibling drop convention. Droid's own `timeout`
        // bounds each tool call, not startup, so it is not grim's `timeout`.
        Some((format!("/mcpServers/{name}"), serde_json::Value::Object(entry)))
    }

    fn skill_index(&self, doc: &str, ctx: &RenderContext) -> Result<Option<RenderedDoc>, RenderError> {
        // Universal shape (registry empty; verbatim fast path for a plain skill).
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
        parsed: &ParsedAgent,
        pinned: &str,
        ctx: &RenderContext,
    ) -> Result<Option<RenderedDoc>, RenderError> {
        self.agent_index_named(parsed, parsed.frontmatter.name.as_str(), pinned, ctx)
    }

    fn agent_index_named(
        &self,
        parsed: &ParsedAgent,
        binding: &str,
        pinned: &str,
        ctx: &RenderContext,
    ) -> Result<Option<RenderedDoc>, RenderError> {
        // Always a transform: grim's `tools` comma string is not Droid's
        // shape (a category string or an array of tool ids). Emit order is
        // deterministic: name, description, model, tools, then the lifted
        // `droid.*` keys. The provenance line also keeps the body — Droid's
        // system prompt, which must not be empty — non-empty.
        let projection = render::project_agent_with(&parsed.frontmatter, self, ctx)?;
        let mut warnings = projection.warnings;

        // The installer gates the binding name (the file stem), but the
        // frontmatter carries the artifact's own name, which `add --name`
        // does not rebind. Droid requires `name` and rejects one outside its
        // grammar, so a rejected name is replaced by the binding name.
        let own = projection.cleaned.name.to_string();
        let name = if render::agent_name_fits(&own, NameGrammar::NoDot) {
            own
        } else {
            warnings.push(format!(
                "agent '{own}': Droid only accepts names matching {}; `name:` written as '{binding}', \
                 the installed file name",
                NameGrammar::NoDot.pattern()
            ));
            binding.to_string()
        };
        let mut natives: Vec<(&'static str, serde_yaml::Value)> = vec![
            ("name", serde_yaml::Value::String(name)),
            (
                "description",
                serde_yaml::Value::String(projection.cleaned.description.to_string()),
            ),
        ];
        if let Some(model) = &projection.cleaned.model {
            natives.push(("model", serde_yaml::Value::String(model.to_string())));
        }
        if let Some(tools) = &projection.cleaned.tools {
            if !projection.native.sets_path(&["tools"]) {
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
            &[],
            &mut warnings,
        )?;
        document.push_str(&provenance(pinned));
        document.push_str(&parsed.body);
        Ok(Some(RenderedDoc { document, warnings }))
    }
}

/// Droid's layout root for a scope: the project `.factory` dir, or the native
/// user-level `~/.factory` root (falling back to the workspace layout when
/// `$HOME` does not resolve).
fn scope_root(workspace: &Path, scope: ConfigScope) -> PathBuf {
    match scope {
        ConfigScope::Project => workspace.join(".factory"),
        ConfigScope::Global => droid_root(home_dir()).unwrap_or_else(|| workspace.join(".factory")),
    }
}

/// Droid's user-level root `~/.factory`. No env override was found on the
/// pages checked. The
/// [`PathAnchor`](super::path_anchor) `VendorRoot("droid")` anchor is rooted
/// here — note the tag is `droid-root` while the directory is `.factory`.
pub(crate) fn droid_root(home: Option<PathBuf>) -> Option<PathBuf> {
    home.map(|h| h.join(".factory"))
}

/// `settings.json` under the resolved `root`: `None` at project scope, where
/// `.factory/settings.json` is a repository file, and `None` with no root,
/// never the workspace stand-in [`scope_root`] falls back to.
fn global_settings_path(scope: ConfigScope, root: Option<PathBuf>) -> Option<PathBuf> {
    match scope {
        ConfigScope::Project => None,
        ConfigScope::Global => root.map(|root| root.join("settings.json")),
    }
}

#[cfg(test)]
mod tests {
    //! Specification tests for Droid — own-directory skills only.
    use super::*;

    use crate::install::client_target::ClientTarget;
    use crate::oci::mcp::McpDescriptor;

    fn parsed_agent(doc: &str) -> ParsedAgent {
        crate::skill::AgentFrontmatter::parse_doc(doc, Path::new("reviewer.md")).unwrap()
    }

    fn mcp(toml: &str) -> McpDescriptor {
        McpDescriptor::from_toml_str(&format!("description = \"d\"\n{toml}")).unwrap()
    }

    #[test]
    fn kind_support_declines_rules_only() {
        for kind in [ArtifactKind::Skill, ArtifactKind::Agent, ArtifactKind::Mcp] {
            assert_eq!(DroidVendor.kind_support(kind), KindSupport::Native, "{kind:?}");
        }
        assert_eq!(DroidVendor.kind_support(ArtifactKind::Rule), KindSupport::Declined);
    }

    #[test]
    fn agents_land_in_droids_not_agents_at_both_scopes() {
        let ws = Path::new("/w");
        assert_eq!(
            DroidVendor.agent_path(ws, ConfigScope::Project, "rev"),
            PathBuf::from("/w/.factory/droids/rev.md")
        );
        let global = DroidVendor.agent_path(ws, ConfigScope::Global, "rev");
        if let Some(root) = droid_root(home_dir()) {
            assert_eq!(global, root.join("droids/rev.md"));
        }
    }

    #[test]
    fn agent_index_projects_name_description_model_tools_and_effort() {
        let doc = "---\nname: reviewer\ndescription: Reviews diffs.\nmodel: inherit\ntools: Read, Grep,Execute\nmetadata:\n  droid.reasoning-effort: high\n---\nYou review.\n";
        let out = DroidVendor
            .agent_index(&parsed_agent(doc), "r@sha256:d", &RenderContext::default())
            .unwrap()
            .unwrap();
        assert!(
            out.document.starts_with(
                "---\nname: reviewer\ndescription: Reviews diffs.\nmodel: inherit\ntools:\n- Read\n- Grep\n- Execute\nreasoningEffort: high\n---\n"
            ),
            "{}",
            out.document
        );
        assert!(out.document.contains("<!-- generated by grim from r@sha256:d"));
        assert!(out.document.ends_with("You review.\n"));
        assert_eq!(
            out.warnings,
            vec!["agent 'reviewer' for droid: tool names are passed as written; droid may not limit them"]
        );
    }

    #[test]
    fn agent_index_renders_native_keys_and_does_not_warn_when_one_sets_tools() {
        let doc = "---\nname: reviewer\ndescription: Reviews diffs.\ntools: Read\nmetadata:\n  native.droid.tools: '[Read]'\n  native.droid.color: blue\n---\nYou review.\n";
        let ctx = RenderContext {
            native_active: true,
            ..RenderContext::default()
        };
        let out = DroidVendor
            .agent_index(&parsed_agent(doc), "r@sha256:d", &ctx)
            .unwrap()
            .unwrap();
        assert!(out.document.contains("color: blue"), "{}", out.document);
        assert!(out.warnings.is_empty(), "{:?}", out.warnings);

        // Positive control: with no native tools the warning stays.
        let doc = doc.replace("  native.droid.tools: '[Read]'\n", "");
        let out = DroidVendor
            .agent_index(&parsed_agent(&doc), "r@sha256:d", &ctx)
            .unwrap()
            .unwrap();
        assert_eq!(out.warnings.len(), 1, "{:?}", out.warnings);
    }

    #[test]
    fn agent_index_rejects_a_bad_reasoning_effort_and_warns_on_unknown_keys() {
        let bad = "---\nname: reviewer\ndescription: d\nmetadata:\n  droid.reasoning-effort: max\n---\nb\n";
        let err = DroidVendor
            .agent_index(&parsed_agent(bad), "p", &RenderContext::default())
            .unwrap_err();
        assert!(err.to_string().contains("droid.reasoning-effort"), "{err}");

        let typo = "---\nname: reviewer\ndescription: d\nmetadata:\n  droid.effort: high\n---\nb\n";
        let out = DroidVendor
            .agent_index(&parsed_agent(typo), "p", &RenderContext::default())
            .unwrap()
            .unwrap();
        assert!(
            out.warnings.iter().any(|w| w.contains("droid.effort")),
            "{:?}",
            out.warnings
        );
        assert!(!out.document.contains("effort"), "{}", out.document);
    }

    #[test]
    fn agent_index_named_rebinds_a_frontmatter_name_droid_rejects() {
        // A `code.rev` artifact bound as `coderev` installs to coderev.md,
        // but its frontmatter still says `code.rev`. Droid requires `name`
        // and rejects that one, so the binding name is written instead.
        let doc = "---\nname: code.rev\ndescription: d\n---\nbody\n";
        let out = DroidVendor
            .agent_index_named(&parsed_agent(doc), "coderev", "p", &RenderContext::default())
            .unwrap()
            .unwrap();
        assert!(
            out.document.starts_with("---\nname: coderev\ndescription: d\n"),
            "{}",
            out.document
        );
        assert!(!out.document.contains("code.rev"), "{}", out.document);
        assert_eq!(out.warnings.len(), 1, "{:?}", out.warnings);
        assert!(out.warnings[0].contains("[a-z0-9_-]+"), "{:?}", out.warnings);

        // A name Droid accepts is kept even when the binding differs.
        let doc = "---\nname: reviewer\ndescription: d\n---\nbody\n";
        let out = DroidVendor
            .agent_index_named(&parsed_agent(doc), "rev", "p", &RenderContext::default())
            .unwrap()
            .unwrap();
        assert!(out.document.starts_with("---\nname: reviewer\n"), "{}", out.document);
        assert!(out.warnings.is_empty(), "{:?}", out.warnings);
    }

    #[test]
    fn agent_index_is_deterministic() {
        let doc = "---\nname: reviewer\ndescription: d\ntools: a,b\n---\nbody\n";
        let a = DroidVendor
            .agent_index(&parsed_agent(doc), "p", &RenderContext::default())
            .unwrap()
            .unwrap();
        let b = DroidVendor
            .agent_index(&parsed_agent(doc), "p", &RenderContext::default())
            .unwrap()
            .unwrap();
        assert_eq!(a.document, b.document);
    }

    #[test]
    fn a_dotted_agent_name_is_not_hosted_by_droid() {
        use crate::install::installer::client_hosts;
        let ws = Path::new("/w");
        let scope = ConfigScope::Project;
        assert!(client_hosts(
            ClientTarget::Droid,
            ArtifactKind::Agent,
            "code-rev_1",
            &[],
            ws,
            scope
        ));
        assert!(!client_hosts(
            ClientTarget::Droid,
            ArtifactKind::Agent,
            "code.rev",
            &[],
            ws,
            scope
        ));
        // The grammar is Droid's agent rule only: skills and other clients keep dots.
        assert!(client_hosts(
            ClientTarget::Droid,
            ArtifactKind::Skill,
            "code.rev",
            &[],
            ws,
            scope
        ));
        assert!(client_hosts(
            ClientTarget::Claude,
            ArtifactKind::Agent,
            "code.rev",
            &[],
            ws,
            scope
        ));
    }

    #[test]
    fn mcp_config_is_dot_factory_mcp_json_at_both_scopes() {
        assert_eq!(
            DroidVendor.mcp_config_paths(Path::new("/w"), ConfigScope::Project),
            vec![PathBuf::from("/w/.factory/mcp.json")]
        );
        if let Some(root) = droid_root(home_dir()) {
            assert_eq!(
                DroidVendor.mcp_config_paths(Path::new("/w"), ConfigScope::Global),
                vec![root.join("mcp.json")]
            );
        }
    }

    #[test]
    fn mcp_entry_stdio_and_remote_shapes() {
        let d = mcp(
            "[server]\ntransport = \"stdio\"\ncommand = \"grim\"\nargs = [\"mcp\"]\ntimeout = 5000\n[server.env]\nTOKEN = \"${GH_TOKEN}\"",
        );
        let (pointer, value) = DroidVendor.mcp_entry(ConfigScope::Project, "grim", &d).unwrap();
        assert_eq!(pointer, "/mcpServers/grim");
        assert_eq!(
            value,
            serde_json::json!({"type": "stdio", "command": "grim", "args": ["mcp"], "env": {"TOKEN": "${GH_TOKEN}"}}),
            "env refs verbatim; startup timeout dropped"
        );
        for (transport, ty) in [("http", "http"), ("sse", "sse")] {
            let d = mcp(&format!(
                "[server]\ntransport = \"{transport}\"\nurl = \"https://x/mcp\"\n[server.headers]\nAuthorization = \"Bearer ${{TOKEN}}\""
            ));
            let (_, value) = DroidVendor.mcp_entry(ConfigScope::Global, "m", &d).unwrap();
            assert_eq!(
                value,
                serde_json::json!({"type": ty, "url": "https://x/mcp", "headers": {"Authorization": "Bearer ${TOKEN}"}})
            );
        }
        let ws = mcp("[server]\ntransport = \"ws\"\nurl = \"wss://x\"");
        assert!(DroidVendor.mcp_entry(ConfigScope::Project, "m", &ws).is_none());
    }

    #[test]
    fn mcp_entry_skips_env_refs_droid_does_not_expand() {
        for toml in [
            "[server]\ntransport = \"stdio\"\ncommand = \"${BIN}\"",
            "[server]\ntransport = \"stdio\"\ncommand = \"srv\"\nargs = [\"--token\", \"${TOKEN}\"]",
            "[server]\ntransport = \"http\"\nurl = \"https://${HOST}/mcp\"",
        ] {
            assert!(
                DroidVendor.mcp_entry(ConfigScope::Project, "m", &mcp(toml)).is_none(),
                "{toml}"
            );
        }
    }

    #[test]
    fn mcp_entry_oauth_is_lossless_or_skipped() {
        let written =
            mcp("[server]\ntransport = \"http\"\nurl = \"https://x\"\n[server.oauth]\nclient_id = \"${CLIENT_ID}\"");
        let (_, value) = DroidVendor.mcp_entry(ConfigScope::Project, "m", &written).unwrap();
        assert_eq!(value["oauth"], serde_json::json!({"clientId": "${CLIENT_ID}"}));

        let empty = mcp("[server]\ntransport = \"http\"\nurl = \"https://x\"\n[server.oauth]");
        let (_, value) = DroidVendor.mcp_entry(ConfigScope::Project, "m", &empty).unwrap();
        assert!(value.get("oauth").is_none(), "an empty block projects nothing: {value}");

        for extra in [
            "scopes = [\"read\"]",
            "callback_port = 43110",
            "auth_server_metadata_url = \"https://a/.well-known/x\"",
        ] {
            let d = mcp(&format!(
                "[server]\ntransport = \"http\"\nurl = \"https://x\"\n[server.oauth]\nclient_id = \"c\"\n{extra}"
            ));
            assert!(
                DroidVendor.mcp_entry(ConfigScope::Project, "m", &d).is_none(),
                "{extra}"
            );
        }
    }

    #[test]
    fn mcp_entry_oauth_issuer_is_written_and_client_id_only_is_unchanged() {
        let both = mcp(
            "[server]\ntransport = \"http\"\nurl = \"https://x\"\n[server.oauth]\nclient_id = \"c\"\nauthorization_server_issuer = \"https://auth.example\"",
        );
        let (_, value) = DroidVendor.mcp_entry(ConfigScope::Project, "m", &both).unwrap();
        assert_eq!(
            value["oauth"],
            serde_json::json!({"clientId": "c", "authorizationServerIssuer": "https://auth.example"})
        );
        // A client id alone renders exactly as before the issuer existed.
        let only = mcp("[server]\ntransport = \"http\"\nurl = \"https://x\"\n[server.oauth]\nclient_id = \"c\"");
        let (_, value) = DroidVendor.mcp_entry(ConfigScope::Project, "m", &only).unwrap();
        assert_eq!(
            serde_json::to_string(&value).unwrap(),
            r#"{"oauth":{"clientId":"c"},"type":"http","url":"https://x"}"#
        );
    }

    #[test]
    fn docs_reference_matches_droid_registry() {
        // `vendor-metadata.md` documents exactly the `droid.*` keys the
        // registry knows (mirrors vendor_gemini.rs).
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/docs/src/content/docs/vendor-metadata.md");
        let doc = std::fs::read_to_string(path).expect("vendor-metadata.md exists");
        let documented: std::collections::BTreeSet<&str> = doc
            .split('`')
            .skip(1)
            .step_by(2)
            .filter_map(|t| t.strip_prefix("droid."))
            .filter(|f| !f.is_empty() && f.chars().all(|c| c.is_ascii_lowercase() || c == '-'))
            .collect();
        let registry: std::collections::BTreeSet<&str> = DROID_AGENT_FIELDS.iter().map(|f| f.field).collect();
        assert_eq!(
            documented, registry,
            "vendor-metadata.md must document exactly the droid.* registry"
        );
    }

    #[test]
    fn client_name_and_directory_deliberately_differ() {
        // Both are frozen contracts pointing in different directions: `droid`
        // is what `--client` accepts and what `state.json` records; `.factory`
        // is what the tool reads. A future "consistency" fix to either one is
        // a breaking change.
        assert_eq!(DroidVendor.name(), "droid");
        assert_eq!(DroidVendor.root_dir(), ".factory");
    }

    #[test]
    fn skills_root_is_dot_factory_not_the_pool_nor_the_singular_compat_dir() {
        let ws = Path::new("/w");
        assert_eq!(
            DroidVendor.skills_root(ws, ConfigScope::Project),
            ws.join(".factory/skills")
        );
        // `.agent` (singular) is Factory's own compat dir and is NOT the
        // cross-vendor `.agents` pool; grim writes neither by default.
        for foreign in [".agents", ".agent"] {
            assert!(
                !DroidVendor
                    .skills_root(ws, ConfigScope::Project)
                    .starts_with(ws.join(foreign)),
                "must not render into {foreign}"
            );
        }
        // Droid reads `.agents/skills` at both scopes (CLI v0.228.0), so its
        // skills can join the pool; that choice is made per install, not here.
        assert!(DroidVendor.pool_capable(), "eligible to join the shared pool");
        assert!(
            DroidVendor.skill_fields().is_empty(),
            "a pool member must render the universal bytes"
        );
    }

    #[test]
    fn droid_root_is_home_dot_factory() {
        assert_eq!(
            droid_root(Some(PathBuf::from("/home/u"))),
            Some(PathBuf::from("/home/u/.factory"))
        );
        assert_eq!(droid_root(None), None);
    }

    #[test]
    fn detect_project_follows_dot_factory_only() {
        let tmp = tempfile::tempdir().unwrap();
        let w = tmp.path();
        assert!(!DroidVendor.detect(w, ConfigScope::Project));
        std::fs::create_dir_all(w.join(".agents/skills")).unwrap();
        std::fs::create_dir_all(w.join(".agent")).unwrap();
        assert!(
            !DroidVendor.detect(w, ConfigScope::Project),
            "neither the shared pool nor the singular compat dir may detect Droid"
        );
        std::fs::create_dir_all(w.join(".factory")).unwrap();
        assert!(DroidVendor.detect(w, ConfigScope::Project));
    }

    // ── settings: global only, `~/.factory/settings.json` ──

    #[test]
    fn settings_rows_match_the_key_list() {
        let rows: Vec<_> = DroidVendor
            .settings_fields()
            .iter()
            .map(|field| (field.pointer, field.ty, field.merge, field.scopes))
            .collect();
        let level = Ty::Enum(&["off", "low", "medium", "high"]);
        let effort = Ty::Enum(&[
            "none", "dynamic", "off", "minimal", "low", "medium", "high", "xhigh", "max",
        ]);
        let focus = Ty::Enum(&["always", "focused", "unfocused"]);
        let atomic = Ty::Atomic { keys: &["source"] };
        assert_eq!(
            rows,
            vec![
                ("/sessionDefaultSettings/autonomyLevel", level, Scalar, GlobalOnly),
                (
                    "/sessionDefaultSettings/interactionMode",
                    Ty::Enum(&["auto", "spec", "agi"]),
                    Scalar,
                    GlobalOnly
                ),
                ("/sessionDefaultSettings/model", Ty::String, Scalar, GlobalOnly),
                ("/sessionDefaultSettings/reasoningEffort", effort, Scalar, GlobalOnly),
                ("/outputStyle", Ty::String, Scalar, GlobalOnly),
                ("/diffMode", Ty::Enum(&["github", "unified"]), Scalar, GlobalOnly),
                ("/soundFocusMode", focus, Scalar, GlobalOnly),
                ("/completionSoundFocusMode", focus, Scalar, GlobalOnly),
                ("/awaitingInputSoundFocusMode", focus, Scalar, GlobalOnly),
                (
                    "/toolResultDisplay",
                    Ty::Enum(&["expanded", "compact"]),
                    Scalar,
                    GlobalOnly
                ),
                (
                    "/logoAnimation",
                    Ty::Enum(&["once", "always", "off"]),
                    Scalar,
                    GlobalOnly
                ),
                (
                    "/subagentAutonomyLevel",
                    Ty::Enum(&["inherit", "off", "low", "medium", "high"]),
                    Scalar,
                    GlobalOnly
                ),
                ("/includeCoAuthoredByDroid", Ty::Bool, Scalar, GlobalOnly),
                ("/enableDroidShield", Ty::Bool, Scalar, GlobalOnly),
                ("/ideAutoConnect", Ty::Bool, Scalar, GlobalOnly),
                ("/showThinkingInMainView", Ty::Bool, Scalar, GlobalOnly),
                ("/streamAssistantResponses", Ty::Bool, Scalar, GlobalOnly),
                ("/vimMode", Ty::Bool, Scalar, GlobalOnly),
                ("/blockOnMcpLoad", Ty::Bool, Scalar, GlobalOnly),
                ("/showTokenUsageIndicator", Ty::Bool, Scalar, GlobalOnly),
                ("/overrideTerminalColors", Ty::Bool, Scalar, GlobalOnly),
                ("/nerdFont", Ty::Bool, Scalar, GlobalOnly),
                ("/disabledSkills", Ty::StringList, Set, GlobalOnly),
                ("/sandbox/enabled", Ty::Bool, Scalar, GlobalOnly),
                (
                    "/sandbox/mode",
                    Ty::Enum(&["per-command", "whole-process"]),
                    Scalar,
                    GlobalOnly
                ),
                ("/sandbox/filesystem/denyRead", Ty::StringList, Set, GlobalOnly),
                ("/sandbox/filesystem/denyWrite", Ty::StringList, Set, GlobalOnly),
                ("/sandbox/filesystem/allowWrite", Ty::StringList, Set, GlobalOnly),
                ("/sandbox/network/allowedDomains", Ty::StringList, Set, GlobalOnly),
                ("/extraKnownMarketplaces/<name>", atomic, Map, GlobalOnly),
            ]
        );
    }

    #[test]
    fn settings_rows_narrow_nothing_and_require_nothing() {
        for field in DroidVendor.settings_fields() {
            assert_eq!(field.map_keys, None, "{}", field.pointer);
            assert_eq!(field.project_values, None, "{}", field.pointer);
            assert!(!field.required_by_client, "{}", field.pointer);
        }
    }

    /// One value per value type is taken, and a wrong one is refused.
    #[test]
    fn settings_document_checks_each_value_type() {
        use crate::oci::settings::SettingsDocument;

        let good = concat!(
            "description = \"d\"\n[droid]\n",
            "diffMode = \"unified\"\noutputStyle = \"s\"\nvimMode = true\n",
            "disabledSkills = [\"a\"]\n",
            "[droid.sessionDefaultSettings]\nreasoningEffort = \"xhigh\"\n",
            "[droid.extraKnownMarketplaces.m]\nsource = \"https://example.com/m.git\"\n",
        );
        let (document, _) = SettingsDocument::from_toml_str_with_requires(good).unwrap();
        assert_eq!(
            document.vendors["droid"]["extraKnownMarketplaces"]["m"],
            serde_json::json!({"source": "https://example.com/m.git"})
        );
        for bad in [
            "diffMode = \"split\"",
            "outputStyle = 1",
            "vimMode = \"yes\"",
            "disabledSkills = \"a\"",
            "sessionDefaultSettings = { autonomyLevel = \"auto\" }",
            "extraKnownMarketplaces = { m = { source = \"x\", ref = \"main\" } }",
            "hooks = {}",
        ] {
            let text = format!("description = \"d\"\n[droid]\n{bad}\n");
            assert!(SettingsDocument::from_toml_str_with_requires(&text).is_err(), "{bad}");
        }
    }

    /// The marketplace row shares Claude's pointer, so a URL carrying a
    /// credential is refused for Droid as it is for Claude.
    #[test]
    fn settings_marketplace_url_with_userinfo_is_refused() {
        use crate::oci::settings::{SettingsDocument, SettingsError};

        let text = concat!(
            "description = \"d\"\n",
            "[droid.extraKnownMarketplaces.m]\nsource = \"https://u:p@example.com/m.git\"\n",
        );
        assert_eq!(
            SettingsDocument::from_toml_str_with_requires(text).unwrap_err(),
            SettingsError::CredentialInUrl {
                pointer: "/droid/extraKnownMarketplaces/m/source".to_string()
            }
        );
    }

    #[test]
    fn settings_path_has_no_answer_at_project_scope() {
        let root = Some(PathBuf::from("/home/u/.factory"));
        assert_eq!(global_settings_path(ConfigScope::Project, root), None);
        assert_eq!(
            DroidVendor.settings_config_path(Path::new("/w"), ConfigScope::Project),
            None
        );
    }

    /// No home resolves no file, never the workspace stand-in MCP falls back to.
    #[test]
    fn settings_path_at_global_scope_is_the_factory_settings_file() {
        assert_eq!(
            global_settings_path(ConfigScope::Global, droid_root(Some(PathBuf::from("/home/u")))),
            Some(PathBuf::from("/home/u/.factory/settings.json"))
        );
        assert_eq!(global_settings_path(ConfigScope::Global, droid_root(None)), None);
    }

    #[test]
    fn settings_format_is_json() {
        assert_eq!(
            DroidVendor.settings_config_format(),
            crate::install::vendor::McpConfigFormat::Json
        );
    }
}

#[cfg(test)]
mod hook_tests {
    use super::*;
    use crate::install::hook_command::HostOs;
    use crate::oci::hook::{CanonicalEvent, HookCommand, HookEntry, HookTier};
    use grimoire_hook_core::table::DispatchEvent;

    const ROOT: &str = "0123456789abcdef0123456789abcdef";

    fn register(tier: HookTier) -> Result<crate::oci::hook::HookRegistration, super::super::vendor::HookDecline> {
        let entry = HookEntry {
            id: "h".to_owned(),
            event: Some(CanonicalEvent::PreToolUse),
            tier,
            matcher: Some("Bash".to_owned()),
            handler: Some(crate::oci::hook::HookHandler::Command("./g.sh".to_owned())),
            timeout: Some(5),
            payload: None,
            policy: None,
            vendor: std::collections::BTreeMap::new(),
        };
        let root = crate::install::hook_dispatch::RootToken::for_test(ROOT);
        DroidVendor.hook_registration(
            &entry,
            DispatchEvent::Canonical(CanonicalEvent::PreToolUse),
            Path::new("/h/grim-hook"),
            &root,
            HostOs::Unix,
            ConfigScope::Global,
        )
    }

    #[test]
    fn the_element_is_claude_shaped_with_a_seconds_timeout() {
        let got = register(HookTier::Mutator).unwrap();
        assert_eq!(
            got.command,
            HookCommand::Shell(format!("/h/grim-hook droid PreToolUse {ROOT}"))
        );
        let handler = DroidVendor.hook_spliced_handler(&got).unwrap();
        assert_eq!(handler.member, "PreToolUse");
        assert_eq!(handler.group_value, "Bash");
        assert_eq!(
            handler.element,
            serde_json::json!({
                "type": "command",
                "command": format!("/h/grim-hook droid PreToolUse {ROOT}"),
                "timeout": 5,
                "com.grimoire.managed": "hook-dispatcher",
            })
        );
    }

    #[test]
    fn hooks_are_global_only_in_factory_settings() {
        let w = Path::new("/w");
        assert!(!DroidVendor.kind_surface(ArtifactKind::Hook, ConfigScope::Project));
        assert!(DroidVendor.kind_surface(ArtifactKind::Hook, ConfigScope::Global));
        assert_eq!(DroidVendor.hook_config_path(w, ConfigScope::Project), None);
        let global = DroidVendor.hook_config_path(w, ConfigScope::Global);
        assert_eq!(global, DroidVendor.settings_config_path(w, ConfigScope::Global));
        assert!(global.is_some_and(|p| p.ends_with(".factory/settings.json")));
    }
}
