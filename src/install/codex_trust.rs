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

#[cfg(test)]
mod tests {
    use super::*;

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
}
