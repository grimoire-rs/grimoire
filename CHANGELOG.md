# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.17.2] - 2026-12-11

### Added

- Move the consent verbs to grim consent *(consent)*
- Add native vendor keys and a derived OpenCode permission block *(install)*

### Documentation

- Record the index views decision and design *(agents)*
- State the browse filter depth idioms *(config)*
- State that a browse filter's p/** leaves out p itself *(catalog)*
- Name 0.17.2 for the consent move, native keys and the agent-key gate

### Fixed

- Bump serde_json to 1.0.157 for three RUSTSEC advisories *(deps)*
- Show a bundle's update on its row and update its members with it *(tui)*

## [0.17.1] - 2026-12-05

### Added

- Show failures in a dialog with a matching fix action *(tui)*
- Register Claude hooks in exec form at global scope *(hooks)*
- Add common client fields to the envelope *(hook)*
- Let observers add context and a user message *(hook)*
- Deliver user messages and stop requests *(hook)*
- Pass vendor response fields through *(hook)*
- Rewrite a tool result at PostToolUse *(hook)*
- Translate glob matchers per client *(hook)*
- Allow mutators on shell-command tools *(hook)*
- Pass vendor registration fields through *(hook)*
- Dispatch hooks on vendor-native events *(hook)*
- Register native non-command handlers *(hook)*
- Arm Qoder hooks at project scope *(hook)*
- Render hooks for six more clients *(hook)*
- Let a Claude mod ship its own plugin manifest fields *(mod)*
- Rewrite Cursor MCP tool output from a PostToolUse mutator *(hook)*
- Name abandoned entries in the install and add reports *(install)*

### Documentation

- Describe the TUI error dialog and its fix buttons
- Describe the Claude exec form and the duplicate-entry repair *(hooks)*
- Describe pinned members of the same run and the planning pass *(publish)*
- Verify the Qoder Stop gatekeeper *(hook)*
- Re-verify Copilot events and input rewrite *(hook)*
- Describe the Claude plugin manifest file *(mod)*
- Record the vendor object as the Gemini merge-rewrite path *(hook)*
- Record the vendor object as the Gemini tail-call path *(hook)*
- Record the vendor object as the Qoder MCP output path *(hook)*
- Bring the grim skills in line with the 0.17.1 surface *(catalog)*
- Name 0.17.1 as the release the hook changes ship in

### Fixed

- Keep announce titles short and report the real 422 *(announce)*
- Keep one dispatcher entry when a client rewrites its settings *(hooks)*
- Pin members of the same manifest from the run's own plan *(publish)*
- Carry the deny reason Codex requires *(hook)*
- Match Codex's current hook answers and report disabled hooks *(hook)*
- Read Codex hook approval from its trust record *(status)*
- Run the dropped-client reap off the async runtime *(update)*
- Rerun the unit tests when a docs page they read changes *(task)*
- Run the header check under hawkeye 7 and gate it locally *(license)*
- Pin a requires range tag through its claim *(release)*

## [0.17.0] - 2026-11-24

### Added

- Move workspace consent to one kind-free record *(consent)* **BREAKING**
- **Migration:** a workspace consented by an earlier grim is asked again once, because the record moved and is not imported. A run with `--trust-workspace` is unaffected. Settings entries in the record and in `grim consent allow --format json` lose their `settings:` prefix. Both surfaces are experimental.
- Add the experimental mod artifact kind *(mod)*
- Name flat rows and the detail pane by the index placement *(tui)*
- Bound the pre-pass registry fetches (#396) *(update)*

### Documentation

- Correct the install delete claim and two json-interface example messages (#390)
- Flat list and detail pane name rows by the index *(tui)*
- Align the shipped skills with grim 0.17.0 *(catalog)*
- Name the offline add exit and the indexer a mod needs

### Fixed

- End line comments at carriage returns as well as line feeds *(jsonc)*
- Report offline cache miss as offline-blocked, not kind inference *(add)*
- Bump url to 2.5.9 for RUSTSEC-2026-0592 *(deps)*
- Repair cascade floats left below a higher release (#391) *(release)*
- Refuse a skill whose root carries a Claude plugin manifest *(skill)* **BREAKING**
- **Migration:** a skill whose root carries a `.claude-plugin` entry no longer builds, publishes or installs (exit 65, reason `skill-plugin-manifest`). Ship the plugin through a marketplace, or list the entry in `.grimignore`.
- Reuse decoded layers within a run, document the adopted line (#393) *(status)*

## [0.16.1] - 2026-11-19

### Added

- Filter the catalog by several kinds *(tui)*
- Open a filter and sort popup with F *(tui)*
- Edit settings from a config dialog *(tui)*
- Apply config dialog edits to the running browser *(tui)*
- Manage registries from the config dialog *(tui)*
- Size the config dialog to its content and add reset buttons *(tui)*
- Preview and apply config dialog settings live *(tui)*

### Changed

- Expose the config edit seam to the TUI *(config)*

### Documentation

- Document the filter and sort popup *(tui)*
- Document the config dialog *(tui)*
- Describe the dependency and nested bundle fixes
- Explain how to verify the OCX package

### Fixed

- Refuse stale edges of installed entries *(install)*
- Refuse a repository republished as another kind *(resolve)*
- Store install record pins without the tag *(install)*
- Refuse before the first delete *(uninstall)*
- Warn when an edited dependency file is removed *(uninstall)*
- Name the real holder of a kept artifact *(uninstall)*
- Judge a bundle by its nested members *(tui)*
- Show a dependency-only artifact as via-dependency *(tui)*
- Take the kind of a kindless row from the lock *(tui)*
- Install a bundle member of a namespaced registry *(tui)*
- Mark bundle-provided and dependency rows outdated *(tui)*
- Keep the cursor, parent label and pending count in nested views *(tui)*
- List nested bundles in pulled_in *(add)*
- Warn about a dependency hook that stays armed *(remove)*
- Derive a bundle badge from its members *(search)*
- Stop promising an update that update can refuse *(status)*
- Report overrides and redundancy for a declared bundle *(why)*
- Arm nothing on add while a declared hook lacks consent *(hooks)*

## [0.16.0] - 2026-11-17

### Added

- Declare and resolve dependencies between artifacts
- Raise the fetch layer gate from 8 MiB to 32 MiB *(fetch)*
- Add harness settings as an experimental artifact kind *(settings)*
- Add the global client list to a project's detected clients *(install)*
- Publish each package's own README as its description *(publish)*
- Say when a declaration holds back a dependency's request *(lock)*
- Theme module with a terminal-following default and built-in themes *(tui)*
- Kind filter for search, TUI and MCP *(search)*
- Grim-only collector settings through GRIM_CONFIG files *(telemetry)*
- Read a dependency tag as a version claim *(resolve)*
- Relock in the same run so the lock never goes stale *(remove)*
- Add --locked to refuse an out-of-sync lock *(cli)*
- Warn when a lock first records dependencies *(lock)*
- Refuse a rule or agent that ships support files *(rule)* **BREAKING**
- **Migration:** a rule can no longer ship a support directory, and an agent no longer packs README.md, logo.png or logo.svg. Move support files into a skill and require it from the rule with grim.requires.skills.<name>. See upgrading.md#rule-support-dir.
- Look up each package's own README and logo *(publish)*
- Prefer an SVG logo over a PNG *(publish)* **BREAKING**
- **Migration:** a repository that holds both logo.png and logo.svg in the same place now publishes the SVG as its catalog logo. Remove the file you do not want, or name one with `logo` in [description].
- Treat install records as a cache of the disk *(install)*
- Accept the values upstream added and add two rows *(settings)*
- Write the Droid issuer, Copilot scopes and Junie timeout *(mcp)*
- Lift the new Copilot and Claude agent frontmatter keys *(vendor)*

### Changed

- Drop the dead below-pick switch and tighten three tests *(resolve)*
- Load the global config once per run *(config)*
- Extract the registry memo from Graph *(resolve)*
- Extract the held-pin attestation state from Graph *(resolve)*
- Move edge_origin beside EdgeOrigin *(resolve)*
- Read moved pins only for a tagless warning *(resolve)*

### Documentation

- Document declared artifact dependencies
- Add the declared dependencies guide
- Add the settings reference page *(settings)*
- Add a guide to sharing harness settings *(settings)*
- Cover the settings kind across the reference and guide pages
- Re-record the registries cast with today's kind list
- Drift-review the first-party skills for the settings kind *(catalog)*
- State that only grim update moves a pin
- Describe the issue-sweep changes and their upgrade notes
- Describe the rule support directory removal and the catalog lookup
- Teach the support-skill pattern in the first-party skills *(catalog)*
- Split long sentences on the lock and pick pages
- State the retyped-line case of reached_rows *(lock)*
- Describe record adoption and the plain-HTTP credential rule
- Teach record adoption in the grim-usage skill *(catalog)*
- Repoint the moved Droid and Cline documentation links
- Describe the adopted upstream changes
- Drift-review the first-party skills for 0.16.0 *(catalog)*
- Add the upgrade notes the 0.16.0 inventory found missing
- Name the indexer an index needs for the settings kind *(index)*

### Fixed

- Bound the direct resolve fan-out *(resolve)*
- Never replace a stored blob *(store)*
- Install a skill once when a pool reader meets a pool writer
- Write the exclude rule to the common git directory *(install)*
- Keep an adopted MCP entry when its client drops *(install)*
- Drop state outputs their kind may not address *(install)*
- Keep JSONC parseable when a removal sits beside a comment *(install)*
- Re-read kindless cached rows once after an upgrade *(catalog)*
- Name --global in the flag-off remedy at global scope *(hook)*
- Move rmcp to 3.9.0 to clear three RUSTSEC advisories *(deps)*
- Keep existing pins on every relock and edit path *(lock)*
- Judge a path not created yet where its spelling lands *(install)*
- Keep a dropped client's output when its config cannot be read *(install)*
- Report an unparseable TOML config as an error *(install)*
- Bind the other JSON spelling only for clients that pick it *(install)*
- Report entries the relocated-root reap left behind *(install)*
- Print a vendor's MCP decline once per run *(install)*
- Keep an emptied container that holds a comment *(install)*
- Read Claude settings past a byte-order mark *(install)*
- Name a miss without a kind or the reserved tag *(fetch)*
- Apply --log-level *(cli)*
- Judge every binding a nested list names one bundle under *(resolve)*
- Match a held bundle edge under another binding name *(resolve)*
- Judge the rows a held bundle requirement lists *(resolve)*
- Refuse when a held tag was republished onto the moved digest *(resolve)*
- Say what the whole-plugin update moves *(resolve)*
- Find an entry README when the source path is spelled through a link *(publish)*
- Say when a GRIM_LOG value is not usable *(cli)*
- Report an edited file the relocated-root reap kept *(install)*
- Stop opening announcements for a new commit date alone *(announce)*
- Refuse a dev-install that collides with a bundle member or dependency *(install)*
- Selected row keeps the status column readable *(tui)*
- Refuse a state, config or client file that is not a regular file *(store)*
- Held-delete remedy stays readable offline at 80 columns *(tui)*
- Move a float found on a prerelease *(release)*
- Relock a stale part that a marketplace run did not pick *(export)*
- Lock a plugin that has no part in the marketplace lock *(export)*
- Word the refused kept-pin note for a version conflict *(add)*
- Keep stored credentials off project-declared plain-HTTP hosts *(oci)*
- Move Claude doc and support links into plugin.json *(export)*
- Fall back to ~/.kiro for an unusable KIRO_HOME *(kiro)*
- Decline a global agent whose body holds an expansion token *(kilo)*
- Keep a bundle member's pin when its direct declaration is removed *(lock)*
- Refuse a rule or agent with support files before any push *(publish)*
- Refuse a repeated grim.requires key in frontmatter metadata *(build)*
- Accept several unquoted query words *(search)*
- Declare the tools capability in the initialize answer *(mcp)*

## [0.15.1] - 2026-10-28

### Added

- Replace the sh launcher with an embedded native grim-hook *(hook)*
- Report section and advanced for each config list key *(config)*
- Tag a missing grimoire.lock with reason no-lock *(error)*
- Preserve comments and layout when rewriting grimoire.toml *(config)*

### Changed

- Skip parse and copies on refresh-failure and stats paths *(catalog)*
- Score, sort and page before cloning catalog rows *(search)*

### Documentation

- Document the native grim-hook launcher *(hook)*
- Drift-review the hook skills for the native launcher *(catalog)*
- Document the withheld gatekeeper on a handler failure *(hook)*

### Fixed

- Escape search cells before measuring and truncating them *(cli)*
- Drop the Contents list and size the logo in plugin READMEs *(export)*
- Resolve cached MCP descriptors for outputs_pending *(status)*
- Withhold a gatekeeper whose handler gives no usable verdict *(hook)*
- Scope nested grim-hook rustflags to the target *(build)*

## [0.15.0] - 2026-10-23

### Added

- Add hooks as an experimental artifact kind *(hook)*
- Decline hook members with a per-family reason *(export)*
- Publish tool-call-logger and command-guard example hooks *(catalog)*
- Derive plugin versions from the rendered tree *(export)*
- Export qoder plugins *(export)*
- Add .cursor-plugin/plugin.json to cursor trees *(export)*
- Parse and validate the [marketplace] table *(export)*
- Contain declared inputs and add the repo layout *(export)*
- Add grim export marketplace *(export)*
- Carry plugin author, links, licence and keywords into each harness's files *(export)*
- Ship a plugin README with its contents and an optional changelog *(export)*
- Write a marketplace README with each harness's add command *(export)*
- Report total and truncated in the JSON envelope *(search)*
- Add --limit to grim search and the MCP grim_search tool *(search)*
- Add --offset to page through grim search and grim_search *(search)*
- Mark capped sources in the search JSON envelope *(search)*
- Checkpoint and resume long oci catalog builds *(catalog)*
- Opt-in gzip compression for published artifact layers
- Add opt-in OTLP usage telemetry behind GRIM_TELEMETRY
- Redact index locators in errors and logs *(catalog)*
- Escape hidden and control characters in plain table cells *(cli)*
- Refresh an index through a root probe and a bound sync sidecar *(catalog)*
- Report each source's catalog sync state *(context)*
- Refetch stats once before reporting a row unrated *(rate)*
- Bare --compression means gzip *(release)*

### Changed

- Extract the declared path and the stage step *(export)*
- Revalidate oci rows by manifest digest *(catalog)*
- Run the place/commit phase in spawn_blocking *(export)*
- Move index transport and git into their own modules *(catalog)*
- Hash, inflate and derive index URLs in the transport *(catalog)*
- Move IndexPackage into its own module *(catalog)*
- Share the exit mapping with main.rs *(telemetry)*

### Documentation

- Add a user-facing changelog page and the /changelog release skill
- Document experimental hooks *(hook)*
- Teach the first-party skills about hooks *(catalog)*
- List the experimental hook kind wherever kinds are enumerated
- Fix VS Code extension id to grimoire-rs.grimoire-vscode and link the marketplace
- Document grim export marketplace and the render-derived plugin version
- Add guides for using and hosting a plugin marketplace
- Cover grim export marketplace in grim-usage *(catalog)*
- Document the ChatGPT and Claude Desktop GUI routes to a marketplace
- Document hook omission for the export marketplace path
- Host a department marketplace from its index repository
- Document uncapped index browsing, --limit and stale-cache serving
- Document paging search results with --offset and total
- Describe the uncapped oci listing in the search and JSON references
- Warn grim_search callers about unbounded large indexes *(mcp)*
- Describe the index root, flat blob, sync sidecar and backoff
- Document the refresh wait, the stats refetch and the context catalog field
- State only the two flat-blob limits in the host ceiling
- Document the tag pick for duplicate bindings *(telemetry)*
- Add the two fail-closed redaction rows to C-010 *(telemetry)*
- Teach grim-authoring to host a marketplace and a package index *(catalog)*
- Add marketplace and telemetry references to grim-usage *(catalog)*
- Cover plugin marketplaces in ai-config-authoring *(catalog)*

### Fixed

- Size the title row and tree labels to the terminal *(tui)*
- Refuse declaration keys that could escape the install root *(install)*
- Resolve a relative --config to an absolute workspace *(config)*
- Apply publish metadata defaults to hook packages *(build)*
- Cap logo reads by bytes read *(export)*
- Keep hook members in marketplace.lock so a rerun stays unchanged *(export)*
- Bump rustls and zip for RUSTSEC-2026-0346 to 0349 and 0367 *(deps)*
- Stop capping index sources at 500 entries *(catalog)*
- Serve the cached catalog when a refresh fails *(catalog)*
- Harden index fetches for indexes past 500 entries *(catalog)*
- Stop advising a narrower query for a capped catalog *(search)*
- Order --sort ties across sources by declaration rank *(search)*
- Flag a _catalog walk cut short by its 8000-repo ceiling *(catalog)*
- Follow _catalog pagination to the end *(oci)*
- Build every oci repository *(catalog)*
- Follow tags/list pagination when listing a repository's tags *(oci)*
- Bump rustls-webpki and webpki-root-certs for RUSTSEC-2026-0382 and RUSTSEC-2026-0383 *(deps)*
- Bump vite and sharp in the docs site lockfile *(deps)*
- Scope the atomic-write perms mut to unix
- Refuse case-colliding member entries before extraction for every kind *(export)*
- Name every client in the all-empty plugin refusal *(export)*
- Name Cursor's plugin-root placeholder, warn on the data dir *(export)*
- Refuse https-to-http redirects on index requests *(catalog)*
- Run index and announce git through one hardened helper *(catalog)*
- Report updated from the install outcome *(telemetry)*
- Keep a telemetry panic off stderr *(telemetry)*
- Bump ctutils to 0.4.5 for RUSTSEC-2026-0385 *(deps)*

## [0.14.3] - 2026-09-28

### Added

- Keep the selection centered while the catalog scrolls *(tui)*
- Add Qoder as a client *(install)*
- Drop weak fuzzy hits behind a configurable relevance cutoff *(search)*
- Confirm before acting on more than one artifact *(tui)*
- Add -g as the short form of --global *(cli)*
- Open in global scope when no project config exists *(tui)*
- Add grim export plugin and grim update --marketplace *(export)*
- Cap plugin descriptions at 500 characters, add --description and progress *(export)*
- Keep plugin.json description to the base text, list omissions in README.md *(export)*
- Ship a plugin logo from --logo or the declared logo *(export)*
- Fall back to a single reference's published logo *(export)*
- Share a project as a plugin *(export)*
- Track upstream harness capability changes *(vendor)*
- Honour .grimignore when packing and hashing *(install)*
- Conclude the 2026-09-27 upstream follow-ups *(vendor)*
- Group index-backed rows by the index layout *(tui)*
- Translate plugin placeholders per client *(export)*

### Changed

- Extract declare, client-list, staging, rebind and roll-forward seams

### Documentation

- Describe word-prefix matching, the cutoff notice and batch confirmation *(search)*
- Document grim export plugin, marketplace.toml and update --marketplace
- Say why --client names the target client, and when agents suffices *(export)*
- Say why Codex skills get no per-skill icon *(export)*

### Fixed

- Keep the name visible on long repo cells, drop the deprecation reserve *(tui)*
- Quote the slash in the search placeholder *(tui)*
- Make the chosen confirm button unmistakable *(tui)*
- Fill the chosen confirm button and drop the arrow hint *(tui)*
- Match prose by word prefix and rank exact names first *(search)*
- Honour the relevance cutoff on every path and say what it hid *(search)*
- Keep confirm buttons on screen and say what a batch targets *(tui)*
- Keep both confirm buttons whole on narrow terminals *(tui)*
- Pad the confirm popup and center its buttons *(tui)*
- Escape member keys spliced into JSON configs *(install)*
- Never print the undeclared-name placeholder identity *(update)*
- Keep host:port tag-cache dirs valid on Windows *(oci)*
- Report file paths with forward slashes on Windows *(fetch)*
- Ignore line-ending-only changes in the index clone *(announce)*
- Unlink directory symlinks on Windows *(install)*
- Keep the flat view until the search query is cleared *(tui)*
- Make esc clear the search query before leaving search *(tui)*

## [0.14.2] - 2026-09-13

### Added

- Carry the index's download count onto every row *(search)*
- Show the download count in the detail pane *(tui)*
- Carry the sidecar's per-release download counts *(search)*
- Add the downloads browse order *(sort)*
- Rating and download columns, and an aligned alias-only Registry cell *(tui)*
- Cycle the browse order with s and flip its direction with S *(tui)*
- Options.tui.sort and sort_order seed the browse order *(config)*
- Home and end jump to the first and last row *(tui)*
- Per-entry `announce = false` opt-out *(publish)*

### Documentation

- Replace mdBook with Astro Starlight, keeping every URL
- Add twelve use-case pages and eleven recorded screencasts
- Rebuild the landing around what readers are stuck on
- Drop footer note and unstyle heading autolinks

### Fixed

- Size the help overlay's columns to their widest entry *(tui)*
- Keep the transport error off the Overview's Support section *(tui)*
- Follow a symlinked config instead of refusing it *(lock)*
- Write vendor config splices through a symlink *(install)*
- Warn when the generic-client fallback picks the pool *(install)*

## [0.14.1] - 2026-09-01

### Added

- Let the index declare its rating host *(rate)* **BREAKING**
- **Migration:** `GRIM_RATING_HOST` is removed, and `--token-host` no longer requires `--token-stdin` (retiring that usage error). Both land before the 1.0 freeze makes the documented `GRIM_*` set a semver contract.

### Fixed

- Report update availability for bundles and their members *(status)*
- Report per-source load status in the JSON envelope *(search)*
- Keep alias-less registry views over one locator *(config)*
- Dial GHE.com data residency like github.com *(rate)*

## [0.14.0] - 2026-08-28

### Added

- Read artifact ratings from the index stats.json sidecar *(catalog)*
- Vote on artifacts through the index's rating forge *(rate)*
- Report artifact ratings and order the browse by them *(search)*
- Show an artifact's rating in the detail pane *(tui)*
- Restate a dropped path scope in the rule body *(install)*
- Name the cause when an error hits an unrecognized key *(cli)*
- Derive provenance by default, add descriptive + support annotations *(oci)*
- Metadata flags, publish.toml defaults, index pointer fields *(publish)*
- Show the compatibility annotation, and settle where metadata lands *(tui)*
- Tabbed detail pane with repository docs and support channels *(tui)*
- Move support channels to a manifest-level [support] table *(publish)*

### Changed

- Share the managed-array config splice driver *(install)*
- Close the provenance disclosure seam behind the module boundary *(oci)*

### Documentation

- Explain forge-backed ratings and how to set them up
- Record the vendor compensation boundary and support tiers
- State the real bundle member-kind rule on every surface
- Record default provenance, new annotations, and support channels
- Hand the indexer pickup for #106 over *(agents)*
- Finish the catalog drift pass, state the annotation additive rule
- Name both consumer handovers in the grim-side record *(agents)*
- State the metadata defaults, flat repository layout, and default provenance

### Fixed

- Edit an existing global opencode.jsonc in place *(opencode)*
- Exclude a rule's Claude support directory from auto-load *(install)*
- Author MCP members from a bundle's [mcp] table *(build)*

## [0.13.0] - 2026-08-13

### Added

- Add per-registry browse filters *(config)*
- Add `registry set` to edit an entry in place *(config)*
- Match browse filters against the repository path *(config)*
- Match browse filters against both candidate strings *(config)*
- Add `--clear-include` / `--clear-exclude` to `registry set` *(config)*
- Attribute every JSON item to its registry entry *(search)*
- Match fuzzily and rank results by relevance *(search)*
- Add insecure as a per-registry config field *(config)*
- Report materialization drift as outputs_pending *(status)*

### Changed

- Reuse the access seam within one invocation *(oci)*

### Documentation

- Document registry browse filters and what they do not do
- Move the browse-filter remedy past the schema prefix boundary *(config)*
- State that a wildcard-free pattern expands downward only *(config)*
- Restate the browse-filter rule as dual-candidate everywhere *(config)*
- Document insecure as a per-registry field *(config)*
- State the --registry and credential boundaries *(config)*
- Document the update integrity gate and outputs_pending
- Reframe the update integrity gate as a contract restoration
- Describe the update integrity gate and the TUI states it produces
- Report insecure as the sixth addressable registry field

### Fixed

- Resolve logout's registry from the config the user named *(login)*
- Browse every entry a file declares at one locator *(config)*
- Give every declared entry its own tree root *(tui)*
- Key registry identity by entry, not locator *(tui)*
- Flip every row sharing a repo when a check reports outdated *(tui)*
- Re-pin a declared artifact instead of refusing the tag change *(add)*
- Resolve plain-HTTP hosts from declared registries *(config)*
- Never follow a plaintext `Bearer` realm from an HTTPS registry *(login)*
- Report 65 when an index swap collides with insecure *(config)*
- Re-resolve the declared tag, not the repository head *(status)*
- Run the same integrity gate as install *(update)*
- Update honours the integrity gate and opens the Overwrite dialog *(tui)*
- Let `i` act on a pending row, and explain the badges *(tui)*
- Derive the status-bar legend so `pending` appears in it *(tui)*
- Fold member health into the bundle row state *(tui)*
- Correct the badge ladder's stale cross-enum claims *(status)*
- Stage a forced install before publishing it *(install)*
- Bound the access-seam memo so credential changes take effect *(oci)*
- Stop claiming outputs_pending detects a deleted output *(status)*
- Keep the report when the integrity gate refuses *(update)*
- Measure the status-bar legend against what it actually paints *(tui)*

## [0.12.1] - 2026-08-02

### Added

- Record whether an output was adopted or written *(install)*

### Changed

- Share one client-hosts-kind predicate with the installer *(status)*

### Documentation

- Document the --force gate on managed MCP entries *(uninstall)*
- Record the two contract changes the code already made *(status)*
- Drop hardcoded version from the interface spec row *(landing)*

### Fixed

- Lock the config file even when it does not exist yet *(config)*
- Guard and persist install-state mutations correctly *(tui)*
- Roll the declaration back when the relock fails *(add)*
- Install a bundle's mcp members *(add)*
- Persist install state before the prune and reap passes *(update)*
- Keep the original file after a lossy migration *(install-state)*
- Evict mcp entries when a declaration or bundle is removed *(lock)*
- Compare mcp pins when deciding to preserve generated_at *(lock)*
- Badge an installed MCP server as installed *(search)*
- Refuse to discard a locally modified MCP entry *(uninstall)*
- Keep a partial install pass recoverable *(install)*
- Gate every MCP client before splicing any of them *(install)*
- Make the untracked gate verify content, not just the path *(install)*
- Write materialized files through a temp and rename *(install)*
- Keep a hand-authored container header in the Codex TOML splice *(mcp)*
- Splice the managed instructions entry and anchor its MCP config *(opencode)*
- Classify from the recorded footprint, not from client detection *(status)*
- Stop conscripting a dropped client's edited copy *(update)*
- Never record a first install's half-written destination *(install)*
- Snapshot a lossy migration in save, not in persist *(state)*
- Make an adopted MCP entry reportable and forceable *(uninstall)*
- Converge the instructions removal and harden the temp copy *(install)*
- Stop writing the adopted flag on file outputs *(install)*

## [0.12.0] - 2026-08-01

### Added

- Add the [options.vendors.<name>] per-client table *(config)*
- Add the vendor-neutral `agents` client *(install)*
- Install an opted-in client's skills into the shared pool *(install)*
- Add Google Antigravity 2.0 as a client *(install)*
- Host Junie rules at project scope, decline them globally *(install)*
- Add six skills-only clients *(install)*

### Changed

- Parameterize the per-vendor root anchor *(install)*

### Documentation

- Record promotion positioning research for 1.0
- Correct proposed GitHub topics against real browse counts
- Fix README quick start
- State that grim add installs by default in the quick start
- Record short-ref resolution research for W1-B
- Explain that short refs expand verbatim, without a kind segment
- Explain that the kind segment is optional, not required
- Reframe short-ref findings and record the dual-identity test
- Drop premature stability rationale from the catalog README
- Scope the short-ref fix to a recommendation, not a layout change
- Ocx renamed upgrade to update
- Add a landing page at the site root
- Add a social preview card for the site
- Emit canonical, Open Graph, and sitemap metadata
- Pin mdBook in the contributor instructions too
- Point the landing client marks at their vendors
- Show client marks in the compatibility matrix
- Name the compatibility matrix on the landing page
- State the inbound license and require a DCO sign-off
- Lead with what grim does, not what it is built on
- Add a security policy that states the no-signing boundary
- Add a recorded demo cast to the landing page
- Replace the landing-page demo GIF with a vendored asciinema player
- Record the vendor config and client selection decisions *(adr)*
- Reconcile the vendor surface across docs, rules, and catalog
- Add an upgrading page for the visible behaviour changes
- Show every client on the landing page and align the matrix marks
- Lead with the self-hosted index as the adoption path
- Raise the index section above the demo and link it from quickstart
- Use reference-style links on the hosting page
- Anchor the hosting page on the Helm chart-repo precedent
- Add a guided setup page for running your own index
- Bring the hosting reference up to the repo-owned CI
- Describe what a re-run of `init` actually preserves
- Drop the back arrow from the guided setup header
- Play the demo once, and tidy two header strings
- Start the demo when it scrolls into view, not on page load
- Add a privacy notice, and stamp the version from Cargo.toml
- Give the chapters a footer, and widen the guided setup page
- Extend the privacy notice to cover index.grimoire.rs
- Record the 64 KiB lock downgrade boundary *(stability)*
- Install grim as ocx.sh/grimoire/cli *(installation)*

### Fixed

- Resolve each client's global root from its own override *(install)*
- Escape untrusted config content in error messages *(config)*
- Reap outputs stranded at a relocated vendor root *(install)*
- Warn by name when a reserved namespace drops a skill key *(install)*
- Close the reaper overlap gap and escape untrusted text *(install)*
- Warn (not info) when the forge declines to open the PR/MR *(announce)*
- Fold the forge's response body into the PR/MR decline reason *(announce)*
- Keep seo.py from lifting a comment into og:title *(docs)*
- Refuse a name claimed by two kinds *(announce)*
- Stop rejecting a lock grim itself wrote *(lock)*
- Report every bundle conflict in one run *(lock)*

## [0.11.1] - 2026-07-23

### Added

- Add a never|auto|always fork policy to announce *(publish)*

### Documentation

- Freeze the remaining 1.0 contract surfaces *(stability)*

### Fixed

- Always serialize grim_render warnings *(mcp)*

## [0.11.0] - 2026-07-22

### Added

- Add color resolution module *(cli)*
- Add --color flag and styled clap help *(cli)*
- Add grim completions command *(cli)*
- Stub wave-1 vendor surface *(install)*
- Thread rule scope, shared-skill refcount guard, client matrix docs *(install)*
- Cursor client renders (rules, agents, mcp) *(install)*
- Gemini client renders (agents, mcp) *(install)*
- Kiro client renders (steering rules, mcp) *(install)*
- Junie client mcp render *(install)*
- Zed client mcp render *(install)*
- Amp client mcp render *(install)*
- Add publishing bootstrapper reference to grim-authoring *(catalog)*
- Auto-fork index repo on announce without push access *(publish)*

### Changed

- Route print_json through shared write_json_pretty *(cli)*
- Bundle materialize params *(install)*
- Universal skill renderer, shared-pool dedup, cursor serializer *(install)*

### Documentation

- Document --color and grim completions
- Document broken-pipe exit-0 convention
- Tidy stale stub comment and registry group label
- Correct 4-vs-10 client drift across docs, catalog, and rules
- Scope the empty-registry claim and disclose the publish-gate narrowing *(adr)*
- Align shipped skills with the ten-client release *(catalog)*

### Fixed

- Count vendor MCP config file as client-detection signal *(install)*
- Gate batch action targets by per-op install state *(tui)*
- Tag stdout broken-pipe errors with a sentinel *(cli)*
- Exit 0 silently when stdout pipe closes *(cli)*
- Pipe-safe schema and completions output *(cli)*
- Best-effort stderr writes in publish batch and tui guards *(cli)*
- Harden vendor-wave renders (opencode scope-warn, cursor glob escaping, error-list drift) *(install)*
- Correct vendor config-path resolution and harden anchor fallbacks *(install)*
- Compile the Zed Windows root test under forbid(unsafe); harden drift guards *(install)*
- Recover from an anchor escape instead of wedging *(install)*
- Carry deprecation through the package index *(catalog)*

## [0.10.0] - 2026-07-19

### Added

- Emit license annotation for rules, agents, bundles, and mcp *(oci)*
- Allow periods in artifact names *(skill)*
- Verify credentials against the registry by default *(login)*
- Recover modified state with --force *(add)*
- Support a push registry distinct from the pull registry *(publish)*
- Add Codex (OpenAI Codex CLI) as a client vendor *(install)*
- Accept "manual" permission-mode *(vendor-claude)*
- Project claude.allowed-tools skill key *(vendor-claude)*
- Project agent model into frontmatter *(vendor-copilot)*
- Warn when dropping agent tools *(vendor-opencode)*
- Map remote MCP headers to http_headers/env_http_headers *(vendor-codex)*
- Additive refinement fields on the descriptor *(mcp)*
- Project refinement fields per vendor *(mcp)*
- Reap moved outputs on re-install (layout-migration migrator) *(install)*
- Route global rules to native ~/.copilot instructions *(vendor-copilot)*
- Ws transport variant *(mcp)*
- Structured oauth block *(mcp)*
- Grim schema --kind mcp *(cli)*
- Add --dry-run to grim config set *(config)*
- No-config and locked reasons, retryable envelope field *(error)*
- Grim config registry fields *(config)*
- Machine-readable constraints on config list entries *(config)*
- Report client-set drift, network-free *(status)*
- Add --check surfacing deprecated and replaced_by *(status)*
- Add update_available via fresh re-resolution under --check *(status)*
- Forward check to grim_status *(mcp)*
- Reap dropped-client outputs on update *(update)*

### Changed

- Rename used param _scope to scope *(vendor-opencode)*
- Extract classify_codex_headers *(vendor-codex)*
- Extract shared tree-separator predicate *(config)*
- Extract update-availability seam from tui *(catalog)*
- Fold autodetect gate into client_drift *(status)*

### Documentation

- Ws + oauth reference, emit matrix, forward-incompat note *(mcp)*
- Correct copilot model row, add allowed-tools, note unknown-fields stance
- Add contributor style rule for config key copy *(config)*
- Document grim status --check, client drift, and update reaping
- Note codex namespace reservation and upgrade impact *(vendor-metadata)*
- Qualify reap/drift as explicit-[options].clients-only
- Autodetect carve-out on report contracts + reap no-op test

### Fixed

- Accept leading ./ in description paths *(publish)*
- Browse the built-in index on the no-scope fallback path *(search)*
- Restore "xhigh" reasoning-effort literal *(vendor-codex)*
- Remove stale MCP entry on pin-change decline *(install)*
- Reaper resolved-identity guard + support-dir reap tests *(install)*
- Decline case-insensitive duplicate header names *(vendor-codex)*
- Validate oauth.auth_server_metadata_url env refs *(mcp)*
- Path-identity hardening for reaper and decline splice *(install)*
- Rewrite key descriptions for plain, user-facing copy *(config)*
- Resolve commit verification state from the target worktree *(hooks)*
- Reap dropped clients only on explicit [options].clients *(update)*
- Gate client drift on explicit [options].clients *(status)*
- Skip fcntl lock test on Windows via skipif decorator *(test)*
- Update stale org in grim-usage search term *(catalog)*

## [0.9.1] - 2026-07-12

### Fixed

- Advertise z fold toggle in the tree-mode hint bar *(tui)*
- Drop logo image from published package readmes *(catalog)*
- Separate changelog link refs from the last list item *(release)*

## [0.9.0] - 2026-07-12

### Added

- Surface curated OCI metadata in the detail pane *(tui)*
- Hide deprecated artifacts by default in search and TUI
- Refuse to clobber untracked destinations *(install)*
- Refuse conflicting same-name re-declaration *(add)*
- Report per-client output paths in --format json *(status)*
- Wrap list reports in an items envelope *(cli)* **BREAKING**
- **Migration:** --format json consumers must read the items array from the envelope object instead of the top-level array; publish JSON key entries is now items. MCP grim_search/grim_status payloads follow.
- Emit structured JSON error document on failure *(cli)* **BREAKING**
- **Migration:** JSON consumers should treat a top-level "error" key on stdout as the error document.
- Preserve the #:schema directive across config rewrites *(config)*
- Seed the #:schema directive in new configs *(init)*
- Add --kind lock for the grimoire.lock schema *(schema)*
- Add read-only resolution introspection command *(context)*
- Port the MCP grim_fetch tool as a CLI command *(fetch)*
- NDJSON progress events via --progress json *(progress)*
- Unify publish/release version and cascade interface *(publish)* **BREAKING**
- **Migration:** `grim publish --tag <x>` is removed; use `grim publish --version <x>` instead. A channel re-publish now requires --force to move an existing tag instead of moving it silently.
- Warn when an install shadows the same name at the other scope *(install)*
- Enforce the artifact-name charset on skill/rule/agent bindings *(add)*
- Add path-source core types for local path dependencies *(config)*
- Parse local path values into DeclaredSource across the pipeline *(config)*
- Pin lock entries and install records to a LockedSource *(lock)*
- Pin, install, and update local path sources end to end *(resolve)*
- Declare local path sources via grim add <path> *(add)*
- Dev-install a local path with grim install <path> *(install)*
- Local-path bundles and TUI Local group *(local-path)*
- Grim describe, replaced_by metadata, and binary fetch payloads *(cli)*
- Annotate stale-lock refusals with a machine-readable reason *(errors)*
- Report per-registry authentication in grim context *(context)*
- Pack well-known README/logo companions into the agent layer *(agents)*
- Carry keywords and summary through the package index *(index)*
- Repository description companion for every artifact kind **BREAKING**
- **Migration:** grim publish now auto-publishes a description companion when conventional files are present; opt out with publish = false under [description] or per-entry description = false.
- Collapse tree to configurable depth on open + z fold toggle *(tui)*
- Typed config-key registry and config list --all with settings metadata *(cli)*
- Closed string-set semantics for options.clients *(cli)*

### Changed

- Collapse redeclared scope flags onto GlobalOptions *(cli)*
- Extract neutral fetch core, break command↔mcp cycle *(fetch)*
- Dedupe error-wrapping into a local helper *(fetch)*
- Typed ErrorReason via unified classify *(errors)*
- Fold typed defaults into ValueType variants *(cli)*
- Add ResolvedOptions view with compile-time tripwire *(config)*

### Documentation

- Document the 1.0 stability contract
- Add JSON interface reference for the 1.0 contract
- Correct frozen-contract drift before 1.0 *(json-interface)*
- Document the two-ceiling fetch download cap *(commands)*
- Record the fetch-service extraction and blob-size hardening *(adr)*
- Link SearchEntry manual serialize count to its guard test *(api)*
- Document config list --all, string-set metadata, and validation

### Fixed

- Keep install status readable in the catalog list *(tui)*
- Aggregate bundle install progress across members *(tui)*
- Show full artifact detail for catalog-backed bundle members *(tui)*
- Release search focus on arrow keys *(tui)*
- Correct ocx catalog link to ocx.sh/catalog/grim *(docs)*
- Exit 79 for missing explicit --config path *(cli)*
- Resolve login/logout through [[registries]] *(registry)*
- Serialize optional report fields as explicit null *(cli)* **BREAKING**
- **Migration:** registry list/show rows always carry both oci and index keys (exactly one non-null); publish announce carries url: null off the pull-request outcome.
- Bound blob download against a lying descriptor (CWE-770) *(oci)*
- Gate install and render against oversized layer descriptors (CWE-770) *(oci)*
- Classify pre-download oversize as a data error *(fetch)*
- Materialize --name-rebound artifacts and rewrite skill name *(install)*
- Harden packing, source-loss status, pins, and dev intent *(local-path)*
- Correct bundle removal, dev-install collision, and status source *(local-path)*
- Close lock-integrity and reverse-order collision gaps *(local-path)*
- Correct stale kind-inference wording and schema help string *(cli)*
- Accept OS-native path separators for local path CLI args *(cli)*

## [0.8.4] - 2026-07-07

### Added

- Enforce repository prefix via --registry host/prefix *(publish)*
- Catalog-wide version with ${version} inheritance and --version override *(publish)*
- Deployment-relative member refs resolved at install *(bundle)*

### Fixed

- Adopt patched oci-client fork to survive an empty trust store *(oci)*
- Dedupe merged registries by normalized locator *(config)*
- Arrow keys always navigate the list, even with detail open *(tui)*

## [0.8.3] - 2026-07-05

### Fixed

- Resolve HOME on Windows for global-scope installs *(install)*

## [0.8.2] - 2026-07-05

### Added

- Install added artifact by default, --no-install to opt out *(add)*

### Fixed

- Include MCP in direct-declared set for via-bundle badge *(tui)*
- Even split for stacked detail pane *(tui)*
- Bundle CA roots so TLS works without a system trust store *(oci)*
- Add missing claude_user_dir to macOS test AnchorRoots *(install)*
- Canonicalize tempdir root in uninstall path assertions *(test)*
- Classify Windows lock contention as TempFail *(lock)*
- Make acceptance suite pass on Windows *(test)*

## [0.8.1] - 2026-07-03

### Added

- Machine-readable announce outcome + GitLab job-token push fallback *(publish)* **BREAKING**
- **Migration:** `grim publish --format json` now emits
- BUMP/VERSION selection for release:prepare *(release)*

### Documentation

- Recommend ocx --global add grim for installation
- Refresh stale pages against 0.8 behavior
- Index-first quick loop in grim-usage (0.8.1) *(catalog)*

### Fixed

- Correct stale help strings and doc comments *(cli)*

## [0.8.0] - 2026-07-02

### Added

- Span-preserving JSON splice editor *(install)*
- Add mcp artifact kind and wire format *(oci)*
- Publish mcp descriptors *(release)*
- Entry-typed client outputs with semantic drift *(install)*
- Register mcp servers in client configs *(install)*
- Publish grim mcp descriptor *(catalog)*
- Per-call scope for MCP tools; drop --global/--config from grim mcp *(mcp)* **BREAKING**
- **Migration:** grim mcp --global / --config exit 64 (the root-level scope flags are rejected with a migration hint). Migration: pass the scope inside each tool call's arguments instead.  Design record: .claude/artifacts/adr_mcp_percall_scope_fetch_render.md. SearchArgs/StatusArgs gain a non-CLI #[arg(skip)] workspace seed; the CLI surface is unchanged. grim_status now takes an all-optional args object; empty-object calls stay valid (serde(default), no deny_unknown_fields — SSRF inert-key contract retained).
- Grim_fetch read tool (in-context artifact content) *(mcp)*
- Grim_render write tool gated behind --allow-writes *(mcp)*

### Changed

- Extract shared managed-JSON parsing helpers *(install)*
- Seedable project-config walk-up and scope resolution *(config)*

### Documentation

- Mcp artifact kind
- Adr for per-call mcp scope and fetch/render tools
- Per-call scope + fetch/render docs and catalog drift *(mcp)*

## [0.7.0] - 2026-07-02

### Added

- Package-index browse sources and publish --announce
- Default to the public index and GHCR, retire grim.ocx.sh
- Rename registry `url` key to `oci` and seed index-first init defaults *(config)* **BREAKING**
- Add index/oci source-type step to the init dialog *(tui)*
- Forge-API announce with CI auto-detection *(publish)* **BREAKING**
- **Migration:** non-GitHub announces previously wrote pointers under index/github.com/ — they now land under the real index/<host>/ (delete stale entries); the gh-CLI namespace fallback is gone (set [announce] namespace or rely on CI env / GitHub token).

### Documentation

- Update ocx installer URL to setup.ocx.sh
- Setup.grimoire.rs installers, setup-grimoire action, announce and index flags
- Lead README install with setup.grimoire.rs installers
- Publishing-from-CI page + GitLab CI/CD component coverage
- Self-hosted GitLab setup guide + announce reference update

### Fixed

- Resolve GitLab user-namespace owner id via public /users lookup *(publish)*
- Expand short ids via the default chain when the browse set is index-only *(add)*
- Group index-sourced rows under their source root in the tree *(tui)*

## [0.6.2] - 2026-07-01

### Added

- Add grim config command for settings and registries *(config)*
- Accept multiple --registry values *(cli)*

### Fixed

- Group namespaced-registry rows under their configured root *(tui)*

## [0.6.1] - 2026-06-30

### Added

- Browse all configured registries (#16) *(tui)*
- Mark, warn on, and highlight deprecated packages *(deprecation)*
- Embed git provenance via opt-in --git *(publish)*
- Join single-child group chains in the browse tree (#19) *(tui)*
- Show a progress bar during install *(install)*
- Show a progress dialog during install/update/uninstall *(tui)*

### Fixed

- Detect updates via fresh tag discovery, not the cached catalog tag *(tui)*

## [0.6.0] - 2026-06-21

### Added

- Add grouped tree view with scrollable help overlay *(tui)*
- Show bundle members as virtual tree children *(tui)*
- Make [[registries]] the single source of truth for the default registry *(config)*
- Collapsible bundle nodes with per-member install *(tui)*
- Add via-bundle badge; key member actions by member name *(tui)*

### Changed

- Extract fetch_bundle_members seam from expand_bundles *(resolve)*

### Fixed

- TOML-escape the registry url written by grim init *(config)*
- Keep log output off the alternate screen and clarify the bundle-supersede note *(tui)*
- Mark a bundle installed when its members are installed directly *(tui)*
- Keep files when a declared bundle still provides the artifact *(uninstall)*
- Derive bundle row state from the declaration, not member installs *(tui)*
- Delete orphaned bundle members and refresh stale member badges *(tui)*
- Protect bundle-provided members and derive via-bundle from the snapshot *(tui)*

## [0.5.0] - 2026-06-19

### Added

- Multi-registry support, shared catalog core, and grim mcp server
- Add shell and PowerShell installers hosted on the docs site *(release)*
- Support repository_prefix / per-entry repository in publish.toml *(publish)*

### Documentation

- Document grim mcp and multi-registry config
- Lead the install page with ocx, then the install script
- Supersede artifact-type ADR with empty-config compatibility *(adr)*
- Document registry compatibility for catalog discovery
- Record that GitLab rejects the custom artifactType *(adr)*

### Fixed

- Reconcile install state against the active client set *(install)*
- Tolerate destroyed or malformed state when removing and syncing *(install)*
- Re-materialize all active clients on a partial-client version bump *(install)*
- Warn instead of failing on vendor-config sync after install/uninstall *(tui)*
- Use the OCI empty config media type so GitLab accepts manifests *(oci)*
- Drop the custom artifactType too — GitLab rejects it *(oci)*
- Apply swarm-review remediations across gitlab-registry-compat

## [0.4.3] - 2026-06-14

### Added

- Add `grim schema` to emit JSON Schemas for the TOML formats *(cli)*
- Portable anchor-relativized install state *(install)*

## [0.4.2] - 2026-06-13

### Added

- Manifest-driven batch release command *(publish)*
- Popup init dialog persisting default registry *(tui)*

### Fixed

- Checkout LFS logo so ocx describe publishes real PNG *(ci)*
- Reap empty OpenCode rules dir on last uninstall *(install)*
- Align table columns by chars, not bytes *(cli)*

## [0.4.1] - 2026-06-12

### Added

- Add first-party skills and starter bundle *(catalog)*
- Add validation and release tooling *(catalog)*
- Cross-link companion skills bidirectionally *(catalog)*
- Add install-by-identifier fallback to companion links *(catalog)*
- Selective publish flags and release-triggered publishing *(catalog)*
- Add --skip-existing for manifest-driven publishing *(release)*
- Skip published versions and start the 0.x line *(catalog)*
- Document the scripted-publishing pattern in grim-usage *(catalog)*
- Default to grim.ocx.sh when nothing is configured *(registry)*
- Snapshot the default registry into the seed config *(init)*
- Offer config init when the scope has no grimoire.toml *(tui)*

### Fixed

- Correct registry resolution precedence *(docs)*
- Render error chains once *(error)*
- Degrade to anonymous when the credential store fails *(oci)*
- Remove the lock sidecar on drop *(lock)*
- Open repository URLs on all platforms *(tui)*
- Build the same catalog window the TUI loads *(search)*
- Fall back to all clients when none are detected *(install)*
- Set DOCKER_CONFIG via GITHUB_ENV in publish-catalog *(ci)*

## [0.4.0] - 2026-06-11

### Added

- Allow non-version tags without cascade *(release)*
- Infer artifact kind from manifest annotation *(oci)*
- Replace editor option with clients array *(config)* **BREAKING**
- **Migration:** config key `editor` renamed to `clients` (array); CLI flag `--target` renamed to `--client`.
- Infer kind, optional name, honor default registry *(add)*
- Discriminate artifact kind by OCI artifactType *(oci)* **BREAKING**
- **Migration:** published manifests change shape (new digests) and the com.grimoire.kind annotation is removed. No migration is provided (provisional project).
- Support multi-file rules with a sibling support dir *(install)*
- In-file metadata with summary column and width-aware search *(catalog)*
- Render skills and rules per client with vendor env overrides *(install)*
- Shared multi-term matcher for CLI and TUI, tui --refresh *(search)*
- Detect installed clients and centralize registry precedence *(clients)*
- Flat kind-sorted list, shared search matcher, clients line *(tui)*
- Live background update checks for catalog and floating tags *(tui)*
- Add agent artifact kind with canonical frontmatter and packing *(oci)*
- Declare, hash, lock, and resolve agents *(config,lock,resolve)*
- Per-vendor agent materialization *(install)*
- Agent command surface and TUI parity *(cli,tui)*
- Cache bundle expansion and compute effective sets offline *(lock,resolve)*
- Authored repository metadata wins the source annotation *(oci)*
- Read back repository URL from the source annotation *(catalog)*
- Semantic detail pane with scrolling and o-to-open *(tui)*
- Page keys scroll the detail pane without focusing it *(tui)*
- Clamp detail scrolling at the content's end *(tui)*

### Changed

- Drop dead effective_default_registry helper *(command)*

### Documentation

- Update for clients array, new add CLI, non-version release tags
- Describe artifactType-based kind discrimination
- Document the rule support directory
- Align rig README, detection rule, env table, auth doc comments
- Document TUI declare/relock semantics
- Agent artifact reference and ADR
- Lock [[bundle]] cache and effective-declaration removal semantics
- Add artifact reference page
- Repository metadata key, source annotation, and TUI detail pane

### Fixed

- Resolve catalog under namespaced default registry *(catalog)*
- Use authorized catalog endpoint of oci dep *(oci)*
- Harden background update checks and catalog merge *(tui)*
- Release global registry tier, dedup helper, clients display *(command)*
- Longest-term prefilter and visible catalog truncation *(search)*
- Surface catalog truncation on the legend line *(tui)*
- Generation-key in-flight dedup and stamp catalog refreshes *(tui)*
- Extract shared declare/undeclare seams *(command)*
- Declare installs in grimoire.toml, flip outdated badge fast *(tui)*
- Install bundles as bundles, not skills *(tui)*
- Keep shared bundle members on bundle removal *(lock,resolve)*
- Pack [agents] members of an authored bundle *(build)*
- Mutate the lock via before/after effective sets *(remove,uninstall,tui)*
- Recompute all row states after a batch operation *(tui)*
- Hold the config flock on a sidecar, not the file itself *(lock)*

## [0.3.0] - 2026-06-04

### Added

- Add login and logout commands *(auth)*
- Add OCI bundles with conflict policy and provenance *(bundles)*
- Prune lock-orphaned artifacts, preserving local edits *(update)*

### Changed

- Collapse access modes to online/offline *(access)* **BREAKING**
- **Migration:** the `--remote` flag and `GRIM_REMOTE` environment variable are removed. Online resolution (always fresh) is now the default; no flag is needed. Use `--offline` for cache-only behaviour.

### Documentation

- Update project logo
- Document registry authentication, login and logout

## [0.2.0] - 2026-06-01

### Added

- Build musl archives and publish grim to ocx.sh *(release)*

### Documentation

- Refresh README for the v0.1.0 release
- Replace SVG logo with PNG

## [0.1.0] - 2026-06-01

### Added

- Domain core, errors, exit codes, output (phase 1)
- Config (global+project), lock, atomic store (phase 2)
- OCI access seam, cache, resolve (phase 3)
- Install, integrity, spine commands (phase 4)
- Skill standard, build, release/cascade, multi-editor transform (phase 5)
- Catalog + TUI (phase 6)
- Richer status states + color/icon polish *(tui)*
- Multi-select marks + batch install/update *(tui)*
- Uninstall seam + grim uninstall + TUI delete
- Runtime Global<->Project scope toggle *(tui)*
- Fixed-width columns, full colorization, ? help overlay *(tui)*
- Grouped tree view with version picker and UX polish *(tui)*

### Documentation

- Document multi-select/batch/scope/delete in manual rig *(tui)*
- Add mdBook documentation site
- Document registry resolution precedence

### Fixed

- Make release-update.sh executable; add rolling-release regression tests
- Contact loopback registries over plain HTTP on any port

[0.17.2]: https://github.com/grimoire-rs/grimoire/compare/v0.17.1..v0.17.2
[0.17.1]: https://github.com/grimoire-rs/grimoire/compare/v0.17.0..v0.17.1
[0.17.0]: https://github.com/grimoire-rs/grimoire/compare/v0.16.1..v0.17.0
[0.16.1]: https://github.com/grimoire-rs/grimoire/compare/v0.16.0..v0.16.1
[0.16.0]: https://github.com/grimoire-rs/grimoire/compare/v0.15.1..v0.16.0
[0.15.1]: https://github.com/grimoire-rs/grimoire/compare/v0.15.0..v0.15.1
[0.15.0]: https://github.com/grimoire-rs/grimoire/compare/v0.14.3..v0.15.0
[0.14.3]: https://github.com/grimoire-rs/grimoire/compare/v0.14.2..v0.14.3
[0.14.2]: https://github.com/grimoire-rs/grimoire/compare/v0.14.1..v0.14.2
[0.14.1]: https://github.com/grimoire-rs/grimoire/compare/v0.14.0..v0.14.1
[0.14.0]: https://github.com/grimoire-rs/grimoire/compare/v0.13.0..v0.14.0
[0.13.0]: https://github.com/grimoire-rs/grimoire/compare/v0.12.1..v0.13.0
[0.12.1]: https://github.com/grimoire-rs/grimoire/compare/v0.12.0..v0.12.1
[0.12.0]: https://github.com/grimoire-rs/grimoire/compare/v0.11.1..v0.12.0
[0.11.1]: https://github.com/grimoire-rs/grimoire/compare/v0.11.0..v0.11.1
[0.11.0]: https://github.com/grimoire-rs/grimoire/compare/v0.10.0..v0.11.0
[0.10.0]: https://github.com/grimoire-rs/grimoire/compare/v0.9.1..v0.10.0
[0.9.1]: https://github.com/grimoire-rs/grimoire/compare/v0.9.0..v0.9.1
[0.9.0]: https://github.com/grimoire-rs/grimoire/compare/v0.8.4..v0.9.0
[0.8.4]: https://github.com/grimoire-rs/grimoire/compare/v0.8.3..v0.8.4
[0.8.3]: https://github.com/grimoire-rs/grimoire/compare/v0.8.2..v0.8.3
[0.8.2]: https://github.com/grimoire-rs/grimoire/compare/v0.8.1..v0.8.2
[0.8.1]: https://github.com/grimoire-rs/grimoire/compare/v0.8.0..v0.8.1
[0.8.0]: https://github.com/grimoire-rs/grimoire/compare/v0.7.0..v0.8.0
[0.7.0]: https://github.com/grimoire-rs/grimoire/compare/v0.6.2..v0.7.0
[0.6.2]: https://github.com/grimoire-rs/grimoire/compare/v0.6.1..v0.6.2
[0.6.1]: https://github.com/grimoire-rs/grimoire/compare/v0.6.0..v0.6.1
[0.6.0]: https://github.com/grimoire-rs/grimoire/compare/v0.5.0..v0.6.0
[0.5.0]: https://github.com/grimoire-rs/grimoire/compare/v0.4.3..v0.5.0
[0.4.3]: https://github.com/grimoire-rs/grimoire/compare/v0.4.2..v0.4.3
[0.4.2]: https://github.com/grimoire-rs/grimoire/compare/v0.4.1..v0.4.2
[0.4.1]: https://github.com/grimoire-rs/grimoire/compare/v0.4.0..v0.4.1
[0.4.0]: https://github.com/grimoire-rs/grimoire/compare/v0.3.0..v0.4.0
[0.3.0]: https://github.com/grimoire-rs/grimoire/compare/v0.2.0..v0.3.0
[0.2.0]: https://github.com/grimoire-rs/grimoire/compare/v0.1.0..v0.2.0
[0.1.0]: https://github.com/grimoire-rs/grimoire/tree/v0.1.0

