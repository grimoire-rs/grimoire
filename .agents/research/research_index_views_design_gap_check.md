# Research: Index views — design gap check

## Metadata

**Date:** 2026-12-03
**Domain:** packaging
**Triggered by:** hex-architect index-audience-views
**Expires:** 2027-06-03

## Direct answer

The design is sound on all six items. No source argues for a different approach. I found four small gaps, none of which changes the file format.

1. Glob parity: the hand-written matcher plus a shared case file is the right call. No JS library is documented to match globset. Add four edge cases to the case file.
2. URL state: repeated keys are correct. The caps allow links of about 25,000 characters. Add a soft length cap on share links.
3. Storage: versioned keys and swallowed exceptions are the common practice. One gap: a stale tab can overwrite another tab's saved views.
4. TOML: no evidence either way on review diffs. CI checks for duplicates and cycles are already in the design.
5. Copy command: double quotes with a safe charset is the cross-shell answer. Handled.
6. Default view: visible notice plus a reset action matches UX guidance. Handled.

Source quality is mixed. Most hits are blogs or docs without dates. Marked `[RE-VERIFY]` where undated or old.

## Key findings (each with a link)

### 1. Glob parity in JavaScript

- globset with `literal_separator` makes `*` and `?` never match `/`. `**` is legal only as `**/` at the start, `/**` at the end, `/**/` inside, or alone. `foo/**` does not match `foo`. `[!ab]` negates a class. `{a,b}` nests. https://docs.rs/globset/latest/globset/
- `empty_alternates` is off by default and lets `foo{,.txt}` match `foo` and `foo.txt`. `backslash_escape` default depends on platform. https://docs.rs/globset/latest/globset/struct.GlobBuilder.html
- picomatch: `*` skips dotfiles unless `dot` is set. `**` crosses `/` only as a whole segment. Backslash escapes are on by default. Brace support is comma lists only, no ranges. The page does not say how `{a,}` behaves. https://github.com/micromatch/picomatch
- minimatch: `*` does not cross `/`. `**` is a globstar only as a whole segment. Brace expansion runs first. It does not compile to regexes, to avoid ReDoS. It caps expansion with `braceExpandMax`. The page is silent on `{a,}` and on `[!a]` versus `[^a]`. https://github.com/isaacs/minimatch
- micromatch claims minimatch treats backslashes as separators. That is a partisan claim, and minimatch's own page says the opposite on Unix (escape by default). https://github.com/micromatch/micromatch/blob/d0ae95b07705c15ebccbcd1092608d0e28b0c3ca/README.md `[RE-VERIFY]` (pinned old commit)
- Net: all three libraries differ from globset in at least one documented way (dotfiles, empty alternates, brace ranges, caps). None publishes a parity claim with globset. The silent points are exactly the ones a case file must pin.
- WASM: no source gives a size for globset compiled to WebAssembly. globset depends on the regex crate. One blog build that pulled in regex reached 697 KB, and a regex maintainer thread reports 150 KB growth. https://zenn.dev/mizchi/scraps/413cd989324fc7 `[RE-VERIFY]` and https://github.com/rust-lang/regex/discussions/790 `[RE-VERIFY]`. I found no evidence that shipping globset as WASM is a common pattern. A WASM matcher would also need async load before first filter.
- Why the design is still right: the D4 charset excludes backslash, `!`, `^` and spaces, so the divergent corners (escapes, negation) are already out. What remains is `* ? [ab] {a,b} **`, which is small.

Gap: add cases to the case file (design § 6.5): an empty alternate (`acme/{a,}x`, check the grim answer), nested braces (`{a,{b,c}}`), a class with a range and a leading or trailing `-` (`[a-c]`, `[a-]`), and an alternate that contains `/` (`{a/b,c}/**`). Today only `brace-alternation` and `char-class` exist. Also record in D4 that dotfile handling is not special (OCI names cannot start with a dot, so this is low risk, but a hand-written matcher should not copy picomatch's dotfile rule).
Verdict: gap (small): four more case-file entries, § 6.5.

### 2. URL state for filters

- Repeated query keys is the established form for multi-value filters. Airtable uses repeated parameters for one multi-value filter. https://support.airtable.com/docs/shared-view-url-filters `[RE-VERIFY]` (undated)
- Browser limits: Chromium caps at 2 MB across its process boundary. Firefox has a 1 MB standard limit, and history and bookmarks cap URLs at 2,000 characters. https://simonwillison.net/2025/Dec/23/url-limits-investigation/
- Older lowest-common-denominator figure is 2,083 characters (Internet Explorer and Edge legacy). https://learn.microsoft.com/en-us/archive/blogs/ieinternals/url-length-limits `[RE-VERIFY]` (archive blog, old)
- Chat tools: no current documented limits found for Slack, Teams, Discord. One old report shows HipChat cutting links with "...". https://community.atlassian.com/t5/Hipchat-questions/How-can-untruncate-links-in-Hipchat/qaq-p/180306 `[RE-VERIFY]`. ServiceNow auto-shortens URLs over 2,000 characters, which shows that products treat about 2,000 as a practical bound. https://www.servicenow.com/docs/r/now-intelligence/url-filter-parameters.html `[RE-VERIFY]` (undated)
- Versioning a filter link: I found no product that documents a version parameter. The visible practice is stable parameter names and parsers that accept old and new forms. Shopify moved filter URLs from text values to stable identifiers, and its asset parameter change told parsers to accept both forms. https://changelog.shopify.com/posts/storefront-filter-urls-now-use-stable-identifiers-instead-of-text-values `[RE-VERIFY]` and https://shopify.dev/changelog/standardization-of-asset-url-version-parameters `[RE-VERIFY]`
- Design check: § 6.3 allows 64 patterns of 200 characters per list, so a link may reach about 25,000 characters per list. That works in browsers but is far past the 2,000 mark where products shorten or truncate. A typical layered view (5 layers, a few patterns each) is under 600 characters, so the cap is the issue, not the common case.
- Versioning: the design freezes names and adds only (§ 6.3), which is the same practice. No `v` parameter is needed now. If a later grammar change needs one, an absent `v` can mean 1.

Gap: lower the share-link cap or add a soft limit. Suggest 2,000 characters for the whole link. When a view exceeds it, disable "share link" with a reason and keep CLI and index entry. The ad-hoc import cap (64) can stay for hand-written links. Touches design § 5.4 (Share link) and § 6.3.
Verdict: gap (small): soft length cap on generated share links.

### 3. Browser storage for saved user objects

- Common practice: version the key or store a version field, run migrations on load, make them idempotent, test corrupt values, and do not overwrite a newer schema. https://qaskills.sh/blog/localstorage-schema-migration-testing `[RE-VERIFY]` (blog, undated)
- Blocked storage: access can throw in Safari private mode, sandboxed iframes and when disabled. Wrap every call in try/catch with a default. https://raw.githubusercontent.com/Gaspar1992/angular-helpers/HEAD/public/content/blog/web-storage-safari-private-and-unified-api.md `[RE-VERIFY]` (blog, undated)
- Cross-tab: the `storage` event reaches other same-origin tabs but not the writer. Two tabs migrating at once makes idempotency important. https://dev.to/helloashish99/building-offline-first-web-apps-with-localstorage-a-practical-guide-5akk `[RE-VERIFY]` and the migration guide above.
- Design check: `v1` prefix, `v2` reads `v1` once and leaves it in place, swallow-on-throw accessors, validate-on-read, and base-path scoping all match. The design says "no write on page load", which avoids the two-tabs-migrating race for now.
- Gap: § 6.4 says an unparseable value is "overwritten only by the next user write". With two tabs open, tab B can hold a stale in-memory `saved` array and write it over tab A's newer one (lost update). Fix: re-read the key immediately before every write (read-modify-write) and subscribe to the `storage` event to refresh the picker and tabs. Blocked-storage state should also show one line ("saved views are not stored in this browser") when the first write fails, so a user does not lose work silently. The design only says "ignored".
Verdict: gap (small): re-read before write, `storage` listener, one visible notice on failed save. Touches design § 6.4 and § 5.6 (save action).

### 4. Operator-authored config compiled into a catalog file

- TOML arrays of tables repeat the `[[views]]` header per element and the double bracket is easy to confuse with a single table. https://dev.to/siddharthshyniben/why-not-toml-1fj9 `[RE-VERIFY]` (undated). A PostgreSQL thread argues arrays of tables make a config language harder to work with. https://www.postgresql.org/message-id/CAEze2Wi-FJHA2--Cv-oBqLi1mVgTLuuFUkbQ5%3DLtmTnaKa5gmg%40mail.gmail.com `[RE-VERIFY]`
- Counterpoint: YAML's indentation sensitivity is the usual TOML argument. https://www.heroku.com/blog/why-buildpacks-use-toml/ `[RE-VERIFY]` (2018 era). A 2026 piece defends YAML and says nested tables and arrays of tables get hard to read as nesting deepens. https://opensource.posit.co/blog/2026-05-21_in-defense-of-yaml/
- Diff behavior: I found no source on how arrays of tables read in pull-request diffs. Reasoning only: a flat list with `id` and `parent` keeps each view a small, independent block, so a diff touches one block. That is an inference.
- Validation in CI: Backstage-style catalogs and EventCatalog lint for duplicate ids and bad files in CI. https://www.eventcatalog.dev/docs/development/developer-tools/eventcatalog-linter and https://earthly.dev/lunar/guardrails/backstage/catalog-info-valid/ `[RE-VERIFY]`. I found no tool example for cycle detection on parent pointers. A graph walk in the validator is the normal answer, and § 6.1 already specifies it with the loop path in the message.
- Design check: the gate adds one reason per error, duplicates and cycles are named, and the file is flat with ids. This is at or beyond the sources.
Verdict: no evidence either way on TOML versus YAML in review. Validation: the design already handles this.

### 5. Copy-a-command UX

- bash and zsh: single quotes pass text unchanged, double quotes interpolate. PowerShell follows the same rule. cmd.exe understands only double quotes, and single quotes become part of the value. https://learn.microsoft.com/powershell/module/microsoft.powershell.core/about/about_quoting_rules and https://learn.microsoft.com/en-us/cli/azure/use-azure-cli-successfully-quoting
- PowerShell calling native programs loses inner double quotes in some cases. This hits JSON arguments with embedded quotes, not plain strings. https://github.com/PowerShell/PowerShell-Docs/issues/2361 `[RE-VERIFY]`
- Azure CLI documents quoting per shell on one page and keeps it as guidance rather than per-shell tabs. https://learn.microsoft.com/en-us/cli/azure/use-azure-cli-successfully-quoting
- Design check: D4 excludes `$`, backtick, `%`, `^`, `!`, quotes and spaces, so inside double quotes no shell expands anything. Double quotes work in bash, zsh, PowerShell and cmd. `* ? [ ] { }` are inert inside double quotes in all four. This is the "pick the one form that works everywhere by restricting the payload" approach, and it is stronger than per-shell tabs.
- Untested point: the ADR also claims fish. I found no source on fish. Double quotes in fish do not expand `*` or `{}` either, but I did not verify it.
Verdict: the design already handles this. Optional: one acceptance test that runs the copied string through `bash`, and a PowerShell run on the Windows host, with the full charset boundary.

### 6. Default filtered view

- Baymard recommends an overview of applied filters so users do not lose track of how the list relates to the full catalog. 28% of benchmarked sites show none. https://baymard.com/research-articles/how-to-design-applied-filters `[RE-VERIFY]` (undated)
- Ibexa issue: default filters with no label or distinct look confused a tester, who assumed the missing close button was a bug. https://issues.ibexa.co/browse/IBX-3774 `[RE-VERIFY]`
- SAP Fiori shows applied filters in a feedback bar above the list. https://www.sap.com/design-system/fiori-design-ios/v25-8/components/filter-feedback-bar/usage
- eBay: a group may start empty when users are expected to narrow, and pre-selected when it acts as an inclusion list. https://playbook.ebay.com/design-system/patterns/filtering-patterns `[RE-VERIFY]`
- Zentail's default "Active" view hides archived products, an example of a default narrowed view in a product catalog. https://help.zentail.com/catalog/catalog-filters-explained `[RE-VERIFY]`
- Design check: § 5.5 shows a visible notice `Showing view "<name>": <n> of <N> packages` with a "show all" action, and keeps an All tab. That matches the sources. Nothing found measures "missing package" support load for a default view, so the evidence is advisory.
- Suggestion, my own and unsourced: when a search returns zero rows inside a narrowed view, say "N matches in All" with the same action. This is where "missing package" confusion would show up first.
Verdict: the design already handles this. Optional addition: zero-result hint.

## Sources (URL — what it covers)

- https://docs.rs/globset/latest/globset/ — globset syntax, `**` rules, classes, alternates
- https://docs.rs/globset/latest/globset/struct.GlobBuilder.html — `empty_alternates`, `backslash_escape`, `case_insensitive`
- https://github.com/micromatch/picomatch — picomatch semantics, dotfiles, braces, bash option
- https://github.com/isaacs/minimatch — minimatch semantics, escapes, expansion caps
- https://github.com/micromatch/micromatch/blob/d0ae95b07705c15ebccbcd1092608d0e28b0c3ca/README.md — micromatch claims about minimatch `[RE-VERIFY]`
- https://zenn.dev/mizchi/scraps/413cd989324fc7 — one wasm regex size figure `[RE-VERIFY]`
- https://github.com/rust-lang/regex/discussions/790 — regex binary size in wasm `[RE-VERIFY]`
- https://simonwillison.net/2025/Dec/23/url-limits-investigation/ — Chromium and Firefox URL limits
- https://learn.microsoft.com/en-us/archive/blogs/ieinternals/url-length-limits — 2,083 figure `[RE-VERIFY]`
- https://community.atlassian.com/t5/Hipchat-questions/How-can-untruncate-links-in-Hipchat/qaq-p/180306 — chat link truncation `[RE-VERIFY]`
- https://www.servicenow.com/docs/r/now-intelligence/url-filter-parameters.html — URLs over 2,000 shortened `[RE-VERIFY]`
- https://support.airtable.com/docs/shared-view-url-filters — repeated parameters `[RE-VERIFY]`
- https://changelog.shopify.com/posts/storefront-filter-urls-now-use-stable-identifiers-instead-of-text-values — filter URL change `[RE-VERIFY]`
- https://shopify.dev/changelog/standardization-of-asset-url-version-parameters — accept both forms `[RE-VERIFY]`
- https://qaskills.sh/blog/localstorage-schema-migration-testing — migration practice `[RE-VERIFY]`
- https://raw.githubusercontent.com/Gaspar1992/angular-helpers/HEAD/public/content/blog/web-storage-safari-private-and-unified-api.md — blocked storage `[RE-VERIFY]`
- https://dev.to/helloashish99/building-offline-first-web-apps-with-localstorage-a-practical-guide-5akk — storage event `[RE-VERIFY]`
- https://dev.to/siddharthshyniben/why-not-toml-1fj9 — array-of-tables verbosity `[RE-VERIFY]`
- https://www.postgresql.org/message-id/CAEze2Wi-FJHA2--Cv-oBqLi1mVgTLuuFUkbQ5%3DLtmTnaKa5gmg%40mail.gmail.com — arrays of tables critique `[RE-VERIFY]`
- https://www.heroku.com/blog/why-buildpacks-use-toml/ — TOML versus YAML `[RE-VERIFY]`
- https://opensource.posit.co/blog/2026-05-21_in-defense-of-yaml/ — nested tables readability
- https://www.eventcatalog.dev/docs/development/developer-tools/eventcatalog-linter — catalog lint in CI
- https://earthly.dev/lunar/guardrails/backstage/catalog-info-valid/ — Backstage catalog validity check `[RE-VERIFY]`
- https://learn.microsoft.com/powershell/module/microsoft.powershell.core/about/about_quoting_rules — PowerShell quoting
- https://learn.microsoft.com/en-us/cli/azure/use-azure-cli-successfully-quoting — cross-shell quoting guidance
- https://github.com/PowerShell/PowerShell-Docs/issues/2361 — native exe quote loss `[RE-VERIFY]`
- https://baymard.com/research-articles/how-to-design-applied-filters — applied filter overview `[RE-VERIFY]`
- https://issues.ibexa.co/browse/IBX-3774 — unlabeled default filter confusion `[RE-VERIFY]`
- https://www.sap.com/design-system/fiori-design-ios/v25-8/components/filter-feedback-bar/usage — feedback bar
- https://playbook.ebay.com/design-system/patterns/filtering-patterns — default selection guidance `[RE-VERIFY]`
- https://help.zentail.com/catalog/catalog-filters-explained — default "Active" view `[RE-VERIFY]`

## Recommendation (with rationale)

Keep the design. Apply four small changes, ranked by effect:

1. Case file (§ 6.5): add empty alternate, nested braces, class with range and edge `-`, and an alternate holding `/`. Reason: these are the points where every JS library is silent or different, and the whole parity promise rests on the case file.
2. Share-link length (§ 5.4, § 6.3): soft cap of about 2,000 characters on generated links, with a disabled-reason when exceeded. Reason: products shorten or truncate near that size, and a truncated link would silently apply different rules (the design already refuses partial links for VS Code for the same reason).
3. Storage (§ 6.4): re-read before write, a `storage` listener, and a visible notice when a save fails. Reason: avoids a lost update between tabs and a silent failed save.
4. Optional: zero-result hint inside a narrowed view (§ 5.5), and a shell-run test of the copied command (§ 13).

Do not compile globset to WebAssembly. No evidence of size or of use as a pattern, and the D4 subset makes the hand-written matcher small and testable.

Weakest evidence: items 2, 3 and 4 rest on blog posts and docs without dates. Chat-tool link limits and fish quoting found no source.
