// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The Grimoire Authors

//! `grim hook list` output (S-015).
//!
//! Plain format: a single 6-column table
//! (Hook | Tier | Events | Client | State | Detail). One row per
//! `(hook entry, affected client)` — a hook that is armed everywhere
//! contributes exactly one row with `all` in the client column (issue #94:
//! an em dash there read as "armed for no client").
//!
//! JSON format: the uniform `{"items": [...]}` envelope, one object per
//! `[[hooks]]` entry, each carrying a nested `arming` array. Nested rather
//! than flattened because a consumer asking "which clients withheld this
//! hook" should not have to re-group rows — and because a bare array could
//! never grow a sibling field under the 1.0 additive-field policy.
//!
//! The `state` tokens and the per-client `cause` / `message` are reused from
//! [`ArtifactStatus`] and [`HookArming`], not re-declared: C-017's whole point
//! is that a refusal reports one distinguishable cause with one remedy, and a
//! second vocabulary for the same facts is how `grim status` and
//! `grim hook list` come to disagree about the same hook.

use std::io::{self, Write};

use serde::Serialize;

use crate::api::artifact_status::ArtifactStatus;
use crate::api::status_report::HookArming;
use crate::cli::printer::{Printable, print_table, screen_plain};
use crate::config::scope::Invocation;
use crate::install::launcher::LauncherState;
use crate::oci::hook::HookTier;

/// One declared `[[hooks]]` entry and its arming state.
#[derive(Debug, Serialize)]
pub struct HookListEntry {
    /// The config binding name of the artifact the entry came from.
    pub artifact: String,
    /// `hook.toml`'s entry id, unique within the artifact. Together with
    /// `artifact` this is the `<artifact>/<id>` identity the audit trail and
    /// the dispatch table use.
    pub id: String,
    /// What the entry is allowed to do with the moment it fires at.
    pub tier: HookTier,
    /// Every moment the entry names: the canonical event, plus any
    /// `<vendor>.event` native moment. A list because an entry may declare
    /// both, and `[]` is impossible — `grim build` rejects an entry that names
    /// no moment.
    pub events: Vec<String>,
    /// The roll-up state token for the entry, in the same vocabulary
    /// `grim status` uses.
    pub state: ArtifactStatus,
    /// Per-client verdicts, sorted by client name. `[]` means armed on every
    /// configured client — never "unknown".
    pub arming: Vec<HookArming>,
}

/// The native launcher on disk, beside the hooks that depend on it.
///
/// Always present in the report: `sha256` is `null` when no regular file sits at
/// the path.
#[derive(Debug, Serialize)]
pub struct LauncherReport {
    /// Absolute path of the launcher, `$GRIM_HOME/hooks/grim-hook[.exe]`.
    pub path: String,
    /// Hex SHA-256 of the file on disk; `null` for a missing, occupied or linked path.
    pub sha256: Option<String>,
    /// How the file compares with the launcher embedded in this grim.
    pub state: LauncherState,
}

/// Every declared hook entry, in a stable order.
#[derive(Debug, Serialize)]
pub struct HookListReport {
    /// One element per `[[hooks]]` entry. `items`, not a bare array: an
    /// envelope can grow a sibling field additively and a top-level array
    /// cannot.
    pub items: Vec<HookListEntry>,
    /// The launcher every listed hook fires through.
    pub launcher: LauncherReport,
    /// Plain text only: the `grim` the launcher line names. Skipped in JSON,
    /// whose shape is frozen.
    #[serde(skip)]
    grim: Invocation,
}

impl HookListReport {
    /// Build from resolved state. The caller sorts; this constructor does not
    /// re-order, so the report's order is the one the operation produced.
    pub fn new(items: Vec<HookListEntry>, launcher: LauncherReport) -> Self {
        Self {
            items,
            launcher,
            grim: Invocation::WALKED,
        }
    }

    /// Name `grim` in the command the plain rendering prints.
    #[must_use]
    pub fn naming(mut self, grim: Invocation) -> Self {
        self.grim = grim;
        self
    }
}

impl Printable for HookListReport {
    fn print_plain(&self, w: &mut impl Write) -> io::Result<()> {
        let mut rows = Vec::new();
        for item in &self.items {
            let hook = format!("{}/{}", item.artifact, item.id);
            let events = item.events.join(",");
            if item.arming.is_empty() {
                rows.push(vec![
                    hook,
                    item.tier.to_string(),
                    events,
                    "all".to_string(),
                    item.state.to_string(),
                    "—".to_string(),
                ]);
                continue;
            }
            for arming in &item.arming {
                rows.push(vec![
                    hook.clone(),
                    item.tier.to_string(),
                    events.clone(),
                    arming.client.clone(),
                    arming.cause.state().to_string(),
                    arming.message.clone(),
                ]);
            }
        }
        // One table, static headers, unconditionally — an empty declared set
        // renders the header row and nothing else, which is a readable "no
        // hooks" rather than silence.
        print_table(w, &["Hook", "Tier", "Events", "Client", "State", "Detail"], &rows)?;
        // The launcher is what every row fires through; a hook cannot run when it is
        // anything but current, and the table above would not say so.
        if self.launcher.state != LauncherState::Current {
            writeln!(
                w,
                "\nLauncher {}: {} (run {} install to write it)",
                self.launcher.state,
                screen_plain(&self.launcher.path),
                self.grim
            )?;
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
    use crate::api::artifact_status::HookArmingCause;

    #[test]
    fn the_consent_report_carries_every_kinds_entries_under_hooks() {
        let report = HookConsentReport::new(
            "/w/proj".into(),
            HookConsentAction::Consented,
            vec![
                "guard@ghcr.io/acme/guard".to_string(),
                "team@ghcr.io/acme/team".to_string(),
            ],
            None,
        );

        let json = serde_json::to_value(&report).unwrap();

        assert_eq!(
            json["hooks"],
            serde_json::json!(["guard@ghcr.io/acme/guard", "team@ghcr.io/acme/team"])
        );
        assert!(json.get("settings").is_none(), "no second key: {json}");
        assert!(!json.to_string().contains("settings:"), "{json}");
    }

    fn entry(arming: Vec<HookArming>, state: ArtifactStatus) -> HookListEntry {
        HookListEntry {
            artifact: "shell-guard".to_string(),
            id: "deny-curl-pipe-sh".to_string(),
            tier: HookTier::Gatekeeper,
            events: vec!["PreToolUse".to_string()],
            state,
            arming,
        }
    }

    fn launcher() -> LauncherReport {
        LauncherReport {
            path: "/home/u/.grimoire/hooks/grim-hook".to_string(),
            sha256: None,
            state: LauncherState::Missing,
        }
    }

    fn arming(client: &str, cause: HookArmingCause) -> HookArming {
        HookArming {
            client: client.to_string(),
            cause,
            message: cause.message(&crate::config::scope::Invocation::WALKED),
            transient: cause.transient(),
        }
    }

    #[test]
    fn plain_is_one_table_with_a_row_per_client() {
        let report = HookListReport::new(
            vec![entry(
                vec![
                    arming("claude", HookArmingCause::FeatureFlagOff),
                    arming("codex", HookArmingCause::ClientTrustPending),
                ],
                ArtifactStatus::Gated,
            )],
            launcher(),
        );
        let mut out = Vec::new();
        report.print_plain(&mut out).unwrap();
        let text = String::from_utf8(out).unwrap();
        assert!(text.contains("shell-guard/deny-curl-pipe-sh"));
        assert!(text.contains("claude"));
        assert!(text.contains("codex"));
        // Each client's own token, not the roll-up: the two causes map to
        // different states and collapsing them is the defect C-017 closes.
        assert!(text.contains("gated"));
        assert!(text.contains("untrusted"));
    }

    /// Issue #94: `arming: []` means armed on every client, so the plain
    /// `Client` cell says `all` — an em dash there read as "no client".
    #[test]
    fn an_armed_hook_renders_one_row_armed_for_all_clients() {
        let report = HookListReport::new(vec![entry(Vec::new(), ArtifactStatus::Installed)], launcher());
        let mut out = Vec::new();
        report.print_plain(&mut out).unwrap();
        let text = String::from_utf8(out).unwrap();
        let row = text.lines().nth(1).expect("one data row");
        let cells: Vec<&str> = row.split_whitespace().collect();
        assert_eq!(cells[3], "all", "{text}");
        assert_eq!(cells[4], "installed", "{text}");
    }

    #[test]
    fn plain_names_a_launcher_that_is_not_current() {
        let mut report = HookListReport::new(Vec::new(), launcher());
        let mut out = Vec::new();
        report.print_plain(&mut out).unwrap();
        let text = String::from_utf8(out).unwrap();
        assert!(
            text.contains("Launcher missing: /home/u/.grimoire/hooks/grim-hook"),
            "{text}"
        );

        report.launcher.state = LauncherState::Current;
        let mut out = Vec::new();
        report.print_plain(&mut out).unwrap();
        assert!(!String::from_utf8(out).unwrap().contains("Launcher"));
    }

    #[test]
    fn a_launcher_line_names_the_run() {
        let report = HookListReport::new(Vec::new(), launcher()).naming(Invocation::GLOBAL);
        let mut out = Vec::new();
        report.print_plain(&mut out).unwrap();
        let text = String::from_utf8(out).unwrap();
        assert!(text.contains("(run grim --global install to write it)"), "{text}");
    }

    #[test]
    fn plain_screens_a_control_character_in_the_launcher_path() {
        let mut report = HookListReport::new(Vec::new(), launcher());
        report.launcher.path = "/h/\u{1b}[31m\nx/grim-hook".to_string();
        let mut out = Vec::new();
        report.print_plain(&mut out).unwrap();
        let text = String::from_utf8(out).unwrap();
        assert!(!text.contains('\u{1b}'), "{text:?}");
        assert!(
            text.contains("Launcher missing: /h/\\u{1b}[31m x/grim-hook (run"),
            "{text:?}"
        );
    }

    #[test]
    fn json_uses_the_items_envelope() {
        let report = HookListReport::new(Vec::new(), launcher());
        let mut out = Vec::new();
        report.print_json(&mut out).unwrap();
        let value: serde_json::Value = serde_json::from_slice(&out).unwrap();
        assert!(
            value.get("items").is_some_and(|items| items.is_array()),
            "multi-item reports carry the uniform items envelope: {value}"
        );
    }

    /// C-021: `launcher` is a top-level sibling of `items`, and every key is present.
    #[test]
    fn json_carries_the_launcher_beside_the_items() {
        let report = HookListReport::new(Vec::new(), launcher());
        let mut out = Vec::new();
        report.print_json(&mut out).unwrap();
        let value: serde_json::Value = serde_json::from_slice(&out).unwrap();
        let launcher = value.get("launcher").expect("launcher is top-level");
        let keys: Vec<&str> = launcher.as_object().unwrap().keys().map(String::as_str).collect();
        assert_eq!(keys, ["path", "sha256", "state"], "the launcher object's exact key set");
        assert_eq!(launcher["path"], "/home/u/.grimoire/hooks/grim-hook");
        assert!(launcher.get("sha256").is_some_and(serde_json::Value::is_null));
        assert_eq!(launcher["state"], "missing");
    }
}

// ── `grim consent allow` / `grim consent revoke` ──────────────────────────────

/// What the consent gesture did.
///
/// Four outcomes, not two, because "already in the state you asked for" is
/// worth telling apart from "changed it" on both verbs — and because a
/// consumer branches on this token, never on the plain wording.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum HookConsentAction {
    /// A record was written for the workspace.
    Consented,
    /// An existing record was removed.
    Revoked,
    /// `revoke` on a workspace that carried no record. Exit 0: the requested
    /// state is the state that already held.
    NotConsented,
}

impl std::fmt::Display for HookConsentAction {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let token = match self {
            Self::Consented => "consented",
            Self::Revoked => "revoked",
            Self::NotConsented => "not-consented",
        };
        f.write_str(token)
    }
}

/// The result of `grim consent allow` or `grim consent revoke`.
///
/// Plain format: a single 3-column table (Workspace | Action | Hooks).
///
/// JSON format: one flat object. `hooks` is `[]` on every revoke — the set is
/// what consent now covers, not what the workspace declares, so an emptied
/// record and a workspace declaring nothing report the same thing, which is
/// exactly what they mean. `record` is always present, null when no file was
/// written or one was removed.
#[derive(Debug, Serialize)]
pub struct HookConsentReport {
    /// The resolved workspace the record keys on — the identity, printed so a
    /// user can see *which* checkout answered, not just that one did.
    pub workspace: std::path::PathBuf,
    /// What happened.
    pub action: HookConsentAction,
    /// The `<binding>@<registry>/<repository>` entries consent now covers,
    /// sorted, for every gated kind: a hook and a settings package spell theirs
    /// alike, so one key holds both. `[]` after a revoke, and `[]` for a
    /// workspace that declares nothing gated.
    pub hooks: Vec<String>,
    /// The record's own path, or null when none was written.
    pub record: Option<std::path::PathBuf>,
}

impl HookConsentReport {
    /// Build from the recorded outcome.
    pub fn new(
        workspace: std::path::PathBuf,
        action: HookConsentAction,
        hooks: Vec<String>,
        record: Option<std::path::PathBuf>,
    ) -> Self {
        Self {
            workspace,
            action,
            hooks,
            record,
        }
    }
}

impl Printable for HookConsentReport {
    fn print_plain(&self, w: &mut impl Write) -> io::Result<()> {
        let hooks = if self.hooks.is_empty() {
            "—".to_string()
        } else {
            self.hooks.join(", ")
        };
        print_table(
            w,
            &["Workspace", "Action", "Hooks"],
            &[vec![
                self.workspace.display().to_string(),
                self.action.to_string(),
                hooks,
            ]],
        )
    }

    fn print_json(&self, w: &mut impl Write) -> io::Result<()> {
        crate::cli::printer::write_json_pretty(w, self)
    }
}

#[cfg(test)]
mod consent_tests {
    use super::*;

    #[test]
    fn json_is_one_flat_object_with_every_key_present() {
        let report = HookConsentReport::new(
            std::path::PathBuf::from("/ws"),
            HookConsentAction::NotConsented,
            Vec::new(),
            None,
        );
        let mut out = Vec::new();
        report.print_json(&mut out).unwrap();
        let value: serde_json::Value = serde_json::from_slice(&out).unwrap();
        // Always-present-null: a consumer distinguishing "no record" from
        // "older grim" needs the key either way.
        for key in ["workspace", "action", "hooks", "record"] {
            assert!(value.get(key).is_some(), "{key} missing from {value}");
        }
        assert_eq!(value["action"], "not-consented");
    }

    #[test]
    fn an_empty_hook_set_still_renders_a_row() {
        let report = HookConsentReport::new(
            std::path::PathBuf::from("/ws"),
            HookConsentAction::Consented,
            Vec::new(),
            Some(std::path::PathBuf::from("/home/u/.grimoire/consent/abc.json")),
        );
        let mut out = Vec::new();
        report.print_plain(&mut out).unwrap();
        let text = String::from_utf8(out).unwrap();
        assert!(text.contains("consented"), "{text}");
        assert!(text.contains("/ws"), "{text}");
    }
}
