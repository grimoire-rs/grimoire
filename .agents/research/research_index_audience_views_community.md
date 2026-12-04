# Research: Index audience views — community reports

## Metadata

**Date:** 2026-12-03
**Domain:** packaging
**Triggered by:** hex-discuss index-audience-views
**Expires:** 2027-06-03

Lane: community threads and blogs. Scope: first-hand reports on shared internal catalogs that show too much and hide ownership. No recommendation. Candidates: (A) finer catalogs, (B) consumer filters/views, (C) author-declared metadata, (D) curator/operator views, (E) namespace/path grouping.

Evidence quality: no Hacker News or Reddit thread was surfaced by search; most items are adopter or vendor-adjacent blogs. Vendor posts are marked (V). Items before mid-2025 are marked [RE-VERIFY].

## Q1. What is the actual pain?

- Stale/unknown owner dominates the reports; volume is secondary and mostly raised for performance, not browsing.
- "Ownership fields decay. Catalog entries go stale within weeks." and "Half the catalog entries still show the default owner. Nobody updated them." — forum thread, Feb 2026, https://tianpan.co/forum/t/backstage-holds-89-market-share-but-only-10-internal-adoption-why/417 (anonymous forum handles; weak provenance)
- "Once developers lose trust in the data, they stop checking." — same thread.
- Hand-maintained entries: "the gap opens within about two weeks, and it compounds" — Economakis, Jul 2026, https://thereliabilityengineering.substack.com/p/your-service-catalog-is-already-wrong
- Volume + low quality: "a 200-skill library isn't useful, since nobody wants to scan that many files" (search-result paraphrase of The New Stack, May 2026; page returned 403, not verified) https://thenewstack.io/engineering-team-skills-library/
- Volume hurting findability: "The volume of contributions to inner source is impacting the ability to find components." — InnerSource Commons pattern, reviewed 2017, status "Initial", no known instances. [RE-VERIFY] https://www.github.com/InnerSourceCommons/InnerSourcePatterns/blob/main/patterns/1-initial/improve-findability.md
- Duplicates: "valuable internal libraries ... remain hidden" and same library copied across registries (Inedo, V) https://blog.inedo.com/package-management/level-2 ; near-identical MCP servers for the same API, nobody retires the old ones (Lausier) https://dev.to/evanlausier/mcp-servers-are-the-new-microservices-sprawl-and-were-making-all-the-same-mistakes-4mmm (snippet only)
- Over-ingestion: broad GitHub discovery "ingests entities you didn't intend — including archived, deprecated, or private repositories" — https://grokdatum.github.io/grokdevops-wiki/library/topics/backstage/footguns (wiki, unknown author)
- Backstage's own stance: catalog "intended to capture human mental models ... rather than an exhaustive inventory" — https://backstage.io/docs/features/software-catalog/faq (doc, not first-hand)

## Q2. Splitting per team/unit, and merging back

- Against splitting (A): "This is inefficient and quickly these catalogs fall out of sync." "To avoid multiple catalogs you need a single source of truth." Nixon (Roadie, V), Apr 2025, https://roadie.io/blog/entering-the-danger-zone-multiple-software-catalogs/ . Same post: Backstage catalogs of 100-200k entities are routine, use filter params for volume (via search summary of The New Stack repost).
- Scale handled by chunking, not splitting audience: Roadie, Sep 2024, "chunk the ingested entities into smaller buckets" [RE-VERIFY] https://dev.to/roadie/scaling-backstage-2ka3
- No first-hand "we split and it worked" or "we merged back" account found. Gap.

## Q3. Author-supplied tags / audience / visibility fields

- Drift: manual fields "are also the fields that go stale fastest because nobody's job depends on keeping them accurate" (forum, Feb 2026, URL above). A director there reports "Killed 60% of our catalog fields."
- Left blank/default: "Half the catalog entries still show the default owner" (same thread).
- Roadie on YAML: "trusting humans to update a random file in their repository" [RE-VERIFY, Sep 2024] https://dev.to/roadie/scaling-backstage-2ka3
- InnerSource pattern proposes "Apply tagging to repositories (validated)" — unproven idea, no instances. [RE-VERIFY] pattern URL above.
- Gaming: only non-target evidence (Chrome Web Store keyword stuffing, 4000+ char titles) https://groups.google.com/a/chromium.org/g/chromium-extensions/c/-mn58Z1-G8g/m/5Tclu0ujAAAJ — public marketplace, not internal. No internal-catalog gaming report found.
- Validated, required, machine-checked fields worked at GitHub (see Q5).

## Q4. Curation and default filters

- Backstage default filter is "Owned" (docs, not a report): older customization docs note it "may show an empty list to start" while the catalog is being built; `initiallySelectedFilter="all"` flips it. https://backstage.io/docs/features/software-catalog/catalog-customization--old . No adopter complaint thread about the default found.
- Golden path as curation: Spotify onboarding says blessed tools are "visualized in the Explore section" https://backstage.spotify.com/learn/onboarding-software-to-backstage/11-spotify-templates (vendor doc). A GitLab issue shows a "Golden path" label on the recommended template https://gitlab.com/gitlab-com/Product/-/issues/5259 . No outcome data.
- Curated instructions: Thoughtworks Radar (Apr 2026) rates curated shared instructions as a collaborative asset; does not mention sprawl or ownership. https://www.thoughtworks.com/radar/techniques/curated-shared-instructions-for-software-teams
- Governance: "treating the marketplace as a distribution channel when it's actually a governance layer" — opinion, predicts rather than reports. https://dev.to/michaeltuszynski/your-claude-plugin-marketplace-needs-more-than-a-git-repo-5631
- InnerSource: concierge service proposed; portal "a good way to get people involved and increase project visibility" (GitHub blog, 2021, SAP portal) [RE-VERIFY] https://blog.github.com/enterprise-software/devops/solving-the-innersource-discovery-problem/

## Q5. What made ownership legible

- GitHub, Jul 2026: ownership as queryable custom properties `ownership-type`/`ownership-name`; handles validated against org membership; teams need at least two members; Service Catalog sync filled ~1,500 repos; required at creation; loss flagged "within one hour"; unclaimed repos archived, not deleted; a low-water-mark halts runs on suspicious bulk actions. About 3,000 active and 11,000 archived repos in under 45 days. https://blog.github.com/security/application-security/how-github-gave-every-repository-a-durable-owner/
- Derive, do not declare: ownership from "deploy history and contributor activity" (Economakis, Jul 2026, URL above).
- GitHub SERVICEOWNERS: one-line YAML change of maintaining team, CODEOWNERS generated from it [RE-VERIFY, Dec 2023] https://github.blog/2023-12-19-how-we-organize-and-get-things-done-with-serviceowners/ ; Rippling: service concept independent of the org chart [date unverified] https://rippling.com/blog/code-ownership-at-rippling
- Provenance/freshness: "Record provenance and freshness rather than treating every label as equally reliable." OneUptime, Sep 2026, https://oneuptime.com/blog/post/2026-09-29-incident-routing-missing-stale-ownership/view
- Namespace ownership (E): "repository ordering also does not replace namespace ownership" (OneUptime guide via snippet, Nov 2026) https://oneuptime.com/blog/post/2026-11-20-organize-artifact-repositories-format-team-trust-boundary/view ; GitHub topics can group repos by owning team (GitHub docs, via snippet).
- Orphan handling: Roadie added UI warnings for orphaned entities https://roadie.io/changelog/warnings-on-orphaned-catalog-entities (V)

## Negative: dead ends and contradicting evidence

- No HN, Reddit, or conference-talk thread surfaced; no Claude Code plugin marketplace sprawl case study; no internal VS Code marketplace account; no internal npm/Artifactory ownership thread beyond vendor posts (Inedo, Harness, JFrog are marketing).
- The tianpan forum thread may be synthetic or low-provenance; treat quotes as sentiment only.
- Evidence for (A) splitting is absent; evidence against is from a vendor selling a single catalog (Roadie).
- Evidence on (C) cuts both ways: hand-declared fields decay, but enforced and validated fields (GitHub) held. No report isolates "audience" or "visibility intent" fields specifically.
- No source reports on (B) saved views beyond Backstage's default-filter docs.
- Several fetches were summarised by a small model; quotes outside the Q1-Q5 URLs fetched directly are search-snippet level.

## Leads

- Backstage GitHub issues/discussions on owner-filter default and orphan UX (search GitHub directly; the github MCP failed to connect this session).
- Wikimedia Service Catalog FAQ (ownership surviving reorgs) https://www.mediawiki.org/wiki/Wikimedia_Production/Service_Catalog/FAQ
- Yelp code-ownership post https://engineeringblog.yelp.com/2021/01/whose-code-is-it-anyway.html [RE-VERIFY]
- Open edX Backstage OEP-0055 decision record (maintainer-facing catalog) https://open-edx-proposals.readthedocs.io/en/latest/processes/oep-0055/decisions/0001-use-backstage-to-support-maintainers.html
- SAP InnerSource Project Portal write-ups (portal curation).
- Amplitude Builder Skills Library "earn their place through real use" https://amplitude.com/blog/builder-skills
