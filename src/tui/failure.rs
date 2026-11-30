// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The Grimoire Authors

//! Maps grim's error classification to the notice the TUI shows — pure, no I/O.
//!
//! The summary and chain lines pass through unchanged; this module only adds
//! the one-sentence remedy, an optional one-key fix, and whether the notice
//! opens on its own.

use crate::cli::exit_code::ExitCode;
use crate::error::{Classification, ErrorReason};

/// The repair sentence for a containment refusal.
pub const ANCHOR_ESCAPE_REPAIR: &str = "a recorded path resolves outside its anchor root; grim will not read or write \
         through it — uninstall and reinstall to repair. Files may remain on disk.";

/// A repair the notice offers as a key. Never an overwrite: `--force` stays
/// a shell decision.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FixKind {
    Retry,
    Relock,
    OfferInit,
}

impl FixKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Retry => "Retry",
            Self::Relock => "Relock",
            Self::OfferInit => "Set up project",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ErrorNotice {
    pub summary: String,
    pub detail: Vec<String>,
    pub remedy: Option<String>,
    pub fix: Option<FixKind>,
    pub auto_open: bool,
}

const LOCKED_REMEDY: &str = "This session runs with `--locked` or `GRIM_LOCKED`, so the lock cannot be updated here. \
                             Quit, run `grim lock`, then start `grim tui` again.";

pub fn notice_for(summary: &str, detail: Vec<String>, class: Classification, locked: bool) -> ErrorNotice {
    let (remedy, fix, auto_open) = row(class, locked);
    ErrorNotice {
        summary: summary.to_string(),
        detail,
        remedy: remedy.map(str::to_string),
        fix,
        auto_open,
    }
}

fn row(class: Classification, locked: bool) -> (Option<&'static str>, Option<FixKind>, bool) {
    let relock = |remedy: &'static str| {
        if locked {
            (Some(LOCKED_REMEDY), None, true)
        } else {
            (Some(remedy), Some(FixKind::Relock), true)
        }
    };
    match class.reason {
        Some(ErrorReason::AnchorEscape) => (Some(ANCHOR_ESCAPE_REPAIR), None, false),
        Some(ErrorReason::LocalModified | ErrorReason::UntrackedDestination) => (
            Some(
                "The destination holds content grim did not write. Rerun the command with `--force` in a shell to \
                 overwrite it.",
            ),
            None,
            true,
        ),
        Some(ErrorReason::Locked) => (
            Some("Another grim run is using this project. Wait for it to finish, then try again."),
            Some(FixKind::Retry),
            true,
        ),
        Some(ErrorReason::StaleLock) => relock("grimoire.lock is out of step with grimoire.toml."),
        Some(ErrorReason::NoLock) => relock("There is no grimoire.lock yet."),
        Some(ErrorReason::NoConfig) => (
            Some("This directory has no `grimoire.toml`. Set up a project first (`grim init`)."),
            Some(FixKind::OfferInit),
            true,
        ),
        Some(ErrorReason::MajorDowngrade) => (
            Some("Run `grim lock --allow-downgrade` in a shell to accept the lower major version."),
            None,
            true,
        ),
        Some(ErrorReason::UnsupportedLayerMediaType | ErrorReason::UnsupportedArtifactFeature) => {
            (Some("This artifact needs a newer grim. Upgrade grim."), None, true)
        }
        Some(ErrorReason::SkillPluginManifest | ErrorReason::InvalidMod) => (None, None, true),
        // Exit 65 mixes forceable and containment refusals and exit 75 mixes a held
        // lock with a credential-helper timeout, so only unambiguous codes are read.
        None => match class.exit {
            ExitCode::AuthError => (
                Some("Run `grim login <registry>` in a shell, then retry."),
                Some(FixKind::Retry),
                true,
            ),
            ExitCode::OfflineBlocked => (
                Some("grim is offline. Restart without `--offline` or `GRIM_OFFLINE`."),
                None,
                true,
            ),
            ExitCode::Unavailable => (
                Some("The registry did not answer. Check the network or the registry address, then try again."),
                Some(FixKind::Retry),
                true,
            ),
            _ => (None, None, true),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL_REASONS: [ErrorReason; 12] = [
        ErrorReason::StaleLock,
        ErrorReason::LocalModified,
        ErrorReason::UntrackedDestination,
        ErrorReason::NoConfig,
        ErrorReason::Locked,
        ErrorReason::AnchorEscape,
        ErrorReason::UnsupportedLayerMediaType,
        ErrorReason::NoLock,
        ErrorReason::UnsupportedArtifactFeature,
        ErrorReason::MajorDowngrade,
        ErrorReason::SkillPluginManifest,
        ErrorReason::InvalidMod,
    ];

    fn notice(exit: ExitCode, reason: Option<ErrorReason>, locked: bool) -> ErrorNotice {
        notice_for("s", vec![], Classification { exit, reason }, locked)
    }

    fn check(n: ErrorNotice, remedy: Option<&str>, fix: Option<FixKind>, auto_open: bool) {
        assert_eq!(n.remedy.as_deref(), remedy);
        assert_eq!(n.fix, fix);
        assert_eq!(n.auto_open, auto_open);
    }

    #[test]
    fn containment_refusal_gives_the_repair_and_stays_closed() {
        let n = notice(ExitCode::DataError, Some(ErrorReason::AnchorEscape), false);
        check(n, Some(ANCHOR_ESCAPE_REPAIR), None, false);
    }

    #[test]
    fn forceable_refusals_point_at_the_shell_flag_without_a_fix() {
        for reason in [ErrorReason::LocalModified, ErrorReason::UntrackedDestination] {
            let n = notice(ExitCode::DataError, Some(reason), false);
            assert!(n.remedy.as_deref().unwrap().contains("`--force` in a shell"));
            assert_eq!((n.fix, n.auto_open), (None, true));
        }
    }

    #[test]
    fn held_lock_offers_retry() {
        let n = notice(ExitCode::TempFail, Some(ErrorReason::Locked), false);
        check(
            n,
            Some("Another grim run is using this project. Wait for it to finish, then try again."),
            Some(FixKind::Retry),
            true,
        );
    }

    #[test]
    fn stale_lock_offers_relock() {
        let n = notice(ExitCode::DataError, Some(ErrorReason::StaleLock), false);
        check(
            n,
            Some("grimoire.lock is out of step with grimoire.toml."),
            Some(FixKind::Relock),
            true,
        );
    }

    #[test]
    fn missing_lock_offers_relock() {
        let n = notice(ExitCode::NotFound, Some(ErrorReason::NoLock), false);
        check(n, Some("There is no grimoire.lock yet."), Some(FixKind::Relock), true);
    }

    #[test]
    fn missing_config_offers_project_setup() {
        let n = notice(ExitCode::NotFound, Some(ErrorReason::NoConfig), false);
        check(
            n,
            Some("This directory has no `grimoire.toml`. Set up a project first (`grim init`)."),
            Some(FixKind::OfferInit),
            true,
        );
    }

    #[test]
    fn major_downgrade_names_the_shell_flag() {
        let n = notice(ExitCode::DataError, Some(ErrorReason::MajorDowngrade), false);
        check(
            n,
            Some("Run `grim lock --allow-downgrade` in a shell to accept the lower major version."),
            None,
            true,
        );
    }

    #[test]
    fn unsupported_artifact_asks_for_an_upgrade() {
        for reason in [
            ErrorReason::UnsupportedLayerMediaType,
            ErrorReason::UnsupportedArtifactFeature,
        ] {
            let n = notice(ExitCode::DataError, Some(reason), false);
            check(n, Some("This artifact needs a newer grim. Upgrade grim."), None, true);
        }
    }

    #[test]
    fn auth_failure_without_a_reason_names_login_and_offers_retry() {
        let n = notice(ExitCode::AuthError, None, false);
        check(
            n,
            Some("Run `grim login <registry>` in a shell, then retry."),
            Some(FixKind::Retry),
            true,
        );
    }

    #[test]
    fn offline_block_names_the_switches() {
        let n = notice(ExitCode::OfflineBlocked, None, false);
        check(
            n,
            Some("grim is offline. Restart without `--offline` or `GRIM_OFFLINE`."),
            None,
            true,
        );
    }

    #[test]
    fn unreachable_registry_offers_retry() {
        let n = notice(ExitCode::Unavailable, None, false);
        check(
            n,
            Some("The registry did not answer. Check the network or the registry address, then try again."),
            Some(FixKind::Retry),
            true,
        );
    }

    #[test]
    fn unmatched_failures_get_no_remedy_and_still_open() {
        check(notice(ExitCode::Failure, None, false), None, None, true);
        check(
            notice(ExitCode::DataError, Some(ErrorReason::SkillPluginManifest), false),
            None,
            None,
            true,
        );
        check(notice(ExitCode::TempFail, None, false), None, None, true);
    }

    #[test]
    fn a_reason_that_takes_the_catch_all_row_ignores_the_exit_code() {
        check(
            notice(ExitCode::AuthError, Some(ErrorReason::SkillPluginManifest), false),
            None,
            None,
            true,
        );
    }

    #[test]
    fn summary_and_detail_pass_through_unchanged() {
        let detail = vec!["a".to_string(), "b: c".to_string()];
        let class = Classification {
            exit: ExitCode::Unavailable,
            reason: None,
        };
        let n = notice_for("summary line", detail.clone(), class, false);
        assert_eq!(n.summary, "summary line");
        assert_eq!(n.detail, detail);
    }

    #[test]
    fn locked_mode_swaps_the_relock_fix_for_a_remedy() {
        for reason in [ErrorReason::StaleLock, ErrorReason::NoLock] {
            let n = notice(ExitCode::DataError, Some(reason), true);
            check(n, Some(LOCKED_REMEDY), None, true);
            assert!(LOCKED_REMEDY.contains("Quit, run `grim lock`, then start `grim tui` again."));
        }
    }

    #[test]
    fn overwrite_never_offered_and_only_containment_stays_closed() {
        for reason in ALL_REASONS {
            for locked in [false, true] {
                let n = notice(ExitCode::DataError, Some(reason), locked);
                let guarded = matches!(
                    reason,
                    ErrorReason::AnchorEscape | ErrorReason::LocalModified | ErrorReason::UntrackedDestination
                );
                if guarded {
                    assert_eq!(n.fix, None, "{reason:?}");
                }
                assert_eq!(n.auto_open, reason != ErrorReason::AnchorEscape, "{reason:?}");
            }
        }
    }

    #[test]
    fn ambiguous_exit_codes_without_a_reason_get_no_remedy() {
        for exit in [
            ExitCode::DataError,
            ExitCode::TempFail,
            ExitCode::ConfigError,
            ExitCode::NotFound,
        ] {
            check(notice(exit, None, false), None, None, true);
        }
    }

    #[test]
    fn fix_labels_read_as_buttons() {
        assert_eq!(FixKind::Retry.label(), "Retry");
        assert_eq!(FixKind::Relock.label(), "Relock");
        assert_eq!(FixKind::OfferInit.label(), "Set up project");
    }
}
