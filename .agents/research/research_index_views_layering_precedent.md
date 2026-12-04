# Research: Index views — layering and inheritance precedent

## Metadata

**Date:** 2026-12-03
**Domain:** packaging
**Triggered by:** hex-architect index-audience-views
**Expires:** 2027-06-03

## Direct answer

1. Inheritance direction: almost every system inherits downward and additively. Almost none aggregate upward by default. Backstage groups and Artifactory virtual repos are the main cases where a parent is a union of its children, and Backstage does not do it for members.
2. Export: config systems keep a reference chain (`extends`). Copies made by hand are flat and go stale. No source describes a "snapshot an inherited rule" feature. Our plain flattened copy is the safe side of this trade.
3. Shape: a flat list with a parent pointer is the common format for hand-edited, reviewed files (Backstage, Hugo). Evidence for the stated reasons is thin and mostly opinion.
4. Glob depth: `dir/*` means direct children and `dir/**` means everything below, in gitignore, CODEOWNERS and globset (with `literal_separator`). So "direct children only" already exists as `dir/*`. The footgun is that globset's default `*` crosses `/`.
5. Icons: built-in named set is the norm. Uploaded SVG needs sanitising, `<img>` rendering and a CSP, and many vendors say to refuse it.
6. Multi-select of saved views: niche. Tools offer one saved view at a time, or an AND/OR builder inside one view.

## Trends (trending / established / emerging / declining)

- Established: downward additive inheritance (GitLab, GitHub teams, Grafana). `extends` chains (TypeScript, Renovate, ESLint).
- Established: `*` versus `**` depth semantics in gitignore style globs.
- Trending: filter-based targeting instead of hand-listed members, for example GitHub ruleset targeting by name pattern or custom property.
- Emerging: shared saved views as links (Linear), but only for single views.
- Declining: Kubernetes Hierarchical Namespaces. The repo was archived on 2025-04-17. Deep nesting is discouraged (GitLab suggests 5 levels or fewer).
- Declining: npm-hosted Renovate presets are deprecated.

## Key findings

### Q1 Inheritance direction

- GitLab: members and roles flow down to subgroups. A child cannot give a user a lower role than the parent gives. Warning: public parents reveal that private subgroups exist. Nesting up to 20 levels, 5 or fewer recommended. https://docs.gitlab.com/ee/user/group/subgroups/
- GitHub teams: child teams inherit the parent's access. Members of a child are not direct members of the parent, though the parent page lists them. https://docs.github.com/en/organizations/organizing-members-into-teams/about-teams
- GitHub org rulesets: layered by aggregation. A new ruleset can only tighten, and the strictest version of a rule wins. Narrowing by child is impossible by design. https://docs.github.com/en/enterprise-cloud@latest/repositories/configuring-branches-and-merges-in-your-repository/managing-rulesets/about-rulesets and https://github.blog/changelog/2025-06-24-filter-based-ruleset-targeting
- Backstage: Group has `spec.parent` (at most one) and a required `spec.children` list. Members are direct only, "no transitive memberships". No roll-up is defined. https://backstage.io/docs/features/software-catalog/descriptor-format/
- Kubernetes HNC: RBAC objects are copied down to children. A child cannot hold a same-name RoleBinding (HNC overwrites it). No opt-out; exceptions were "being considered". Ancestor admins become admins of all descendants. https://github.com/kubernetes-retired/multi-tenancy/blob/hnc-v0.4/incubator/hnc/docs/user-guide/concepts.md `[RE-VERIFY]` (v0.4 era). Project archived: https://github.com/kubernetes-sigs/hierarchical-namespaces
- Artifactory virtual repos: a virtual repo is an aggregate (union) of local, remote and other virtual repos. Nesting allowed, circular nesting is warned about. Include and Exclude patterns on it steer resolution. This is the closest match to our include/exclude plus tree. https://docs.jfrog.com/artifactory/docs/virtual-repositories
- Azure Artifacts: feed searches in a fixed tier order, then upstreams in listed order. https://learn.microsoft.com/en-us/azure/devops/artifacts/concepts/upstream-sources
- Grafana: permissions flow downward, subfolders can add but not remove. Users hit a locked "Inherited Permission" and cannot remove it on the child. The fix is at the parent. https://community.grafana.com/t/removing-permissions-from-a-nested-folder/138260 (community thread, answer not confirmed)
- TypeScript `extends`: child overrides base, but `files`, `include`, `exclude` are replaced, not merged. https://www.typescriptlang.org/tsconfig/#extends . Confusion write-up: https://echobind.com/post/deep-dive-into-extending-tsconfig-json `[RE-VERIFY]` (undated)
- ESLint flat config: `extends` inherits rules and options, and later objects win. The page recommends pairing it with `files`. https://eslint.org/docs/latest/use/configure/configuration-files
- Renovate: presets nest. Unpinned preset follows the default branch, so upstream edits reach consumers silently. A broken relative reference breaks every consumer. https://docs.renovatebot.com/config-presets/

Pattern: child-removes-parent-rule is rare. Where it exists (TypeScript include/exclude), it is replacement, and users trip on it. Where it is absent (GitLab, Grafana), users ask for it.

### Q2 Flatten on export

- Renovate and TypeScript keep the chain as a live reference. The footgun is silent change at the source and a repo-wide break on a bad edit (Renovate page above).
- HNC copies objects down but keeps them synced to the source, so edits to copies are reverted or blocked (concepts doc above).
- I found no system that offers "flatten this inherited config into a standalone copy". That absence is itself the finding. Our design (copy, no live reference) trades freshness for predictability. No source documents harm from a flat copy beyond drift.

### Q3 Shape of the published list

- Backstage uses a parent pointer in the hand-edited YAML (`spec.parent`), plus a redundant `children` list that must be kept in step. https://backstage.io/docs/features/software-catalog/descriptor-format/
- Hugo menus use a `parent` field pointing to a parent identifier, with a separate `identifier` required when names collide. https://gohugo.io/content-management/menus/
- Flat-with-keys argument for merge conflicts, one W3C design-token thread (opinion): https://lists.w3.org/Archives/Public/public-design-tokens-log/2022Mar/0044.html `[RE-VERIFY]`
- Tree-grid docs: parent-id records suit flat data and patch updates, nesting suits natively hierarchical data. https://www.ag-grid.com/angular-data-grid/tree-data-data/
- Cost of parent pointers: need validation for cycles and orphans. Artifactory warns on circular nesting (link in Q1).
- Gap: I found no authoritative statement of rename cost for path-like ids versus parent pointers. Treat as reasoning, not precedent. Reasoning: a path-like name encodes the parent, so renaming a parent renames all children. A stable id with a parent pointer avoids that.

### Q4 Glob depth

- gitignore: `*` matches anything except `/`. `abc/**` matches everything inside with infinite depth. `a/**/b` matches zero or more dirs. https://git-scm.com/docs/gitignore
- CODEOWNERS: `docs/*` matches direct files but not nested ones. `/docs/` covers subdirectories. No `!` negation, no `[ ]` ranges. https://docs.github.com/en/repositories/managing-your-repositorys-settings-and-features/customizing-your-repository/about-code-owners
- Rust `globset`: `*` matches zero or more characters and crosses `/` unless `literal_separator` is on. `**` is legal only as leading `**/`, trailing `/**`, or middle `/**/`. `foo/**` does not match `foo` itself. https://docs.rs/globset/latest/globset/
- minimatch and bash globstar: not fetched. Not verified in this run.
- Footguns: (a) `*` crossing `/` in globset by default, so `dir/*` silently means recursive. (b) `dir/**` not matching `dir` itself. (c) CODEOWNERS and gitignore differ in small ways.
- "Direct children only" idiom: `dir/*` with a separator-aware matcher. No other common spelling exists.

### Q5 Icons

- Backstage maps icon keys to components and merges a custom set with built-ins. Community plugin adds Simple Icons by slug. https://backstage.io/docs/reference/plugin-catalog.defaultentitypresentationapioptions.kindicons and https://roadie.io/backstage/plugins/simple-icons/ (full built-in name list not found)
- SVG uploads: sanitise, then also serve with a restrictive CSP, for example `default-src 'none'; img-src data:; style-src 'unsafe-inline'; sandbox` plus `nosniff`. https://packagist.org/packages/normann/silverstripe-svg-sanitization
- `<img>` blocks script execution but direct navigation to the file is still a risk. https://www.drupal.org/project/drupal/issues/3494583
- Shopify: reject SVG, XML, HTML uploads unless needed, else sanitise and serve from a separate origin. https://shopify.dev/docs/apps/build/security/app-server/handle-uploads-as-untrusted-input
- Cloudflare built `svg-hush` to strip active content from SVG. https://blog.cloudflare.com/svg-support-in-cloudflare-images/
- Not found: an official OWASP page on this.

### Q6 Selecting several saved views

- Linear: custom views are single saved filters shared by link. Only main filters go in the URL. AND/OR groups live inside one view. https://linear.app/docs/custom-views and https://linear.app/docs/filters
- Airtable: repeated URL parameters make one multi-value filter. No mixed AND/OR in URLs. https://support.airtable.com/docs/shared-view-url-filters
- Smartsheet: users ask for stacking saved filters, so it is not offered. https://community.smartsheet.com/discussion/143109/stack-multiple-saved-filters
- NetBox: saved filter stores URL params as JSON, repeated values as arrays. https://netbox.unipa.it/static/docs/models/extras/savedfilter/
- Verdict: niche. Repeated query parameters are the common URL form.

## Sources

- https://docs.gitlab.com/ee/user/group/subgroups/ — GitLab downward inheritance, limits
- https://docs.github.com/en/organizations/organizing-members-into-teams/about-teams — nested teams
- https://docs.github.com/en/enterprise-cloud@latest/repositories/configuring-branches-and-merges-in-your-repository/managing-rulesets/about-rulesets — ruleset aggregation
- https://github.blog/changelog/2025-06-24-filter-based-ruleset-targeting — filter targeting
- https://backstage.io/docs/features/software-catalog/descriptor-format/ — Group parent and children
- https://github.com/kubernetes-retired/multi-tenancy/blob/hnc-v0.4/incubator/hnc/docs/user-guide/concepts.md — HNC propagation `[RE-VERIFY]`
- https://github.com/kubernetes-sigs/hierarchical-namespaces — HNC archived
- https://docs.jfrog.com/artifactory/docs/virtual-repositories — virtual repo union and nesting
- https://learn.microsoft.com/en-us/azure/devops/artifacts/concepts/upstream-sources — Azure feed order
- https://community.grafana.com/t/removing-permissions-from-a-nested-folder/138260 — Grafana lock
- https://www.typescriptlang.org/tsconfig/#extends — tsconfig extends
- https://echobind.com/post/deep-dive-into-extending-tsconfig-json — tsconfig confusion `[RE-VERIFY]`
- https://eslint.org/docs/latest/use/configure/configuration-files — ESLint extends
- https://docs.renovatebot.com/config-presets/ — Renovate presets
- https://gohugo.io/content-management/menus/ — Hugo parent identifier
- https://lists.w3.org/Archives/Public/public-design-tokens-log/2022Mar/0044.html — flat keys opinion `[RE-VERIFY]`
- https://www.ag-grid.com/angular-data-grid/tree-data-data/ — parent-id versus nested
- https://git-scm.com/docs/gitignore — gitignore globs
- https://docs.github.com/en/repositories/managing-your-repositorys-settings-and-features/customizing-your-repository/about-code-owners — CODEOWNERS globs
- https://docs.rs/globset/latest/globset/ — globset
- https://backstage.io/docs/reference/plugin-catalog.defaultentitypresentationapioptions.kindicons — icon map
- https://roadie.io/backstage/plugins/simple-icons/ — icon by slug
- https://packagist.org/packages/normann/silverstripe-svg-sanitization — SVG CSP
- https://www.drupal.org/project/drupal/issues/3494583 — img caveat
- https://shopify.dev/docs/apps/build/security/app-server/handle-uploads-as-untrusted-input — upload practice
- https://blog.cloudflare.com/svg-support-in-cloudflare-images/ — svg-hush
- https://linear.app/docs/custom-views — Linear views
- https://linear.app/docs/filters — Linear filters
- https://support.airtable.com/docs/shared-view-url-filters — Airtable URL filters
- https://community.smartsheet.com/discussion/143109/stack-multiple-saved-filters — stacking request
- https://netbox.unipa.it/static/docs/models/extras/savedfilter/ — NetBox saved filter

## Recommendation (with rationale)

(a) Shape: flat list, each view has a stable `id` and optional `parent` id. Reasons: matches Backstage and Hugo precedent, gives small per-node diffs, and renaming a display name or moving a node touches one entry. Do not use path-like names as identity, because a rename cascades to children. Do not store a `children` list (Backstage's redundancy invites drift). Validate cycles and orphans at publish time.

(b) Selecting a parent: show the union of the parent's own filter and all descendants (aggregate upward). Reason: the tree mirrors an organisation, and a company-wide view that hides business-unit packages would be useless. This is the Artifactory aggregate model. Do not make children inherit the parent's filter downward. Downward inheritance with exclude-wins means a parent exclude silently hides what a child include asks for, and users cannot remove an inherited rule (the GitLab and Grafana complaint). Each view stays self-contained, so what it shows is readable from its own entry.

(c) Depth: yes, support a direct-children form next to the recursive one. Keep `dir/**` as recursive and add `dir/*` meaning one level, with `*` never crossing `/`. Make this explicit in the docs, because globset's default lets `*` cross `/` and CODEOWNERS users already trip on this. Define whether `dir/**` matches `dir` itself (globset says no) and test it.

(d) Icons: carry a name from a small fixed built-in set, plus an optional emoji. Do not accept uploaded SVG in v1. If it is ever needed, sanitise at publish time, render via `<img>`, and ship a CSP, following the Shopify and Cloudflare guidance. A name-only field is trivially reviewable in a pull request.

Export and multi-select: keep export flat (a copy of the effective filter, no live reference) and say so in the UI. The precedent shows live chains cause silent breakage (Renovate), and no system offers a flat snapshot, so state it as a feature. Do not build multi-select of views for v1. It is niche, and Airtable and Smartsheet both decline it. If wanted later, use a repeated query parameter, and define the result as the union.

Weakest evidence: Q3 reasons (rename cost, diff friendliness) rest on opinion threads and my own reasoning, and Q2 rests on an absence of precedent. Minimatch and bash globstar were not checked. HNC and Grafana child-override answers rest on old or unconfirmed pages.
