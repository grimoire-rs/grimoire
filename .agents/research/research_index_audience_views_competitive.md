# Research: Index audience views — competitive and vendor

## Metadata

**Date:** 2026-12-03
**Domain:** packaging
**Triggered by:** hex-discuss index-audience-views
**Expires:** 2027-06-03

Scope: AI-tooling products only. Generic registries (npm, Artifactory, Backstage, Artifact Hub, Terraform, Homebrew) are another lane. Page contents were read via search snippets and WebFetch summaries on 2026-12-03; "not stated" means the fetched page did not say, not that the product lacks it. No recommendation is made.

Candidate directions: (A) more, finer catalogs; (B) consumer-side filters or saved views; (C) author-declared metadata; (D) curator/operator views; (E) grouping from namespace or path.

## Per product

### Claude Code plugin marketplaces
- Scope declarer: author declares the catalog (`marketplace.json`: required `name`, `owner`, `plugins`; per-entry free-form `category`, `tags`, `displayName`, `author`, `keywords`) [marketplace reference](https://code.claude.com/docs/en/plugins/marketplace-reference.md). Admin declares who gets which catalog via managed settings.
- Default view: the user sees only registered marketplaces (user, project `.claude/settings.json`, or managed `extraKnownMarketplaces`) [org page](https://code.claude.com/docs/en/plugins/org.md). Project-level `extraKnownMarketplaces` applies only after workspace trust [settings](https://code.claude.com/docs/en/settings).
- Ownership display: marketplace `owner` (name, email, url) and entry `author` shown in listings; `/plugin` shows entry fields before install [reference](https://code.claude.com/docs/en/plugins/marketplace-reference.md).
- Multiple catalogs are the scoping unit: yes. Per-group release channels are done by hosting two marketplaces and giving each group its own managed settings; a group config does not merge with the org config [org page](https://code.claude.com/docs/en/plugins/org.md).
- Allow/deny: `strictKnownMarketplaces` (allowlist of sources, supports `owner/*`, `hostPattern`), `blockedMarketplaces`, managed `enabledPlugins: false` blocks at every scope and "hides the plugin from the marketplace listing". The docs say the allowlist "doesn't restrict entries inside an allowed marketplace" and that there is no per-user or per-group targeting key [org page](https://code.claude.com/docs/en/plugins/org.md). It is a trust control that also shrinks the view as a side effect, not a relevance filter.
- Distinct: author-side `relevance` signals (cwd, cli, hosts, filesRead, manifestDeps) make the client pin or suggest a plugin when the session matches; suggestions need an admin to list the marketplace in `pluginSuggestionMarketplaces`. Local matching only, user always confirms [relevance](https://code.claude.com/docs/en/plugins/relevance.md). This is the one found case of context-derived audience selection. Also `defaultEnabled` per entry.

### Claude (claude.ai) organization skills
- Declarer: admin/owner provisions skills to everyone; Enterprise bundles skills into a plugin and assigns it to a group; members can share with colleagues or groups (group sharing off by default, needs admin toggle) [Anthropic help](https://support.claude.com/en/articles/13119606-provision-and-manage-skills-for-your-organization).
- Default view: Customize > Skills split into Personal, Shared with you, Organization skills; published items carry Default access of Available / Installed by default / Not available / Required, plus per-group access.
- Ownership: owner-provisioned skills carry a visual indicator; Inventory has a Source filter "Your organization". Publishing mode Requires review / Open / Off.
- Distinct: provenance is a source category (personal, shared, org), not a free-text owner. Sources conflict on the review default (one page says a default switches to "Requires review" on 2026-10-02) [search result](https://claude.com/blog/organization-skills-and-directory); verify live.

### Cursor
- Declarer: admin imports a GitHub repo as a team marketplace; "Team Access groups" control who sees what [Cursor 2.6 post, 2026-03-03](https://forum.cursor.com/t/cursor-2-6-team-marketplaces-for-plugins/153484). Install modes Default Off / Default On / Required.
- Scoping unit: one marketplace belongs to one team; Teams plan gets one, Enterprise unlimited. A group "grants access only to group members" within the owning team. Cursor said on 2026-08-18 that one marketplace across all teams "isn't supported yet" [forum request](https://forum.cursor.com/t/organization-level-plugin-marketplaces-configure-and-govern-plugins-across-all-teams-not-team-by-team/167991). A Teams-plan Public Marketplace Allowlist exists under Dashboard > Settings (forum answer, unofficial).
- Ownership display: not stated in sources found.
- Distinct: strongest evidence for direction A's cost: the vendor's own customers report per-team catalogs drift, new teams start from zero, and ask for an org baseline plus team narrowing.

### GitHub Copilot
- Plugin marketplaces: managed settings `extraKnownMarketplaces`, `strictKnownMarketplaces` ("also disables the built-in marketplaces"), `enabledPlugins`, `strictPluginOnlyCustomization`; `team-mappings.json` lets enterprise teams get additional requirements or blocks. Docs do not say whether disallowed items are hidden [GitHub docs](https://docs.github.com/en/copilot/how-tos/administer-copilot/manage-for-enterprise/use-managed-settings/manage-plugin-marketplaces-and-plugins).
- MCP: enterprise/org policy "Registry only" blocks anything off the registry; default "Allow all" only surfaces registry servers as recommendations; enterprise policy beats org policy. The docs call allowlists in managed settings the recommended method over the registry URL [registry docs](https://docs.github.com/en/copilot/how-tos/administer-copilot/manage-mcp-usage/restrict-based-on-registry), [changelog 2026-08-06](https://github.blog/changelog/2026-08-06-mcp-allowlists-in-enterprise-managed-settings). Enforcement is uneven per client [enforcement reference](https://docs.github.com/en/enterprise-cloud@latest/copilot/reference/enterprise-administrators/mcp-private-registry-enforcement).
- Instructions: org custom instructions only for Chat, code review and cloud agent on GitHub.com; all applicable layers are sent, precedence varies by client [custom instructions](https://docs.github.com/en/copilot/concepts/prompting-and-context/custom-instructions). Agent skills exist at project and personal level; org/enterprise skills "coming soon" [skills docs](https://docs.github.com/en/copilot/concepts/agents/about-agent-skills).
- Distinct: the registry default (recommend, do not block) separates "relevance" from "enforcement" as two policy values.

### OpenAI Codex / ChatGPT
- Plugin marketplaces: admin imports a repo (Codex `.agents/plugins/marketplace.json` or Claude-compatible `.claude-plugin/marketplace.json`) via Admin > Plugins; daily sync; `plugin_sharing = false` in cloud requirements [plugin management](https://learn.chatgpt.com/docs/enterprise/plugin-management), [managed configuration](https://learn.chatgpt.com/docs/enterprise/managed-configuration.md).
- Custom GPTs: sharing set to invite-only, workspace-only or broader; third-party GPTs all / owner-approved / none; groups "discoverable by workspace users" is a separate toggle [OpenAI help](https://help.openai.com/en/articles/9119070-how-do-i-restrict-my-gpt-s-share-settings). Retirement of custom GPTs for some Enterprise workspaces is planned (2026-12-11 per one result, dates inconsistent); OpenAI points to Plugins instead [help](https://help.openai.com/en/articles/8555535).
- Distinct: adopts the Claude marketplace file format, so marketplace catalogs are portable; scope is admin-set, author declares only the catalog.

### VS Code (private marketplace)
- Admin hosts a private marketplace and may upstream public extensions with an allow list; `extensions.allowed` / `AllowedExtensions` policy: default allow-all, once configured unmatched are blocked, most specific rule wins, key without a period is a publisher ID, versions listed individually [VS Code enterprise extensions](https://code.visualstudio.com/docs/enterprise/extensions).
- Ownership: publisher ID is the unit of trust and of rule grouping. How the UI displays it: not stated.
- Distinct: grouping by publisher namespace is the allowlist primitive (direction E for policy), and the catalog is one merged private surface, not many.

### JetBrains
- JetBrains Central Console: MCP servers attach to AI policies for users, groups, service accounts; servers in the default policy reach every custom policy and cannot be removed by a custom policy; applies only to AI Assistant and Air [Central Console MCP servers](https://www.jetbrains.com/help/jetbrains-console/mcp-servers.html). Enterprise custom plugin repositories exist [Marketplace help](https://plugins.jetbrains.com/docs/marketplace/intellij-enterprise-plugin-repositories.html) but were not read. Plugin-level AI allowlisting: not found.
- Distinct: additive inheritance (default policy floor, custom policies add).

### MCP registries
- Official MCP Registry: reverse-DNS namespaces verified by GitHub/DNS/HTTP (`io.github.user/server`, `com.example/server`); metadata "deliberately unopinionated"; no private servers; curation, ratings and views delegated to downstream aggregators and private registries implementing the same OpenAPI spec; host apps should consume sub-registries, not the official one [about](https://modelcontextprotocol.io/registry/about). Page is a preview-era doc; re-verify.
- Smithery: namespaces hold servers, connections and skills; URLs `smithery.ai/servers/<ns>/<slug>` [namespaces](https://smithery.ai/docs/concepts/namespaces). Private visibility: not confirmed.
- Docker MCP: admin-curated custom catalogs (subset of the public catalog plus private servers, pinned versions) pushed as OCI artifacts; access is registry-namespace permissions; the gateway's `mcp-find` searches only the custom catalog; profiles are developer-made groupings, governance for profiles listed as future work [Docker blog 2026-05-15](https://www.docker.com/blog/create-custom-mcp-catalogs-and-profiles/), [docs](https://docs.docker.com/ai/mcp-catalog-and-toolkit/catalog.md). Closest structural match to grim (OCI, registry ACLs); no web admin UI or RBAC found.
- Kiro: admin sets an MCP Registry URL (HTTPS JSON); only listed servers allowed; profile at org or account level, account supersedes org; enforced client-side [Kiro MCP governance](https://kiro.dev/docs/enterprise/governance/mcp/). Admins also push steering, skills and powers to groups via console [Kiro enterprise](https://kiro.dev/docs/enterprise/enterprise-management/). Whether unlisted servers are hidden: not stated.

### Windsurf (Devin docs mirror)
- Team admin toggles MCP and whitelists server IDs; three modes: ID only (plugin-store config free), exact config match, regex on config [Windsurf MCP admin](https://docs.windsurf.com/plugins/cascade/mcp). Undated; re-verify.

### Gemini CLI
- Enterprise admin MCP allowlist: server must be in both admin list and user config; admin values override local; separate "required servers" injected regardless [enterprise controls](https://geminicli.com/docs/admin/enterprise-controls/). Extensions gallery public; no private registry or gallery allowlist found.

### Tessl, localskills, Alibaba skills registry (skill registries)
- Tessl: items private by default to the workspace, members get roles, private items appear in search for members like public ones; plugin visibility from manifest `private` field; docs conflict on reversibility [Tessl sharing](https://docs.tessl.io/distribute/sharing-plugins-publicly). Author declares visibility (direction C), workspace is the scoping unit.
- localskills.sh: every skill belongs to an org; folders restrict to teams; default visible to all org members [teams docs](https://localskills.sh/docs/teams), [folders](https://localskills.sh/docs/folders). Third party, small.
- Alibaba Skills Registry: namespace is the isolation unit with fine-grained permissions; skills marked Public or Private; enterprise imports from a public market and uploads its own [Alibaba blog](https://alibabacloud.com/blog/skills-registry-public-beta-launches-building-a-private-skill-management-center-for-enterprises_603091), [guide](https://help.aliyun.com/en/mse/user-guide/ai-registry-skill-management-guide). Naming (Skills Registry vs AI Registry) unconfirmed.
- skills.sh, ClawHub, skillctl: no org-scoping docs found (comparables per `.agents/research/research_promotion_positioning.md`).

## Evidence per direction

**A. More, finer catalogs.** For: Claude Code and Docker use catalog-per-audience as the scoping unit; Claude release channels are separate marketplaces per group. Against: Cursor customers report per-team marketplaces drift and ask for an org baseline ([forum](https://forum.cursor.com/t/organization-level-plugin-marketplaces-configure-and-govern-plugins-across-all-teams-not-team-by-team/167991)); Claude per-group configs do not merge, so each repeats shared entries.

**B. Consumer-side filters/saved views.** For: Claude `/plugin` Discover, `tags`, Source filter in claude.ai, Docker profiles (developer-built groupings). Against: Docker lists profile governance as future work; no vendor was found using consumer filters as the answer to "too many"; the default-all view is still what a new user sees.

**C. Author-declared metadata.** For: Claude `owner`/`author`/`category`/`tags`/`relevance`/`defaultEnabled`, Tessl `private`, Alibaba Public/Private. Against: Claude `category`/`tags` are free-form and `metadata` is unread; Claude relevance is gated by an admin allowlist before it shows; no product lets an author declare an audience that the client enforces without admin consent.

**D. Curator/operator views.** For: dominant pattern: Claude managed settings and group configs, Cursor install modes, Copilot policies, VS Code allowlist, Docker curated catalogs, Kiro/Windsurf/Gemini MCP allowlists, claude.ai Required/Installed-by-default. Against: these are security allowlists first; Claude states no per-user targeting key and "doesn't restrict entries inside an allowed marketplace"; Kiro/Gemini enforce client-side; Copilot registry "Allow all" only recommends.

**E. Namespace/path grouping.** For: MCP registry reverse-DNS, VS Code publisher IDs, Smithery and Tessl and Alibaba namespaces as isolation units, Claude `owner/*` allowlist wildcards. Against: namespace encodes who published, not who should see it; Claude's wildcard matches only whole-repo names (`your-org/tools-*` is invalid); no AI product found that derives audience from path depth.

## Sources
All links inline above. Docs fetched 2026-12-03.

## Negative / dead ends
- Cursor docs URLs redirect to an unrelated docs site; Cursor evidence is forum posts only.
- JetBrains plugin-level AI controls, Gemini extension allowlist, Smithery private visibility, skills.sh org features, Copilot org skills: not found.
- Docs disagree: Tessl reversibility, Claude skill-review default, custom GPT retirement dates.
- Whether allowlist-blocked items are hidden or merely uninstallable is stated only by Claude (`enabledPlugins: false` hides) and Docker (`mcp-find` limited to custom catalog).

## Leads
- Generic portals' "audience/visibility" fields (other lane) to compare with Claude `relevance`.
- Official MCP Registry `_meta` and sub-registry filtering API (`updated_since`, search) as a model for server-side views.
- Claude `plugin-suggestion` telemetry and Analytics API (per-group counts) to see whether usage data drives curation.
- Cursor "Marketplace Install Cooldown" and signature controls for trust-driven views.

## Search terms
`strictKnownMarketplaces`, `extraKnownMarketplaces`, `pluginSuggestionMarketplaces`, "team marketplaces" Cursor, "MCP registry only" Copilot, "custom MCP catalog" Docker, `extensions.allowed`, "skills registry" namespace.
