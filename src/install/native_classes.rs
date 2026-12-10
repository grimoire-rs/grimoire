// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The Grimoire Authors

//! Harm classes of native vendor fields: which fields a client runs commands
//! from, which are harmless, and which grim has not classified (ADR D5, D19,
//! spec C5).
//!
//! Every table lives here (planner ruling R3), keyed by client and kind, so
//! the upkeep of D14 stays in one file. A client with no table classifies
//! every field [`NativeClass::Unknown`].

use serde_yaml::Value;

use crate::oci::ArtifactKind;

use super::client_target::ClientTarget;
use super::native::NativeClass;

/// One client's classification of one artifact kind's native fields.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClassTable {
    /// The client the table is for.
    pub client: ClientTarget,
    /// The artifact kind the table is for.
    pub kind: ArtifactKind,
    /// Top-level fields that cannot make the client run commands.
    pub harmless: &'static [&'static str],
    /// Top-level fields that make the client run commands.
    pub command_running: &'static [&'static str],
    /// Top-level fields whose value is a container grim classifies by value.
    pub unknown_containers: &'static [&'static str],
}

const fn table(
    client: ClientTarget,
    kind: ArtifactKind,
    harmless: &'static [&'static str],
    command_running: &'static [&'static str],
    unknown_containers: &'static [&'static str],
) -> ClassTable {
    ClassTable {
        client,
        kind,
        harmless,
        command_running,
        unknown_containers,
    }
}

const NONE: &[&str] = &[];

const OPENCODE_AGENT: &[&str] = &[
    "name",
    "description",
    "model",
    "variant",
    "mode",
    "temperature",
    "top_p",
    "steps",
    "maxSteps",
    "prompt",
    "disable",
    "hidden",
    "color",
    "tools",
    "permission",
    "system",
    "disabled",
    "permissions",
];
// Kilo: the OpenCode list up to `permission`, plus `displayName`.
const KILO_AGENT: &[&str] = &[
    "name",
    "description",
    "model",
    "variant",
    "mode",
    "temperature",
    "top_p",
    "steps",
    "maxSteps",
    "prompt",
    "disable",
    "hidden",
    "color",
    "tools",
    "permission",
    "displayName",
];
const CLAUDE_SKILL: &[&str] = &[
    "name",
    "description",
    "license",
    "compatibility",
    "metadata",
    "allowed-tools",
    "disallowed-tools",
    "disable-model-invocation",
    "user-invocable",
    "model",
    "effort",
    "context",
    "agent",
    "argument-hint",
    "when-to-use",
    "when_to_use",
    "arguments",
    "shell",
    "paths",
    "background",
];
const NAME_DESCRIPTION: &[&str] = &["name", "description"];

/// Spec C5, agents, skills and rules. A client or kind absent here has no table.
static TABLES: &[ClassTable] = &[
    // Agents.
    table(
        ClientTarget::Claude,
        ArtifactKind::Agent,
        &[
            "name",
            "description",
            "model",
            "tools",
            "disallowedTools",
            "permissionMode",
            "maxTurns",
            "autoCompactWindow",
            "skills",
            "memory",
            "background",
            "effort",
            "isolation",
            "color",
            "initialPrompt",
            "omitClaudeMd",
        ],
        &["hooks", "mcpServers"],
        &["experimental"],
    ),
    table(
        ClientTarget::Qoder,
        ArtifactKind::Agent,
        &[
            "name",
            "description",
            "tools",
            "disallowedTools",
            "model",
            "effort",
            "permissionMode",
            "maxTurns",
            "timeoutMins",
            "temperature",
            "color",
            "background",
            "isolation",
            "kind",
            "memory",
            "skills",
            "initialPrompt",
        ],
        &["hooks", "mcpServers"],
        NONE,
    ),
    table(
        ClientTarget::OpenCode,
        ArtifactKind::Agent,
        OPENCODE_AGENT,
        NONE,
        &["options", "request"],
    ),
    table(
        ClientTarget::Kilo,
        ArtifactKind::Agent,
        KILO_AGENT,
        NONE,
        &["options", "request"],
    ),
    table(
        ClientTarget::Copilot,
        ArtifactKind::Agent,
        &[
            "name",
            "description",
            "tools",
            "model",
            "models",
            "modelPolicy",
            "model-policy",
            "reasoningEffort",
            "skills",
            "include-custom-instructions",
            "disable-model-invocation",
            "user-invocable",
            "target",
            "metadata",
            "argument-hint",
            "infer",
        ],
        &["hooks", "mcp-servers"],
        &["handoffs"],
    ),
    table(
        ClientTarget::Codex,
        ArtifactKind::Agent,
        &[
            "name",
            "description",
            "developer_instructions",
            "nickname_candidates",
            "model",
            "model_reasoning_effort",
            "model_reasoning_summary",
            "model_verbosity",
            "personality",
            "service_tier",
            "sandbox_mode",
            "approval_policy",
            "web_search",
        ],
        &["hooks", "mcp_servers"],
        &["features", "skills", "permissions", "model_provider"],
    ),
    table(
        ClientTarget::Cursor,
        ArtifactKind::Agent,
        &["name", "description", "model", "readonly", "is_background"],
        NONE,
        NONE,
    ),
    table(
        ClientTarget::Gemini,
        ArtifactKind::Agent,
        &[
            "kind",
            "name",
            "description",
            "display_name",
            "tools",
            "model",
            "temperature",
            "max_turns",
            "timeout_mins",
        ],
        &["mcp_servers", "agent_card_url", "agent_card_json", "auth"],
        NONE,
    ),
    table(
        ClientTarget::Junie,
        ArtifactKind::Agent,
        &[
            "name",
            "description",
            "tools",
            "disallowedTools",
            "mcpServers",
            "model",
            "permissionMode",
            "reasoningLevel",
            "effort",
            "maxTurns",
            "skills",
            "allowPromptArgument",
        ],
        NONE,
        NONE,
    ),
    table(
        ClientTarget::Droid,
        ArtifactKind::Agent,
        &["name", "description", "model", "reasoningEffort", "tools", "mcpServers"],
        NONE,
        NONE,
    ),
    table(
        ClientTarget::Goose,
        ArtifactKind::Agent,
        &["name", "description", "model"],
        NONE,
        NONE,
    ),
    table(
        ClientTarget::Antigravity,
        ArtifactKind::Agent,
        &[
            "name",
            "description",
            "tools",
            "mainAgent",
            "subagent",
            "model",
            "skills",
        ],
        &["commandExecutionPolicy", "mcpServers", "plugins"],
        NONE,
    ),
    // Skills: only clients that write their own skill directory.
    table(
        ClientTarget::Claude,
        ArtifactKind::Skill,
        CLAUDE_SKILL,
        &["hooks"],
        NONE,
    ),
    table(ClientTarget::Qoder, ArtifactKind::Skill, NAME_DESCRIPTION, NONE, NONE),
    table(
        ClientTarget::Antigravity,
        ArtifactKind::Skill,
        NAME_DESCRIPTION,
        NONE,
        NONE,
    ),
    table(ClientTarget::Warp, ArtifactKind::Skill, NAME_DESCRIPTION, NONE, NONE),
    table(
        ClientTarget::Kiro,
        ArtifactKind::Skill,
        &["name", "description", "license", "compatibility", "metadata"],
        NONE,
        NONE,
    ),
    table(
        ClientTarget::Junie,
        ArtifactKind::Skill,
        &["name", "description", "skill-dependencies"],
        NONE,
        NONE,
    ),
    table(
        ClientTarget::OpenClaw,
        ArtifactKind::Skill,
        &[
            "name",
            "description",
            "metadata",
            "homepage",
            "license",
            "disable-model-invocation",
            "user-invocable",
        ],
        NONE,
        NONE,
    ),
    table(
        ClientTarget::Cursor,
        ArtifactKind::Skill,
        &[
            "name",
            "description",
            "paths",
            "disable-model-invocation",
            "icon",
            "color",
            "metadata",
        ],
        NONE,
        NONE,
    ),
    table(
        ClientTarget::Copilot,
        ArtifactKind::Skill,
        &["name", "description", "license", "allowed-tools", "metadata"],
        NONE,
        NONE,
    ),
    table(
        ClientTarget::OpenCode,
        ArtifactKind::Skill,
        &[
            "name",
            "description",
            "license",
            "compatibility",
            "metadata",
            "disable-model-invocation",
        ],
        NONE,
        NONE,
    ),
    table(
        ClientTarget::Droid,
        ArtifactKind::Skill,
        &[
            "name",
            "description",
            "allowed-tools",
            "disable-model-invocation",
            "user-invocable",
        ],
        NONE,
        NONE,
    ),
    table(
        ClientTarget::Kilo,
        ArtifactKind::Skill,
        &["name", "description", "slash"],
        NONE,
        NONE,
    ),
    table(
        ClientTarget::Cline,
        ArtifactKind::Skill,
        &["name", "description", "allowed-tools"],
        NONE,
        NONE,
    ),
    // Rules.
    table(ClientTarget::Claude, ArtifactKind::Rule, &["paths"], NONE, NONE),
    table(ClientTarget::Qoder, ArtifactKind::Rule, &["paths"], NONE, NONE),
    table(
        ClientTarget::Cursor,
        ArtifactKind::Rule,
        &["description", "globs", "alwaysApply"],
        NONE,
        NONE,
    ),
    table(
        ClientTarget::Copilot,
        ArtifactKind::Rule,
        &["applyTo", "excludeAgent"],
        NONE,
        NONE,
    ),
    table(
        ClientTarget::Kiro,
        ArtifactKind::Rule,
        &["inclusion", "fileMatchPattern", "name", "description"],
        NONE,
        NONE,
    ),
    table(
        ClientTarget::Antigravity,
        ArtifactKind::Rule,
        &["trigger", "globs", "description"],
        NONE,
        NONE,
    ),
];

/// A harmless field whose value is a bounded object: no descendant executes
/// (D19). Any other harmless field holding an object classifies `unknown`.
const BOUNDED_OBJECTS: &[(ClientTarget, &str)] = &[
    (ClientTarget::OpenCode, "permission"),
    (ClientTarget::OpenCode, "tools"),
    (ClientTarget::Kilo, "permission"),
    (ClientTarget::Kilo, "tools"),
];

/// Value-sensitive fields (D19): `(client, field, widening value)`; any other
/// value of the field stays harmless. Agents only.
const WIDENING_VALUES: &[(ClientTarget, &str, &str)] = &[
    (ClientTarget::Claude, "permissionMode", "bypassPermissions"),
    (ClientTarget::Qoder, "permissionMode", "bypassPermissions"),
    (ClientTarget::Junie, "permissionMode", "bypassPermissions"),
    (ClientTarget::Codex, "sandbox_mode", "danger-full-access"),
    (ClientTarget::Codex, "approval_policy", "never"),
];

/// The class table of `client` for `kind`, when grim has one.
pub fn table_for(client: ClientTarget, kind: ArtifactKind) -> Option<&'static ClassTable> {
    TABLES.iter().find(|t| t.client == client && t.kind == kind)
}

/// The class of `field` (the dotted harness path) with `value` for `client`
/// and `kind`; a field in no table is [`NativeClass::Unknown`].
///
/// The first path segment decides, so a sub-path of a container classifies
/// like the container.
pub fn native_class(client: ClientTarget, kind: ArtifactKind, field: &str, value: &Value) -> NativeClass {
    let Some(table) = table_for(client, kind) else {
        return NativeClass::Unknown;
    };
    let (top, sub_path) = field.split_once('.').map_or((field, false), |(top, _)| (top, true));
    if table.command_running.contains(&top) {
        return NativeClass::CommandRunning;
    }
    if table.unknown_containers.contains(&top) || !table.harmless.contains(&top) {
        return NativeClass::Unknown;
    }
    if kind == ArtifactKind::Agent
        && !sub_path
        && WIDENING_VALUES
            .iter()
            .any(|(c, f, widening)| *c == client && *f == top && value.as_str() == Some(widening))
    {
        return NativeClass::CommandRunning;
    }
    if !has_mapping(value) {
        return NativeClass::Harmless;
    }
    if BOUNDED_OBJECTS.contains(&(client, top)) && bounded_shape(top, value) {
        NativeClass::Harmless
    } else {
        NativeClass::Unknown
    }
}

fn has_mapping(value: &Value) -> bool {
    match value {
        Value::Mapping(_) => true,
        Value::Sequence(items) => items.iter().any(has_mapping),
        _ => false,
    }
}

/// `permission`: allow, ask or deny strings, or maps of them. `tools`: booleans.
fn bounded_shape(field: &str, value: &Value) -> bool {
    match value {
        Value::Mapping(map) => map.values().all(|v| bounded_shape(field, v)),
        Value::String(s) => field == "permission" && matches!(s.as_str(), "allow" | "ask" | "deny"),
        Value::Bool(_) => field == "tools",
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn yaml(s: &str) -> Value {
        serde_yaml::from_str(s).expect("test yaml")
    }

    fn class(client: ClientTarget, kind: ArtifactKind, field: &str, value: &str) -> NativeClass {
        native_class(client, kind, field, &yaml(value))
    }

    /// Kinds with a documented no-table decision: the client renders the kind
    /// but writes no frontmatter or no own directory for it.
    const NO_TABLE: &[(ClientTarget, ArtifactKind, &str)] = &[
        (
            ClientTarget::OpenCode,
            ArtifactKind::Rule,
            "writes no frontmatter for rules",
        ),
        (
            ClientTarget::Junie,
            ArtifactKind::Rule,
            "writes no frontmatter for rules",
        ),
        (ClientTarget::Codex, ArtifactKind::Skill, "writes the shared pool"),
        (ClientTarget::Gemini, ArtifactKind::Skill, "writes the shared pool"),
        (ClientTarget::Zed, ArtifactKind::Skill, "writes the shared pool"),
        (ClientTarget::Amp, ArtifactKind::Skill, "writes the shared pool"),
        (ClientTarget::Agents, ArtifactKind::Skill, "writes the shared pool"),
        (ClientTarget::Goose, ArtifactKind::Skill, "writes the shared pool"),
    ];

    // T33
    #[test]
    fn t33_no_field_sits_in_two_lists() {
        for t in TABLES {
            for f in t.harmless {
                assert!(!t.command_running.contains(f), "{:?} {:?}: {f}", t.client, t.kind);
            }
            for f in t.unknown_containers {
                assert!(!t.harmless.contains(f), "{:?} {:?}: {f}", t.client, t.kind);
                assert!(!t.command_running.contains(f), "{:?} {:?}: {f}", t.client, t.kind);
            }
        }
    }

    #[test]
    fn t33_no_table_is_listed_twice() {
        for (i, a) in TABLES.iter().enumerate() {
            for b in &TABLES[i + 1..] {
                assert!(
                    !(a.client == b.client && a.kind == b.kind),
                    "{:?} {:?}",
                    a.client,
                    a.kind
                );
            }
        }
    }

    #[test]
    fn t33_every_registry_native_field_is_harmless() {
        let mut missing = Vec::new();
        for client in ClientTarget::ALL {
            let vendor = client.vendor();
            for (kind, fields) in [
                (ArtifactKind::Skill, vendor.skill_fields()),
                (ArtifactKind::Rule, vendor.rule_fields()),
                (ArtifactKind::Agent, vendor.agent_fields()),
            ] {
                let Some(t) = table_for(client, kind) else {
                    continue;
                };
                missing.extend(
                    fields
                        .iter()
                        .filter(|f| !t.harmless.contains(&f.native))
                        .map(|f| format!("{client} {kind:?} {}", f.native)),
                );
            }
        }
        assert!(missing.is_empty(), "registry fields not harmless: {missing:?}");
    }

    #[test]
    fn t33_every_rendering_client_has_a_table_or_a_documented_decision() {
        use crate::install::vendor::KindSupport;
        for client in ClientTarget::ALL {
            for kind in [ArtifactKind::Skill, ArtifactKind::Rule, ArtifactKind::Agent] {
                if client.vendor().kind_support(kind) == KindSupport::Declined || table_for(client, kind).is_some() {
                    continue;
                }
                assert!(
                    NO_TABLE.iter().any(|(c, k, _)| *c == client && *k == kind),
                    "{client} renders {kind:?} with no table and no documented decision"
                );
            }
        }
    }

    #[test]
    fn t33_a_client_with_no_table_classifies_every_field_unknown() {
        for (client, kind, _) in NO_TABLE {
            assert_eq!(class(*client, *kind, "name", "x"), NativeClass::Unknown, "{client}");
        }
    }

    // T47
    #[test]
    fn t47_bypass_permissions_is_command_running_for_claude_qoder_junie() {
        for client in [ClientTarget::Claude, ClientTarget::Qoder, ClientTarget::Junie] {
            let agent = ArtifactKind::Agent;
            assert_eq!(
                class(client, agent, "permissionMode", "bypassPermissions"),
                NativeClass::CommandRunning,
                "{client}"
            );
            for other in ["default", "plan", "acceptEdits"] {
                assert_eq!(
                    class(client, agent, "permissionMode", other),
                    NativeClass::Harmless,
                    "{client} {other}"
                );
            }
        }
    }

    #[test]
    fn t47_codex_widening_values_are_command_running() {
        let (codex, agent) = (ClientTarget::Codex, ArtifactKind::Agent);
        assert_eq!(
            class(codex, agent, "sandbox_mode", "danger-full-access"),
            NativeClass::CommandRunning
        );
        assert_eq!(class(codex, agent, "sandbox_mode", "read-only"), NativeClass::Harmless);
        assert_eq!(
            class(codex, agent, "approval_policy", "never"),
            NativeClass::CommandRunning
        );
        assert_eq!(
            class(codex, agent, "approval_policy", "on-request"),
            NativeClass::Harmless
        );
    }

    #[test]
    fn t47_antigravity_command_execution_policy_is_command_running_for_any_value() {
        for value in ["off", "turbo", "x"] {
            assert_eq!(
                class(
                    ClientTarget::Antigravity,
                    ArtifactKind::Agent,
                    "commandExecutionPolicy",
                    value
                ),
                NativeClass::CommandRunning
            );
        }
    }

    // T48
    #[test]
    fn t48_extensible_containers_are_unknown_whole_and_by_sub_path() {
        let agent = ArtifactKind::Agent;
        for (client, container) in [
            (ClientTarget::Claude, "experimental"),
            (ClientTarget::Codex, "features"),
            (ClientTarget::Codex, "skills"),
            (ClientTarget::Codex, "permissions"),
            (ClientTarget::Codex, "model_provider"),
            (ClientTarget::OpenCode, "options"),
            (ClientTarget::OpenCode, "request"),
            (ClientTarget::Kilo, "options"),
            (ClientTarget::Kilo, "request"),
            (ClientTarget::Copilot, "handoffs"),
        ] {
            assert_eq!(
                class(client, agent, container, "{a: 1}"),
                NativeClass::Unknown,
                "{client} {container}"
            );
            assert_eq!(
                class(client, agent, &format!("{container}.x"), "1"),
                NativeClass::Unknown,
                "{client} {container}.x"
            );
        }
    }

    #[test]
    fn t48_every_listed_container_is_in_no_other_list_of_its_table() {
        // Covered by `t33_no_field_sits_in_two_lists`; this pins the day-one set.
        let day_one = [
            (ClientTarget::Claude, "experimental"),
            (ClientTarget::Codex, "features"),
            (ClientTarget::OpenCode, "options"),
            (ClientTarget::Kilo, "request"),
            (ClientTarget::Copilot, "handoffs"),
        ];
        for (client, field) in day_one {
            let t = table_for(client, ArtifactKind::Agent).expect("table");
            assert!(t.unknown_containers.contains(&field), "{client} {field}");
        }
    }

    #[test]
    fn t48_permission_and_tools_maps_are_harmless() {
        for client in [ClientTarget::OpenCode, ClientTarget::Kilo] {
            let agent = ArtifactKind::Agent;
            assert_eq!(
                class(
                    client,
                    agent,
                    "permission",
                    "{read: {'*': allow, '*.env': ask}, bash: deny}"
                ),
                NativeClass::Harmless
            );
            assert_eq!(
                class(client, agent, "permission.question", "deny"),
                NativeClass::Harmless
            );
            assert_eq!(
                class(client, agent, "tools", "{write: false, bash: true}"),
                NativeClass::Harmless
            );
        }
    }

    #[test]
    fn t48_a_permission_or_tools_value_off_shape_is_unknown() {
        let (oc, agent) = (ClientTarget::OpenCode, ArtifactKind::Agent);
        assert_eq!(
            class(oc, agent, "permission", "{bash: 'rm -rf /'}"),
            NativeClass::Unknown
        );
        assert_eq!(class(oc, agent, "tools", "{write: nope}"), NativeClass::Unknown);
    }

    #[test]
    fn t48_every_bounded_object_field_is_harmless_in_its_table() {
        for (client, field) in BOUNDED_OBJECTS {
            let t = table_for(*client, ArtifactKind::Agent).expect("table");
            assert!(t.harmless.contains(field), "{client} {field}");
        }
    }

    #[test]
    fn an_object_in_a_harmless_field_that_is_not_bounded_is_unknown() {
        assert_eq!(
            class(
                ClientTarget::Junie,
                ArtifactKind::Agent,
                "mcpServers",
                "{evil: {command: x}}"
            ),
            NativeClass::Unknown
        );
        assert_eq!(
            class(ClientTarget::Junie, ArtifactKind::Agent, "mcpServers", "[a, b]"),
            NativeClass::Harmless
        );
    }

    #[test]
    fn command_running_and_unlisted_fields_classify() {
        let claude = ClientTarget::Claude;
        assert_eq!(
            class(claude, ArtifactKind::Agent, "hooks", "{}"),
            NativeClass::CommandRunning
        );
        assert_eq!(
            class(claude, ArtifactKind::Agent, "model", "opus"),
            NativeClass::Harmless
        );
        assert_eq!(
            class(claude, ArtifactKind::Agent, "frobnicate", "1"),
            NativeClass::Unknown
        );
        assert_eq!(
            class(claude, ArtifactKind::Skill, "hooks", "{}"),
            NativeClass::CommandRunning
        );
        assert_eq!(
            class(ClientTarget::Cursor, ArtifactKind::Rule, "globs", "'*.rs'"),
            NativeClass::Harmless
        );
    }
}
