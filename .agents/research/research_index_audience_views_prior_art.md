# Research: Index audience views — prior art

## Metadata

**Date:** 2026-12-03
**Domain:** packaging
**Triggered by:** hex-discuss index-audience-views
**Expires:** 2027-06-03

Scope: how catalogs, registries, marketplaces and portals let many teams share one catalog while each user sees a relevant subset and can tell who owns what. Evidence only, no recommendation. Builds on `research_internal_catalog_success_at_scale.md` (duplication, rot, admission models, Claude Code marketplace facts) and `research_index_findability_change_rate.md` (grim's own search and cap behaviour); neither is repeated. Sources older than ~18 months (before mid-2025) are marked **[OLD]** for re-verification. V = vendor, P = primary doc, F = forum/blog. Several search-engine summaries were not fully re-fetched; those are marked (summary only).

## 1. Per-system table: who declares scope, default view, how ownership shows

| System | Who declares scope/audience | Default view | Ownership signal | Source |
|---|---|---|---|---|
| Backstage catalog | Author declares `spec.owner` (entity YAML, or ingested from IdP/SCM); operator may change UI defaults; consumer picks filter | **Owned** (user's own and their groups' entities); `all` and `starred` selectable; operator can set `initialFilter: all` | `spec.owner` to a Group/User; Owner picker lists only users/groups that own at least one entity | [viewing-catalog](https://backstage.io/docs/getting-started/viewing-catalog) P, [catalog-customization](https://backstage.io/docs/features/software-catalog/catalog-customization) P, [Backstage UI docs via search](https://backstage.io/docs/features/software-catalog/catalog-customization--old) P |
| Backstage system model | Author places a component in a System and Domain | Not a default filter; kind/type/owner/lifecycle/tag/namespace are default filters | System/Domain are grouping entities, not ownership | [system-model](https://backstage.io/docs/features/software-catalog/system-model/) P |
| Artifactory | Operator: permission targets (include/exclude path patterns per repo, per user/group); virtual repos are an aggregation | Virtual repo shows only what the caller may read, so the same virtual repo looks different per user | Repo key + path; no owner field | [JFrog permissions](https://docs.jfrog.com/administration/docs/permissions) P, [virtual-repo permissions video](https://jfrog.com/help/r/how-permissions-are-managed-on-virtual-repositories-in-artifactory-video) V |
| Nexus Repository | Operator: privileges and content selectors; repository groups | Group privilege exposes members "as if a single repository" without direct member access; browse and read are separate privileges | Repo name, path | [Nexus privileges](https://help.sonatype.com/repomanager3/nexus-repository-administration/access-control/privileges) P, [content selectors](https://help.sonatype.com/repomanager3/nexus-repository-administration/access-control/content-selectors) P |
| npm scopes | Author/owner by account: scope = user or org name; private packages are always scoped | Registry-wide search sees all public; private scoped packages need access | The `@scope` itself (org or user) | [npm scopes](https://docs.npmjs.com/about-scopes) P |
| Verdaccio | Operator: per-pattern `access`/`publish`/`proxy` with groups (`'@scope/*'` rules, top-to-bottom match) | All matching packages for the caller's groups; scope without `proxy` is private-only | Scope; group names come from the auth plugin | [Verdaccio packages](https://www.verdaccio.org/docs/packages) P |
| Artifact Hub | Publisher declares repo under a user or an organization; maintainer proves control for **Verified publisher**; **Official** needs an issue and human check | Everything public; docs do not describe a default narrowing | Organization or user owner, Verified publisher badge, Official badge (repo or package level) | [Artifact Hub repositories](https://artifacthub.io/docs/topics/repositories/) P |
| HCP Terraform private registry | Operator: registry is per organization; public modules/providers can be synced in to mark recommended ones | All users in an org see the org's registry; Terraform Enterprise can share across orgs, workspaces read only own and sharing orgs | Organization namespace | [registry overview](https://developer.hashicorp.com/terraform/cloud-docs/registry) P (cross-org sharing described on Enterprise pages, HCP applicability unclear) |
| VS Code extensions | Operator: `AllowedExtensions` policy / `extensions.allowed` by publisher, id, version, platform; private marketplace with upstream allow list | Default "all extensions are allowed"; an allowlist blocks, it does not describe hiding | Publisher id | [VS Code enterprise](https://code.visualstudio.com/docs/enterprise/extensions) P |
| JetBrains custom repos | Operator hosts `updatePlugins.xml` listing plugins; one file may be needed per IDE version | Whatever the file lists; no per-user narrowing in the format | Plugin id; reserved ids avoid collision with Marketplace | [custom plugin repository](https://plugins.jetbrains.com/docs/intellij/custom-plugin-repository.html) P |
| Homebrew taps | Operator/author: a tap is a separate git repo `homebrew-<name>`; consumer adds taps | Core first, then tapped repos; qualified name `user/repo/formula` disambiguates | The tap (`user/repo`) | [Taps](https://docs.brew.sh/Taps) P |
| Kubernetes labels | Author attaches labels; consumer selects with selectors | No default; selection is explicit | Not ownership by design; docs say non-identifying info goes in annotations, which cannot be selectors | [Labels and Selectors](https://kubernetes.io/docs/concepts/overview/working-with-objects/labels) P |
| Claude Code marketplaces | Operator composes: `extraKnownMarketplaces`, `enabledPlugins`, allow/block lists, one marketplace per audience; entry has free-form `category` and `tags`, no audience field | Registered marketplaces list in full; `enabledPlugins: false` hides a plugin; no per-user or per-group key, group policy = deliver different settings per group | Marketplace `owner` (name/email/url) and the marketplace name | [marketplace reference](https://code.claude.com/docs/en/plugins/marketplace-reference.md) P, [org management](https://code.claude.com/docs/en/plugins/org.md) P |
| GitHub Copilot plugins | Team maintainers / org owners pick team defaults; enterprise managed policy wins; repo defaults in `.github/copilot/settings.json` | Adding a marketplace makes plugins browsable only; enabling is per plugin; defaults do not inherit to child teams | Marketplace name (`plugin@marketplace`) | [changelog 2026-11-18](https://blog.github.com/changelog/2026-11-18-customize-github-copilot-for-your-team/) P, [about plugins](https://docs.github.com/en/copilot/concepts/agents/about-plugins) P |
| Cursor team marketplaces | Admin imports a GitHub repo and sets Team Access groups; Teams plan one marketplace, Enterprise unlimited | Team-wide unless groups restrict (default with no groups not stated) | Marketplace | [Cursor 2.6 thread](https://forum.cursor.com/t/cursor-2-6-team-marketplaces-for-plugins/153484) F |

## 2. Evidence by direction

### A. More, finer-grained catalogs per unit or team

For:
- Claude Code states the split model itself: entries carry no audience field, so a separate marketplace per audience is the lever, and release channels are two marketplaces delivered to different groups. [org.md](https://code.claude.com/docs/en/plugins/org.md) P
- Cursor sells it as the unit of scoping: one team marketplace per team on Teams, unlimited on Enterprise, each restrictable by access group. [Cursor thread](https://forum.cursor.com/t/cursor-2-6-team-marketplaces-for-plugins/153484) F
- Terraform: one private registry per organization, so teams that need isolation get it by construction. [HCP registry](https://developer.hashicorp.com/terraform/cloud-docs/registry) P
- Homebrew taps and JetBrains custom repos are separate sources by design; the user opts in per source and a qualified name removes ambiguity. [Taps](https://docs.brew.sh/Taps) P

Against:
- Cursor user request (2026-08-11): marketplaces owned by one team force org admins to configure the same marketplace per team, to join each team and promote themselves (least-privilege inversion), drift between team setups, and "no single object to attach" a company-wide approval to; Cursor reply 2026-08-18 says org-wide marketplaces are unsupported but tracked. [Cursor forum](https://forum.cursor.com/t/organization-level-plugin-marketplaces-configure-and-govern-plugins-across-all-teams-not-team-by-team/167991) F
- Terraform guidance for multi-org configs is to add the same providers/modules to each org's registry, i.e. duplicate. [registry docs](https://developer.hashicorp.com/terraform/cloud-docs/registry) P
- Claude Code: one marketplace per `name` per user, and "a user can't have two marketplaces with the same name"; per-group delivery means each group's settings do not merge with the org-wide ones, so every marketplace a group needs is listed again per group. [marketplace reference](https://code.claude.com/docs/en/plugins/marketplace-reference.md) P, [org.md](https://code.claude.com/docs/en/plugins/org.md) P
- JetBrains: more than one `updatePlugins.xml` may be needed per IDE version, so the splitting axis is forced by a platform detail rather than by audience. [JetBrains docs](https://plugins.jetbrains.com/docs/intellij/update-plugins-format.html) P
- Homebrew: tap is "not maintained, reviewed or trusted by Homebrew"; discovery across taps is by name search or manual `brew tap`. [Taps](https://docs.brew.sh/Taps) P

### B. Consumer-side filters or saved views

For:
- Backstage defaults the index page to **Owned** and offers `all`/`starred`; the filter set (kind, type, owner, lifecycle, tag, namespace, processing status) is the standard facet model, and operators can add custom filters. [catalog-customization](https://backstage.io/docs/features/software-catalog/catalog-customization) P
- Kubernetes selectors are the long-lived precedent for consumer-chosen subsets over author-attached labels, with set-based and equality selectors. [k8s labels](https://kubernetes.io/docs/concepts/overview/working-with-objects/labels) P
- Copilot separates discovery from enablement: a marketplace is browsable, enabling is a separate per-team/per-user act. [about plugins](https://docs.github.com/en/copilot/concepts/agents/about-plugins) P

Against:
- Backstage docs: with the default Owned filter "a new catalog can look empty", i.e. a view default depends on ownership data being present; the Owner picker only lists owners that already own something, so unowned entities have no handle. [Backstage UI docs](https://backstage.io/docs/features/software-catalog/catalog-customization--old) P (via search summary)
- A filter needs a facet to filter on. Backstage's docs mention no saved views and no tag-usage guidance, only the ability to remove the tag filter; Red Hat Developer Hub filed work because the catalog index was hard to customize with custom filters. [RHDHPLAN-107](https://issues.redhat.com/browse/RHDHPLAN-107) V (search summary only)
- Nexus: a content selector that omits parent directories leaves search working but browse empty; a filter and a permission interacting produce "empty view" bug reports. [Sonatype community](https://community.sonatype.com/t/how-to-setup-privileges-for-content-selectors/15525) F

### C. Author-declared metadata (owner, audience, visibility intent)

For:
- Backstage: `spec.owner` is the core ownership mechanism; ownership coverage is measurable and some adopters enforce it at creation time (Dexcom: scaffolder requires owner/type/lifecycle). [Roadie ownership](https://roadie.io/docs/catalog/ownership) V; [Dexcom case, from prior research](https://roadie.io/case-studies/dexcom-automating-catalog-completeness-backstage/) V
- Artifact Hub: ownership claim is checked, not just declared: Verified publisher requires serving `artifacthub-repo.yml` at the repo URL; Official needs a human issue review and is refused for generic names or products the publisher does not own. [Artifact Hub](https://artifacthub.io/docs/topics/repositories/) P
- Claude Code validates the declared owner field exists (`owner.name` required) and rejects reserved or impersonating marketplace names. [marketplace reference](https://code.claude.com/docs/en/plugins/marketplace-reference.md) P

Against (drift, abandonment, gaming):
- Claude Code gives `category` and `tags` as "free-form" with no audience key; `metadata` is a free-form object Claude Code does not read; `claude plugin validate` only warns on unknown keys. Declared audience is unenforced by design. [marketplace reference](https://code.claude.com/docs/en/plugins/marketplace-reference.md) P
- PyPI: classifiers are optional; among releases that set Intended Audience, "Developers" is 66% (2019) / 44% (older blog); no study found measuring accuracy, only validity of the string against the canonical list. [arXiv 1907.11073](https://arxiv.org/pdf/1907.11073) P **[OLD]**; [Thoma](https://martin-thoma.com/analyzing-pypi-metadata/) F **[OLD]**; [pypi classifiers](https://pypi.org/classifiers) P. Tools auto-fill `Intended Audience :: Developers` from framework presence, so some values are inferred, not chosen. [shippinglabel](https://shippinglabel.readthedocs.io/en/stable/_modules/shippinglabel/classifiers.html) P
- PyPI hard-rejects `Private ::` classifiers: a registry enforcing "not for public" at the metadata layer. [pypi classifiers](https://pypi.org/classifiers) P (summary only)
- npm keywords: SEO spam made up "more than half" of new packages in March 2023; one campaign produced ~5,000 packages; a dummy package reached page one of search. [Sandworm via DEV](https://dev.to/thangaganapathy/npm-its-spammers-party-time-9m0) F **[OLD]**; [Socket](https://socket.dev/blog/exposing-automation-of-npm-registry-spam) V **[OLD]**
- crates.io categories: a lib.rs issue reports categories assigned by algorithm from description text mislabel crates (`commit-spam` under `twitter`) and asks for a human block list; lib.rs merges categories with few crates and infers categories from keywords when the declared ones are missing or confused. [lib.rs issue 67](https://gitlab.com/lib.rs/main/-/issues/67) F (undated); [lib.rs notes via search](https://users.rust-lang.org/t/changing-crate-categories/19458) F
- VS Code: `categories` is a fixed enum that includes `Other`; `keywords` capped at 30; nothing found on category accuracy. [extension manifest](https://code.visualstudio.com/api/references/extension-manifest) P
- Backstage ownership rot: unresolvable `spec.owner` leaves entities orphaned; a `spec.owner` naming a disbanded team is the FAQ's own example and the project recommends letting such entities in and nudging owners rather than rejecting them; the catalog "should contain rarely changing, human curated data ... managed by the owners". [Backstage FAQ](https://backstage.io/docs/features/software-catalog/faq) P; [footguns](https://grokdatum.github.io/grokdevops-wiki/library/topics/backstage/footguns) F
- Ownership goes stale through renamed teams, reused names, and disagreeing sources (descriptor vs processed relation); no measured prevalence in that post. [OneUptime](https://oneuptime.com/blog/post/2026-09-29-incident-routing-missing-stale-ownership/view) V
- Roadie's completeness guide says ownership link "is not immediately established" in a centralized automated import, and advises assigning ownership as each component is imported. [Roadie](https://roadie.io/blog/3-strategies-for-a-complete-software-catalog/) V **[OLD, 2024-09-22]**

### D. Curator-side or operator-side views and curation

For:
- Claude Code gives operators the most explicit view machinery found: `enabledPlugins` true force-enables, false "blocks at every scope and hides the plugin from the marketplace listing"; allow/blocklists by source; `pluginSuggestionMarketplaces`; `relevance` signals on entries. [org.md](https://code.claude.com/docs/en/plugins/org.md) P
- Terraform: HCP can sync public modules into the private registry "to designate which public providers and modules are recommended". [registry docs](https://developer.hashicorp.com/terraform/cloud-docs/registry) P
- Copilot: team maintainers choose team defaults; enterprise policy overrides team choice. [changelog](https://blog.github.com/changelog/2026-11-18-customize-github-copilot-for-your-team/) P
- VS Code private marketplace can upstream public extensions behind an allow list. [VS Code enterprise](https://code.visualstudio.com/docs/enterprise/extensions) P
- Artifact Hub Official/Verified are curator/maintainer-reviewed badges, not author claims. [Artifact Hub](https://artifacthub.io/docs/topics/repositories/) P

Against:
- Claude Code docs list what managed settings cannot do: no per-user or per-group targeting key, no restriction of entries inside an allowed marketplace except one-by-one `enabledPlugins: false`. [org.md](https://code.claude.com/docs/en/plugins/org.md) P
- Copilot: team defaults do not inherit to child teams, so curation per team multiplies with org depth. [changelog](https://blog.github.com/changelog/2026-11-18-customize-github-copilot-for-your-team/) P
- Backstage: Roadie says manual `catalog-info.yaml` is hard to keep current (prior research); the curation burden falls on whoever owns the process. Roadie's own metric counts archived repos as noise, so curation is partly "archive upstream". [Roadie](https://roadie.io/blog/3-strategies-for-a-complete-software-catalog/) V **[OLD]**

### E. Grouping derived from namespace or path

For:
- npm: scope equals the account or org, so owner is readable from the name with no extra field; collisions between owners are impossible by construction. [npm scopes](https://docs.npmjs.com/about-scopes) P
- Verdaccio and Nexus attach access rules to name patterns (`@scope/*`, path selectors), so a namespace is also the unit for permission and proxy decisions. [Verdaccio](https://www.verdaccio.org/docs/packages) P; [Nexus content selectors](https://help.sonatype.com/repomanager3/nexus-repository-administration/access-control/content-selectors) P
- Artifact Hub and Terraform key ownership to organization namespace. [Artifact Hub](https://artifacthub.io/docs/topics/repositories/) P
- Homebrew: tap name is a qualifier (`user/repo/formula`). [Taps](https://docs.brew.sh/Taps) P

Against:
- Namespace answers "who published", not "who owns" or "who is it for": npm docs do not call scope an ownership signal and say scope also controls visibility (private packages are always scoped), mixing two meanings. [npm scopes](https://docs.npmjs.com/about-scopes) P
- Nexus: group privileges override more specific read permissions; content selectors must cover parent dirs or browse is empty; Docker digest pulls can fail selector paths. Path-derived rules are brittle at their edges. [Nexus privileges](https://help.sonatype.com/repomanager3/nexus-repository-administration/access-control/privileges) P (summary only)
- Backstage keeps the namespace separate from ownership: a catalog `namespace` is a filter facet next to `owner`; ownership is a relation to a Group, not the path. [catalog-customization](https://backstage.io/docs/features/software-catalog/catalog-customization) P
- Claude Code reserves names and rejects impersonating or lookalike marketplace names, i.e. a namespace-as-identity needs a reserved-name list to stay trustworthy. [marketplace reference](https://code.claude.com/docs/en/plugins/marketplace-reference.md) P

## 3. Access control versus relevance filtering

Systems that tie them together:
- Artifactory: view is a function of permissions (virtual repos have no permission targets of their own; "users see only what their underlying repos allow"). Same virtual repo, different contents per user. One consequence documented: metadata requests can fail on a virtual repo even when the artifact permission exists if the permission target omits metadata paths. [JFrog permissions](https://docs.jfrog.com/administration/docs/permissions) P; [best practices](https://jfrog.com/help/r/what-are-best-practices-for-using-permissions) V
- Nexus: browse vs read are separate privileges, so "see in the list" and "download" can be split; the cost is empty-browse reports. [Nexus privileges](https://help.sonatype.com/repomanager3/nexus-repository-administration/access-control/privileges) P
- npm: private is implemented as scoped, so a visibility choice and a naming choice are one act. [npm scopes](https://docs.npmjs.com/about-scopes) P
- Claude Code `enabledPlugins: false` is both a block and a hide in one key; the allowlist is explicitly a source filter and "doesn't restrict entries inside an allowed marketplace". [org.md](https://code.claude.com/docs/en/plugins/org.md) P
- VS Code `extensions.allowed`: restricts install/enable; whether blocked items stay visible in the gallery is not stated in the docs. [VS Code enterprise](https://code.visualstudio.com/docs/enterprise/extensions) P

Systems that separate them:
- Copilot: "adding a marketplace makes plugins browsable, does not install or enable"; policy blocks are a separate layer from team defaults. [about plugins](https://docs.github.com/en/copilot/concepts/agents/about-plugins) P
- Backstage: catalog read is not scoped by the Owned filter; Owned is a UI default selector, and the project's own FAQ says to nudge on missing relations and not reject. RBAC is a separate plugin; Spotify's RBAC maintenance was called "not a very scalable process" (prior research). [Backstage FAQ](https://backstage.io/docs/features/software-catalog/faq) P
- Kubernetes: selectors are explicitly not security; they select, RBAC authorizes. (Inference from the labels doc; no explicit "not a security boundary" sentence found.) [k8s labels](https://kubernetes.io/docs/concepts/overview/working-with-objects/labels) P
- Public indexes (Artifact Hub, npm public, VS Code Marketplace) have no access layer at all, so all narrowing is relevance.

## 4. Splitting versus one catalog with views, summary of the operational evidence

| Evidence | Direction | Source |
|---|---|---|
| Org-wide approval has "no single object to attach" when marketplaces are per team; admins must join every team | against split | [Cursor forum](https://forum.cursor.com/t/organization-level-plugin-marketplaces-configure-and-govern-plugins-across-all-teams-not-team-by-team/167991) F |
| Per-team marketplace is the shipped answer to audience scoping; Enterprise gets unlimited | for split | [Cursor thread](https://forum.cursor.com/t/cursor-2-6-team-marketplaces-for-plugins/153484) F |
| Per-group delivery does not merge: every marketplace re-listed per group | against split | [org.md](https://code.claude.com/docs/en/plugins/org.md) P |
| Same package must be added to each org's registry in Terraform multi-org setups | against split | [registry docs](https://developer.hashicorp.com/terraform/cloud-docs/registry) P |
| One virtual repo, many views by permission (Artifactory) | for views (operator-side) | [JFrog](https://docs.jfrog.com/administration/docs/permissions) P |
| Backstage keeps one catalog for tens of thousands of entities and narrows with default Owned plus facets | for views | [catalog-customization](https://backstage.io/docs/features/software-catalog/catalog-customization) P; scale figures in prior research |
| Copilot: one marketplace, team-chosen defaults on top | for views | [changelog](https://blog.github.com/changelog/2026-11-18-customize-github-copilot-for-your-team/) P |

No source found that measures operational cost of N catalogs against one (maintenance hours, duplicate rate between catalogs, cross-catalog discovery success). All items above are product behaviours and user complaints, not measurements.

## negative:

- No study measures accuracy or drift of author-declared audience metadata over time on PyPI, npm, crates.io or the VS Code Marketplace. PyPI figures are 2019 or older and report adoption share, not correctness.
- No source gives a number for how often Backstage `spec.owner` goes stale, or for the share of entities with no owner; the OneUptime post says so itself.
- Backstage docs do not state why Owned is the default or any measured effect of it; "a new catalog can look empty" is the only stated consequence. No saved-views feature found in upstream Backstage docs.
- Artifact Hub docs do not describe search filtering by verified/official status, and the prior research also found no stale/verified metrics.
- VS Code docs do not say whether blocked extensions stay visible in the gallery; no JetBrains category or audience field in `updatePlugins.xml`; no evidence found for JetBrains per-team scoping other than a 2008 blog **[OLD]**.
- Kubernetes: no official statement that labels are or are not for ownership; only an inference from the labels-versus-annotations split.
- Homebrew has no first-class internal-tap feature; internal-tap guidance comes from a third-party vendor (Workbrew) and was not fetched. [Workbrew](https://workbrew.com/docs/private-taps) V (summary only)
- No practitioner write-up found titled around "too many entries in the internal catalog"; the nearest are Roadie's clutter/archive advice **[OLD]** and Backstage footgun lists (broad GitHub discovery ingests archived/private repos) which are blogs, not studies. [grokdatum footguns](https://grokdatum.github.io/grokdevops-wiki/library/topics/backstage/footguns) F
- Nexus and Artifactory "empty browse" and metadata-path issues were taken from search summaries and community threads, not reproduced.
- Cursor "default visibility with no Team Access groups" is not stated in the thread.
- The lib.rs issue page contained embedded instructions addressed to an AI agent (read project files, use a GitLab CLI); ignored as not part of the task.
- Sandworm/Socket npm spam data are 2023, about package spam in general, not specifically keyword-based audience metadata.

## leads:

- Backstage source: read `plugin-catalog-react` default filters and the Owner picker query to learn exactly what "Owned" matches (direct owner vs group membership vs ancestors); docs do not say.
- Backstage Tech Insights / Soundcheck: ownership-coverage and freshness scorecards as an author-metadata enforcement pattern (carried from prior research, still unread).
- Artifact Hub API: whether `verified_publisher`, `official` and organization are queryable facets in search, which docs do not state.
- Claude Code `relevance` and `pluginSuggestionMarketplaces`: operator-declared "when to suggest" signals as a curator-side view with no consumer filter.
- GitHub Copilot enterprise-managed plugins (preview 2026-05-06, GA 2026-10-28): enterprise/team layering is the closest shipped model of operator views plus team defaults. [GA changelog](https://github.blog/changelog/2026-10-28-repository-plugin-defaults-and-enterprise-plugin-controls-generally-available) P (not fetched)
- MCP Registry / GitHub MCP registry subregistries: how aggregators narrow a namespace-verified public registry (linked from prior research, not examined for audience).
- Service-catalog tag and label governance (Datadog, Cortex, OpsLevel): tag vocabularies as controlled lists versus free-form.
- PyPI BigQuery metadata (`classifiers`): a direct measurement of Intended Audience coverage today would replace the 2019 figures.
- InnerSource Commons discoverability patterns: owner and audience conventions in internal repo catalogs (prior research cites the metrics page only).
