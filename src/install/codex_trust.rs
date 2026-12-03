// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The Grimoire Authors

//! Reads Codex's own `config.toml` for the two facts that decide whether a
//! registered hook runs: the `features.hooks` switch and the per-hook trust
//! record. Grim only reads this file; it never writes either.

/// Whether a Codex `config.toml` switches hooks off: `Some(true)` for
/// `[features] hooks = false`, `Some(false)` for an explicit `true`, `None`
/// when the key is absent, not a boolean, or the text does not parse.
pub fn hooks_feature_disabled(config_toml: &str) -> Option<bool> {
    let table: toml::Table = config_toml.parse().ok()?;
    let enabled = table.get("features")?.get("hooks")?.as_bool()?;
    Some(!enabled)
}

/// The Codex release whose trust record format this reader knows.
pub const KNOWN_CODEX_VERSION: &str = "0.172.0";

/// Whether Codex's recorded trust covers a registered handler.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CodexTrust {
    /// The record's hash equals the hash of the handler grim registered.
    Trusted,
    /// No record exists for the key.
    Absent,
    /// A record exists but its hash is for different handler content.
    Stale,
    /// The record is present in a shape this reader does not know.
    UnknownFormat,
}

/// What Codex's trust hash covers for one registered handler.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodexHandlerIdentity {
    pub event_label: String,
    pub matcher: Option<String>,
    pub command: String,
    pub timeout_sec: u64,
    pub is_async: bool,
    pub status_message: Option<String>,
}

// Field order is alphabetical on purpose: serde writes fields in declaration
// order and Codex hashes key-sorted JSON.
#[derive(serde::Serialize)]
struct HashedHandler<'a> {
    #[serde(rename = "async")]
    is_async: bool,
    command: &'a str,
    #[serde(rename = "statusMessage", skip_serializing_if = "Option::is_none")]
    status_message: Option<&'a str>,
    timeout: u64,
    #[serde(rename = "type")]
    kind: &'static str,
}

#[derive(serde::Serialize)]
struct HashedGroup<'a> {
    event_name: &'a str,
    hooks: [HashedHandler<'a>; 1],
    #[serde(skip_serializing_if = "Option::is_none")]
    matcher: Option<&'a str>,
}

/// `sha256:` + hex over the compact JSON Codex hashes for one handler.
pub fn handler_hash(identity: &CodexHandlerIdentity) -> String {
    use sha2::{Digest, Sha256};
    let group = HashedGroup {
        event_name: &identity.event_label,
        hooks: [HashedHandler {
            is_async: identity.is_async,
            command: &identity.command,
            status_message: identity.status_message.as_deref(),
            timeout: identity.timeout_sec,
            kind: "command",
        }],
        matcher: identity.matcher.as_deref(),
    };
    let bytes = serde_json::to_vec(&group).unwrap_or_default();
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(7 + 64);
    out.push_str("sha256:");
    for byte in digest {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

/// Compares the `hooks.state."<key>"` record in a Codex `config.toml` with the
/// hash of `registration`. Reads only that table.
pub fn trust_state(config_toml: &str, key: &str, registration: &CodexHandlerIdentity) -> CodexTrust {
    record_state(config_toml, key, &handler_hash(registration))
}

fn record_state(config_toml: &str, key: &str, hash: &str) -> CodexTrust {
    let Ok(table) = config_toml.parse::<toml::Table>() else {
        return CodexTrust::UnknownFormat;
    };
    let Some(record) = table.get("hooks").and_then(|h| h.get("state")).and_then(|s| s.get(key)) else {
        return CodexTrust::Absent;
    };
    match record.get("trusted_hash").map(toml::Value::as_str) {
        Some(Some(stored)) if stored == hash => CodexTrust::Trusted,
        Some(Some(_)) => CodexTrust::Stale,
        _ => CodexTrust::UnknownFormat,
    }
}

/// Hash of a non-command handler in the same single-handler group shape as a
/// command's, the handler's members as written with `timeout` and `async`
/// filled. Codex's own input for a non-command handler is unconfirmed.
fn native_handler_hash(label: &str, matcher: Option<&str>, handler: &serde_json::Value) -> String {
    let mut handler = handler.clone();
    if let Some(members) = handler.as_object_mut() {
        members.entry("timeout").or_insert(600.into());
        members.entry("async").or_insert(false.into());
    }
    let mut group = serde_json::json!({"event_name": label, "hooks": [handler]});
    if let Some(matcher) = matcher {
        group["matcher"] = matcher.into();
    }
    format!(
        "sha256:{}",
        super::hook_registrar::sha256_hex(&serde_json::to_vec(&group).unwrap_or_default())
    )
}

/// Events whose hooks carry no matcher in Codex's hash, even if the file has one.
const MATCHERLESS_EVENTS: [&str; 5] = [
    "PreModelRequest",
    "PostModelRequest",
    "UserPromptSubmit",
    "Stop",
    "Interrupt",
];

/// `PreToolUse` to `pre_tool_use`.
fn snake_case(event: &str) -> String {
    let mut out = String::with_capacity(event.len() + 3);
    for (i, ch) in event.chars().enumerate() {
        if ch.is_ascii_uppercase() {
            if i > 0 {
                out.push('_');
            }
            out.push(ch.to_ascii_lowercase());
        } else {
            out.push(ch);
        }
    }
    out
}

/// Trust for every handler in grim's own `hooks.json` text: `Trusted` only when
/// the file has at least one handler and each has a matching record.
/// `hooks_path` is the path as Codex displays it. `UnknownFormat` wins over
/// `Absent`/`Stale`; an unreadable `hooks.json` reads as `Absent`.
pub fn hooks_file_trust(hooks_json: &str, config_toml: &str, hooks_path: &str) -> CodexTrust {
    let Ok(doc) = serde_json::from_str::<serde_json::Value>(hooks_json) else {
        return CodexTrust::Absent;
    };
    let Some(events) = doc.get("hooks").and_then(|h| h.as_object()) else {
        return CodexTrust::Absent;
    };
    let mut worst = CodexTrust::Trusted;
    let mut seen = false;
    for (event, groups) in events {
        let label = snake_case(event);
        let matcherless = MATCHERLESS_EVENTS.contains(&event.as_str());
        for (gi, group) in groups.as_array().into_iter().flatten().enumerate() {
            let matcher = group.get("matcher").and_then(|m| m.as_str()).filter(|_| !matcherless);
            for (hi, handler) in group
                .get("hooks")
                .and_then(|h| h.as_array())
                .into_iter()
                .flatten()
                .enumerate()
            {
                let key = format!("{hooks_path}:{label}:{gi}:{hi}");
                if handler.get("type").and_then(|t| t.as_str()) == Some("mcp_tool") {
                    seen = true;
                    let hash = native_handler_hash(&label, matcher, handler);
                    match record_state(config_toml, &key, &hash) {
                        CodexTrust::Trusted => {}
                        CodexTrust::UnknownFormat => return CodexTrust::UnknownFormat,
                        other => worst = other,
                    }
                    continue;
                }
                let Some(command) = handler.get("command").and_then(|c| c.as_str()) else {
                    continue;
                };
                seen = true;
                let identity = CodexHandlerIdentity {
                    event_label: label.clone(),
                    matcher: matcher.map(str::to_owned),
                    command: command.to_owned(),
                    timeout_sec: handler
                        .get("timeout")
                        .and_then(serde_json::Value::as_u64)
                        .unwrap_or(600)
                        .max(1),
                    is_async: handler
                        .get("async")
                        .and_then(serde_json::Value::as_bool)
                        .unwrap_or(false),
                    status_message: handler.get("statusMessage").and_then(|m| m.as_str()).map(str::to_owned),
                };
                match trust_state(config_toml, &key, &identity) {
                    CodexTrust::Trusted => {}
                    CodexTrust::UnknownFormat => return CodexTrust::UnknownFormat,
                    other => worst = other,
                }
            }
        }
    }
    if seen { worst } else { CodexTrust::Absent }
}

/// [`hooks_file_trust`] over the two files on disk. `hooks_path` is Codex's own
/// spelling: `CODEX_HOME` canonicalised when set, so the caller passes the
/// resolved path. A missing `config.toml` is an empty one; any other read
/// failure is `UnknownFormat`. Only the path is ever named, never a value.
pub fn read_client_trust(hooks_path: &std::path::Path, config_path: &std::path::Path) -> CodexTrust {
    let Ok(hooks) = crate::store::read_regular::read_regular_to_string(hooks_path) else {
        return CodexTrust::Absent;
    };
    let config = match crate::store::read_regular::read_regular_to_string(config_path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(_) => return CodexTrust::UnknownFormat,
    };
    hooks_file_trust(&hooks, &config, &hooks_path.display().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn identity(command: &str) -> CodexHandlerIdentity {
        CodexHandlerIdentity {
            event_label: "pre_tool_use".to_owned(),
            matcher: Some("Bash".to_owned()),
            command: command.to_owned(),
            timeout_sec: 600,
            is_async: false,
            status_message: None,
        }
    }

    #[test]
    fn an_explicit_false_reads_as_disabled() {
        assert_eq!(hooks_feature_disabled("[features]\nhooks = false\n"), Some(true));
    }

    #[test]
    fn an_explicit_true_reads_as_enabled() {
        assert_eq!(hooks_feature_disabled("[features]\nhooks = true\n"), Some(false));
    }

    #[test]
    fn malformed_toml_reads_as_none() {
        assert_eq!(hooks_feature_disabled("[features\nhooks = false"), None);
        assert_eq!(hooks_feature_disabled("[features]\nhooks = \"no\"\n"), None);
    }

    #[test]
    fn an_absent_key_or_a_missing_table_reads_as_none() {
        assert_eq!(hooks_feature_disabled(""), None);
        assert_eq!(hooks_feature_disabled("[features]\nother = true\n"), None);
    }

    #[test]
    fn no_record_for_the_key_is_absent() {
        let key = "/home/u/.codex/hooks.json:pre_tool_use:0:0";
        assert_eq!(
            trust_state("", key, &identity("grim-hook codex PreToolUse r")),
            CodexTrust::Absent
        );
    }

    #[test]
    fn a_hash_for_another_command_is_stale() {
        let key = "/home/u/.codex/hooks.json:pre_tool_use:0:0";
        let config = format!(
            "[hooks.state.\"{key}\"]\ntrusted_hash = \"sha256:{}\"\n",
            "0".repeat(64)
        );
        assert_eq!(
            trust_state(&config, key, &identity("grim-hook codex PreToolUse r")),
            CodexTrust::Stale
        );
    }

    const FIXTURE_HOOKS: &str = include_str!("testdata/codex_trust/0.172.0.hooks.json");
    const FIXTURE_TOML: &str = include_str!("testdata/codex_trust/0.172.0.toml");
    const FIXTURE_PATH: &str = "/codex-home/hooks.json";

    #[test]
    fn the_fixture_hash_comes_out_of_the_implementation() {
        let identity = CodexHandlerIdentity {
            event_label: "pre_tool_use".to_owned(),
            matcher: Some("Bash".to_owned()),
            command: "/home/u/.grimoire/hooks/grim-hook codex PreToolUse 0000000000000000000000000000000000000000000000000000000000000000".to_owned(),
            timeout_sec: 5,
            is_async: false,
            status_message: None,
        };
        let key = "/codex-home/hooks.json:pre_tool_use:0:0";
        assert_eq!(trust_state(FIXTURE_TOML, key, &identity), CodexTrust::Trusted);
    }

    #[test]
    fn a_matching_record_trusts_the_whole_file() {
        assert_eq!(
            hooks_file_trust(FIXTURE_HOOKS, FIXTURE_TOML, FIXTURE_PATH),
            CodexTrust::Trusted
        );
    }

    #[test]
    fn no_record_or_another_hash_leaves_the_file_pending() {
        assert_eq!(hooks_file_trust(FIXTURE_HOOKS, "", FIXTURE_PATH), CodexTrust::Absent);
        let other = FIXTURE_TOML.replace("5188b542", "00000000");
        assert_eq!(hooks_file_trust(FIXTURE_HOOKS, &other, FIXTURE_PATH), CodexTrust::Stale);
    }

    #[test]
    fn a_record_in_an_unknown_shape_is_unknown_format() {
        let key = "/codex-home/hooks.json:pre_tool_use:0:0";
        let config = format!("[hooks.state.\"{key}\"]\ntrusted_hash = 42\n");
        assert_eq!(
            hooks_file_trust(FIXTURE_HOOKS, &config, FIXTURE_PATH),
            CodexTrust::UnknownFormat
        );
        assert_eq!(
            hooks_file_trust(FIXTURE_HOOKS, "[broken", FIXTURE_PATH),
            CodexTrust::UnknownFormat
        );
    }

    #[test]
    fn matcherless_events_hash_without_a_matcher() {
        let hooks = r#"{"hooks":{"Stop":[{"matcher":"x","hooks":[{"type":"command","command":"c"}]}]}}"#;
        let identity = CodexHandlerIdentity {
            event_label: "stop".to_owned(),
            matcher: None,
            command: "c".to_owned(),
            timeout_sec: 600,
            is_async: false,
            status_message: None,
        };
        let config = format!(
            "[hooks.state.\"/h:stop:0:0\"]\ntrusted_hash = \"{}\"\n",
            handler_hash(&identity)
        );
        assert_eq!(hooks_file_trust(hooks, &config, "/h"), CodexTrust::Trusted);
    }

    const MCP_HOOKS: &str = r#"{"hooks":{"Stop":[{"hooks":[{"type":"mcp_tool","server":"s","tool":"t"}]}]}}"#;
    const MCP_GROUP: &str =
        r#"{"event_name":"stop","hooks":[{"async":false,"server":"s","timeout":600,"tool":"t","type":"mcp_tool"}]}"#;

    #[test]
    fn an_mcp_tool_handler_needs_its_own_record() {
        assert_eq!(hooks_file_trust(MCP_HOOKS, "", "/h"), CodexTrust::Absent);
        let hash = format!(
            "sha256:{}",
            crate::install::hook_registrar::sha256_hex(MCP_GROUP.as_bytes())
        );
        let config = format!("[hooks.state.\"/h:stop:0:0\"]\ntrusted_hash = \"{hash}\"\n");
        assert_eq!(hooks_file_trust(MCP_HOOKS, &config, "/h"), CodexTrust::Trusted);
        let stale = config.replace("sha256:", "sha256:0");
        assert_eq!(hooks_file_trust(MCP_HOOKS, &stale, "/h"), CodexTrust::Stale);
    }
}
