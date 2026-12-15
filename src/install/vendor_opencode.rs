// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The Grimoire Authors

//! OpenCode's vendor strategy: universal skills, config-wired rules.
//!
//! OpenCode reads only the universal agentskills `SKILL.md` fields
//! (opencode.ai/docs/skills) — its registries are empty, so a skill
//! renders to the clean universal shape (identical to Copilot's). It has
//! no per-file rule scoping: the rule index is rewritten to provenance +
//! body, and loading is wired through the managed `instructions` entry in
//! `opencode.json` (see [`super::opencode_config`]).
//!
//! Skill, agent, rule and MCP surfaces verified 2026-09-27 against
//! OpenCode 1.18.32 (docs and source at tag `v1.18.32`); live-verified the
//! same day with `opencode agent list`, `opencode debug skill`,
//! `opencode debug config` and `opencode mcp list` in a sandbox. grim writes
//! the V1 shapes (npm `latest` 1.19.5); V2 (GitHub v2.x) still reads them and
//! reads `OPENCODE_CONFIG`, re-checked 2026-11-16.

use crate::install::native::{FormatGeneration, RenderContext};
use std::io;
use std::path::{Path, PathBuf};

use crate::config::scope::ConfigScope;
use crate::oci::ArtifactKind;
use crate::skill::agent_frontmatter::ParsedAgent;
use crate::skill::rule_frontmatter::ParsedRule;

use super::client_target::ClientTarget;
use super::install_state::{ClientOutput, InstallState};
use super::opencode_config;
use super::render::{self, RenderError, RenderedDoc};
use super::vendor::MergeClass::{Map, Scalar};
use super::vendor::SettingsScopes::GlobalOnly;
use super::vendor::SettingsValueType as Ty;
use super::vendor::{
    FieldType, KindSupport, KnownField, SettingsField, SyncAdds, Vendor, env_dir, provenance, xdg_config_dir,
};

/// OpenCode.
pub struct OpenCodeVendor;

/// The permission keys OpenCode V1 accepts, in the order a derived block emits them.
///
/// The upstream set is open (a rest record admits any other key), so this
/// list is grim-owned, not an upstream enum. Kilo's key set contains it.
pub(crate) const OPENCODE_V1_PERMISSION_KEYS: &[&str] = &[
    "read",
    "edit",
    "glob",
    "grep",
    "list",
    "bash",
    "task",
    "todowrite",
    "skill",
    "lsp",
    "question",
    "webfetch",
    "websearch",
    "external_directory",
    "doom_loop",
];

/// The format generation an unset `options.vendors.opencode.format` resolves
/// to; moving it is how the default generation moves.
pub(crate) const OPENCODE_DEFAULT_FORMAT: FormatGeneration = FormatGeneration::V2;

/// The agent fields only OpenCode's V1 format reads; a native key under one
/// of them keeps the agent in V1.
pub(crate) const OPENCODE_V1_ONLY_FIELDS: &[&str] = &[
    "permission",
    "tools",
    "temperature",
    "top_p",
    "prompt",
    "disable",
    "maxSteps",
    "options",
];

/// The agent fields whose presence makes OpenCode 2.x read a file as V2.
pub(crate) const OPENCODE_V2_ONLY_FIELDS: &[&str] = &["permissions", "request", "system", "disabled"];

/// Whether an agent document's frontmatter carries a V2 `permissions` list.
pub(crate) fn writes_v2_permissions(document: &str) -> bool {
    document
        .strip_prefix("---\n")
        .and_then(|rest| rest.split_once("\n---\n"))
        .is_some_and(|(front, _)| front.lines().any(|l| l.starts_with("permissions:")))
}

/// The V2 permission action of a V1 permission key.
fn v2_action(key: &str) -> &str {
    match key {
        "bash" => "shell",
        "task" => "subagent",
        other => other,
    }
}

/// The ordered V2 `permissions` rule list of a derived V1 `permission` block.
///
/// `list`, `lsp` and `doom_loop` are not V2 actions, so they are left out.
fn v2_rules(block: &serde_yaml::Mapping) -> serde_yaml::Value {
    use serde_yaml::Value;
    let rule = |action: &str, resource: &str, effect: &Value| {
        let mut m = serde_yaml::Mapping::new();
        m.insert(Value::String("action".into()), Value::String(action.into()));
        m.insert(Value::String("resource".into()), Value::String(resource.into()));
        m.insert(Value::String("effect".into()), effect.clone());
        Value::Mapping(m)
    };
    let mut rules = Vec::new();
    for (key, value) in block {
        let Some(key) = key.as_str() else { continue };
        if matches!(key, "list" | "lsp" | "doom_loop") {
            continue;
        }
        match value {
            Value::Mapping(patterns) => {
                for (pattern, effect) in patterns {
                    if let Some(pattern) = pattern.as_str() {
                        rules.push(rule(v2_action(key), pattern, effect));
                    }
                }
            }
            effect => rules.push(rule(v2_action(key), "*", effect)),
        }
    }
    Value::Sequence(rules)
}

/// The warning for a tool entry whose grant would be wider than written.
fn not_translated_warning(
    agent_esc: &dyn std::fmt::Display,
    entry: &str,
    key: &str,
    client_name: &str,
    generation: FormatGeneration,
) -> String {
    let entry = entry.escape_debug();
    match generation {
        FormatGeneration::V1 => format!(
            "agent '{agent_esc}': tool entry '{entry}' is not translated; '{key}' stays denied for {client_name}, set 'native.{client_name}.permission.{key}' to allow it"
        ),
        FormatGeneration::V2 => format!(
            "agent '{agent_esc}': tool entry '{entry}' is not translated; '{}' stays denied for {client_name}, set 'native.{client_name}.permissions' to write the rule list yourself",
            v2_action(key)
        ),
    }
}

/// The warning for an MCP tool entry whose key is one the derivation decides itself.
///
/// Such a key is `ask`, or absent for the client, so "stays denied" would be false.
fn guard_collision_warning(
    agent_esc: &dyn std::fmt::Display,
    entry: &str,
    key: &str,
    client_name: &str,
    generation: FormatGeneration,
) -> String {
    let entry = entry.escape_debug();
    match generation {
        FormatGeneration::V1 => format!(
            "agent '{agent_esc}': tool entry '{entry}' is not translated; '{key}' is a permission guard and is not widened for {client_name}, set 'native.{client_name}.permission.{key}' to allow it"
        ),
        FormatGeneration::V2 => format!(
            "agent '{agent_esc}': tool entry '{entry}' is not translated; '{}' is a permission guard and is not widened for {client_name}, set 'native.{client_name}.permissions' to write the rule list yourself",
            v2_action(key)
        ),
    }
}

/// The Claude tool names that share one permission key, with the key.
const SHARED_KEY_FAMILIES: &[(&str, &[&str])] = &[
    ("edit", &["Edit", "Write", "NotebookEdit", "MultiEdit"]),
    ("bash", &["Bash", "PowerShell"]),
];

/// The OpenCode permission key of a Claude tool name, `None` when it has none.
fn permission_key(name: &str) -> Option<&'static str> {
    Some(match name {
        "Read" => "read",
        "Edit" | "Write" | "NotebookEdit" | "MultiEdit" => "edit",
        "Glob" => "glob",
        "Grep" => "grep",
        "LS" => "list",
        "Bash" | "PowerShell" => "bash",
        "WebFetch" => "webfetch",
        "WebSearch" => "websearch",
        "Agent" | "Task" => "task",
        "TodoWrite" => "todowrite",
        "Skill" => "skill",
        "AskUserQuestion" => "question",
        "LSP" => "lsp",
        _ => return None,
    })
}

/// Split a `tools` list on commas outside parentheses, trimmed, blanks dropped.
fn split_tools(tools: &str) -> Vec<&str> {
    let mut pieces = Vec::new();
    let (mut depth, mut start) = (0usize, 0usize);
    for (i, c) in tools.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                pieces.push(&tools[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    pieces.push(&tools[start..]);
    pieces.into_iter().map(str::trim).filter(|p| !p.is_empty()).collect()
}

/// The permission key of an `mcp__<server>__<tool>` entry: characters outside
/// `[A-Za-z0-9_-]` become `_`, a whole server (`mcp__<s>`, `mcp__<s>__*`) is `<s>_*`.
fn mcp_key(name: &str) -> Option<String> {
    let rest = name.strip_prefix("mcp__")?;
    let sanitize = |part: &str| -> String {
        part.chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                    c
                } else {
                    '_'
                }
            })
            .collect()
    };
    let (server, tool) = rest.split_once("__").unwrap_or((rest, "*"));
    let tool = if tool == "*" { "*".to_string() } else { sanitize(tool) };
    Some(format!("{}_{tool}", sanitize(server)))
}

/// The `permission` block derived from an agent's common `tools` field for
/// `client` (OpenCode or Kilo), plus its `W14` to `W16` warnings; `None` when
/// `tools` holds no entry.
///
/// The catch-all deny comes first because the last matching rule wins. Kilo's
/// block omits `external_directory`: Kilo drops the catch-all when it checks
/// that key, so a derived `ask` would only narrow its own allow-list.
pub(crate) fn derive_permission(
    agent: &str,
    tools: &str,
    client: ClientTarget,
    generation: FormatGeneration,
) -> (Option<serde_yaml::Value>, Vec<String>) {
    use serde_yaml::Value;

    let entries = split_tools(tools);
    if entries.is_empty() {
        return (None, Vec::new());
    }
    let client_name = client.as_str();
    let agent_esc = agent.escape_debug();
    let mut warnings = Vec::new();
    let mut allowed: Vec<&'static str> = Vec::new();
    let mut mcp: Vec<String> = Vec::new();
    let named = |n: &str| entries.contains(&n);

    for entry in &entries {
        let (base, specified) = match entry.split_once('(') {
            Some((base, _)) => (base.trim(), true),
            None => (*entry, false),
        };
        if let Some(key) = mcp_key(base) {
            // A parameterized entry narrows the grant; the whole tool or server
            // would be wider than written, so it stays denied.
            if specified {
                warnings.push(not_translated_warning(&agent_esc, entry, &key, client_name, generation));
                continue;
            }
            // An MCP key equal to a key the derivation decides itself would overwrite that decision.
            if key == "*" || OPENCODE_V1_PERMISSION_KEYS.contains(&key.as_str()) {
                warnings.push(guard_collision_warning(
                    &agent_esc,
                    entry,
                    &key,
                    client_name,
                    generation,
                ));
                continue;
            }
            if !mcp.contains(&key) {
                mcp.push(key);
            }
            continue;
        }
        if generation == FormatGeneration::V2 && base == "LSP" {
            warnings.push(format!(
                "agent '{agent_esc}': tool 'LSP' has no {client_name} V2 action; left out"
            ));
            continue;
        }
        if generation == FormatGeneration::V2 && base == "LS" && !named("Read") {
            warnings.push(format!(
                "agent '{agent_esc}': tool 'LS' is not translated; OpenCode V2 lists directories under 'read'"
            ));
        }
        let Some(key) = permission_key(base) else {
            warnings.push(format!(
                "agent '{agent_esc}': tool '{}' has no {client_name} permission key; left out",
                base.escape_debug()
            ));
            continue;
        };
        if specified && key != "task" {
            warnings.push(not_translated_warning(&agent_esc, entry, key, client_name, generation));
            continue;
        }
        if let Some((_, family)) = SHARED_KEY_FAMILIES.iter().find(|(k, _)| *k == key) {
            let widens = if key == "edit" { base != "Edit" } else { true };
            let others: Vec<&str> = family.iter().copied().filter(|n| *n != base && !named(n)).collect();
            if widens && !others.is_empty() {
                let shown = if generation == FormatGeneration::V2 {
                    v2_action(key)
                } else {
                    key
                };
                warnings.push(format!(
                    "agent '{agent_esc}': tool '{}' becomes {client_name} '{shown}', which also allows {}",
                    base.escape_debug(),
                    others.join(", ")
                ));
            }
        }
        if !allowed.contains(&key) {
            allowed.push(key);
        }
    }
    mcp.sort();

    let has = |k: &str| allowed.contains(&k);
    let mut block = serde_yaml::Mapping::new();
    let mut put = |key: &str, value: Value| {
        block.insert(Value::String(key.to_string()), value);
    };
    let allow = || Value::String("allow".to_string());
    let ask = || Value::String("ask".to_string());
    put("*", Value::String("deny".to_string()));
    let file_access = has("read") || has("grep") || has("glob");
    for key in OPENCODE_V1_PERMISSION_KEYS {
        match *key {
            "read" if has("read") => {
                let mut guard = serde_yaml::Mapping::new();
                for (pattern, action) in [
                    ("*", "allow"),
                    ("*.env", "ask"),
                    ("*.env.*", "ask"),
                    ("*.env.example", "allow"),
                ] {
                    guard.insert(Value::String(pattern.to_string()), Value::String(action.to_string()));
                }
                put("read", Value::Mapping(guard));
            }
            "list" if has("list") || file_access => put("list", allow()),
            "todowrite" | "question" => put(key, allow()),
            "external_directory" if client == ClientTarget::OpenCode => put(key, ask()),
            "doom_loop" => put(key, ask()),
            _ if has(key) && *key != "read" && *key != "list" => put(key, allow()),
            _ => {}
        }
    }
    for key in mcp {
        put(&key, allow());
    }
    (Some(Value::Mapping(block)), warnings)
}

/// The derived permission field of an agent's frontmatter, appended after the
/// typed keys: `permission` in V1, the `permissions` rule list in V2. `None`
/// when nothing derives (no `tools`, the client's opt-out, or a native key set
/// at exactly that field).
pub(crate) fn derived_permission_field(
    agent: &str,
    tools: Option<&str>,
    client: ClientTarget,
    generation: FormatGeneration,
    ctx: &RenderContext,
    native: &render::NativeLane,
    warnings: &mut Vec<String>,
) -> Option<(&'static str, serde_yaml::Value)> {
    let field = match generation {
        FormatGeneration::V1 => "permission",
        FormatGeneration::V2 => "permissions",
    };
    if ctx.options.derive_permission == Some(false) || native.sets_path(&[field]) {
        return None;
    }
    let (block, mut derived_warnings) = derive_permission(agent, tools?, client, generation);
    warnings.append(&mut derived_warnings);
    let value = match (generation, block?) {
        (FormatGeneration::V2, serde_yaml::Value::Mapping(m)) => v2_rules(&m),
        (_, other) => other,
    };
    Some((field, value))
}

/// `opencode.*` agent fields → native OpenCode agent frontmatter
/// (opencode.ai/docs/agents). `model` shadows the projected canonical
/// common field — the per-vendor override escape hatch (OpenCode expects
/// `provider/model-id`, which the canonical value may not be).
/// Object-valued fields (`permission`, the deprecated `tools` map) are
/// deliberately absent: they cannot be expressed as a single string
/// metadata value.
pub const OPENCODE_AGENT_FIELDS: &[KnownField] = &[
    KnownField {
        field: "model",
        native: "model",
        ty: FieldType::String,
    },
    KnownField {
        field: "mode",
        native: "mode",
        ty: FieldType::Enum(&["primary", "subagent", "all"]),
    },
    KnownField {
        field: "temperature",
        native: "temperature",
        ty: FieldType::Float,
    },
    KnownField {
        field: "top-p",
        native: "top_p",
        ty: FieldType::Float,
    },
    KnownField {
        field: "steps",
        native: "steps",
        ty: FieldType::Integer,
    },
    KnownField {
        field: "prompt",
        native: "prompt",
        ty: FieldType::String,
    },
    KnownField {
        field: "disable",
        native: "disable",
        ty: FieldType::Bool,
    },
    KnownField {
        field: "hidden",
        native: "hidden",
        ty: FieldType::Bool,
    },
    KnownField {
        field: "color",
        native: "color",
        ty: FieldType::String,
    },
];

/// The common agent fields a lifted `opencode.*` key may silently override.
const OPENCODE_AGENT_OVERRIDES: &[&str] = &["model"];

/// [`Vendor::reads_pool`] for OpenCode, with the disable flag injected.
fn reads_pool_from(external_skills_disabled: bool) -> bool {
    !external_skills_disabled
}

/// What OpenCode accepts as a permission's action.
const OPENCODE_PERMISSION_ACTIONS: &[&str] = &["allow", "ask", "deny"];

/// OpenCode's settings keys, from the list in `adr_settings_artifact_kind.md`.
const OPENCODE_SETTINGS_FIELDS: &[SettingsField] = &[
    SettingsField::new("/model", Ty::String, Scalar, GlobalOnly),
    SettingsField::new("/small_model", Ty::String, Scalar, GlobalOnly),
    SettingsField::new("/default_agent", Ty::String, Scalar, GlobalOnly),
    SettingsField::new(
        "/autoupdate",
        Ty::OneOf(&[Ty::Bool, Ty::Enum(&["notify"])]),
        Scalar,
        GlobalOnly,
    ),
    SettingsField::new("/snapshot", Ty::Bool, Scalar, GlobalOnly),
    SettingsField::new("/compaction/auto", Ty::Bool, Scalar, GlobalOnly),
    SettingsField::new("/compaction/prune", Ty::Bool, Scalar, GlobalOnly),
    SettingsField::new("/permission", Ty::Enum(OPENCODE_PERMISSION_ACTIONS), Scalar, GlobalOnly),
    SettingsField {
        map_keys: Some(&[
            "read",
            "edit",
            "glob",
            "grep",
            "bash",
            "task",
            "todowrite",
            "skill",
            "lsp",
            "question",
            "webfetch",
            "websearch",
            "external_directory",
            "doom_loop",
        ]),
        // A pattern object's keys are the author's globs, and its order is
        // meaning: the last matching rule wins, so it is compared whole.
        ..SettingsField::new(
            "/permission/<tool>",
            Ty::OneOf(&[
                Ty::Enum(OPENCODE_PERMISSION_ACTIONS),
                Ty::EnumMap(OPENCODE_PERMISSION_ACTIONS),
            ]),
            Map,
            GlobalOnly,
        )
    },
    // `auto` publishes every new session to a share link, which only the
    // user may turn on.
    SettingsField::new("/share", Ty::Enum(&["manual", "disabled"]), Scalar, GlobalOnly),
];

impl Vendor for OpenCodeVendor {
    fn name(&self) -> &'static str {
        "opencode"
    }

    /// OpenCode skips the `.claude` and `.agents` skill dirs when
    /// `OPENCODE_DISABLE_EXTERNAL_SKILLS` is set (v1.18.32 `skill/index.ts`; V1
    /// docs only, V2 documents no such variable).
    fn reads_pool(&self, _scope: ConfigScope) -> bool {
        reads_pool_from(super::vendor::env_disable_flag("OPENCODE_DISABLE_EXTERNAL_SKILLS"))
    }

    fn root_dir(&self) -> &'static str {
        ".opencode"
    }

    // Skill/rule registries empty: OpenCode reads only universal fields.

    fn kind_support(&self, kind: ArtifactKind) -> KindSupport {
        // OpenCode has a per-file rules surface but no path scoping — a rule
        // installs with `paths:` dropped and a warning (adr_vendor_wave_expansion §2:
        // Degraded, formalizing the pre-existing de-facto behavior).
        match kind {
            ArtifactKind::Rule => KindSupport::Degraded,
            // A mod is hosted natively unless `plugin_api` opts out with `v1`;
            // the mod phase judges that, as it sees the config.
            _ => KindSupport::Native,
        }
    }

    fn agent_fields(&self) -> &'static [KnownField] {
        OPENCODE_AGENT_FIELDS
    }

    fn settings_fields(&self) -> &'static [SettingsField] {
        OPENCODE_SETTINGS_FIELDS
    }

    /// The file rules and MCP already edit. `None` at project scope:
    /// `opencode.json` there is tracked, so a value would reach every cloner.
    fn settings_config_path(&self, workspace: &Path, scope: ConfigScope) -> Option<PathBuf> {
        match scope {
            ConfigScope::Project => None,
            ConfigScope::Global => opencode_config::config_path_for_scope(workspace, scope),
        }
    }

    fn detect(&self, workspace: &Path, scope: ConfigScope) -> bool {
        // A client whose only footprint is its grim-managed MCP config is
        // still a real OpenCode user — check that path too (same
        // `opencode.json`/`.jsonc` grim already manages for both scopes).
        let config_present = self.mcp_config_path(workspace, scope).is_some_and(|p| p.is_file());
        match scope {
            ConfigScope::Project => workspace.join(".opencode").exists() || config_present,
            // Global: a present native skills dir (or its
            // `$OPENCODE_CONFIG_DIR` override) OR a present global
            // `opencode.json` config file. A configured-but-empty OpenCode
            // user — only an `opencode.json`, no skills dir yet — still
            // counts as a real OpenCode user.
            ConfigScope::Global => {
                global_skills_root(env_dir("OPENCODE_CONFIG_DIR"), xdg_config_dir()).is_some_and(|p| p.exists())
                    || config_present
            }
        }
    }

    fn skills_root(&self, workspace: &Path, scope: ConfigScope) -> PathBuf {
        match scope {
            ConfigScope::Project => workspace.join(".opencode").join("skills"),
            ConfigScope::Global => global_skills_root(env_dir("OPENCODE_CONFIG_DIR"), xdg_config_dir())
                .unwrap_or_else(|| workspace.join(".opencode").join("skills")),
        }
    }

    fn rule_path(&self, workspace: &Path, scope: ConfigScope, name: &str) -> PathBuf {
        // Rules stay under the workspace for BOTH scopes: OpenCode has no
        // native rules directory — loading is wired through the managed
        // `instructions` entry (absolute glob for the global scope), so
        // the files themselves live in grim's own layout.
        let _ = scope;
        workspace.join(".opencode").join("rules").join(format!("{name}.md"))
    }

    fn mcp_config_path(&self, workspace: &Path, scope: ConfigScope) -> Option<PathBuf> {
        // MCP servers register in the same `opencode.json`/`.jsonc` grim
        // already manages for rules (`mcp` key instead of `instructions`).
        super::opencode_config::config_path_for_scope(workspace, scope)
    }

    fn mcp_entry(
        &self,
        scope: ConfigScope,
        name: &str,
        descriptor: &crate::oci::mcp::McpDescriptor,
    ) -> Option<(String, serde_json::Value)> {
        use crate::oci::mcp::McpTransport;

        // OpenCode's `mcp` entry schema (opencode.ai/docs/mcp-servers):
        // `type: local` with `command` as ONE array (cmd + args) and env
        // under `environment`; `type: remote` with `url`/`headers`. Env
        // references use `{env:VAR}`.
        let s = &descriptor.server;
        // OpenCode's remote `oauth` object (`McpOAuthConfig`, config/mcp.ts
        // v1.18.32) takes `clientId`, `scope` (one space-separated string)
        // and `callbackPort` (1..=65535). Lossless-or-skip
        // (`adr_mcp_oauth_projection.md`): a pinned metadata URL, or a port
        // OpenCode rejects, skips the server instead of being dropped.
        let mut oauth = serde_json::Map::new();
        if let Some(o) = &s.oauth {
            use crate::oci::mcp::OAuthField;
            let mut unmapped = o.unmapped(&[OAuthField::ClientId, OAuthField::Scopes, OAuthField::CallbackPort]);
            if o.callback_port == Some(0) {
                unmapped.push("callback_port");
            }
            if !unmapped.is_empty() {
                tracing::warn!(
                    "mcp server '{name}' skipped for opencode ({scope}): no oauth mapping for {}",
                    unmapped.join(", ")
                );
                return None;
            }
            if let Some(client_id) = &o.client_id {
                oauth.insert("clientId".into(), serde_json::json!(client_id));
            }
            if !o.scopes.is_empty() {
                oauth.insert("scope".into(), serde_json::json!(o.scopes.join(" ")));
            }
            if let Some(port) = o.callback_port {
                oauth.insert("callbackPort".into(), serde_json::json!(port));
            }
        }
        let mut entry = serde_json::Map::new();
        match s.transport {
            McpTransport::Stdio => {
                let mut command: Vec<String> = Vec::with_capacity(1 + s.args.len());
                command.extend(s.command.clone());
                command.extend(s.args.iter().cloned());
                entry.insert("type".into(), serde_json::json!("local"));
                entry.insert("command".into(), serde_json::json!(command));
                if !s.env.is_empty() {
                    entry.insert("environment".into(), serde_json::json!(s.env));
                }
                // Native local-only key (opencode.ai/docs/mcp-servers):
                // relative paths resolve from the workspace.
                if let Some(cwd) = &s.cwd {
                    entry.insert("cwd".into(), serde_json::json!(cwd));
                }
            }
            // WebSocket transport has no OpenCode `mcp` schema mapping —
            // skip with a warning rather than writing a `remote` entry
            // OpenCode would try to speak HTTP to.
            McpTransport::Ws => {
                tracing::warn!("mcp server '{name}' skipped for opencode ({scope}): no ws transport in the mcp schema");
                return None;
            }
            McpTransport::Http | McpTransport::Sse => {
                entry.insert("type".into(), serde_json::json!("remote"));
                entry.insert("url".into(), serde_json::json!(s.url));
                if !s.headers.is_empty() {
                    entry.insert("headers".into(), serde_json::json!(s.headers));
                }
                // Validation admits oauth on http/sse only, so this is the
                // one arm that can carry it.
                if !oauth.is_empty() {
                    entry.insert("oauth".into(), serde_json::Value::Object(oauth));
                }
            }
        }
        // `timeout` is native for both types; `always_load` and
        // `headers_helper` have no OpenCode equivalent — dropped (pure
        // refinements, nothing auth-critical is lost).
        if let Some(timeout) = s.timeout {
            entry.insert("timeout".into(), serde_json::json!(timeout));
        }
        entry.insert("enabled".into(), serde_json::json!(true));
        let mut value = serde_json::Value::Object(entry);
        super::mcp_config::translate_env_refs(&mut value, &|var| format!("{{env:{var}}}"));
        Some((format!("/mcp/{name}"), value))
    }

    fn agent_path(&self, workspace: &Path, scope: ConfigScope, name: &str) -> PathBuf {
        let root = match scope {
            ConfigScope::Project => workspace.join(".opencode").join("agents"),
            // OpenCode discovers user-level agents natively from
            // `<config dir>/agents/` — same override order as skills.
            ConfigScope::Global => global_agents_root(env_dir("OPENCODE_CONFIG_DIR"), xdg_config_dir())
                .unwrap_or_else(|| workspace.join(".opencode").join("agents")),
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
        // Frontmatter is meaningless to OpenCode — always rewrite to
        // provenance + body. The projection still runs for its typo-guard
        // warnings (an `opencode.*` rule key is unknown by definition).
        let projection = render::project_rule_with(&parsed.frontmatter, self, ctx)?;
        let mut warnings = projection.warnings;

        // OpenCode has no per-file rule scoping (Degraded per
        // adr_vendor_wave_expansion §2): the `paths:` key has no native
        // target and is dropped. The scope itself is not lost — it is
        // restated in the body as prose so the model self-gates
        // (class-2 compensating render, adr_vendor_support_tiers). The
        // author still gets the warning: prose is weaker than a native
        // key, and only the author can decide whether that is enough.
        let mut document = provenance(pinned);
        if !parsed.frontmatter.paths.is_empty() {
            warnings.push(
                "path scoping ('paths:') is dropped for OpenCode: it has no per-file rule scoping, \
                 so the scope is rendered into the rule body as prose instead"
                    .to_string(),
            );
            document.push_str(&render::scope_notice(&parsed.frontmatter.paths));
        }
        document.push_str(&parsed.body);
        Ok(Some(RenderedDoc { document, warnings }))
    }

    fn agent_index(
        &self,
        parsed: &ParsedAgent,
        pinned: &str,
        ctx: &RenderContext,
    ) -> Result<Option<RenderedDoc>, RenderError> {
        // OpenCode agents are always a transform: the filename carries the
        // identity (the canonical `name` is dropped) and only the fields
        // OpenCode reads are emitted — `description` plus the pass-through
        // `model` (caveat documented: OpenCode expects `provider/model-id`;
        // `opencode.model` overrides). `tools` becomes a derived `permission`
        // block (the `tools` map is deprecated upstream).
        let projection = render::project_agent_with(&parsed.frontmatter, self, ctx)?;
        let mut warnings = projection.warnings;
        let name = projection.cleaned.name.as_str();

        let mut generation = ctx.options.format.unwrap_or(OPENCODE_DEFAULT_FORMAT);
        if generation == FormatGeneration::V2
            && let Some(segment) = projection.native.first_segment_in(OPENCODE_V1_ONLY_FIELDS)
        {
            warnings.push(format!(
                "agent '{}': native key 'native.opencode.{}' is an OpenCode V1 field, so this agent is written in the V1 format",
                name.escape_debug(),
                segment.escape_debug()
            ));
            generation = FormatGeneration::V1;
        }
        if generation == FormatGeneration::V1
            && let Some(segment) = projection.native.first_segment_in(OPENCODE_V2_ONLY_FIELDS)
        {
            warnings.push(format!(
                "agent '{}': native key 'native.opencode.{}' makes OpenCode 2.x read this file in the V2 format, which ignores its V1 fields",
                name.escape_debug(),
                segment.escape_debug()
            ));
        }

        let mut lifted = drop_invalid_opencode_values(projection.lifted, &mut warnings, self.name(), name);
        if generation == FormatGeneration::V2 {
            lifted = v2_lifted(lifted, &mut warnings, name);
        }
        lifted.extend(derived_permission_field(
            name,
            projection.cleaned.tools.as_deref(),
            ClientTarget::OpenCode,
            generation,
            ctx,
            &projection.native,
            &mut warnings,
        ));

        let mut natives: Vec<(&'static str, serde_yaml::Value)> = vec![(
            "description",
            serde_yaml::Value::String(projection.cleaned.description.to_string()),
        )];
        if let Some(model) = &projection.cleaned.model {
            natives.push(("model", serde_yaml::Value::String(model.clone())));
        }

        let mut document = render::agent_frontmatter_block(
            natives,
            lifted,
            &projection.native,
            self.name(),
            OPENCODE_AGENT_OVERRIDES,
            &mut warnings,
        )?;
        document.push_str(&provenance(pinned));
        document.push_str(&parsed.body);
        Ok(Some(RenderedDoc { document, warnings }))
    }

    // The managed `instructions` glob is a single fixed value keyed off
    // `state` alone (present iff any OpenCode rule is recorded), so there is
    // nothing a removal set could tell this vendor that the post-state does
    // not already say — `retired` is ignored.
    fn sync_config(
        &self,
        state: &InstallState,
        workspace: &Path,
        scope: ConfigScope,
        _retired: &[ClientOutput],
        adds: SyncAdds<'_>,
    ) -> io::Result<()> {
        let outcome = opencode_config::sync_for_state(state, workspace, scope, adds)?;
        tracing::debug!("opencode instructions sync: {outcome:?}");
        Ok(())
    }
}

/// OpenCode's user-level skills dir. `$OPENCODE_CONFIG_DIR` is OpenCode's
/// **additive** extra scan directory (V1; V1 also reads an `opencode.json[c]`
/// there, which grim never writes; opencode.ai/docs/config — searched
/// with the `{skill,skills}/**/SKILL.md` pattern alongside the always-
/// scanned global config dir): when the user set it, grim installs there
/// to respect the explicit override; else the default
/// `$XDG_CONFIG_HOME|~/.config/opencode/skills`. `$OPENCODE_CONFIG` (a
/// config **file** path) deliberately plays no role — it does not affect
/// OpenCode's skill discovery (anomalyco/opencode#3432).
pub(crate) fn global_skills_root(config_dir_override: Option<PathBuf>, xdg_config: Option<PathBuf>) -> Option<PathBuf> {
    config_dir_override
        .map(|d| d.join("skills"))
        .or_else(|| xdg_config.map(|c| c.join("opencode").join("skills")))
}

/// OpenCode's user-level agents dir — same resolution order as
/// [`global_skills_root`], with the native `agents/` subdirectory
/// (opencode.ai/docs/agents: global agents live in
/// `~/.config/opencode/agents/`).
fn global_agents_root(config_dir_override: Option<PathBuf>, xdg_config: Option<PathBuf>) -> Option<PathBuf> {
    config_dir_override
        .map(|d| d.join("agents"))
        .or_else(|| xdg_config.map(|c| c.join("opencode").join("agents")))
}

/// OpenCode theme names accepted for `color` alongside a `#RRGGBB` hex
/// literal (`config/agent.ts`'s `Color` union, tag `v1.18.32`).
const OPENCODE_COLOR_THEMES: &[&str] = &["primary", "secondary", "accent", "success", "warning", "error", "info"];

/// Drop a lifted `color` or `steps` value OpenCode's own schema would
/// reject, warning once per drop instead of writing a config OpenCode
/// refuses to load in its entirety (every agent and verb, not just this
/// one — vendor-capability-watchlist.md). `color` must be `#RRGGBB` or one
/// of [`OPENCODE_COLOR_THEMES`]; `steps` must be a positive safe integer
/// (`Number.isSafeInteger`, i.e. `1..=2^53-1` — OpenCode's `PositiveInt` is
/// `Schema.Int.check(isGreaterThan(0))` over that narrower integer type, not
/// every `i64`). `FieldType::String`/`FieldType::Integer` accept any
/// string/any `i64`, so an invalid literal survives that gate — this is
/// grim repairing its own output (class 1, `adr_vendor_support_tiers.md`),
/// not a tightening of publish-time validation: an artifact valid today
/// stays installable, and only the bad field is dropped.
///
/// Kilo shares the schema (its `ConfigAgentV1`), so it calls this too with
/// its own `vendor` namespace; there an invalid value makes Kilo skip the
/// one agent rather than the whole config, still a silent loss.
pub(super) fn drop_invalid_opencode_values(
    lifted: Vec<(&'static str, serde_yaml::Value)>,
    warnings: &mut Vec<String>,
    vendor: &str,
    agent_name: &str,
) -> Vec<(&'static str, serde_yaml::Value)> {
    lifted
        .into_iter()
        .filter(|(native, value)| match *native {
            "color" => {
                let raw = value.as_str().unwrap_or_default();
                let valid = is_opencode_hex_color(raw) || OPENCODE_COLOR_THEMES.contains(&raw);
                if !valid {
                    // `raw` is unconstrained registry-fetched text reaching a
                    // terminal through `tracing::warn!` — escaped and capped
                    // for the same reason as `RenderError::InvalidValue` and
                    // the unknown-key warning in `render::partition_metadata`.
                    warnings.push(format!(
                        "agent '{agent_name}': {vendor}.color {} is not '#RRGGBB' or one of {} \
                         ({vendor} rejects an invalid value); dropped",
                        quote_opencode_value(raw),
                        OPENCODE_COLOR_THEMES.join(", ")
                    ));
                }
                valid
            }
            "steps" => {
                let valid = value
                    .as_i64()
                    .is_some_and(|n| (1..=OPENCODE_MAX_SAFE_INTEGER).contains(&n));
                if !valid {
                    warnings.push(format!(
                        "agent '{agent_name}': {vendor}.steps must be a positive safe integer (<= 2^53-1) \
                         ({vendor} rejects an invalid value); dropped"
                    ));
                }
                valid
            }
            _ => true,
        })
        .collect()
}

/// The typed `opencode.*` fields of an agent as OpenCode's V2 format reads
/// them: `disable` becomes `disabled`, fields V2 has no place for are left out
/// with a warning, and a `color` other than `#RRGGBB` is dropped (V2 drops it
/// silently, and a theme name is not accepted there).
fn v2_lifted(
    lifted: Vec<(&'static str, serde_yaml::Value)>,
    warnings: &mut Vec<String>,
    agent_name: &str,
) -> Vec<(&'static str, serde_yaml::Value)> {
    let agent = agent_name.escape_debug();
    let mut out = Vec::with_capacity(lifted.len());
    for (native, value) in lifted {
        match native {
            "temperature" | "top_p" => {
                let field = if native == "top_p" { "top-p" } else { native };
                warnings.push(format!(
                    "agent '{agent}': 'opencode.{field}' has no effect in the OpenCode V2 format and is left out; set it on a model variant"
                ));
            }
            "prompt" => warnings.push(format!(
                "agent '{agent}': 'opencode.prompt' is left out of the OpenCode V2 format; the agent body is the system prompt"
            )),
            "disable" => out.push(("disabled", value)),
            "color" if !value.as_str().is_some_and(is_opencode_hex_color) => warnings.push(format!(
                "agent '{agent}': 'opencode.color' must be '#RRGGBB' in the OpenCode V2 format; dropped"
            )),
            _ => out.push((native, value)),
        }
    }
    out
}

/// `^#[0-9a-fA-F]{6}$`, written by hand rather than pulling in `regex` for
/// one fixed-shape check.
fn is_opencode_hex_color(s: &str) -> bool {
    s.len() == 7 && s.starts_with('#') && s[1..].chars().all(|c| c.is_ascii_hexdigit())
}

/// `Number.MAX_SAFE_INTEGER` (2^53 - 1) — the upper bound of effect's
/// `isInt` (`Number.isSafeInteger`), which underlies OpenCode's
/// `PositiveInt` schema for `steps`.
const OPENCODE_MAX_SAFE_INTEGER: i64 = 9_007_199_254_740_991;

/// Chars of an invalid `opencode.color` value shown in a warning before
/// truncation, mirroring `command::config::quote_pattern`'s cap on another
/// unconstrained-length, registry-fetched string reaching a terminal.
const MAX_SHOWN_COLOR_CHARS: usize = 80;

/// `escape_debug`d and length-capped, so a hostile or oversized
/// `opencode.color` literal cannot inject terminal control sequences or
/// flood the warning line.
fn quote_opencode_value(raw: &str) -> String {
    match raw.char_indices().nth(MAX_SHOWN_COLOR_CHARS) {
        None => format!("'{}'", raw.escape_debug()),
        Some((cut, _)) => format!("'{}…' ({} bytes total)", raw[..cut].escape_debug(), raw.len()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::skill::RuleFrontmatter;
    use std::path::Path;

    /// G4 parity-test shell (adr_client_compat_matrix §3 — the missing fourth
    /// `docs_reference_matches_<vendor>_registry` test). Body filled in the
    /// Specify phase: assert `docs/src/content/docs/vendor-metadata.md` documents exactly
    /// the `opencode.*` keys the registry knows (`OPENCODE_AGENT_FIELDS`; the
    /// skill/rule registries are empty), mirroring
    /// `vendor_claude::docs_reference_matches_claude_registry`.
    #[test]
    fn docs_reference_matches_opencode_registry() {
        // Doc/registry parity: `docs/src/content/docs/vendor-metadata.md` must document
        // exactly the `opencode.*` keys the registry knows
        // (`OPENCODE_AGENT_FIELDS`; the skill/rule registries are empty), so
        // the reference page cannot silently drift from the renderer. Mirrors
        // vendor_copilot.rs::docs_reference_matches_copilot_registry.
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/docs/src/content/docs/vendor-metadata.md");
        let doc = std::fs::read_to_string(path)
            .expect("docs/src/content/docs/vendor-metadata.md exists (doc/registry parity)");
        let mut documented = std::collections::BTreeSet::new();
        for token in doc.split('`').skip(1).step_by(2) {
            if let Some(field) = token.strip_prefix("opencode.")
                && !field.is_empty()
                && field.chars().all(|c| c.is_ascii_lowercase() || c == '-')
            {
                documented.insert(field.to_string());
            }
        }
        let registry: std::collections::BTreeSet<String> =
            OPENCODE_AGENT_FIELDS.iter().map(|f| f.field.to_string()).collect();
        assert_eq!(
            documented, registry,
            "vendor-metadata.md must document exactly the opencode.* agent registry fields"
        );
    }

    #[test]
    fn rule_index_strips_frontmatter_and_renders_scope_as_prose() {
        let doc = "---\npaths: [\"**/*.rs\"]\n---\n# Rust Style\nbody\n";
        let parsed = RuleFrontmatter::parse_doc(doc, Path::new("r.md")).unwrap();
        let out = OpenCodeVendor
            .rule_index(&parsed, ConfigScope::Project, "r@sha256:d", &RenderContext::default())
            .unwrap()
            .unwrap();
        // Provenance, the compensating scope notice, then the author's body.
        assert_eq!(
            out.document,
            "<!-- generated by grim from r@sha256:d; edits will be overwritten -->\n\
             > Applies only when working on files matching `**/*.rs`.\n\n\
             # Rust Style\nbody\n"
        );
        assert!(!out.document.contains("paths:"), "OpenCode has no rule frontmatter");
        // A scoped rule still warns: `paths:` scoping is Degraded for
        // OpenCode (ADR §2), and prose is weaker than a native key.
        assert_eq!(out.warnings.len(), 1, "scoped rule warns: {:?}", out.warnings);
        assert!(out.warnings[0].contains("path scoping"), "{:?}", out.warnings);
    }

    #[test]
    fn rule_index_unscoped_rule_is_warning_free() {
        // An unscoped rule (no `paths:`) drops nothing — no warning, and no
        // scope notice to render either.
        let parsed = RuleFrontmatter::parse_doc("# Rule\nguidance\n", Path::new("r.md")).unwrap();
        let out = OpenCodeVendor
            .rule_index(&parsed, ConfigScope::Project, "p", &RenderContext::default())
            .unwrap()
            .unwrap();
        assert!(
            out.warnings.is_empty(),
            "unscoped rule is warning-free: {:?}",
            out.warnings
        );
        assert!(
            !out.document.contains("Applies only"),
            "nothing was scoped, so nothing to restate: {}",
            out.document
        );
    }

    #[test]
    fn global_skills_root_resolution_order() {
        use std::path::PathBuf;
        assert_eq!(
            global_skills_root(Some(PathBuf::from("/custom/oc")), Some(PathBuf::from("/xdg"))),
            Some(PathBuf::from("/custom/oc/skills")),
            "OPENCODE_CONFIG_DIR wins when set"
        );
        assert_eq!(
            global_skills_root(None, Some(PathBuf::from("/xdg"))),
            Some(PathBuf::from("/xdg/opencode/skills"))
        );
        assert_eq!(global_skills_root(None, None), None);
    }

    #[test]
    fn detect_project_scope_follows_dot_opencode_dir() {
        let tmp = tempfile::tempdir().unwrap();
        let w = tmp.path();
        assert!(!OpenCodeVendor.detect(w, ConfigScope::Project));
        std::fs::create_dir_all(w.join(".opencode")).unwrap();
        assert!(OpenCodeVendor.detect(w, ConfigScope::Project));
    }

    fn parsed_agent(doc: &str) -> ParsedAgent {
        crate::skill::AgentFrontmatter::parse_doc(doc, Path::new("code-reviewer.md")).unwrap()
    }

    fn ctx_format(format: Option<FormatGeneration>) -> RenderContext {
        RenderContext {
            options: crate::install::native::RenderVendorOptions {
                format,
                ..Default::default()
            },
            ..RenderContext::default()
        }
    }

    fn render(doc: &str, ctx: &RenderContext) -> RenderedDoc {
        OpenCodeVendor
            .agent_index(&parsed_agent(doc), "p", ctx)
            .unwrap()
            .unwrap()
    }

    const V1_BLOCK: &str = "permission:\n  '*': deny\n  read:\n    '*': allow\n    '*.env': ask\n    '*.env.*': ask\n    '*.env.example': allow\n  grep: allow\n  list: allow\n  todowrite: allow\n  question: allow\n  external_directory: ask\n  doom_loop: ask\n";

    const V2_BLOCK: &str = "permissions:\n- action: '*'\n  resource: '*'\n  effect: deny\n- action: read\n  resource: '*'\n  effect: allow\n- action: read\n  resource: '*.env'\n  effect: ask\n- action: read\n  resource: '*.env.*'\n  effect: ask\n- action: read\n  resource: '*.env.example'\n  effect: allow\n- action: grep\n  resource: '*'\n  effect: allow\n- action: todowrite\n  resource: '*'\n  effect: allow\n- action: question\n  resource: '*'\n  effect: allow\n- action: external_directory\n  resource: '*'\n  effect: ask\n";

    const READ_GREP: &str =
        "---\nname: code-reviewer\ndescription: Reviews diffs.\nmodel: sonnet\ntools: Read,Grep\n---\nYou review.\n";

    #[test]
    fn agent_index_defaults_to_the_v2_permissions_list() {
        let out = render(READ_GREP, &RenderContext::default());
        assert_eq!(
            out.document,
            format!(
                "---\ndescription: Reviews diffs.\nmodel: sonnet\n{V2_BLOCK}---\n<!-- generated by grim from p; edits will be overwritten -->\nYou review.\n"
            )
        );
        assert!(out.warnings.is_empty(), "{:?}", out.warnings);
        let explicit = render(READ_GREP, &ctx_format(Some(FormatGeneration::V2)));
        assert_eq!(out.document, explicit.document, "explicit v2 equals unset");
    }

    #[test]
    fn agent_index_v1_keeps_todays_block() {
        let out = render(READ_GREP, &ctx_format(Some(FormatGeneration::V1)));
        assert_eq!(
            out.document,
            format!(
                "---\ndescription: Reviews diffs.\nmodel: sonnet\n{V1_BLOCK}---\n<!-- generated by grim from p; edits will be overwritten -->\nYou review.\n"
            )
        );
        assert!(!out.document.contains("name:"), "filename carries the identity");
        assert!(out.warnings.is_empty(), "{:?}", out.warnings);
    }

    #[test]
    fn v2_renames_shell_and_subagent_and_leaves_out_lsp() {
        let doc = "---\nname: a\ndescription: d\ntools: Bash, Task, LSP, mcp__github__get_issue\n---\nb\n";
        let out = render(doc, &RenderContext::default());
        assert!(out.document.contains("action: shell"), "{}", out.document);
        assert!(out.document.contains("action: subagent"), "{}", out.document);
        assert!(out.document.contains("action: github_get_issue"), "{}", out.document);
        assert!(
            !out.document.contains("action: bash") && !out.document.contains("lsp"),
            "{}",
            out.document
        );
        assert!(!out.document.contains("doom_loop") && !out.document.contains("action: list"));
        assert_eq!(
            out.warnings,
            vec![
                "agent 'a': tool 'Bash' becomes opencode 'shell', which also allows PowerShell".to_string(),
                "agent 'a': tool 'LSP' has no opencode V2 action; left out".to_string()
            ]
        );
    }

    #[test]
    fn v2_warns_when_ls_is_listed_without_read() {
        let out = render(
            "---\nname: a\ndescription: d\ntools: LS\n---\nb\n",
            &RenderContext::default(),
        );
        assert_eq!(
            out.warnings,
            vec!["agent 'a': tool 'LS' is not translated; OpenCode V2 lists directories under 'read'".to_string()]
        );
        let with_read = render(
            "---\nname: a\ndescription: d\ntools: LS, Read\n---\nb\n",
            &RenderContext::default(),
        );
        assert!(with_read.warnings.is_empty(), "{:?}", with_read.warnings);
    }

    #[test]
    fn v2_warning_names_the_v2_action_and_hint() {
        let out = render(
            "---\nname: a\ndescription: d\ntools: Bash(git status)\n---\nb\n",
            &RenderContext::default(),
        );
        assert_eq!(
            out.warnings,
            vec!["agent 'a': tool entry 'Bash(git status)' is not translated; 'shell' stays denied for opencode, set 'native.opencode.permissions' to write the rule list yourself".to_string()]
        );
        let v1 = render(
            "---\nname: a\ndescription: d\ntools: Bash(git status)\n---\nb\n",
            &ctx_format(Some(FormatGeneration::V1)),
        );
        assert!(
            v1.warnings[0].contains("'native.opencode.permission.bash'"),
            "{:?}",
            v1.warnings
        );
    }

    #[test]
    fn a_native_permissions_key_replaces_the_v2_list() {
        let doc = "---\nname: a\ndescription: d\ntools: Read\nmetadata:\n  native.opencode.permissions: |\n    - {action: read, resource: '*', effect: ask}\n---\nb\n";
        let ctx = RenderContext {
            native_active: true,
            ..RenderContext::default()
        };
        let out = render(doc, &ctx);
        assert_eq!(out.document.matches("permissions:").count(), 1, "{}", out.document);
        assert!(
            out.document.contains("effect: ask") && !out.document.contains("deny"),
            "{}",
            out.document
        );
    }

    const V2_NATIVE_WARNING: &str = "agent 'a': native key 'native.opencode.permissions' makes OpenCode 2.x read this file in the V2 format, which ignores its V1 fields";

    fn native_ctx(format: Option<FormatGeneration>) -> RenderContext {
        RenderContext {
            native_active: true,
            ..ctx_format(format)
        }
    }

    #[test]
    fn a_v1_file_with_a_native_v2_key_warns_that_opencode_two_reads_it_as_v2() {
        let doc = "---\nname: a\ndescription: d\ntools: Read\nmetadata:\n  native.opencode.permissions: |\n    - {action: read, resource: '*', effect: ask}\n---\nb\n";
        let v1 = render(doc, &native_ctx(Some(FormatGeneration::V1)));
        assert!(
            v1.warnings.contains(&V2_NATIVE_WARNING.to_string()),
            "{:?}",
            v1.warnings
        );
        assert!(v1.document.contains("permission:"), "{}", v1.document);
        assert!(v1.document.contains("permissions:"), "{}", v1.document);
        let v2 = render(doc, &native_ctx(Some(FormatGeneration::V2)));
        assert!(
            !v2.warnings.iter().any(|w| w.contains("makes OpenCode 2.x")),
            "{:?}",
            v2.warnings
        );
        assert_eq!(v2.document.matches("permissions:").count(), 1, "{}", v2.document);
        assert!(!v2.document.contains("permission:"), "{}", v2.document);
        assert!(v2.document.contains("effect: ask"), "{}", v2.document);
    }

    #[test]
    fn a_forced_v1_agent_with_a_native_v2_key_carries_both_warnings() {
        let doc = "---\nname: a\ndescription: d\ntools: Read\nmetadata:\n  native.opencode.permissions: |\n    - {action: read, resource: '*', effect: ask}\n  native.opencode.options.x: y\n---\nb\n";
        let out = render(doc, &native_ctx(None));
        assert!(
            out.warnings.contains(&V2_NATIVE_WARNING.to_string()),
            "{:?}",
            out.warnings
        );
        assert!(
            out.warnings
                .iter()
                .any(|w| w.contains("'native.opencode.options' is an OpenCode V1 field")),
            "{:?}",
            out.warnings
        );
    }

    #[test]
    fn a_native_v1_key_forces_the_v1_render_with_a_warning() {
        for key in ["permission", "permission.question"] {
            let doc =
                format!("---\nname: a\ndescription: d\ntools: Read\nmetadata:\n  native.opencode.{key}: ask\n---\nb\n");
            let ctx = RenderContext {
                native_active: true,
                ..RenderContext::default()
            };
            let out = render(&doc, &ctx);
            assert!(!out.document.contains("permissions:"), "{key}: {}", out.document);
            assert!(out.document.contains("permission:"), "{key}: {}", out.document);
            assert!(
                out.warnings.contains(
                    &"agent 'a': native key 'native.opencode.permission' is an OpenCode V1 field, so this agent is written in the V1 format".to_string()
                ),
                "{key}: {:?}",
                out.warnings
            );
        }
    }

    #[test]
    fn v2_renames_disable_and_drops_v1_only_fields() {
        let doc = "---\nname: a\ndescription: d\ntools: Read\nmetadata:\n  opencode.disable: \"true\"\n  opencode.temperature: \"0.2\"\n  opencode.top-p: \"0.9\"\n  opencode.prompt: p\n  opencode.color: primary\n  opencode.hidden: \"true\"\n---\nb\n";
        let out = render(doc, &RenderContext::default());
        assert!(
            out.document.contains("disabled: true") && out.document.contains("hidden: true"),
            "{}",
            out.document
        );
        for v1 in [
            "disable:",
            "temperature",
            "top_p",
            "prompt:",
            "color",
            "permission:",
            "maxSteps",
            "tools:",
            "options:",
        ] {
            assert!(!out.document.contains(v1), "{v1} in {}", out.document);
        }
        for expected in [
            "agent 'a': 'opencode.temperature' has no effect in the OpenCode V2 format and is left out; set it on a model variant",
            "agent 'a': 'opencode.top-p' has no effect in the OpenCode V2 format and is left out; set it on a model variant",
            "agent 'a': 'opencode.prompt' is left out of the OpenCode V2 format; the agent body is the system prompt",
            "agent 'a': 'opencode.color' must be '#RRGGBB' in the OpenCode V2 format; dropped",
        ] {
            assert!(
                out.warnings.iter().any(|w| w == expected),
                "{expected}: {:?}",
                out.warnings
            );
        }
    }

    #[test]
    fn kilo_block_and_warnings_stay_v1() {
        let (kilo, warnings) = derive_permission("rev", "Read, LSP, Bash(x)", ClientTarget::Kilo, FormatGeneration::V1);
        assert!(kilo.is_some());
        assert_eq!(
            warnings,
            vec![
                "agent 'rev': tool entry 'Bash(x)' is not translated; 'bash' stays denied for kilo, set 'native.kilo.permission.bash' to allow it".to_string()
            ]
        );
    }

    #[test]
    fn agent_index_without_tools_derives_nothing() {
        let doc = "---\nname: a\ndescription: d\n---\nbody\n";
        let out = OpenCodeVendor
            .agent_index(&parsed_agent(doc), "p", &RenderContext::default())
            .unwrap()
            .unwrap();
        assert!(!out.document.contains("permission"), "{}", out.document);
    }

    #[test]
    fn the_opt_out_writes_no_derived_block() {
        let doc = "---\nname: a\ndescription: d\ntools: Read\n---\nbody\n";
        let ctx = RenderContext {
            options: crate::install::native::RenderVendorOptions {
                derive_permission: Some(false),
                ..Default::default()
            },
            ..RenderContext::default()
        };
        let out = OpenCodeVendor
            .agent_index(&parsed_agent(doc), "p", &ctx)
            .unwrap()
            .unwrap();
        assert!(!out.document.contains("permission"), "{}", out.document);
        assert!(out.warnings.is_empty(), "{:?}", out.warnings);
    }

    #[test]
    fn a_native_permission_key_replaces_the_derived_block() {
        let doc = "---\nname: a\ndescription: d\ntools: Read\nmetadata:\n  native.opencode.permission: \"edit: ask\"\n---\nbody\n";
        let ctx = RenderContext {
            native_active: true,
            ..RenderContext::default()
        };
        let out = OpenCodeVendor
            .agent_index(&parsed_agent(doc), "p", &ctx)
            .unwrap()
            .unwrap();
        assert!(
            out.document.contains("permission:\n  edit: ask\n---\n"),
            "native value only, nothing derived: {}",
            out.document
        );
    }

    #[test]
    fn a_native_sub_path_changes_one_node_of_the_derived_block() {
        let doc = "---\nname: a\ndescription: d\ntools: Read\nmetadata:\n  native.opencode.permission.question: deny\n---\nbody\n";
        let ctx = RenderContext {
            native_active: true,
            ..RenderContext::default()
        };
        let out = OpenCodeVendor
            .agent_index(&parsed_agent(doc), "p", &ctx)
            .unwrap()
            .unwrap();
        assert!(out.document.contains("  question: deny\n"), "{}", out.document);
        assert!(out.document.contains("  external_directory: ask\n"), "{}", out.document);
    }

    fn derived(tools: &str) -> (Vec<(String, String)>, Vec<String>) {
        let (block, warnings) = derive_permission("rev", tools, ClientTarget::OpenCode, FormatGeneration::V1);
        let rows = match block {
            Some(serde_yaml::Value::Mapping(m)) => m
                .iter()
                .map(|(k, v)| {
                    (
                        k.as_str().unwrap_or_default().to_string(),
                        v.as_str().unwrap_or("map").to_string(),
                    )
                })
                .collect(),
            _ => Vec::new(),
        };
        (rows, warnings)
    }

    fn keys(rows: &[(String, String)]) -> Vec<&str> {
        rows.iter().map(|(k, _)| k.as_str()).collect()
    }

    #[test]
    fn write_without_edit_widens_to_the_edit_key_and_warns() {
        let (rows, warnings) = derived("Read, Write");
        assert!(keys(&rows).contains(&"edit"), "{rows:?}");
        assert_eq!(
            warnings,
            vec!["agent 'rev': tool 'Write' becomes opencode 'edit', which also allows Edit, NotebookEdit, MultiEdit"]
        );
    }

    #[test]
    fn all_four_edit_names_warn_nothing() {
        let (_, warnings) = derived("Edit, Write, NotebookEdit, MultiEdit");
        assert!(warnings.is_empty(), "{warnings:?}");
    }

    #[test]
    fn a_tool_without_a_permission_key_is_left_out_and_warns() {
        let (rows, warnings) = derived("Read, Monitor");
        assert!(!keys(&rows).contains(&"monitor"), "{rows:?}");
        assert_eq!(
            warnings,
            vec!["agent 'rev': tool 'Monitor' has no opencode permission key; left out"]
        );
    }

    #[test]
    fn a_specifier_entry_stays_denied_and_names_the_native_key() {
        let (rows, warnings) = derived("Bash(git *)");
        assert!(!keys(&rows).contains(&"bash"), "{rows:?}");
        assert_eq!(
            warnings,
            vec![
                "agent 'rev': tool entry 'Bash(git *)' is not translated; 'bash' stays denied for opencode, set 'native.opencode.permission.bash' to allow it",
            ]
        );
    }

    #[test]
    fn one_shell_name_widens_to_the_bash_key_and_warns() {
        let (rows, warnings) = derived("PowerShell");
        assert!(keys(&rows).contains(&"bash"), "{rows:?}");
        assert_eq!(
            warnings,
            vec!["agent 'rev': tool 'PowerShell' becomes opencode 'bash', which also allows Bash"]
        );
    }

    #[test]
    fn a_comma_inside_a_specifier_does_not_split_the_entry() {
        let (_, warnings) = derived("Bash(git add, git push)");
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert!(warnings[0].contains("'Bash(git add, git push)'"), "{warnings:?}");
    }

    #[test]
    fn an_mcp_name_maps_to_server_and_tool_with_unsafe_characters_replaced() {
        let (rows, warnings) = derived("mcp__gh.x__y, mcp__srv__*, mcp__only");
        assert!(warnings.is_empty(), "{warnings:?}");
        let mcp: Vec<&str> = keys(&rows)
            .into_iter()
            .filter(|k| !OPENCODE_V1_PERMISSION_KEYS.contains(k) && *k != "*")
            .collect();
        assert_eq!(mcp, vec!["gh_x_y", "only_*", "srv_*"]);
    }

    #[test]
    fn a_parameterized_mcp_entry_is_not_widened_into_a_grant() {
        for client in [ClientTarget::OpenCode, ClientTarget::Kilo] {
            let (block, warnings) = derive_permission(
                "rev",
                "mcp__srv__tool(filter), mcp__srv(filter)",
                client,
                FormatGeneration::V1,
            );
            let Some(serde_yaml::Value::Mapping(block)) = block else {
                panic!("a block derives for {client}");
            };
            assert!(
                block.get("srv_tool").is_none() && block.get("srv_*").is_none(),
                "{block:?}"
            );
            assert_eq!(
                warnings,
                vec![
                    format!(
                        "agent 'rev': tool entry 'mcp__srv__tool(filter)' is not translated; 'srv_tool' stays denied for {client}, set 'native.{client}.permission.srv_tool' to allow it"
                    ),
                    format!(
                        "agent 'rev': tool entry 'mcp__srv(filter)' is not translated; 'srv_*' stays denied for {client}, set 'native.{client}.permission.srv_*' to allow it"
                    ),
                ]
            );
        }
        // Positive control: the unparameterized entry grants.
        let (rows, warnings) = derived("mcp__srv__tool");
        assert!(keys(&rows).contains(&"srv_tool") && warnings.is_empty());
    }

    #[test]
    fn an_mcp_tool_named_like_a_guard_keeps_the_guard() {
        let (rows, warnings) = derived("Read, mcp__doom__loop, mcp__external__directory, mcp__srv__tool");
        let action = |key: &str| rows.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str());
        assert_eq!(action("doom_loop"), Some("ask"), "{rows:?}");
        assert_eq!(action("external_directory"), Some("ask"), "{rows:?}");
        assert_eq!(action("srv_tool"), Some("allow"), "{rows:?}");
        assert_eq!(warnings.len(), 2, "{warnings:?}");
        assert!(
            warnings[0].contains("'mcp__doom__loop'")
                && warnings[0].contains("'doom_loop' is a permission guard and is not widened for"),
            "{warnings:?}"
        );
        assert!(warnings[1].contains("'mcp__external__directory'"), "{warnings:?}");
        assert!(warnings.iter().all(|w| !w.contains("stays denied")), "{warnings:?}");

        // Kilo's block carries no external_directory; the colliding entry must not add one.
        let (block, warnings) = derive_permission(
            "rev",
            "Read, mcp__doom__loop, mcp__external__directory",
            ClientTarget::Kilo,
            FormatGeneration::V1,
        );
        let Some(serde_yaml::Value::Mapping(block)) = block else {
            panic!("a block derives for kilo");
        };
        assert_eq!(block.get("doom_loop").and_then(|v| v.as_str()), Some("ask"));
        assert!(block.get("external_directory").is_none(), "{block:?}");
        assert_eq!(warnings.len(), 2, "{warnings:?}");
        assert!(
            warnings
                .iter()
                .all(|w| !w.contains("stays denied") && w.contains("is a permission guard")),
            "{warnings:?}"
        );

        // V2 has no `permission.<key>`; the fix line names the rule list instead.
        let (_, warnings) = derive_permission(
            "rev",
            "Read, mcp__external__directory",
            ClientTarget::OpenCode,
            FormatGeneration::V2,
        );
        assert_eq!(
            warnings,
            vec![
                "agent 'rev': tool entry 'mcp__external__directory' is not translated; 'external_directory' is a permission guard and is not widened for opencode, set 'native.opencode.permissions' to write the rule list yourself"
                    .to_string()
            ]
        );
    }

    #[test]
    fn an_agent_entry_with_a_type_list_allows_task() {
        let (rows, warnings) = derived("Agent(a), Task");
        assert_eq!(keys(&rows).iter().filter(|k| **k == "task").count(), 1, "{rows:?}");
        assert!(warnings.is_empty(), "{warnings:?}");
    }

    #[test]
    fn a_blank_tools_list_derives_nothing() {
        assert_eq!(
            derive_permission("rev", " , ,", ClientTarget::OpenCode, FormatGeneration::V1),
            (None, Vec::new())
        );
    }

    #[test]
    fn the_block_lists_keys_in_the_const_order_and_kilo_omits_external_directory() {
        let (rows, _) = derived("WebSearch, Bash, Read, Edit, Skill");
        let order: Vec<&str> = keys(&rows)
            .into_iter()
            .filter(|k| OPENCODE_V1_PERMISSION_KEYS.contains(k))
            .collect();
        let expected: Vec<&str> = OPENCODE_V1_PERMISSION_KEYS
            .iter()
            .copied()
            .filter(|k| order.contains(k))
            .collect();
        assert_eq!(order, expected);
        assert_eq!(keys(&rows)[0], "*");
        let (kilo, _) = derive_permission("rev", "Read", ClientTarget::Kilo, FormatGeneration::V1);
        let kilo = serde_yaml::to_string(&kilo).unwrap();
        assert!(!kilo.contains("external_directory"), "{kilo}");
        assert!(kilo.contains("doom_loop: ask"), "{kilo}");
    }

    #[test]
    fn settings_permission_keys_are_a_subset_of_the_derivation_keys() {
        let field = OpenCodeVendor
            .settings_fields()
            .iter()
            .find(|f| f.pointer == "/permission/<tool>")
            .expect("the permission row exists");
        for key in field.map_keys.expect("the permission row closes on a key list") {
            assert!(OPENCODE_V1_PERMISSION_KEYS.contains(key), "{key}");
        }
    }

    #[test]
    fn agent_index_vendor_model_overrides_common_silently() {
        let doc = "---\nname: code-reviewer\ndescription: d\nmodel: sonnet\nmetadata:\n  opencode.model: anthropic/claude-sonnet-4-5\n  opencode.mode: subagent\n  opencode.temperature: \"0.2\"\n---\nbody\n";
        let out = OpenCodeVendor
            .agent_index(&parsed_agent(doc), "p", &ctx_format(Some(FormatGeneration::V1)))
            .unwrap()
            .unwrap();
        assert!(out.document.contains("model: anthropic/claude-sonnet-4-5"));
        assert!(!out.document.contains("model: sonnet"));
        assert!(out.document.contains("mode: subagent"));
        assert!(out.document.contains("temperature: 0.2"), "{}", out.document);
        assert!(
            out.warnings.is_empty(),
            "expected override is silent: {:?}",
            out.warnings
        );
    }

    #[test]
    fn agent_index_rejects_bad_literals() {
        for doc in [
            "---\nname: a\ndescription: d\nmetadata:\n  opencode.mode: pilot\n---\n",
            "---\nname: a\ndescription: d\nmetadata:\n  opencode.temperature: warm\n---\n",
            "---\nname: a\ndescription: d\nmetadata:\n  opencode.steps: few\n---\n",
        ] {
            let parsed = crate::skill::AgentFrontmatter::parse_doc(doc, Path::new("a.md")).unwrap();
            assert!(
                OpenCodeVendor
                    .agent_index(&parsed, "p", &RenderContext::default())
                    .is_err(),
                "{doc}"
            );
        }
    }

    #[test]
    fn agent_index_drops_invalid_color_with_warning() {
        let doc = "---\nname: a\ndescription: d\nmetadata:\n  opencode.color: not-a-color\n---\nbody\n";
        let parsed = crate::skill::AgentFrontmatter::parse_doc(doc, Path::new("a.md")).unwrap();
        let out = OpenCodeVendor
            .agent_index(&parsed, "p", &RenderContext::default())
            .unwrap()
            .unwrap();
        assert!(!out.document.contains("color:"), "{}", out.document);
        assert_eq!(out.warnings.len(), 1, "{:?}", out.warnings);
        assert!(out.warnings[0].contains("color"), "{:?}", out.warnings);
    }

    #[test]
    fn agent_index_drops_non_positive_steps_with_warning() {
        for steps in ["0", "-1"] {
            let doc = format!("---\nname: a\ndescription: d\nmetadata:\n  opencode.steps: \"{steps}\"\n---\nbody\n");
            let parsed = crate::skill::AgentFrontmatter::parse_doc(&doc, Path::new("a.md")).unwrap();
            let out = OpenCodeVendor
                .agent_index(&parsed, "p", &RenderContext::default())
                .unwrap()
                .unwrap();
            assert!(!out.document.contains("steps:"), "{steps}: {}", out.document);
            assert_eq!(out.warnings.len(), 1, "{steps}: {:?}", out.warnings);
            assert!(out.warnings[0].contains("steps"), "{steps}: {:?}", out.warnings);
        }
    }

    /// A `steps` value that is a positive `i64` but exceeds
    /// `Number.MAX_SAFE_INTEGER` still fails OpenCode's own `PositiveInt`
    /// schema (effect's `isInt` is `Number.isSafeInteger`), so grim must
    /// drop it too, not just non-positive values.
    #[test]
    fn agent_index_drops_unsafe_integer_steps_with_warning() {
        let doc = "---\nname: a\ndescription: d\nmetadata:\n  opencode.steps: \"9007199254740992\"\n---\nbody\n";
        let parsed = crate::skill::AgentFrontmatter::parse_doc(doc, Path::new("a.md")).unwrap();
        let out = OpenCodeVendor
            .agent_index(&parsed, "p", &RenderContext::default())
            .unwrap()
            .unwrap();
        assert!(!out.document.contains("steps:"), "{}", out.document);
        assert_eq!(out.warnings.len(), 1, "{:?}", out.warnings);
        assert!(out.warnings[0].contains("safe integer"), "{:?}", out.warnings);
    }

    /// The registry-fetched `opencode.color` literal reaches a
    /// `tracing::warn!` line unescaped otherwise — a bidi/control-character
    /// value must not survive into the warning raw.
    #[test]
    fn agent_index_escapes_control_chars_in_invalid_color_warning() {
        let doc = "---\nname: a\ndescription: d\nmetadata:\n  opencode.color: \"not\u{202e}color\"\n---\nbody\n";
        let parsed = crate::skill::AgentFrontmatter::parse_doc(doc, Path::new("a.md")).unwrap();
        let out = OpenCodeVendor
            .agent_index(&parsed, "p", &RenderContext::default())
            .unwrap()
            .unwrap();
        assert_eq!(out.warnings.len(), 1, "{:?}", out.warnings);
        assert!(!out.warnings[0].contains('\u{202e}'), "{:?}", out.warnings);
        assert!(out.warnings[0].contains("\\u{202e}"), "{:?}", out.warnings);
    }

    #[test]
    fn agent_index_keeps_valid_hex_color_and_positive_steps() {
        let doc = "---\nname: a\ndescription: d\nmetadata:\n  opencode.color: \"#FF5733\"\n  opencode.steps: \"3\"\n---\nbody\n";
        let parsed = crate::skill::AgentFrontmatter::parse_doc(doc, Path::new("a.md")).unwrap();
        let out = OpenCodeVendor
            .agent_index(&parsed, "p", &RenderContext::default())
            .unwrap()
            .unwrap();
        // Exact bytes, not just `contains` — pins the commit-message claim
        // that a valid `color`/`steps` pair renders unchanged (`steps`
        // precedes `color` because `OPENCODE_AGENT_FIELDS` declares it
        // first; `append_lifted` preserves registry order, not frontmatter
        // order). `serde_yaml` single-quotes `#FF5733` because a bare `#`
        // opens a YAML comment.
        assert_eq!(
            out.document,
            "---\ndescription: d\nsteps: 3\ncolor: '#FF5733'\n---\n\
             <!-- generated by grim from p; edits will be overwritten -->\nbody\n"
        );
        assert!(out.warnings.is_empty(), "{:?}", out.warnings);
    }

    #[test]
    fn agent_index_keeps_valid_theme_color() {
        let doc = "---\nname: a\ndescription: d\nmetadata:\n  opencode.color: primary\n---\nbody\n";
        let parsed = crate::skill::AgentFrontmatter::parse_doc(doc, Path::new("a.md")).unwrap();
        let out = OpenCodeVendor
            .agent_index(&parsed, "p", &ctx_format(Some(FormatGeneration::V1)))
            .unwrap()
            .unwrap();
        assert!(out.document.contains("color: primary"), "{}", out.document);
        assert!(out.warnings.is_empty(), "{:?}", out.warnings);
    }

    /// Principle 9's self-heal contract (`adr_render_layout_stability.md`):
    /// re-materializing must leave `status` not-modified, which requires
    /// `agent_index` to be a pure function of its input — the same gap
    /// Copilot, Codex, Cursor, Gemini and Antigravity each already pin with
    /// their own `agent_index_is_deterministic`. Covers both the keep path
    /// (valid `color`/`steps` survive) and the drop path (an invalid
    /// `steps` is dropped with a warning both times, not just once).
    #[test]
    fn agent_index_is_deterministic() {
        let valid = "---\nname: a\ndescription: d\nmetadata:\n  opencode.color: \"#FF5733\"\n  opencode.steps: \"3\"\n---\nbody\n";
        let parsed = crate::skill::AgentFrontmatter::parse_doc(valid, Path::new("a.md")).unwrap();
        let a = OpenCodeVendor
            .agent_index(&parsed, "p", &RenderContext::default())
            .unwrap()
            .unwrap();
        let b = OpenCodeVendor
            .agent_index(&parsed, "p", &RenderContext::default())
            .unwrap()
            .unwrap();
        assert_eq!(a.document, b.document, "regeneration must be byte-identical");
        assert_eq!(a.warnings, b.warnings, "warnings must be byte-identical");

        let dropped = "---\nname: a\ndescription: d\nmetadata:\n  opencode.steps: \"0\"\n---\nbody\n";
        let parsed = crate::skill::AgentFrontmatter::parse_doc(dropped, Path::new("a.md")).unwrap();
        let a = OpenCodeVendor
            .agent_index(&parsed, "p", &RenderContext::default())
            .unwrap()
            .unwrap();
        let b = OpenCodeVendor
            .agent_index(&parsed, "p", &RenderContext::default())
            .unwrap()
            .unwrap();
        assert_eq!(
            a.document, b.document,
            "regeneration must be byte-identical on the drop path too"
        );
        assert_eq!(
            a.warnings, b.warnings,
            "the drop warning must not duplicate or vary across renders"
        );
    }

    #[test]
    fn mcp_entry_oauth_is_projected_losslessly_or_skipped() {
        let entry = |oauth: &str| {
            let d = crate::oci::mcp::McpDescriptor::from_toml_str(&format!(
                "description = \"d\"\n[server]\ntransport = \"http\"\nurl = \"https://x\"\n[server.oauth]\n{oauth}"
            ))
            .unwrap();
            OpenCodeVendor.mcp_entry(ConfigScope::Project, "m", &d).map(|(_, v)| v)
        };
        // Every mappable field set: written, scopes space-joined, `${VAR}`
        // translated to OpenCode's `{env:VAR}`.
        let full = entry("client_id = \"${CID}\"\nscopes = [\"read\", \"write\"]\ncallback_port = 43110").unwrap();
        assert_eq!(
            full["oauth"],
            serde_json::json!({"clientId": "{env:CID}", "scope": "read write", "callbackPort": 43110})
        );
        // Only the fields the descriptor sets are written.
        assert_eq!(
            entry("client_id = \"c\"").unwrap()["oauth"],
            serde_json::json!({"clientId": "c"})
        );
        // An empty block projects nothing and is never a reason to skip.
        assert!(entry("").unwrap().get("oauth").is_none());
        // A pinned metadata URL has no OpenCode target: skip, never drop it.
        assert!(entry("client_id = \"c\"\nauth_server_metadata_url = \"https://auth/.well-known/x\"").is_none());
        // OpenCode rejects port 0 (1..=65535), which would break its whole config.
        assert!(entry("callback_port = 0").is_none());
    }

    #[test]
    fn mcp_entry_plain_remote_writes_no_oauth_key() {
        let plain = crate::oci::mcp::McpDescriptor::from_toml_str(
            "description = \"d\"\n[server]\ntransport = \"http\"\nurl = \"https://x\"",
        )
        .unwrap();
        let (_, v) = OpenCodeVendor.mcp_entry(ConfigScope::Project, "m", &plain).unwrap();
        assert!(v.get("oauth").is_none());
    }

    #[test]
    fn mcp_entry_ws_transport_is_declined() {
        let d = crate::oci::mcp::McpDescriptor::from_toml_str(
            "description = \"d\"\n[server]\ntransport = \"ws\"\nurl = \"wss://x/socket\"",
        )
        .unwrap();
        assert!(
            OpenCodeVendor.mcp_entry(ConfigScope::Project, "m", &d).is_none(),
            "no ws transport in OpenCode's mcp schema — decline, never a broken remote entry"
        );
    }

    #[test]
    fn mcp_entry_projects_timeout_and_cwd_drops_foreign_refinements() {
        let d = crate::oci::mcp::McpDescriptor::from_toml_str(
            "description = \"d\"\n[server]\ntransport = \"stdio\"\ncommand = \"grim\"\ntimeout = 7000\ncwd = \"./srv\"\nalways_load = true\n",
        )
        .unwrap();
        let (_, value) = OpenCodeVendor.mcp_entry(ConfigScope::Project, "m", &d).unwrap();
        assert_eq!(value["timeout"], 7000, "timeout is native for both types");
        assert_eq!(value["cwd"], "./srv", "cwd is native for local servers");
        assert!(
            value.get("always_load").is_none() && value.get("alwaysLoad").is_none(),
            "always_load has no OpenCode equivalent: {value}"
        );
    }

    #[test]
    fn global_agents_root_resolution_order() {
        use std::path::PathBuf;
        assert_eq!(
            global_agents_root(Some(PathBuf::from("/custom/oc")), Some(PathBuf::from("/xdg"))),
            Some(PathBuf::from("/custom/oc/agents")),
            "OPENCODE_CONFIG_DIR wins when set"
        );
        assert_eq!(
            global_agents_root(None, Some(PathBuf::from("/xdg"))),
            Some(PathBuf::from("/xdg/opencode/agents"))
        );
        assert_eq!(global_agents_root(None, None), None);
    }

    #[test]
    fn agent_path_project_scope() {
        assert_eq!(
            OpenCodeVendor.agent_path(Path::new("/w"), ConfigScope::Project, "rev"),
            PathBuf::from("/w/.opencode/agents/rev.md")
        );
    }

    #[test]
    fn own_namespace_rule_key_warns() {
        let doc = "---\nmetadata:\n  opencode.future: \"x\"\n---\nbody\n";
        let parsed = RuleFrontmatter::parse_doc(doc, Path::new("r.md")).unwrap();
        let out = OpenCodeVendor
            .rule_index(&parsed, ConfigScope::Project, "p", &RenderContext::default())
            .unwrap()
            .unwrap();
        assert_eq!(out.warnings.len(), 1);
        assert!(out.warnings[0].contains("opencode.future"));
    }

    #[test]
    fn the_external_skills_flag_stops_opencode_reading_the_pool() {
        assert!(reads_pool_from(false));
        assert!(!reads_pool_from(true));
    }

    /// Every key by pointer, value type and scope, in the list's order.
    #[test]
    fn settings_rows_match_the_key_list() {
        use crate::install::vendor::SettingsScopes::GlobalOnly;
        use crate::install::vendor::SettingsValueType as Ty;

        let rows: Vec<_> = OpenCodeVendor
            .settings_fields()
            .iter()
            .map(|field| (field.pointer, field.ty, field.scopes))
            .collect();
        assert_eq!(
            rows,
            vec![
                ("/model", Ty::String, GlobalOnly),
                ("/small_model", Ty::String, GlobalOnly),
                ("/default_agent", Ty::String, GlobalOnly),
                ("/autoupdate", Ty::OneOf(&[Ty::Bool, Ty::Enum(&["notify"])]), GlobalOnly),
                ("/snapshot", Ty::Bool, GlobalOnly),
                ("/compaction/auto", Ty::Bool, GlobalOnly),
                ("/compaction/prune", Ty::Bool, GlobalOnly),
                ("/permission", Ty::Enum(&["allow", "ask", "deny"]), GlobalOnly),
                (
                    "/permission/<tool>",
                    Ty::OneOf(&[
                        Ty::Enum(&["allow", "ask", "deny"]),
                        Ty::EnumMap(&["allow", "ask", "deny"])
                    ]),
                    GlobalOnly
                ),
                ("/share", Ty::Enum(&["manual", "disabled"]), GlobalOnly),
            ]
        );
    }

    /// `auto` stays out of the value set, so a package cannot share sessions.
    #[test]
    fn settings_document_checks_each_value_type() {
        use crate::oci::settings::SettingsDocument;

        for value in ["manual", "disabled"] {
            let good = format!("description = \"d\"\n[opencode]\nshare = \"{value}\"\n");
            let (document, _) = SettingsDocument::from_toml_str_with_requires(&good).unwrap();
            assert_eq!(
                serde_json::Value::Object(document.vendors["opencode"].clone()),
                serde_json::json!({"share": value})
            );
        }
        for bad in ["share = \"auto\"", "share = \"Manual\"", "share = false"] {
            let text = format!("description = \"d\"\n[opencode]\n{bad}\n");
            assert!(SettingsDocument::from_toml_str_with_requires(&text).is_err(), "{bad}");
        }
    }

    /// The list of tools closes the map, and only that one row has a map.
    #[test]
    fn settings_permission_map_closes_on_the_tool_list() {
        let closed: Vec<_> = OpenCodeVendor
            .settings_fields()
            .iter()
            .filter_map(|field| field.map_keys.map(|keys| (field.pointer, keys)))
            .collect();
        assert_eq!(
            closed,
            vec![(
                "/permission/<tool>",
                [
                    "read",
                    "edit",
                    "glob",
                    "grep",
                    "bash",
                    "task",
                    "todowrite",
                    "skill",
                    "lsp",
                    "question",
                    "webfetch",
                    "websearch",
                    "external_directory",
                    "doom_loop",
                ]
                .as_slice()
            )]
        );
    }

    #[test]
    fn settings_rows_narrow_no_scope_and_require_nothing() {
        for field in OpenCodeVendor.settings_fields() {
            assert_eq!(field.project_values, None, "{}", field.pointer);
            assert!(!field.required_by_client, "{}", field.pointer);
        }
    }

    /// `opencode.json` in a workspace is tracked, whichever spelling exists.
    #[test]
    fn settings_path_has_no_answer_at_project_scope() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("opencode.json"), "{}\n").unwrap();
        assert_eq!(
            opencode_config::config_path_for_scope(tmp.path(), ConfigScope::Project),
            Some(tmp.path().join("opencode.json")),
            "the control: a project file exists"
        );
        assert_eq!(
            OpenCodeVendor.settings_config_path(tmp.path(), ConfigScope::Project),
            None
        );
    }

    /// One file, one resolution: `OPENCODE_CONFIG`, the XDG directory and the
    /// `.jsonc` preference all come from what rules and MCP already use.
    #[test]
    fn settings_share_the_global_config_file() {
        let w = Path::new("/w");
        let settings = OpenCodeVendor.settings_config_path(w, ConfigScope::Global);
        assert_eq!(settings, opencode_config::config_path_for_scope(w, ConfigScope::Global));
        assert_eq!(settings, OpenCodeVendor.mcp_config_path(w, ConfigScope::Global));
    }

    #[test]
    fn settings_format_is_json() {
        assert_eq!(
            OpenCodeVendor.settings_config_format(),
            crate::install::vendor::McpConfigFormat::Json
        );
    }
}
