// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The Grimoire Authors

//! The gate for harness fields an agent carries verbatim in its frontmatter
//! `extra` map (spec C5, C7): which of them are gated and which draw a warning.
//!
//! Only Claude and Qoder copy `extra` into their agent file as authored. Each
//! key is classified by that client's agent table; `command-running` and
//! unclassified keys are gated like a native field, known harmless keys pass.
//! A gated verbatim key is a [`NativeField`] whose `key` and `field` are both
//! the top-level key, as no `native.` metadata key names it.

use std::collections::BTreeMap;

use serde_yaml::Value;

use super::client_target::ClientTarget;
use super::native::{NativeClass, NativeField};
use super::native_classes::native_class;
use crate::oci::ArtifactKind;

fn copies_verbatim(client: ClientTarget) -> bool {
    matches!(client, ClientTarget::Claude | ClientTarget::Qoder)
}

/// The gated fields among `extra` for `client`, sorted by key: the
/// command-running or unclassified ones a verbatim copy would write.
pub fn verbatim_gated_keys(client: ClientTarget, extra: &BTreeMap<String, Value>) -> Vec<NativeField> {
    if !copies_verbatim(client) {
        return Vec::new();
    }
    // A BTreeMap iterates in key order.
    extra
        .iter()
        .filter_map(|(key, value)| {
            let class = native_class(client, ArtifactKind::Agent, key, value);
            (class != NativeClass::Harmless).then(|| NativeField {
                client,
                kind: ArtifactKind::Agent,
                key: key.clone(),
                field: key.clone(),
                class,
            })
        })
        .collect()
}

/// The build lines a verbatim copy of `extra` into `client`'s file draws, one
/// per gated key.
pub fn verbatim_warnings(client: ClientTarget, extra: &BTreeMap<String, Value>) -> Vec<String> {
    verbatim_gated_keys(client, extra)
        .into_iter()
        .map(|f| {
            format!(
                "native field {} '{}' ({}) in agent, written as authored: \
                 consumers need [options.experimental] native_keys and workspace consent",
                client.as_str(),
                f.field.escape_debug(),
                f.class.as_str()
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn extra(pairs: &[(&str, &str)]) -> BTreeMap<String, Value> {
        pairs
            .iter()
            .map(|(k, v)| {
                (
                    (*k).to_string(),
                    serde_yaml::from_str(v).expect("test value is valid yaml"),
                )
            })
            .collect()
    }

    #[test]
    fn command_running_and_unknown_keys_are_gated_sorted_by_key() {
        let map = extra(&[("mcpServers", "{}"), ("frobnicate", "x"), ("hooks", "{}")]);
        for client in [ClientTarget::Claude, ClientTarget::Qoder] {
            let gated = verbatim_gated_keys(client, &map);
            let seen: Vec<_> = gated.iter().map(|f| (f.field.as_str(), f.class)).collect();
            assert_eq!(
                seen,
                [
                    ("frobnicate", NativeClass::Unknown),
                    ("hooks", NativeClass::CommandRunning),
                    ("mcpServers", NativeClass::CommandRunning),
                ]
            );
            assert!(gated.iter().all(|f| f.key == f.field && f.client == client));
            assert!(gated.iter().all(|f| f.kind == ArtifactKind::Agent));
        }
    }

    #[test]
    fn a_harmless_key_passes() {
        let map = extra(&[("color", "blue"), ("effort", "high")]);
        assert!(verbatim_gated_keys(ClientTarget::Claude, &map).is_empty());
        assert!(verbatim_warnings(ClientTarget::Claude, &map).is_empty());
    }

    #[test]
    fn a_widening_value_of_a_harmless_key_is_gated() {
        let map = extra(&[("permissionMode", "bypassPermissions")]);
        let gated = verbatim_gated_keys(ClientTarget::Claude, &map);
        assert_eq!(gated.len(), 1);
        assert_eq!(gated[0].class, NativeClass::CommandRunning);
        assert!(verbatim_gated_keys(ClientTarget::Claude, &extra(&[("permissionMode", "plan")])).is_empty());
    }

    #[test]
    fn an_unknown_container_is_gated() {
        let gated = verbatim_gated_keys(ClientTarget::Claude, &extra(&[("experimental", "{a: 1}")]));
        assert_eq!(gated[0].class, NativeClass::Unknown);
    }

    #[test]
    fn other_clients_copy_nothing_verbatim() {
        let map = extra(&[("hooks", "{}"), ("frobnicate", "x")]);
        for client in [ClientTarget::OpenCode, ClientTarget::Copilot, ClientTarget::Codex] {
            assert!(verbatim_gated_keys(client, &map).is_empty());
            assert!(verbatim_warnings(client, &map).is_empty());
        }
    }

    #[test]
    fn a_warning_names_client_key_and_class() {
        let lines = verbatim_warnings(ClientTarget::Qoder, &extra(&[("hooks", "{}"), ("color", "red")]));
        assert_eq!(lines.len(), 1);
        assert!(lines[0].starts_with("native field qoder 'hooks' (command-running) in agent"));
        assert!(lines[0].contains("native_keys and workspace consent"));
    }
}
