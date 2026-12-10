// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The Grimoire Authors

//! `grim install` output.
//!
//! Plain format: 4-column table (Kind | Name | Target | Status), plus a fifth
//! `Armed` column only when a `hook` row is present — so hook-free output is
//! unchanged. The Target cell is `—` when nothing was written (every selected
//! client declined the kind); the Armed cell is `—` for every kind but `hook`.
//!
//! JSON format: `{"items": [...], "settings_changes": [...], "abandoned_entries": [...]}` where each item
//! is a `{kind, name, target, status, armed}` object (uniform `items` envelope,
//! per subsystem-cli-api.md). `target` is `null` when no client wrote a file
//! (every selected client declined the kind). `settings_changes` is always
//! present, `[]` when no settings value moved, and sits at the top level
//! because an orphan removal has no row. `abandoned_entries` is always present
//! and serialized last, `[]` when nothing was left behind: the shared-config
//! entries (an adopted MCP entry, a settings value) the pass stopped recording
//! but left in the user's file, each `{path, pointer, element}` as in the
//! `update` report. Plain output names each on stderr.
//!
//! ## Why the row names what a hook armed (S-002)
//!
//! Arming a hook is the most consequential thing `grim install` does: it grants
//! a published artifact the ability to run on every matching tool call. The
//! generic `installed` row said only that a file appeared, so the single moment
//! the user is told about that grant did not say **what** gained it, **on which
//! client**, or **at which tier** — and tier is the whole vocabulary of how much
//! the hook may do (`observer` cannot alter anything; `mutator` rewrites the
//! call).
//!
//! `armed` is **always present and `null`** for every non-hook kind rather than
//! skipped: `skip_serializing_if` is banned in `src/api/` because an absent key
//! cannot be told apart from an older grim. For a hook it is a possibly-empty
//! array — `[]` means the hook installed but armed nowhere, which is a different
//! fact from `null` (not applicable).
//!
//! The values come from the dispatch table, the same machine-local arming
//! authority `grim status` and `grim hook list` read. That is deliberate: a
//! third *derivation* of the arming gates is how three commands come to
//! disagree about one hook, so this is a third *consumer* of one source.

use std::io::{self, Write};
use std::path::PathBuf;

use serde::{Serialize, Serializer};

use crate::api::settings_report::SettingsChange;
use crate::cli::printer::{Printable, print_table};
use crate::install::uninstall::AbandonedEntry;
use crate::oci::ArtifactKind;

use super::artifact_status::InstallStatus;

/// One installed artifact row.
#[derive(Debug, Serialize)]
pub struct InstallEntry {
    #[serde(serialize_with = "serialize_kind")]
    pub kind: ArtifactKind,
    pub name: String,
    /// The on-disk path written, or `None` when every selected client
    /// declined the kind (serialized as `null`, rendered as `—`).
    pub target: Option<PathBuf>,
    pub status: InstallStatus,
    /// For a `hook`: every `(client, tier)` this install left armed, sorted.
    /// `Some([])` means the artifact installed and armed nowhere. `None` for
    /// every other kind — the question does not apply.
    pub armed: Option<Vec<ArmedEntry>>,
    /// Clients whose copy of this artifact was skipped, with why and which
    /// native fields. Always present, `[]` when none.
    pub clients_skipped: Vec<ClientSkipped>,
}

/// One client an install skipped for an artifact.
///
/// JSON: `{"client": str, "reason": str, "fields": [str]}`. These names are frozen.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct ClientSkipped {
    /// grim's name for the skipped client.
    pub client: String,
    /// Why the client was skipped, a closed kebab-case set.
    pub reason: String,
    /// The gated `client.field` paths behind the skip.
    pub fields: Vec<String>,
}

/// One `(client, tier)` pair a hook is armed for after this install.
///
/// Read off the dispatch table rather than re-derived from the trust gates —
/// see the module doc.
#[derive(Debug, Clone, Serialize, PartialEq, Eq, PartialOrd, Ord)]
pub struct ArmedEntry {
    /// grim's name for the client whose registration now invokes the hook.
    pub client: String,
    /// How much the entry may do at the moment it fires: `observer`,
    /// `gatekeeper`, or `mutator`.
    pub tier: String,
}

fn serialize_kind<S: Serializer>(kind: &ArtifactKind, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(&kind.to_string())
}

/// The result of an install pass: one row per locked artifact.
#[derive(Debug, Serialize)]
pub struct InstallReport {
    items: Vec<InstallEntry>,
    settings_changes: Vec<SettingsChange>,
    abandoned_entries: Vec<AbandonedEntry>,
}

/// The plain line for one entry left in place; shared by `install` and `add`.
pub(crate) fn abandoned_line(entry: &AbandonedEntry) -> String {
    let element = entry
        .element
        .as_deref()
        .map(|text| format!(" ({text})"))
        .unwrap_or_default();
    format!(
        "{} {}{element}: left in place, grim no longer tracks it",
        entry.path.display(),
        entry.pointer
    )
}

impl InstallReport {
    /// Build from operation results.
    pub fn new(items: Vec<InstallEntry>) -> Self {
        Self {
            items,
            settings_changes: Vec::new(),
            abandoned_entries: Vec::new(),
        }
    }

    /// Name the entries the run left in the user's config files.
    pub fn with_abandoned_entries(mut self, abandoned_entries: Vec<AbandonedEntry>) -> Self {
        self.abandoned_entries = abandoned_entries;
        self
    }

    /// One stderr line per entry left in place.
    fn notes(&self) -> Vec<String> {
        self.abandoned_entries.iter().map(abandoned_line).collect()
    }

    /// Name what the run changed in harness settings files.
    pub fn with_settings_changes(mut self, settings_changes: Vec<SettingsChange>) -> Self {
        self.settings_changes = settings_changes;
        self
    }

    /// The clients skipped for one artifact, `[]` when it has no row.
    pub fn clients_skipped_for(&self, kind: ArtifactKind, name: &str) -> Vec<ClientSkipped> {
        self.items
            .iter()
            .find(|e| e.kind == kind && e.name == name)
            .map(|e| e.clients_skipped.clone())
            .unwrap_or_default()
    }

    /// The change and left-behind lists, for a caller that discards the rest of the report.
    pub fn into_left_behind(self) -> (Vec<SettingsChange>, Vec<AbandonedEntry>) {
        (self.settings_changes, self.abandoned_entries)
    }
}

impl Printable for InstallReport {
    fn print_plain(&self, w: &mut impl Write) -> io::Result<()> {
        // The `Armed` column appears only when a hook row is present, so a
        // hook-free table stays byte-identical to what it was before hooks
        // existed (WP-01 review W4).
        let has_hook = self.items.iter().any(|e| e.armed.is_some());
        let rows: Vec<Vec<String>> = self
            .items
            .iter()
            .map(|e| {
                let mut row = vec![
                    e.kind.to_string(),
                    e.name.clone(),
                    e.target
                        .as_ref()
                        .map_or_else(|| "—".to_string(), |p| p.display().to_string()),
                    e.status.to_string(),
                ];
                if !has_hook {
                    return row;
                }
                row.push(
                    // `—` covers both "not a hook" and "armed nowhere". The two
                    // are distinguishable in JSON (`null` vs `[]`); the plain
                    // table is a human summary and a hook that armed nowhere
                    // already says so through its `Skipped`/`Refused` status.
                    e.armed.as_ref().map_or_else(
                        || "—".to_string(),
                        |armed| {
                            if armed.is_empty() {
                                "—".to_string()
                            } else {
                                armed
                                    .iter()
                                    .map(|a| format!("{} ({})", a.client, a.tier))
                                    .collect::<Vec<_>>()
                                    .join(", ")
                            }
                        },
                    ),
                );
                row
            })
            .collect();
        const HEADERS: [&str; 4] = ["Kind", "Name", "Target", "Status"];
        const HOOK_HEADERS: [&str; 5] = ["Kind", "Name", "Target", "Status", "Armed"];
        print_table(w, if has_hook { &HOOK_HEADERS } else { &HEADERS }, &rows)?;
        // Notes, not the result: a closed stderr must not fail an install that happened.
        for note in self.notes() {
            let _ = writeln!(io::stderr(), "{note}");
        }
        Ok(())
    }

    fn print_json(&self, w: &mut impl Write) -> io::Result<()> {
        crate::cli::printer::write_json_pretty(w, self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_single_table() {
        let r = InstallReport::new(vec![InstallEntry {
            kind: ArtifactKind::Skill,
            name: "code-review".to_string(),
            target: Some(PathBuf::from("/w/.claude/skills/code-review")),
            status: InstallStatus::Installed,
            armed: None,
            clients_skipped: Vec::new(),
        }]);
        let mut buf = Vec::new();
        r.print_plain(&mut buf).unwrap();
        let out = String::from_utf8(buf).unwrap();
        assert!(out.lines().next().unwrap().starts_with("Kind"));
        assert!(out.contains("code-review"));
        assert!(out.contains("installed"));
    }

    /// WP-01 review W4: the `Armed` column appears only beside a hook row, so
    /// a hook-free table keeps main's four columns byte for byte.
    #[test]
    fn the_armed_column_appears_only_with_a_hook_row() {
        let skill = || InstallEntry {
            kind: ArtifactKind::Skill,
            name: "code-review".to_string(),
            target: Some(PathBuf::from("/w/.claude/skills/code-review")),
            status: InstallStatus::Installed,
            armed: None,
            clients_skipped: Vec::new(),
        };
        let plain = |r: InstallReport| {
            let mut buf = Vec::new();
            r.print_plain(&mut buf).unwrap();
            String::from_utf8(buf).unwrap()
        };
        let hook_free = plain(InstallReport::new(vec![skill()]));
        assert_eq!(
            hook_free.lines().next().unwrap().split_whitespace().collect::<Vec<_>>(),
            ["Kind", "Name", "Target", "Status"],
            "{hook_free}"
        );
        assert!(!hook_free.contains('—'), "no placeholder cell: {hook_free}");

        let hook = InstallEntry {
            kind: ArtifactKind::Hook,
            name: "guard".to_string(),
            armed: Some(vec![ArmedEntry {
                client: "claude".to_string(),
                tier: "observer".to_string(),
            }]),
            ..skill()
        };
        let with_hook = plain(InstallReport::new(vec![skill(), hook]));
        assert!(
            with_hook.lines().next().unwrap().trim_end().ends_with("Armed"),
            "{with_hook}"
        );
        assert!(with_hook.contains("claude (observer)"), "{with_hook}");
    }

    #[test]
    fn json_is_items_envelope() {
        let r = InstallReport::new(vec![InstallEntry {
            kind: ArtifactKind::Rule,
            name: "rust-style".to_string(),
            target: Some(PathBuf::from("/w/.claude/rules/rust-style.md")),
            status: InstallStatus::Refused,
            armed: None,
            clients_skipped: Vec::new(),
        }]);
        let mut buf = Vec::new();
        r.print_json(&mut buf).unwrap();
        let v: serde_json::Value = serde_json::from_slice(&buf).unwrap();
        assert!(v.is_object());
        assert!(v["items"].is_array());
        assert_eq!(v["items"][0]["kind"], "rule");
        assert_eq!(v["items"][0]["status"], "refused");
    }

    #[test]
    fn none_target_renders_dash_and_null() {
        // A declined-only install (every selected client declines the kind)
        // has no on-disk path: plain shows `—`, JSON shows `null`.
        let r = InstallReport::new(vec![InstallEntry {
            kind: ArtifactKind::Rule,
            name: "rust-style".to_string(),
            target: None,
            status: InstallStatus::Skipped,
            armed: None,
            clients_skipped: Vec::new(),
        }]);
        let mut plain = Vec::new();
        r.print_plain(&mut plain).unwrap();
        assert!(String::from_utf8(plain).unwrap().contains('—'));
        let mut json = Vec::new();
        r.print_json(&mut json).unwrap();
        let v: serde_json::Value = serde_json::from_slice(&json).unwrap();
        // C3.7: the report is the `{"items": [...]}` envelope (see
        // `json_is_items_envelope` above) — indexing the bare `v[0]` on an
        // object is vacuously always-null and never actually reads the
        // `target` field this test claims to cover.
        assert!(v["items"][0]["target"].is_null());
    }

    #[test]
    fn settings_changes_is_always_present_after_items() {
        let empty = serde_json::to_string(&InstallReport::new(Vec::new())).unwrap();
        assert_eq!(empty, r#"{"items":[],"settings_changes":[],"abandoned_entries":[]}"#);

        let change = crate::api::settings_report::SettingsChange {
            package: "team".to_string(),
            client: "claude".to_string(),
            file: "~/.claude/settings.json".to_string(),
            key: "/model".to_string(),
            element: None,
            action: crate::api::settings_report::SettingsChangeAction::Added,
        };
        let listed = InstallReport::new(Vec::new()).with_settings_changes(vec![change]);
        let v = serde_json::to_value(&listed).unwrap();
        assert_eq!(v["settings_changes"][0]["package"], "team");
        assert_eq!(listed.into_left_behind().0.len(), 1);
    }

    fn left() -> AbandonedEntry {
        AbandonedEntry {
            path: PathBuf::from("/h/.claude.json"),
            pointer: "/mcpServers/srv".to_string(),
            element: None,
        }
    }

    #[test]
    fn abandoned_entries_json_is_last_and_carries_the_entry() {
        let v = serde_json::to_value(InstallReport::new(Vec::new()).with_abandoned_entries(vec![left()])).unwrap();
        assert_eq!(
            v["abandoned_entries"],
            serde_json::json!([{"path": "/h/.claude.json", "pointer": "/mcpServers/srv", "element": null}])
        );
    }

    #[test]
    fn abandoned_entries_text_is_one_line_per_entry() {
        let r = InstallReport::new(Vec::new()).with_abandoned_entries(vec![left()]);
        assert_eq!(
            r.notes(),
            ["/h/.claude.json /mcpServers/srv: left in place, grim no longer tracks it"]
        );
        assert!(InstallReport::new(Vec::new()).notes().is_empty());
    }
}
