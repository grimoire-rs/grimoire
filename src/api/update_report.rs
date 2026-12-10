// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The Grimoire Authors

//! `grim update` output.
//!
//! Plain format: 5-column table (Kind | Name | Old | New | Action).
//!
//! JSON format: `{"items": [...], "settings_changes": [...], "pieces": [...]}`
//! where each item is a
//! `{kind, name, old, new, action, reaped_clients, kept_modified_clients,
//! retained, abandoned_entries, refused, plugin}` object (uniform `items` envelope, per
//! subsystem-cli-api.md). `old` is `null` for an artifact that had no
//! previous lock entry; `reaped_clients` / `kept_modified_clients` are
//! always-present sorted client-name arrays (`[]` when no client was
//! dropped on this row). Reap is only attempted against an explicitly set
//! `[options].clients`; when it is unset (autodetect), both arrays are
//! always `[]`. `retained` is an always-present path array (`[]` on every
//! healthy row); `abandoned_entries` is `retained`'s counterpart for a
//! shared, user-owned config file grim never intended to delete —
//! always-present `{path, pointer}` objects (`[]` on every healthy row).
//! `refused` is an always-present bool — `true` only on a row the integrity
//! gate refused to overwrite (exit 65, forceable), `false` everywhere else.
//! `plugin` is always present: the plugin name on a `--marketplace` row,
//! `null` otherwise; the plain table then shows `Name` as `<plugin>:<name>`.
//! `settings_changes` and `pieces` are always present, `[]` when empty: update
//! emits this report with exit 65, so a refused piece has to travel here and
//! not only in the error document.

use std::io::{self, Write};
use std::path::PathBuf;

use serde::{Serialize, Serializer};

use crate::api::settings_report::{RefusedPiece, SettingsChange};
use crate::cli::printer::{Printable, print_table};
use crate::install::uninstall::AbandonedEntry;
use crate::oci::{ArtifactKind, Digest};

use super::artifact_status::UpdateAction;

/// One updated artifact row.
#[derive(Debug, Serialize)]
pub struct UpdateEntry {
    #[serde(serialize_with = "serialize_kind")]
    pub kind: ArtifactKind,
    pub name: String,
    /// Previous digest, if the artifact was previously locked.
    #[serde(serialize_with = "serialize_opt_digest")]
    pub old: Option<Digest>,
    /// New digest, or `null` for a pruned/kept artifact that left the lock.
    #[serde(serialize_with = "serialize_opt_digest")]
    pub new: Option<Digest>,
    pub action: UpdateAction,
    /// Clients whose unmodified output was reaped because they left the
    /// configured client set (`[options].clients`) — sorted, always present
    /// (`[]` when none). Reap is only attempted against an explicitly set
    /// `[options].clients`; unset (autodetect) ⇒ always `[]`. See
    /// [`grim update`](../commands.md#update).
    pub reaped_clients: Vec<String>,
    /// Clients whose locally-modified output was preserved when they left the
    /// configured client set (re-run `grim update --force` to reap) — sorted,
    /// always present (`[]` when none). Same explicit-`[options].clients`-only
    /// gate as `reaped_clients`.
    pub kept_modified_clients: Vec<String>,
    /// The on-disk targets deliberately left in place on this row — a
    /// footprint the containment guard refuses to delete while the record (a
    /// pruned orphan) or the output entry (a reaped dropped client) is
    /// dropped anyway, or an edited file kept at a relocated vendor root.
    /// Always present, `[]` on every healthy row. Distinct
    /// from `kept_modified_clients`, which is a user edit grim chose to
    /// preserve and left *recorded*.
    pub retained: Vec<PathBuf>,
    /// The managed config-file entries left un-spliced on this row — the
    /// `entry` counterpart of `retained` for a shared, user-owned config
    /// file grim never intended to delete. Always present, `[]` on every
    /// healthy row.
    pub abandoned_entries: Vec<AbandonedEntry>,
    /// The integrity gate refused this artifact: its on-disk bytes drifted
    /// from the recorded hash, so it was left untouched while the rest of
    /// the pass reconciled. Always present, `false` on every other row.
    ///
    /// The exit code is already 65, but the report is emitted alongside it —
    /// this is what tells a consumer *which* row the 65 is about, and that
    /// it is a forceable integrity refusal rather than any other data error.
    /// `action` deliberately keeps reporting the lock diff: the pin did roll
    /// forward, only the materialization was refused.
    pub refused: bool,
    /// The marketplace plugin this row belongs to (C-013) — the plugin name
    /// on a `grim update --marketplace` row, `null` on every other row.
    /// Always present; last so every earlier key keeps its position.
    pub plugin: Option<String>,
    /// Clients whose copy was skipped; always present, `[]` when none.
    /// Appended after `plugin` so every earlier key keeps its position.
    pub clients_skipped: Vec<super::install_report::ClientSkipped>,
}

fn serialize_kind<S: Serializer>(kind: &ArtifactKind, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(&kind.to_string())
}

fn serialize_opt_digest<S: Serializer>(digest: &Option<Digest>, s: S) -> Result<S::Ok, S::Error> {
    match digest {
        Some(d) => s.serialize_some(&d.to_string()),
        None => s.serialize_none(),
    }
}

/// The result of an update pass: one row per locked artifact, or on a named run
/// one per artifact in its closure and per lock change outside it, plus the
/// orphans the prune pass acted on.
#[derive(Debug, Serialize)]
pub struct UpdateReport {
    items: Vec<UpdateEntry>,
    settings_changes: Vec<SettingsChange>,
    pieces: Vec<RefusedPiece>,
}

impl UpdateReport {
    /// Build from operation results.
    pub fn new(items: Vec<UpdateEntry>) -> Self {
        Self {
            items,
            settings_changes: Vec::new(),
            pieces: Vec::new(),
        }
    }

    /// Name what the run changed and refused in harness settings files.
    pub fn with_settings(mut self, settings_changes: Vec<SettingsChange>, pieces: Vec<RefusedPiece>) -> Self {
        self.settings_changes = settings_changes;
        self.pieces = pieces;
        self
    }

    /// The rows, for a caller concatenating several reports in order.
    pub fn into_items(self) -> Vec<UpdateEntry> {
        self.items
    }

    /// Flag the row for `(kind, name)` as refused by the integrity gate.
    ///
    /// Applied after the fact because the refusal is only known once the
    /// installer has run, while the rows come from the lock diff. A name the
    /// report does not carry is a no-op — a refusal can only ever name a
    /// locked artifact, and a silent miss beats a panic on the failure path.
    pub fn mark_refused(&mut self, kind: ArtifactKind, name: &str) {
        if let Some(e) = self.items.iter_mut().find(|e| e.kind == kind && e.name == name) {
            e.refused = true;
        }
    }
}

impl Printable for UpdateReport {
    fn print_plain(&self, w: &mut impl Write) -> io::Result<()> {
        let rows: Vec<Vec<String>> = self
            .items
            .iter()
            .map(|e| {
                vec![
                    e.kind.to_string(),
                    match &e.plugin {
                        Some(p) => format!("{p}:{}", e.name),
                        None => e.name.clone(),
                    },
                    e.old
                        .as_ref()
                        .map(Digest::to_short_string)
                        .unwrap_or_else(|| "-".to_string()),
                    e.new
                        .as_ref()
                        .map(Digest::to_short_string)
                        .unwrap_or_else(|| "-".to_string()),
                    e.action.to_string(),
                ]
            })
            .collect();
        print_table(w, &["Kind", "Name", "Old", "New", "Action"], &rows)
    }

    fn print_json(&self, w: &mut impl Write) -> io::Result<()> {
        crate::cli::printer::write_json_pretty(w, self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::oci::Algorithm;

    #[test]
    fn plain_single_table_with_old_dash_when_absent() {
        let r = UpdateReport::new(vec![UpdateEntry {
            plugin: None,
            kind: ArtifactKind::Skill,
            name: "code-review".to_string(),
            old: None,
            new: Some(Algorithm::Sha256.hash(b"new")),
            action: UpdateAction::Updated,
            reaped_clients: Vec::new(),
            kept_modified_clients: Vec::new(),
            retained: Vec::new(),
            abandoned_entries: Vec::new(),
            refused: false,
            clients_skipped: Vec::new(),
        }]);
        let mut buf = Vec::new();
        r.print_plain(&mut buf).unwrap();
        let out = String::from_utf8(buf).unwrap();
        assert!(out.lines().next().unwrap().starts_with("Kind"));
        assert!(out.contains("code-review"));
        assert!(out.contains("updated"));
        assert!(out.contains(" - "));
    }

    #[test]
    fn json_old_is_null_when_absent_and_string_when_present() {
        let old = Algorithm::Sha256.hash(b"old");
        let r = UpdateReport::new(vec![
            UpdateEntry {
                plugin: None,
                kind: ArtifactKind::Rule,
                name: "a".to_string(),
                old: None,
                new: Some(Algorithm::Sha256.hash(b"x")),
                action: UpdateAction::Updated,
                reaped_clients: Vec::new(),
                kept_modified_clients: Vec::new(),
                retained: Vec::new(),
                abandoned_entries: Vec::new(),
                refused: false,
                clients_skipped: Vec::new(),
            },
            UpdateEntry {
                plugin: None,
                kind: ArtifactKind::Rule,
                name: "b".to_string(),
                old: Some(old.clone()),
                new: Some(old),
                action: UpdateAction::Unchanged,
                reaped_clients: vec!["copilot".to_string()],
                kept_modified_clients: Vec::new(),
                retained: vec![PathBuf::from("/elsewhere/rules/b.md")],
                abandoned_entries: vec![AbandonedEntry {
                    path: PathBuf::from("/elsewhere/.mcp.json"),
                    pointer: "/mcpServers/grim".to_string(),
                    element: None,
                }],
                refused: true,
                clients_skipped: Vec::new(),
            },
        ]);
        let mut buf = Vec::new();
        r.print_json(&mut buf).unwrap();
        let v: serde_json::Value = serde_json::from_slice(&buf).unwrap();
        assert!(v.is_object());
        assert!(v["items"].is_array());
        assert!(v["items"][0]["old"].is_null());
        // Every additive field is always present, even on a row with no drop
        // and nothing left behind.
        assert_eq!(v["items"][0]["reaped_clients"], serde_json::json!([]));
        assert_eq!(v["items"][0]["kept_modified_clients"], serde_json::json!([]));
        // `refused` is always present, both ways round — a consumer's
        // presence check must never distinguish "clean" from "older grim".
        assert_eq!(v["items"][0]["refused"], serde_json::json!(false));
        assert_eq!(v["items"][1]["refused"], serde_json::json!(true));
        assert_eq!(v["items"][0]["retained"], serde_json::json!([]));
        assert_eq!(v["items"][0]["abandoned_entries"], serde_json::json!([]));
        assert!(v["items"][1]["old"].as_str().unwrap().starts_with("sha256:"));
        assert_eq!(v["items"][1]["action"], "unchanged");
        assert_eq!(v["items"][1]["reaped_clients"], serde_json::json!(["copilot"]));
        // A row whose footprint the containment guard refused to delete names
        // it on the wire — the divergence must not be silent.
        assert_eq!(v["items"][1]["retained"], serde_json::json!(["/elsewhere/rules/b.md"]));
        assert_eq!(
            v["items"][1]["abandoned_entries"],
            serde_json::json!([{"path": "/elsewhere/.mcp.json", "pointer": "/mcpServers/grim", "element": null}])
        );
    }

    fn plain_row(kind: ArtifactKind, name: &str) -> UpdateEntry {
        UpdateEntry {
            plugin: None,
            kind,
            name: name.to_string(),
            old: None,
            new: Some(Algorithm::Sha256.hash(b"x")),
            action: UpdateAction::Updated,
            reaped_clients: Vec::new(),
            kept_modified_clients: Vec::new(),
            retained: Vec::new(),
            abandoned_entries: Vec::new(),
            refused: false,
            clients_skipped: Vec::new(),
        }
    }

    #[test]
    fn mark_refused_flags_only_the_matching_row() {
        let mut r = UpdateReport::new(vec![
            plain_row(ArtifactKind::Rule, "edited"),
            plain_row(ArtifactKind::Rule, "sibling"),
            // Same name, different kind: the pair is the key, not the name.
            plain_row(ArtifactKind::Skill, "edited"),
        ]);
        r.mark_refused(ArtifactKind::Rule, "edited");
        r.mark_refused(ArtifactKind::Rule, "never-locked");

        assert!(r.items[0].refused);
        assert!(!r.items[1].refused, "a sibling that reconciled stays clean");
        assert!(!r.items[2].refused, "same name, other kind, must not be flagged");
    }

    #[test]
    fn c013_plugin_is_always_present_and_serialized_last() {
        // C-013 / C-031.3: `null` on a normal row, the name on a marketplace
        // row, and last so every pre-existing key keeps its position.
        let normal = serde_json::to_string(&plain_row(ArtifactKind::Rule, "a")).unwrap();
        assert!(
            normal.ends_with(r#","refused":false,"plugin":null,"clients_skipped":[]}"#),
            "{normal}"
        );
        let mkt = serde_json::to_string(&UpdateEntry {
            plugin: Some("team".to_string()),
            ..plain_row(ArtifactKind::Skill, "hex-plan")
        })
        .unwrap();
        assert!(
            mkt.ends_with(r#","refused":false,"plugin":"team","clients_skipped":[]}"#),
            "{mkt}"
        );
        assert!(
            normal.starts_with(r#"{"kind":"rule","name":"a","old":null,"new":"#),
            "earlier keys unchanged: {normal}"
        );
    }

    #[test]
    fn c013_plain_prefixes_the_plugin_only_on_marketplace_rows() {
        let r = UpdateReport::new(vec![
            UpdateEntry {
                plugin: Some("team".to_string()),
                ..plain_row(ArtifactKind::Skill, "hex-plan")
            },
            plain_row(ArtifactKind::Rule, "code-review"),
        ]);
        let mut buf = Vec::new();
        r.print_plain(&mut buf).unwrap();
        let out = String::from_utf8(buf).unwrap();
        let lines: Vec<&str> = out.lines().collect();
        assert_eq!(
            lines[0].split_whitespace().collect::<Vec<_>>(),
            ["Kind", "Name", "Old", "New", "Action"],
            "no new column: {out}"
        );
        assert!(lines.iter().any(|l| l.contains("team:hex-plan")), "{out}");
        let normal = lines.iter().find(|l| l.contains("code-review")).unwrap();
        assert!(
            normal.split_whitespace().any(|w| w == "code-review"),
            "a normal row's Name is unprefixed: {out}"
        );
    }

    #[test]
    fn settings_changes_and_pieces_are_always_present_after_items() {
        use crate::api::settings_report::{PieceMark, PieceState, RefusedPiece};

        let empty = serde_json::to_string(&UpdateReport::new(Vec::new())).unwrap();
        assert_eq!(empty, r#"{"items":[],"settings_changes":[],"pieces":[]}"#);

        let change = crate::api::settings_report::SettingsChange {
            package: "team".to_string(),
            client: "claude".to_string(),
            file: "~/.claude/settings.json".to_string(),
            key: "/model".to_string(),
            element: None,
            action: crate::api::settings_report::SettingsChangeAction::Added,
        };
        let piece = RefusedPiece {
            package: "team".to_string(),
            client: "claude".to_string(),
            file: Some("~/.claude/settings.json".to_string()),
            pointer: "/model".to_string(),
            element: None,
            marked: PieceMark::Overwrite,
            state: Some(PieceState::Modified),
            wanted: Some("sonnet".to_string()),
            current: Some("opus".to_string()),
        };
        let listed = UpdateReport::new(Vec::new()).with_settings(vec![change], vec![piece]);
        let v = serde_json::to_value(&listed).unwrap();
        assert_eq!(v["settings_changes"][0]["package"], "team");
        assert_eq!(v["pieces"][0]["marked"], "overwrite");
    }
}
