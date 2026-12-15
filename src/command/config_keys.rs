// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The Grimoire Authors

//! The typed registry of `grim config` dotted keys.
//!
//! Single source of truth for the 13 fixed `options.*` keys, the 6
//! per-registry field names, and the per-vendor field
//! ([`VENDOR_SHARED_SKILLS`]): their [`crate::api::ValueType`] (which
//! carries the runtime default alongside the type), title, and
//! description. `command::config` drives `parse_key`, `collect_entries`,
//! and the unknown-key error message off this registry instead of
//! hand-maintained lists, so adding a key here cannot drift out of sync
//! with the CLI surface. Each `ValueType`'s default references
//! `config::defaults`'s consts directly, so the spec table and the
//! runtime fallback can never drift apart — no separate tripwire test
//! needed.
//!
//! Descriptions are a whitespace-normalized PREFIX of the doc comment on
//! the matching field in `config::declaration`, authored here as literals
//! rather than parsed at runtime. The two are independent copies, not a
//! single source — editing one for wording/style requires re-checking the
//! other so the prefix relationship holds; `config_key_metadata_matches_published_schema`
//! is the automated tripwire. See `.claude/rules/subsystem-config-keys.md`
//! for the description-authoring style rules.

use crate::api::{ConfigSection, ValueConstraints, ValueType};
use crate::catalog::{SortMode, SortOrder};
use crate::config::declaration::{DefaultView, TuiTheme};
use crate::config::defaults;
use crate::config::project_config::TREE_SEPARATOR_ITEM_PATTERN;
use crate::install::client_target::ClientTarget;

/// Static metadata for one dotted config key.
pub struct KeySpec {
    /// The dotted key, e.g. `options.tui.default_view`.
    pub key: &'static str,
    /// The key's declared value type, which also carries the runtime
    /// default (see [`crate::api::ValueType::default_str`]).
    pub value_type: ValueType,
    /// Short human title, e.g. `"Default view"`.
    pub title: &'static str,
    /// One-sentence description.
    pub description: &'static str,
    /// Machine-readable pre-check constraints on individual list items,
    /// `None` for a scalar key or a list key with no item-shape rule
    /// beyond closed-set membership (e.g. `options.clients`, whose closed
    /// set is already machine-readable via `ConfigEntry::values`).
    pub constraints: Option<ValueConstraints>,
    /// Settings-UI panel the key belongs to.
    pub section: ConfigSection,
}

/// The 13 fixed `options.*` config keys, in listing order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfigKey {
    DefaultRegistry,
    Clients,
    ShowDeprecated,
    TuiDefaultView,
    TuiGroupByType,
    TuiTreeSeparators,
    TuiExpandLevels,
    TuiSort,
    TuiSortOrder,
    SearchMinRelevance,
    ExperimentalHooks,
    ExperimentalSettings,
    TuiTheme,
    ExperimentalMods,
    ExperimentalNativeKeys,
}

impl ConfigKey {
    /// Every fixed key, in the order `grim config list` emits them —
    /// pins today's `collect_entries` order: `default_registry`,
    /// `clients`, `show_deprecated`, then the `tui.*` keys, then
    /// `search_min_relevance`, then the `experimental.*` keys — **append
    /// only**: consumers of `grim config list --all` may index by position.
    pub const ALL: [ConfigKey; 15] = [
        ConfigKey::DefaultRegistry,
        ConfigKey::Clients,
        ConfigKey::ShowDeprecated,
        ConfigKey::TuiDefaultView,
        ConfigKey::TuiGroupByType,
        ConfigKey::TuiTreeSeparators,
        ConfigKey::TuiExpandLevels,
        ConfigKey::TuiSort,
        ConfigKey::TuiSortOrder,
        ConfigKey::SearchMinRelevance,
        ConfigKey::ExperimentalHooks,
        ConfigKey::ExperimentalSettings,
        ConfigKey::TuiTheme,
        ConfigKey::ExperimentalMods,
        ConfigKey::ExperimentalNativeKeys,
    ];

    /// This key's static metadata.
    pub fn spec(self) -> &'static KeySpec {
        const DEFAULT_REGISTRY: KeySpec = KeySpec {
            key: "options.default_registry",
            value_type: ValueType::String { default: None },
            title: "Default registry",
            description: "Registry used when an artifact reference names no registry. Ignored when a \
                           `[[registries]]` entry is declared — the array's default entry expands short \
                           identifiers instead. Overridden by the `--registry` flag or \
                           `GRIM_DEFAULT_REGISTRY` environment variable when set. Falls back to \
                           `ghcr.io/grimoire-rs` when this key, `--registry`, and \
                           `GRIM_DEFAULT_REGISTRY` are all unset.",
            constraints: None,
            section: ConfigSection::General,
        };
        const CLIENTS: KeySpec = KeySpec {
            key: "options.clients",
            value_type: ValueType::StringSet {
                values: ClientTarget::VALUE_NAMES,
                default: None,
            },
            title: "Clients",
            description: "Determines which clients receive installs and updates when `--client` is \
                           absent. When left empty in a project, the detected clients plus the global \
                           list receive them, falling back to the generic `agents` client when there \
                           are none.",
            // Closed set — already machine-readable via ConfigEntry::values,
            // no item-pattern needed.
            constraints: None,
            section: ConfigSection::General,
        };
        const SHOW_DEPRECATED: KeySpec = KeySpec {
            key: "options.show_deprecated",
            value_type: ValueType::Bool {
                default: Some(defaults::SHOW_DEPRECATED),
            },
            title: "Show deprecated",
            description: "Controls whether deprecated artifacts appear in `grim search` and the TUI \
                           catalog. Hidden by default unless already installed.",
            constraints: None,
            section: ConfigSection::General,
        };
        const TUI_DEFAULT_VIEW: KeySpec = KeySpec {
            key: "options.tui.default_view",
            value_type: ValueType::Enum {
                values: DefaultView::VALUE_NAMES,
                default: Some(defaults::DEFAULT_VIEW.as_str()),
            },
            title: "Default view",
            description: "Sets the view the browser opens in. Defaults to `tree`, grouping items by \
                           path segments; `flat` lists them ungrouped.",
            constraints: None,
            section: ConfigSection::Tui,
        };
        const TUI_GROUP_BY_TYPE: KeySpec = KeySpec {
            key: "options.tui.group_by_type",
            value_type: ValueType::Bool {
                default: Some(defaults::GROUP_BY_TYPE),
            },
            title: "Group by type",
            description: "Controls whether a type-level group (skill, rule, agent, mcp, or bundle) appears \
                           between the registry root and path segments in tree view. Disabled by default.",
            constraints: None,
            section: ConfigSection::Tui,
        };
        const TUI_TREE_SEPARATORS: KeySpec = KeySpec {
            key: "options.tui.tree_separators",
            value_type: ValueType::StringList {
                default: Some(defaults::TREE_SEPARATORS),
            },
            title: "Tree separators",
            description: "Sets the characters that split the repository path into nested groups in \
                           tree view. Defaults to `/`; each entry must be a single character.",
            // Open list (not a closed set) whose items carry a shape rule
            // beyond membership — advisory pattern + the width rule the
            // pattern can't express (see TREE_SEPARATOR_ITEM_PATTERN).
            constraints: Some(ValueConstraints {
                item_pattern: TREE_SEPARATOR_ITEM_PATTERN,
                item_width: 1,
            }),
            section: ConfigSection::Tui,
        };
        const TUI_EXPAND_LEVELS: KeySpec = KeySpec {
            key: "options.tui.expand_levels",
            value_type: ValueType::U32 {
                default: defaults::EXPAND_LEVELS,
            },
            title: "Expand levels",
            description: "Sets how many levels of the grouped tree are expanded when the browser opens. \
                           Defaults to `1` (registry roots only); `0` expands the tree fully.",
            constraints: None,
            section: ConfigSection::Tui,
        };
        const TUI_SORT: KeySpec = KeySpec {
            key: "options.tui.sort",
            value_type: ValueType::Enum {
                values: SortMode::VALUE_NAMES,
                // Unset is the kind-then-name grouping, which no listed
                // value spells — so there is no default to name here.
                default: None,
            },
            title: "Sort",
            description: "Sets the order the browser opens in: `name`, `updated`, `rating` or \
                           `downloads`, the same orders `grim search --sort` applies. Unset, the \
                           browser groups by kind and then by name. Overridden by the `--sort` flag \
                           when given.",
            constraints: None,
            section: ConfigSection::Tui,
        };
        const TUI_SORT_ORDER: KeySpec = KeySpec {
            key: "options.tui.sort_order",
            value_type: ValueType::Enum {
                values: SortOrder::VALUE_NAMES,
                // Unset is "the order's own direction", which depends on
                // `sort` — not a fixed value.
                default: None,
            },
            title: "Sort order",
            description: "Sets the direction the opening order runs in, `asc` or `desc`. Unset, each \
                           order runs its natural way: `name` ascending, every other order and the \
                           default grouping with the biggest or newest first.",
            constraints: None,
            section: ConfigSection::Tui,
        };
        const SEARCH_MIN_RELEVANCE: KeySpec = KeySpec {
            key: "options.search_min_relevance",
            value_type: ValueType::U32 {
                default: defaults::SEARCH_MIN_RELEVANCE,
            },
            title: "Search minimum relevance",
            description: "Sets how relevant a search result must be to be listed, as a percentage of the \
                           best hit's score, from `0` to `100`. Defaults to `50`; `0` lists every match. \
                           Applies to `grim search`, the TUI search and the MCP `grim_search` tool.",
            constraints: None,
            section: ConfigSection::General,
        };
        const EXPERIMENTAL_HOOKS: KeySpec = KeySpec {
            key: "options.experimental.hooks",
            // Literal `false` rather than a `config::defaults` const: the
            // runtime fallback is `bool::default()` on a plain field, and
            // `experimental_hooks_spec_matches_derived_default` pins this
            // against `ExperimentalOptions::default()`.
            value_type: ValueType::Bool { default: Some(false) },
            title: "Experimental hooks",
            description: "Controls whether `grim install` arms declared hooks in your AI clients. When \
                           unset, install arms nothing and removes grim's existing hook registrations; \
                           no environment variable overrides this.",
            constraints: None,
            section: ConfigSection::Experimental,
        };
        const EXPERIMENTAL_SETTINGS: KeySpec = KeySpec {
            key: "options.experimental.settings",
            value_type: ValueType::Bool { default: Some(false) },
            title: "Experimental settings",
            description: "Controls whether `grim install` writes declared settings into your AI clients' own \
                           config files. When unset, install writes and removes no settings; no environment \
                           variable overrides this.",
            constraints: None,
            section: ConfigSection::Experimental,
        };
        const EXPERIMENTAL_MODS: KeySpec = KeySpec {
            key: "options.experimental.mods",
            value_type: ValueType::Bool { default: Some(false) },
            title: "Experimental mods",
            description: "Controls whether `grim install` renders declared mods into the clients that \
                           host them. When unset, install writes and removes no mod output; no \
                           environment variable overrides this.",
            constraints: None,
            section: ConfigSection::Experimental,
        };
        const EXPERIMENTAL_NATIVE_KEYS: KeySpec = KeySpec {
            key: "options.experimental.native_keys",
            value_type: ValueType::Bool { default: Some(false) },
            title: "Experimental native keys",
            description: "Controls whether `grim install` writes native vendor fields that make a client \
                           run commands or that grim does not classify. When unset, a package carrying one \
                           is skipped for that client; harmless fields install either way; no environment \
                           variable overrides this.",
            constraints: None,
            section: ConfigSection::Experimental,
        };
        const TUI_THEME: KeySpec = KeySpec {
            key: "options.tui.theme",
            value_type: ValueType::Enum {
                values: TuiTheme::VALUE_NAMES,
                default: Some(TuiTheme::Terminal.as_str()),
            },
            title: "Theme",
            description: "Color theme of the catalog browser.",
            constraints: None,
            section: ConfigSection::Tui,
        };
        match self {
            Self::DefaultRegistry => &DEFAULT_REGISTRY,
            Self::Clients => &CLIENTS,
            Self::ShowDeprecated => &SHOW_DEPRECATED,
            Self::TuiDefaultView => &TUI_DEFAULT_VIEW,
            Self::TuiGroupByType => &TUI_GROUP_BY_TYPE,
            Self::TuiTreeSeparators => &TUI_TREE_SEPARATORS,
            Self::TuiExpandLevels => &TUI_EXPAND_LEVELS,
            Self::TuiSort => &TUI_SORT,
            Self::TuiSortOrder => &TUI_SORT_ORDER,
            Self::SearchMinRelevance => &SEARCH_MIN_RELEVANCE,
            Self::ExperimentalHooks => &EXPERIMENTAL_HOOKS,
            Self::ExperimentalSettings => &EXPERIMENTAL_SETTINGS,
            Self::TuiTheme => &TUI_THEME,
            Self::ExperimentalMods => &EXPERIMENTAL_MODS,
            Self::ExperimentalNativeKeys => &EXPERIMENTAL_NATIVE_KEYS,
        }
    }

    /// Parse a dotted key against every fixed key's spec, `None` when no
    /// fixed key matches (the caller falls through to the `registry.*`
    /// parse branch).
    pub fn parse(key: &str) -> Option<ConfigKey> {
        Self::ALL.into_iter().find(|k| k.spec().key == key)
    }
}

/// The 6 per-registry field names addressable as `registry.<alias>.<field>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RegistryField {
    Oci,
    Index,
    Include,
    Exclude,
    Default,
    Insecure,
}

impl RegistryField {
    /// Every registry field, in `oci, index, default, include, exclude,
    /// insecure` order.
    ///
    /// **Append here, never insert.** This array is the item order of
    /// `grim config registry fields --format json`, and consumers index it
    /// positionally — the VS Code extension reads this report, and a test
    /// in `api::config_report` addressed the `default` row as `items[2]`
    /// until `include`/`exclude` were added. Inserting the two filter
    /// fields before `default` (the shape first written) silently moved a
    /// shipped index; appending leaves every existing position untouched,
    /// matching the append-only discipline `VENDOR_ROOTS` rows and enum
    /// literals already follow.
    pub const ALL: [RegistryField; 6] = [
        RegistryField::Oci,
        RegistryField::Index,
        RegistryField::Default,
        RegistryField::Include,
        RegistryField::Exclude,
        RegistryField::Insecure,
    ];

    /// This field's short name — the last segment of its pattern key
    /// (`registry.<alias>.oci` → `"oci"`). Used by `grim config registry
    /// fields`, whose rows are keyed by field name rather than a dotted
    /// pattern (there is no alias to interpolate).
    pub fn field_name(self) -> &'static str {
        match self {
            Self::Oci => "oci",
            Self::Index => "index",
            Self::Include => "include",
            Self::Exclude => "exclude",
            Self::Default => "default",
            Self::Insecure => "insecure",
        }
    }

    /// This field's static metadata. `key` is a pattern string
    /// (`registry.<alias>.oci`) — not a literal dotted key, since the
    /// alias segment is user-supplied.
    pub fn spec(self) -> &'static KeySpec {
        const OCI: KeySpec = KeySpec {
            key: "registry.<alias>.oci",
            value_type: ValueType::String { default: None },
            title: "OCI registry ref",
            description: "Sets the OCI registry host, for example `ghcr.io` or `ghcr.io/acme` with a \
                           namespace. Mutually exclusive with `index` on the same registry entry.",
            constraints: None,
            section: ConfigSection::Registry,
        };
        const INDEX: KeySpec = KeySpec {
            key: "registry.<alias>.index",
            value_type: ValueType::String { default: None },
            title: "Package-index locator",
            description: "Sets a package-index locator that replaces the `_catalog` registry listing. \
                           Accepts an `http(s)://` base or a git repository URL. Mutually exclusive with \
                           `oci` on the same registry entry.",
            constraints: None,
            section: ConfigSection::Registry,
        };
        const INCLUDE: KeySpec = KeySpec {
            key: "registry.<alias>.include",
            value_type: ValueType::StringList { default: None },
            title: "Include patterns",
            description: "Narrows registry browsing to repositories matching at least one of these \
                           glob patterns. Each pattern is tested against two strings — the repository path \
                           (`acme/tools`) and the fully-qualified reference (`ghcr.io/acme/tools`) — and a hit \
                           on either counts, so a bare pattern matches on every host while a host-qualified \
                           pattern matches on that host only. Values are never comma-split (a comma is glob \
                           alternation), so `grim config set` writes exactly one pattern and replaces the whole \
                           list. Unset (the default) shows every repository from this registry. \
                           Affects browsing only; a direct reference to a hidden package still \
                           resolves and installs.",
            constraints: None,
            section: ConfigSection::Registry,
        };
        const EXCLUDE: KeySpec = KeySpec {
            key: "registry.<alias>.exclude",
            value_type: ValueType::StringList { default: None },
            title: "Exclude patterns",
            description: "Hides repositories matching any of these glob patterns from registry \
                           browsing. Each pattern is tested against two strings — the repository path \
                           (`acme/tools`) and the fully-qualified reference (`ghcr.io/acme/tools`) — and a hit \
                           on either counts, so a bare pattern hides on every host while a host-qualified \
                           pattern hides on that host only. Values are never comma-split (a comma is glob \
                           alternation), so `grim config set` writes exactly one pattern and replaces the whole \
                           list. Wins over `include` wherever both match. Unset (the default) hides nothing. \
                           Affects browsing only; a direct reference to a hidden package still \
                           resolves and installs.",
            constraints: None,
            section: ConfigSection::Registry,
        };
        // Not an `[options]`/`[options.tui]` key, so there is no matching
        // `config::defaults` const — this literal instead mirrors
        // `RegistryConfig`'s own serde-derived `bool` default (`false`).
        const DEFAULT: KeySpec = KeySpec {
            key: "registry.<alias>.default",
            value_type: ValueType::Bool { default: Some(false) },
            title: "Default registry flag",
            description: "Controls whether this registry is the primary one short identifiers expand \
                           against. Only one entry may set this; the first entry wins when none do.",
            constraints: None,
            section: ConfigSection::Registry,
        };
        // Same rationale as `DEFAULT` above: mirrors `RegistryConfig`'s
        // serde-derived `bool` default, not a `config::defaults` const.
        const INSECURE: KeySpec = KeySpec {
            key: "registry.<alias>.insecure",
            value_type: ValueType::Bool { default: Some(false) },
            title: "Plain-HTTP transport",
            description: "Controls whether this registry is contacted over plain HTTP instead of HTTPS. \
                           Disabled by default; enabling it in a committed `grimoire.toml` downgrades \
                           transport for every collaborator who clones the project. Adds up with the \
                           `GRIM_INSECURE_REGISTRIES` environment variable, which still covers hosts no \
                           entry declares.",
            constraints: None,
            section: ConfigSection::Registry,
        };
        match self {
            Self::Oci => &OCI,
            Self::Index => &INDEX,
            Self::Include => &INCLUDE,
            Self::Exclude => &EXCLUDE,
            Self::Default => &DEFAULT,
            Self::Insecure => &INSECURE,
        }
    }
}

/// The one addressable per-vendor field, `options.vendors.<name>.shared_skills`.
///
/// A *dynamic* key like [`RegistryField`], not a [`ConfigKey`] arm: there is
/// one instance per client name, so it cannot live in the fixed
/// `ConfigKey::ALL` array. `key` is a pattern string — the `<name>` segment
/// is supplied by the user and validated against the closed client set.
///
/// The default is `None`: unset is neither literal, it lets grim decide per
/// run whether a pool reader joins a pool another client writes. The
/// tripwire is `vendor_shared_skills_spec_matches_derived_default`.
pub const VENDOR_SHARED_SKILLS: KeySpec = KeySpec {
    key: "options.vendors.<name>.shared_skills",
    value_type: ValueType::Bool { default: None },
    title: "Shared skills pool",
    description: "Controls whether this client's skills install into the shared `.agents/skills` \
                   pool instead of its own directory. Unset, a client that reads the pool joins it \
                   only when another selected client already writes there, and `false` always keeps \
                   its own directory. Setting it to `true` is refused for a client that does not \
                   read the pool.",
    constraints: None,
    section: ConfigSection::Vendors,
};

/// The host-declaration field, `options.vendors.<name>.plugin_api`.
///
/// Dynamic like [`VENDOR_SHARED_SKILLS`]. A string with the closed value set
/// `{v1, v2}` checked at set and load time, and only under `opencode`.
pub const VENDOR_PLUGIN_API: KeySpec = KeySpec {
    key: "options.vendors.<name>.plugin_api",
    value_type: ValueType::String { default: None },
    title: "Plugin API generation",
    description: "Names the plugin API generation this client's host runs, for the mods grim \
                   renders into it. Only `opencode` hosts mods through a plugin API. Unset means \
                   `v2`. Set `v1` for an OpenCode that still runs the V1 plugin API: grim then \
                   writes no mod for it.",
    constraints: None,
    section: ConfigSection::Vendors,
};

/// The config format generation, `options.vendors.<name>.format`.
///
/// Dynamic like [`VENDOR_SHARED_SKILLS`]. A string with the closed value set
/// `{v1, v2}` checked at set and load time, and only under `opencode`.
pub const VENDOR_FORMAT: KeySpec = KeySpec {
    key: "options.vendors.<name>.format",
    value_type: ValueType::String { default: None },
    title: "Config format generation",
    description: "Names the config format generation grim writes for this client. Only `opencode` \
                   has more than one, `v1` and `v2`. Unset means the newest generation grim \
                   renders, which a later grim release may move. Set `v1` for an OpenCode 1.x client.",
    constraints: None,
    section: ConfigSection::Vendors,
};

/// The permission-derivation opt-out, `options.vendors.<name>.derive_permission`.
///
/// Dynamic like [`VENDOR_SHARED_SKILLS`]. The default is `None`: unset derives
/// the block. Only `opencode` and `kilo` accept it.
pub const VENDOR_DERIVE_PERMISSION: KeySpec = KeySpec {
    key: "options.vendors.<name>.derive_permission",
    value_type: ValueType::Bool { default: None },
    title: "Derived permission block",
    description: "Controls whether grim derives a `permission` block from an agent's `tools` for this \
                   client. Unset derives it, and `false` keeps the agent without one. Only `opencode` \
                   and `kilo` derive a block.",
    constraints: None,
    section: ConfigSection::Vendors,
};

/// The field name of [`VENDOR_DERIVE_PERMISSION`].
pub const VENDOR_DERIVE_PERMISSION_FIELD_NAME: &str = "derive_permission";

/// The field name of [`VENDOR_FORMAT`].
pub const VENDOR_FORMAT_FIELD_NAME: &str = "format";

/// The field name of [`VENDOR_PLUGIN_API`].
pub const VENDOR_PLUGIN_API_FIELD_NAME: &str = "plugin_api";

/// The field name addressable under a vendor table — the last segment of
/// [`VENDOR_SHARED_SKILLS`]'s pattern key, used by the key parser and by the
/// unknown-field error message.
pub const VENDOR_FIELD_NAME: &str = "shared_skills";

/// The addressable `[plugin]` fields, `plugin.<field>`.
///
/// A registry of its own rather than `ConfigKey` arms: `[plugin]` is a
/// project-only table outside `[options]`, so it has no place in the
/// `ConfigOptions` drift tests or in a global-scope listing.
/// `plugin.rename.strip_prefix`, `plugin.author`, `plugin.keywords` and
/// `plugin.tags` are deliberately not addressable — a rule, an object and
/// two lists are authored in `grimoire.toml` by hand.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PluginField {
    Name,
    Description,
    Version,
    Logo,
    Homepage,
    Repository,
    Documentation,
    Support,
    License,
    Category,
}

impl PluginField {
    /// Every plugin field, in the order `grim config list` emits them
    /// (after every other row) — **append only**, like [`ConfigKey::ALL`].
    pub const ALL: [PluginField; 10] = [
        PluginField::Name,
        PluginField::Description,
        PluginField::Version,
        PluginField::Logo,
        PluginField::Homepage,
        PluginField::Repository,
        PluginField::Documentation,
        PluginField::Support,
        PluginField::License,
        PluginField::Category,
    ];

    /// This field's static metadata.
    pub fn spec(self) -> &'static KeySpec {
        const NAME: KeySpec = KeySpec {
            key: "plugin.name",
            value_type: ValueType::String { default: None },
            title: "Plugin name",
            description: "Sets the name of the plugin `grim export plugin --project` builds from this \
                           project. Overridden by the `--name` flag when given.",
            constraints: None,
            section: ConfigSection::Plugin,
        };
        const DESCRIPTION: KeySpec = KeySpec {
            key: "plugin.description",
            value_type: ValueType::String { default: None },
            title: "Plugin description",
            description: "Sets the description written to the exported plugin, at most 500 characters. \
                           Overridden by the `--description` flag when given.",
            constraints: None,
            section: ConfigSection::Plugin,
        };
        const VERSION: KeySpec = KeySpec {
            key: "plugin.version",
            value_type: ValueType::String { default: None },
            title: "Plugin version",
            description: "Sets the plugin version base, a semver version without build metadata; grim \
                           appends a content-hash suffix on export. Overridden by the `--version` flag \
                           when given.",
            constraints: None,
            section: ConfigSection::Plugin,
        };
        const LOGO: KeySpec = KeySpec {
            key: "plugin.logo",
            value_type: ValueType::String { default: None },
            title: "Plugin logo",
            description: "Sets the plugin logo, a `.png` or `.svg` file relative to the `grimoire.toml` \
                           directory, shipped as `assets/logo.<ext>` in every exported plugin. Overridden \
                           by the `--logo` flag when given.",
            constraints: None,
            section: ConfigSection::Plugin,
        };
        const HOMEPAGE: KeySpec = KeySpec {
            key: "plugin.homepage",
            value_type: ValueType::String { default: None },
            title: "Plugin home page",
            description: "Sets the plugin's home page, an `https://` link.",
            constraints: None,
            section: ConfigSection::Plugin,
        };
        const REPOSITORY: KeySpec = KeySpec {
            key: "plugin.repository",
            value_type: ValueType::String { default: None },
            title: "Plugin repository",
            description: "Sets the plugin's source repository, an `https://` link.",
            constraints: None,
            section: ConfigSection::Plugin,
        };
        const DOCUMENTATION: KeySpec = KeySpec {
            key: "plugin.documentation",
            value_type: ValueType::String { default: None },
            title: "Plugin documentation",
            description: "Sets the plugin's documentation, an `https://` link.",
            constraints: None,
            section: ConfigSection::Plugin,
        };
        const SUPPORT: KeySpec = KeySpec {
            key: "plugin.support",
            value_type: ValueType::String { default: None },
            title: "Plugin support link",
            description: "Sets where users get help, an `https://` link.",
            constraints: None,
            section: ConfigSection::Plugin,
        };
        const LICENSE: KeySpec = KeySpec {
            key: "plugin.license",
            value_type: ValueType::String { default: None },
            title: "Plugin license",
            description: "Sets the plugin's license, preferably an SPDX identifier such as `Apache-2.0`; at most 128 \
                           characters.",
            constraints: None,
            section: ConfigSection::Plugin,
        };
        const CATEGORY: KeySpec = KeySpec {
            key: "plugin.category",
            value_type: ValueType::String { default: None },
            title: "Plugin category",
            description: "Sets the plugin's category, a lowercase slug of at most 32 characters.",
            constraints: None,
            section: ConfigSection::Plugin,
        };
        match self {
            Self::Name => &NAME,
            Self::Description => &DESCRIPTION,
            Self::Version => &VERSION,
            Self::Logo => &LOGO,
            Self::Homepage => &HOMEPAGE,
            Self::Repository => &REPOSITORY,
            Self::Documentation => &DOCUMENTATION,
            Self::Support => &SUPPORT,
            Self::License => &LICENSE,
            Self::Category => &CATEGORY,
        }
    }

    /// Parse a dotted key against every plugin field's spec.
    pub fn parse(key: &str) -> Option<PluginField> {
        Self::ALL.into_iter().find(|f| f.spec().key == key)
    }
}

/// All valid dotted key names (fixed keys' literal keys, then registry
/// field pattern keys, then the per-vendor field pattern key, then the
/// plugin keys), comma-joined for the unknown-key error message.
pub fn valid_keys() -> String {
    let fixed = ConfigKey::ALL.iter().map(|k| k.spec().key);
    let registry = RegistryField::ALL.iter().map(|f| f.spec().key);
    let plugin = PluginField::ALL.iter().map(|f| f.spec().key);
    fixed
        .chain(registry)
        .chain(std::iter::once(VENDOR_SHARED_SKILLS.key))
        .chain(std::iter::once(VENDOR_PLUGIN_API.key))
        .chain(std::iter::once(VENDOR_FORMAT.key))
        .chain(std::iter::once(VENDOR_DERIVE_PERMISSION.key))
        .chain(plugin)
        .collect::<Vec<_>>()
        .join(", ")
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    #[test]
    fn descriptions_carry_no_whitespace_runs() {
        // A `\` line continuation dropped from a wrapped literal ships the
        // indentation as ~28 spaces inside `config list --format json`.
        let specs = ConfigKey::ALL
            .iter()
            .map(|k| k.spec())
            .chain(RegistryField::ALL.iter().map(|f| f.spec()))
            .chain(PluginField::ALL.iter().map(|f| f.spec()));
        for spec in specs {
            assert!(
                !spec.description.contains("  "),
                "{}: whitespace run in description",
                spec.key
            );
        }
    }

    /// `section` is what a settings UI groups panels by, so a key filed under
    /// the wrong one lands in the wrong panel with no other symptom.
    #[test]
    fn every_spec_declares_the_section_its_key_prefix_names() {
        let specs = ConfigKey::ALL
            .iter()
            .map(|k| k.spec())
            .chain(RegistryField::ALL.iter().map(|f| f.spec()))
            .chain(std::iter::once(&VENDOR_SHARED_SKILLS))
            .chain(std::iter::once(&VENDOR_PLUGIN_API))
            .chain(std::iter::once(&VENDOR_FORMAT))
            .chain(std::iter::once(&VENDOR_DERIVE_PERMISSION))
            .chain(PluginField::ALL.iter().map(|f| f.spec()));
        for spec in specs {
            let expected = [
                ("options.tui.", ConfigSection::Tui),
                ("options.experimental.", ConfigSection::Experimental),
                ("options.vendors.", ConfigSection::Vendors),
                ("registry.", ConfigSection::Registry),
                ("plugin.", ConfigSection::Plugin),
            ]
            .into_iter()
            .find(|(prefix, _)| spec.key.starts_with(prefix))
            .map_or(ConfigSection::General, |(_, section)| section);
            assert_eq!(spec.section, expected, "{}: wrong section", spec.key);
            assert_eq!(
                spec.section.advanced(),
                spec.key.starts_with("plugin."),
                "{}: only plugin keys are advanced",
                spec.key
            );
        }
    }

    #[test]
    fn spec_keys_are_unique_and_parse_round_trips() {
        let mut seen = BTreeSet::new();
        for k in ConfigKey::ALL {
            assert!(seen.insert(k.spec().key), "duplicate key: {}", k.spec().key);
            assert_eq!(ConfigKey::parse(k.spec().key), Some(k));
        }
        let mut reg_seen = BTreeSet::new();
        for f in RegistryField::ALL {
            assert!(
                reg_seen.insert(f.spec().key),
                "duplicate registry field key: {}",
                f.spec().key
            );
        }
        assert_eq!(ConfigKey::parse("bogus.key"), None);
    }

    /// Tripwire: `registry.<alias>.default` is the one spec default that
    /// cannot be compile-linked to a `config::defaults` const (it mirrors
    /// `RegistryConfig`'s serde-derived `bool` default, which is not
    /// const-evaluable) — pin the literal against the real derived default.
    #[test]
    fn registry_typed_defaults_render_expected_strings() {
        // Pin the typed defaults' rendered CLI string form — a StringList
        // default renders comma-joined, a U32 default renders its decimal
        // digits — against the values `config::defaults` actually holds.
        assert_eq!(
            ConfigKey::TuiTreeSeparators.spec().value_type.default_str(),
            Some("/".to_string())
        );
        assert_eq!(
            ConfigKey::TuiExpandLevels.spec().value_type.default_str(),
            Some("1".to_string())
        );
    }

    /// Drift test: `field_name()` must be the literal last segment of
    /// `spec().key` for every registry field — a renamed variant or a
    /// `spec()`/`field_name()` edit that falls out of sync is caught here.
    #[test]
    fn registry_field_name_matches_spec_key_suffix() {
        for f in RegistryField::ALL {
            assert!(
                f.spec().key.ends_with(f.field_name()),
                "spec().key {:?} must end with field_name() {:?}",
                f.spec().key,
                f.field_name()
            );
        }
    }

    /// Plan C-010 / S-011: `RegistryField::ALL` grows 3 → 5 with `Include`/
    /// `Exclude`; both are `ValueType::StringList { default: None }` with
    /// no `ValueConstraints` (a glob has no width rule — widening
    /// `ValueConstraints` to make `item_width` optional is refused under
    /// Principle 9, since it is published in `grim config list --format
    /// json`). Already implemented in this stub phase (the drift test
    /// `registry_field_completeness_matches_registry_config` below could
    /// not otherwise compile); this test passes today and pins the fact
    /// explicitly rather than only via the generic schema-matching test.
    #[test]
    fn registry_field_all_keeps_the_shipped_prefix_in_order() {
        // `ALL` is append-only, and the ORDER of all five shipped entries is
        // now a frozen on-the-wire contract, on two released surfaces:
        //
        // - `grim config registry fields --format json` maps over `ALL`, and
        //   the shipped VS Code extension addresses the `default` row
        //   positionally as `items[2]` — that is what froze indices 0..3.
        // - `registry set`'s write-report `fields` array is emitted in `ALL`
        //   order too (design C-021), so two invocations touching the same
        //   fields produce byte-identical arrays. That froze indices 3 and 4
        //   as well, which is why the prefix grew from the `..3` this test
        //   originally guarded. `insecure` shipped at index 5 and is frozen
        //   by the same `fields`-order argument, so the prefix is `..6`.
        //
        // **It stays a PREFIX slice, never `&RegistryField::ALL` whole.** A
        // seventh variant makes `ALL` a `[RegistryField; 7]`, and arrays only
        // implement `PartialEq` at equal lengths — comparing the whole array
        // against a 6-element literal is `can't compare [T; 7] with [T; 6]`,
        // a COMPILE error on the one change this discipline explicitly
        // allows. Slicing keeps an append green and an insert or reorder red,
        // which is the whole point.
        //
        // Inserting a variant anywhere within the first six moves a row on
        // one surface or both (Principle 9). The length assertion below and
        // the key-vector assertion in `api::config_report` both survive an
        // accidental insert — only this one fails.
        assert_eq!(
            &RegistryField::ALL[..6],
            &[
                RegistryField::Oci,
                RegistryField::Index,
                RegistryField::Default,
                RegistryField::Include,
                RegistryField::Exclude,
                RegistryField::Insecure,
            ],
            "append to RegistryField::ALL, never insert — items[2] must stay `default`, \
             and `registry set`'s `fields` order must stay byte-stable"
        );
    }

    #[test]
    fn registry_field_all_has_six_fields_including_include_exclude_and_insecure() {
        assert_eq!(RegistryField::ALL.len(), 6);
        for field in [RegistryField::Include, RegistryField::Exclude] {
            assert!(
                matches!(field.spec().value_type, ValueType::StringList { default: None }),
                "{}: expected ValueType::StringList {{ default: None }}",
                field.field_name()
            );
            assert!(
                field.spec().constraints.is_none(),
                "{}: expected no ValueConstraints",
                field.field_name()
            );
        }
    }

    /// The lowercase literal is the machine-readable marker a positional
    /// consumer substring-matches to learn these two lists are not
    /// comma-separated (W-15). Case matters: sentence-start would capitalize
    /// it, so the phrase is kept mid-sentence. Asserted on the token alone —
    /// pinning the sentence would fight every future style pass.
    #[test]
    fn filter_field_descriptions_carry_the_never_comma_split_marker() {
        for field in [RegistryField::Include, RegistryField::Exclude] {
            let description = field.spec().description;
            assert!(
                description.contains("never comma-split"),
                "{}: description must carry the literal `never comma-split`; got {description:?}",
                field.field_name()
            );
        }
    }

    #[test]
    fn registry_default_spec_matches_registry_config_derived_default() {
        use crate::config::declaration::RegistryConfig;
        assert_eq!(
            RegistryField::Default.spec().value_type.default_str(),
            Some(RegistryConfig::default().default.to_string())
        );
    }

    /// Whitespace-normalize like the metadata: collapse newlines/multiple
    /// spaces to single spaces, matching how a schema description
    /// (rustdoc joined with `\n`) is authored here as a `&'static str`.
    fn normalize_ws(s: &str) -> String {
        s.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    /// Recursively flatten a JSON object into dotted paths, prefixed
    /// `options.` — mirrors the on-disk `[options]` / `[options.tui]`
    /// table nesting.
    fn flatten_options(value: &serde_json::Value, prefix: &str, out: &mut BTreeSet<String>) {
        let serde_json::Value::Object(map) = value else {
            return;
        };
        for (k, v) in map {
            let path = format!("{prefix}.{k}");
            if v.is_object() {
                flatten_options(v, &path, out);
            } else {
                out.insert(path);
            }
        }
    }

    /// A fully-populated `ConfigOptions` — every field set/non-empty/true so
    /// no serde skip fires, including one `[options.vendors]` entry.
    fn fully_populated_options() -> crate::config::declaration::ConfigOptions {
        use crate::config::declaration::{ConfigOptions, DefaultView, ExperimentalOptions, TuiOptions, VendorOptions};
        ConfigOptions {
            // `true`, not `Default::default()`: a defaulted table serde-skips,
            // and this fixture exists precisely to defeat every skip.
            experimental: ExperimentalOptions {
                hooks: true,
                settings: true,
                mods: true,
                native_keys: true,
            },
            default_registry: Some("ghcr.io/acme".to_string()),
            clients: vec!["claude".to_string()],
            tui: TuiOptions {
                default_view: Some(DefaultView::Tree),
                group_by_type: true,
                tree_separators: vec!["/".to_string()],
                expand_levels: Some(1),
                sort: Some(crate::catalog::SortMode::Rating),
                sort_order: Some(crate::catalog::SortOrder::Desc),
                theme: Some(crate::config::declaration::TuiTheme::Dark),
            },
            show_deprecated: true,
            search_min_relevance: Some(30),
            vendors: [(
                "claude".to_string(),
                VendorOptions {
                    shared_skills: Some(true),
                    plugin_api: Some("v2".to_string()),
                    format: Some("v2".to_string()),
                    derive_permission: Some(false),
                },
            )]
            .into_iter()
            .collect(),
        }
    }

    #[test]
    fn config_options_completeness_matches_config_key_all() {
        // DRIFT TEST 1: a fully-populated ConfigOptions (every field
        // set/non-empty/true, so no serde skip fires) must produce exactly
        // the dotted-key set ConfigKey::ALL declares — in both directions.
        let value = serde_json::to_value(fully_populated_options()).expect("ConfigOptions must serialize");
        let mut flattened = BTreeSet::new();
        flatten_options(&value, "options", &mut flattened);

        // `options.vendors.*` is a DYNAMIC key family (one per client name),
        // like `registry.<alias>.*`: it has no ConfigKey arm by design, so
        // its instances are removed here and checked against the pattern
        // spec by `vendor_field_completeness_matches_vendor_options`.
        let vendor_keys: BTreeSet<String> = flattened
            .iter()
            .filter(|k| k.starts_with("options.vendors."))
            .cloned()
            .collect();
        assert_eq!(
            vendor_keys,
            BTreeSet::from([
                "options.vendors.claude.derive_permission".to_string(),
                "options.vendors.claude.format".to_string(),
                "options.vendors.claude.plugin_api".to_string(),
                "options.vendors.claude.shared_skills".to_string(),
            ]),
            "the populated vendor entry must flatten to exactly its one dynamic key"
        );
        flattened.retain(|k| !k.starts_with("options.vendors."));

        let expected: BTreeSet<String> = ConfigKey::ALL.iter().map(|k| k.spec().key.to_string()).collect();
        assert_eq!(
            flattened, expected,
            "every fixed ConfigOptions field (fully populated) must have exactly one ConfigKey spec, and vice versa"
        );
    }

    #[test]
    fn vendor_field_completeness_matches_vendor_options() {
        // DRIFT TEST: a fully-populated VendorOptions must produce exactly
        // the field set the per-vendor spec declares. A second field added
        // to VendorOptions without a matching spec fails here.
        use crate::config::declaration::VendorOptions;
        let value = serde_json::to_value(VendorOptions {
            shared_skills: Some(true),
            plugin_api: Some("v2".to_string()),
            format: Some("v2".to_string()),
            derive_permission: Some(false),
        })
        .expect("VendorOptions must serialize");
        let fields: BTreeSet<String> = value
            .as_object()
            .expect("VendorOptions must serialize as an object")
            .keys()
            .cloned()
            .collect();
        assert_eq!(
            fields,
            BTreeSet::from([
                VENDOR_FIELD_NAME.to_string(),
                VENDOR_PLUGIN_API_FIELD_NAME.to_string(),
                VENDOR_FORMAT_FIELD_NAME.to_string(),
                VENDOR_DERIVE_PERMISSION_FIELD_NAME.to_string(),
            ]),
            "every VendorOptions field must have exactly one spec, and vice versa"
        );
        assert!(
            VENDOR_SHARED_SKILLS.key.ends_with(VENDOR_FIELD_NAME),
            "the spec pattern key must end with the addressable field name"
        );
    }

    /// Tripwire mirroring `registry_default_spec_matches_registry_config_derived_default`:
    /// the per-vendor spec default is a literal, so pin it against the real
    /// derived default it claims to mirror.
    #[test]
    fn vendor_shared_skills_spec_matches_derived_default() {
        use crate::config::declaration::VendorOptions;
        assert_eq!(
            VENDOR_SHARED_SKILLS.value_type.default_str(),
            VendorOptions::default().shared_skills.map(|v| v.to_string())
        );
    }

    #[test]
    fn plugin_fields_parse_and_match_plugin_meta_minus_the_structured_fields() {
        // DRIFT TEST: every scalar `[plugin]` field has exactly one spec;
        // the rename rule, the author object and the two lists are
        // deliberately left unaddressable.
        use crate::config::plugin_meta::{PluginAuthor, PluginMeta, RenameRule};
        let text = || Some("x".to_string());
        let meta = PluginMeta {
            name: Some("team".into()),
            description: Some("d".into()),
            version: Some("1.0.0".into()),
            logo: Some("logo.svg".into()),
            readme: Some("README.md".into()),
            changelog: Some("CHANGELOG.md".into()),
            rename: Some(RenameRule {
                strip_prefix: "x-".into(),
            }),
            author: Some(PluginAuthor {
                name: "A".into(),
                email: None,
                url: None,
            }),
            homepage: text(),
            repository: text(),
            documentation: text(),
            support: text(),
            license: text(),
            keywords: vec!["k".into()],
            tags: vec!["t".into()],
            category: text(),
        };
        let mut fields: BTreeSet<String> = serde_json::to_value(meta)
            .expect("PluginMeta must serialize")
            .as_object()
            .expect("PluginMeta must serialize as an object")
            .keys()
            .cloned()
            .collect();
        for structured in ["rename", "author", "keywords", "tags", "readme", "changelog"] {
            assert!(fields.remove(structured), "{structured}");
        }
        let expected: BTreeSet<String> = PluginField::ALL
            .iter()
            .map(|f| {
                f.spec()
                    .key
                    .strip_prefix("plugin.")
                    .expect("plugin. prefix")
                    .to_string()
            })
            .collect();
        assert_eq!(fields, expected);
        for f in PluginField::ALL {
            assert_eq!(PluginField::parse(f.spec().key), Some(f));
        }
        assert_eq!(PluginField::parse("plugin.rename.strip_prefix"), None);
        assert!(valid_keys().ends_with(
            "plugin.name, plugin.description, plugin.version, plugin.logo, plugin.homepage, plugin.repository, \
             plugin.documentation, plugin.support, plugin.license, plugin.category"
        ));
    }

    #[test]
    fn registry_field_completeness_matches_registry_config() {
        // DRIFT TEST: a fully-populated RegistryConfig (every field
        // set/non-empty/true, so no serde skip fires) must produce exactly
        // the field-name set RegistryField::ALL declares, once the alias
        // selector key (the `registry.<alias>` segment itself, not an
        // addressable field) is removed.
        use crate::config::declaration::RegistryConfig;
        let config = RegistryConfig {
            insecure: true,
            alias: Some("acme".to_string()),
            oci: Some("ghcr.io/acme".to_string()),
            index: Some("https://index.example".to_string()),
            include: vec!["acme/platform".to_string()],
            exclude: vec!["acme/platform/legacy".to_string()],
            default: true,
        };
        let value = serde_json::to_value(&config).expect("RegistryConfig must serialize");
        let mut fields: BTreeSet<String> = value
            .as_object()
            .expect("RegistryConfig must serialize as an object")
            .keys()
            .cloned()
            .collect();
        assert!(
            fields.remove("alias"),
            "alias selector key must be present before removal"
        );

        let expected: BTreeSet<String> = RegistryField::ALL
            .iter()
            .map(|f| {
                f.spec()
                    .key
                    .strip_prefix("registry.<alias>.")
                    .expect("registry field key must carry the registry.<alias>. prefix")
                    .to_string()
            })
            .collect();
        assert_eq!(
            fields, expected,
            "every RegistryConfig field (fully populated, alias removed) must have exactly one RegistryField \
             spec, and vice versa"
        );
    }

    // ── DRIFT TEST 2: metadata tripwire against the published JSON schema ──

    /// Resolve a `$ref` to its `$defs` target, tolerating an inline
    /// (non-`$ref`) node by returning it unchanged.
    fn resolve_ref<'a>(schema: &'a serde_json::Value, node: &'a serde_json::Value) -> &'a serde_json::Value {
        match node.get("$ref").and_then(serde_json::Value::as_str) {
            Some(r) => {
                let name = r.rsplit('/').next().unwrap_or(r);
                schema["$defs"].get(name).unwrap_or(node)
            }
            None => node,
        }
    }

    /// Unwrap an `Option<T>` field's `anyOf: [T, null]` shape (or a direct
    /// `$ref`) down to the inner type node.
    fn unwrap_nullable<'a>(schema: &'a serde_json::Value, node: &'a serde_json::Value) -> &'a serde_json::Value {
        let node = resolve_ref(schema, node);
        if let Some(any_of) = node.get("anyOf").and_then(serde_json::Value::as_array) {
            for variant in any_of {
                if variant.get("type").and_then(serde_json::Value::as_str) != Some("null") {
                    return resolve_ref(schema, variant);
                }
            }
        }
        node
    }

    fn schema_has_type(node: &serde_json::Value, ty: &str) -> bool {
        match node.get("type") {
            Some(serde_json::Value::String(s)) => s == ty,
            Some(serde_json::Value::Array(arr)) => arr.iter().any(|v| v.as_str() == Some(ty)),
            _ => false,
        }
    }

    fn schema_enum_values(node: &serde_json::Value) -> BTreeSet<String> {
        if let Some(one_of) = node.get("oneOf").and_then(serde_json::Value::as_array) {
            one_of
                .iter()
                .filter_map(|v| v.get("const").and_then(serde_json::Value::as_str))
                .map(String::from)
                .collect()
        } else if let Some(values) = node.get("enum").and_then(serde_json::Value::as_array) {
            values
                .iter()
                .filter_map(serde_json::Value::as_str)
                .map(String::from)
                .collect()
        } else {
            BTreeSet::new()
        }
    }

    fn assert_schema_type_matches(value_type: ValueType, node: &serde_json::Value, spec_key: &str) {
        match value_type {
            ValueType::Bool { .. } => assert!(
                schema_has_type(node, "boolean"),
                "{spec_key}: expected boolean schema type; got {node}"
            ),
            ValueType::U32 { .. } => assert!(
                schema_has_type(node, "integer"),
                "{spec_key}: expected integer schema type; got {node}"
            ),
            ValueType::String { .. } => assert!(
                schema_has_type(node, "string"),
                "{spec_key}: expected string schema type; got {node}"
            ),
            ValueType::StringList { .. } | ValueType::StringSet { .. } => assert!(
                schema_has_type(node, "array"),
                "{spec_key}: expected array schema type; got {node}"
            ),
            ValueType::Enum { values, .. } => {
                let expected: BTreeSet<String> = values.iter().map(|s| s.to_string()).collect();
                assert_eq!(
                    schema_enum_values(node),
                    expected,
                    "{spec_key}: enum values must match the published schema"
                );
            }
        }
    }

    fn assert_description_prefix(node: &serde_json::Value, spec_description: &str, spec_key: &str) {
        let schema_description = node
            .get("description")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_else(|| panic!("{spec_key}: schema property missing a description"));
        let normalized = normalize_ws(schema_description);
        assert!(
            normalized.starts_with(&normalize_ws(spec_description)),
            "{spec_key}: spec description must be a prefix of the schema description; \
             spec={spec_description:?} schema={normalized:?}"
        );
        // The prefix check above is one-directional: it cannot see a superseded
        // sentence in a LATER paragraph, and that is exactly how the old
        // browse-filter candidate rule reached the *published* schema (design
        // C-012). This is the only negative guard on the generated-schema path
        // — `registry_add_help_states_how_a_pattern_is_anchored` guards clap's
        // help, which is a different string. Both superseded spellings are
        // listed: `f790273`'s and the locator-relative one it replaced.
        for superseded in [
            "registry host removed",
            "source-relative",
            "relative to this entry's own locator",
        ] {
            assert!(
                !normalized.contains(superseded),
                "{spec_key}: the published schema still carries superseded wording \
                 {superseded:?} — it must be gone, not merely supplemented; \
                 schema={normalized:?}"
            );
        }
    }

    #[test]
    fn config_key_metadata_matches_published_schema() {
        let schema = serde_json::to_value(crate::config::project_config::config_json_schema())
            .expect("config schema must serialize to JSON");
        let config_options = &schema["$defs"]["ConfigOptions"];
        let tui_options = resolve_ref(&schema, &config_options["properties"]["tui"]);
        let experimental_options = resolve_ref(&schema, &config_options["properties"]["experimental"]);
        let registry_config = &schema["$defs"]["RegistryConfig"];

        for key in ConfigKey::ALL {
            let spec = key.spec();
            let node = match key {
                ConfigKey::DefaultRegistry => &config_options["properties"]["default_registry"],
                ConfigKey::Clients => &config_options["properties"]["clients"],
                ConfigKey::ShowDeprecated => &config_options["properties"]["show_deprecated"],
                ConfigKey::TuiDefaultView => &tui_options["properties"]["default_view"],
                ConfigKey::TuiGroupByType => &tui_options["properties"]["group_by_type"],
                ConfigKey::TuiTreeSeparators => &tui_options["properties"]["tree_separators"],
                ConfigKey::TuiExpandLevels => &tui_options["properties"]["expand_levels"],
                ConfigKey::TuiSort => &tui_options["properties"]["sort"],
                ConfigKey::TuiSortOrder => &tui_options["properties"]["sort_order"],
                ConfigKey::SearchMinRelevance => &config_options["properties"]["search_min_relevance"],
                ConfigKey::ExperimentalHooks => &experimental_options["properties"]["hooks"],
                ConfigKey::ExperimentalSettings => &experimental_options["properties"]["settings"],
                ConfigKey::ExperimentalMods => &experimental_options["properties"]["mods"],
                ConfigKey::ExperimentalNativeKeys => &experimental_options["properties"]["native_keys"],
                ConfigKey::TuiTheme => &tui_options["properties"]["theme"],
            };
            assert_description_prefix(node, spec.description, spec.key);
            let type_node = unwrap_nullable(&schema, node);
            assert_schema_type_matches(spec.value_type, type_node, spec.key);
        }

        for field in RegistryField::ALL {
            let spec = field.spec();
            let node = match field {
                RegistryField::Oci => &registry_config["properties"]["oci"],
                RegistryField::Index => &registry_config["properties"]["index"],
                RegistryField::Include => &registry_config["properties"]["include"],
                RegistryField::Exclude => &registry_config["properties"]["exclude"],
                RegistryField::Default => &registry_config["properties"]["default"],
                RegistryField::Insecure => &registry_config["properties"]["insecure"],
            };
            assert_description_prefix(node, spec.description, spec.key);
            let type_node = unwrap_nullable(&schema, node);
            assert_schema_type_matches(spec.value_type, type_node, spec.key);
        }

        // The per-vendor field is a dynamic key, so its schema node hangs off
        // the `vendors` map's VALUE type rather than off `ConfigOptions`.
        let vendor_options = resolve_ref(
            &schema,
            config_options["properties"]["vendors"]
                .get("additionalProperties")
                .expect("options.vendors must publish an additionalProperties value schema"),
        );
        // The loader rejects `search_min_relevance` above 100; the schema
        // must say so too, or an editor validates a config the loader
        // refuses with exit 78.
        let relevance = unwrap_nullable(&schema, &config_options["properties"]["search_min_relevance"]);
        assert_eq!(
            relevance.get("maximum").and_then(serde_json::Value::as_u64),
            Some(u64::from(defaults::SEARCH_MIN_RELEVANCE_MAX)),
            "options.search_min_relevance must publish its 0–100 range; got {relevance}"
        );

        let node = &vendor_options["properties"][VENDOR_FIELD_NAME];
        assert_description_prefix(node, VENDOR_SHARED_SKILLS.description, VENDOR_SHARED_SKILLS.key);
        let type_node = unwrap_nullable(&schema, node);
        assert_schema_type_matches(VENDOR_SHARED_SKILLS.value_type, type_node, VENDOR_SHARED_SKILLS.key);

        let api_node = &vendor_options["properties"][VENDOR_PLUGIN_API_FIELD_NAME];
        assert_description_prefix(api_node, VENDOR_PLUGIN_API.description, VENDOR_PLUGIN_API.key);
        assert_schema_type_matches(
            VENDOR_PLUGIN_API.value_type,
            unwrap_nullable(&schema, api_node),
            VENDOR_PLUGIN_API.key,
        );

        let format_node = &vendor_options["properties"][VENDOR_FORMAT_FIELD_NAME];
        assert_description_prefix(format_node, VENDOR_FORMAT.description, VENDOR_FORMAT.key);
        assert_schema_type_matches(
            VENDOR_FORMAT.value_type,
            unwrap_nullable(&schema, format_node),
            VENDOR_FORMAT.key,
        );

        let derive_node = &vendor_options["properties"][VENDOR_DERIVE_PERMISSION_FIELD_NAME];
        assert_description_prefix(
            derive_node,
            VENDOR_DERIVE_PERMISSION.description,
            VENDOR_DERIVE_PERMISSION.key,
        );
        assert_schema_type_matches(
            VENDOR_DERIVE_PERMISSION.value_type,
            unwrap_nullable(&schema, derive_node),
            VENDOR_DERIVE_PERMISSION.key,
        );

        let plugin_meta = &schema["$defs"]["PluginMeta"];
        for field in PluginField::ALL {
            let spec = field.spec();
            let node = &plugin_meta["properties"][spec.key.strip_prefix("plugin.").expect("plugin. prefix")];
            assert_description_prefix(node, spec.description, spec.key);
            let type_node = unwrap_nullable(&schema, node);
            assert_schema_type_matches(spec.value_type, type_node, spec.key);
        }
    }

    /// C-153: `options.experimental.hooks` is **appended** — index 10, after
    /// `options.search_min_relevance` — so `grim config list` gains one row
    /// at the end and every existing row keeps its position; the description
    /// is the design record's text verbatim.
    #[test]
    fn c153_experimental_hooks_is_the_appended_eleventh_row() {
        assert_eq!(ConfigKey::ALL.len(), 15);
        assert_eq!(ConfigKey::ALL[9], ConfigKey::SearchMinRelevance);
        assert_eq!(ConfigKey::ALL[10], ConfigKey::ExperimentalHooks);
        let spec = ConfigKey::ExperimentalHooks.spec();
        assert_eq!(spec.key, "options.experimental.hooks");
        assert_eq!(spec.title, "Experimental hooks");
        assert!(matches!(spec.value_type, ValueType::Bool { default: Some(false) }));
        assert_eq!(
            spec.description,
            "Controls whether `grim install` arms declared hooks in your AI clients. When unset, install arms \
             nothing and removes grim's existing hook registrations; no environment variable overrides this."
        );
    }

    /// Appended after the theme row, so `grim config list` gains one row at
    /// the end and every existing row keeps its position.
    #[test]
    fn experimental_mods_is_the_appended_last_row() {
        assert_eq!(ConfigKey::ALL[12], ConfigKey::TuiTheme);
        assert_eq!(ConfigKey::ALL[13], ConfigKey::ExperimentalMods);
        let spec = ConfigKey::ExperimentalMods.spec();
        assert_eq!(spec.key, "options.experimental.mods");
        assert!(matches!(spec.value_type, ValueType::Bool { default: Some(false) }));
    }

    /// Appended after the mods row, so `grim config list` gains one row at
    /// the end and every existing row keeps its position.
    #[test]
    fn experimental_native_keys_is_the_appended_last_row() {
        assert_eq!(ConfigKey::ALL[13], ConfigKey::ExperimentalMods);
        assert_eq!(ConfigKey::ALL[14], ConfigKey::ExperimentalNativeKeys);
        let spec = ConfigKey::ExperimentalNativeKeys.spec();
        assert_eq!(spec.key, "options.experimental.native_keys");
        assert!(matches!(spec.value_type, ValueType::Bool { default: Some(false) }));
    }

    /// Appended after the hook row, so `grim config list` gains one row at
    /// the end of the fixed keys and every existing row keeps its position.
    #[test]
    fn experimental_settings_is_the_appended_twelfth_row() {
        assert_eq!(ConfigKey::ALL.len(), 15);
        assert_eq!(ConfigKey::ALL[10], ConfigKey::ExperimentalHooks);
        assert_eq!(ConfigKey::ALL[11], ConfigKey::ExperimentalSettings);
        let spec = ConfigKey::ExperimentalSettings.spec();
        assert_eq!(spec.key, "options.experimental.settings");
        assert_eq!(spec.title, "Experimental settings");
        assert!(matches!(spec.value_type, ValueType::Bool { default: Some(false) }));
        assert_eq!(
            spec.description,
            "Controls whether `grim install` writes declared settings into your AI clients' own config files. \
             When unset, install writes and removes no settings; no environment variable overrides this."
        );
    }
}
