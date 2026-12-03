# Research: Delivery shapes for a batch of tracked changes (15-20 issues, parallel automated agents)

<!--
Technology Landscape Research
Filename: .agents/research/research_hook_parity_loop_delivery_shapes.md
Owner: Researcher (hex research phase), lane: ecosystem / prior-art web scan
Handoff to: Architect (/hex-architect), /hex-plan
Findings only; no recommendation (requested).
-->

## Metadata

**Date:** 2026-12-02
**Domain:** ci-cd
**Triggered by:** Choosing a delivery shape and working method for a batch of about 15-20 tracked issues (a few defects, several features, some needing a design decision) done by several parallel automated coding agents, where the result must be reviewable and releasable.
**Expires:** 2027-06-02 (GitHub stacked PRs went GA 2026-10-06 and are still rolling out sub-features; agent-conflict literature is moving monthly)

## Direct Answer

Item 1, GitHub issue linking (sources: [linking a PR to an issue](https://docs.github.com/en/issues/tracking-your-work-with-issues/using-issues/linking-a-pull-request-to-an-issue), [merge methods](https://docs.github.com/en/repositories/configuring-branches-and-merges-in-your-repository/configuring-pull-request-merges/about-merge-methods-on-github), [protected branches](https://docs.github.com/en/repositories/configuring-branches-and-merges-in-your-repository/managing-protected-branches/about-protected-branches)):

- Keywords: close, closes, closed, fix, fixes, fixed, resolve, resolves, resolved. Colons and capitals allowed. Each issue needs its own keyword: `Resolves #10, resolves #123`. Cross-repo form: `KEYWORD OWNER/REPO#N`.
- Commit message: a keyword closes the issue when that commit lands on the default branch. The PR containing it is NOT shown as a linked PR.
- PR description: the keyword links the PR to the issue and closes it on merge, but only when the PR targets the default branch. For a PR targeting any other branch the keywords are ignored: no link, no close.
- Limit: one PR can link up to 10 issues, manually or by keyword. Keyword links cannot be removed from the sidebar; edit the description.
- Per merge method, the docs are silent on keyword behaviour. What the docs do state:
  - Merge commit: branch commits are kept and a `--no-ff` merge commit is added, so per-commit messages reach the default branch.
  - Squash: one commit; original commits and SHAs are not visible on the base branch. Default squash message: the single commit's message if the PR has one commit; with 2+ commits, the PR title plus a list of commits ([squash config](https://docs.github.com/en/repositories/configuring-branches-and-merges-in-your-repository/configuring-pull-request-merges/configuring-commit-squashing-for-pull-requests)). Whether keywords inside that list close issues is not documented. Needs a test on a scratch repo.
  - Rebase merge: each commit is replayed individually with NEW SHAs and updated committer info; empty commits are dropped. Messages are carried per commit. Closing then follows the "commit lands on default branch" rule, but the docs do not say so explicitly. Needs a test.
- "Require linear history": blocks merge commits being pushed to the protected branch. Only squash merge and rebase merge remain allowed; one of them must already be enabled. The docs do not describe the interaction with merge queue beyond "queue uses the configured merge method".
- Merge queue: groups each PR with the target branch and the PRs ahead on a temporary `gh-readonly-queue/{base}` branch, runs required checks, merges FIFO. Uses merge, squash, or rebase per admin setting. Ejects PRs that fail checks or conflict, then rebuilds the groups behind. Needs `merge_group` trigger in Actions ([merge queue](https://docs.github.com/en/repositories/configuring-branches-and-merges-in-your-repository/configuring-pull-request-merges/managing-a-merge-queue)).

## Technology Landscape

### Trending (gaining momentum)

| Tool/Pattern | Adoption Signal | Key Benefit | Relevance to Grimoire |
|-------------|----------------|-------------|-------------------|
| Native GitHub stacked PRs (`gh stack`) | Private preview 2026-04-13, public preview 2026-07-30, GA 2026-10-06 ([GA](https://blog.github.com/changelog/2026-10-06-stacked-pull-requests-generally-available/), [Register](https://www.theregister.com/2026/04/14/github_stacked_prs/)) | Dependent PRs reviewed separately; merge queue lands a stack as one group; all three merge methods; cascading rebase | Direct candidate for ordered dependent changes; auto-merge and queue sub-features were still "rolling out" at GA |
| Worktree-per-agent with a lead/integrator | Many practitioner guides, vendor docs ([Claude Code worktrees](https://code.claude.com/docs/en/common-workflows)) | Filesystem isolation per agent | The default pattern for parallel agents; conflicts move to integration time |
| Small agentic PRs | Bloomberg Pomona: 32 of 39 PRs merged (82.1%), median close just over 2 h ([arXiv 2606.06752](https://arxiv.org/abs/2606.06752)) | Small diffs get accepted | Small units fit the agent model; evidence is one team, three months |

### Established (proven, widely accepted)

| Tool/Pattern | Status | Notes |
|-------------|--------|-------|
| One logical change per commit, each leaving the tree working | Standard (kernel, Git) | [kernel](https://www.kernel.org/doc/html/latest/process/submitting-patches.html), [Git](https://git-scm.com/docs/SubmittingPatches) |
| Merge queue | Standard on GitHub | FIFO grouping, tests the combined result; [docs](https://docs.github.com/en/repositories/configuring-branches-and-merges-in-your-repository/configuring-pull-request-merges/managing-a-merge-queue) |
| Fix on trunk, then cherry-pick to release branch | Standard trunk-based practice | [trunkbaseddevelopment.com](https://trunkbaseddevelopment.com/branch-for-release/) |
| `git rebase --autosquash`, `--update-refs`, `git range-diff` | Core git | [rebase](https://git-scm.com/docs/git-rebase), [range-diff](https://git-scm.com/docs/git-range-diff) |
| Gerrit relation chains / Phabricator stacked diffs | Mature (Phabricator itself stopped development 2021; Phorge fork alive) | [Gerrit UI](https://gerrit-review.googlesource.com/Documentation/user-review-ui.html), [Register](https://www.theregister.com/2026/04/14/github_stacked_prs/) |
| SemVer + Keep a Changelog | Standard | [semver](https://semver.org/), [keepachangelog](https://keepachangelog.com/en/1.1.0/) |

### Emerging (early but promising)

| Tool/Pattern | Signal | Worth Watching Because |
|-------------|--------|----------------------|
| Jujutsu (jj) first-class conflicts and auto-rebase | Docs describe conflicts stored in commits, rebase never blocks, descendants auto-rebase ([conflicts](http://docs.jj-vcs.dev/latest/conflicts/), [GitHub](http://docs.jj-vcs.dev/latest/github/)); third-party `jjpr` has GitHub-stacks support | Cheapest way to keep a stack in order while agents amend lower commits |
| File-claim / CRDT shared workspace for agents | [AgentRoom 2608.23740](https://arxiv.org/pdf/2608.23740) reports 0% semantic conflicts for file claims; [CodeCRDT 2510.18893](https://www.arxiv.org/pdf/2510.18893) 5-10% semantic conflicts | Alternative to branch-and-merge; preprints, not vetted |
| CAID (central manager, dependency-aware plan, isolated workspaces, test-gated merge) | [arXiv 2603.21489](https://arxiv.org/abs/2603.21489): +25.6 points PaperBench, +14.7 Commit0 vs single agent | Names branch-and-merge with worktrees as the coordination mechanism; benchmark tasks, not release engineering |

### Declining (losing mindshare)

| Tool/Pattern | Signal | Avoid Because |
|-------------|--------|---------------|
| Phabricator (upstream) | Development stopped 2021 ([Register](https://www.theregister.com/2026/04/14/github_stacked_prs/)) | Fork Phorge only |
| Gitflow-style long-lived hotfix/develop branches | Trunk-based sources contrast and avoid it ([trunkbaseddevelopment.com](https://trunkbaseddevelopment.com/branch-for-release/)) | Double-merge overhead; not measured, positional source |

## Design Patterns Worth Considering (evidence per option and axis)

Axes: C = conflict cost on shared files, R = review cost, B = bisectability, V = revert cost, T = issue-to-commit tracking, X = release risk, A = fit for parallel agents.

**Option 1. One PR, linear history, one commit per issue**
- C: all conflicts resolved once, by the integrator, at rebase time. Agents on separate worktrees still collide on the same files at integration ([guide](https://dev.to/jcamarate/claude-code-worktrees-parallel-agents-without-the-conflicts-3fnl)).
- R: one PR holds 15-20 commits. Kernel guidance: post about 15 patches at a time, then wait for review ([kernel](https://www.kernel.org/doc/html/latest/process/submitting-patches.html)). Google: about 100 lines reasonable, 1000 too large ([eng-practices](https://google.github.io/eng-practices/review/developer/small-cls.html)). Controlled experiment (28 developers): decomposed changes gave fewer false-alarm findings and more context-seeking, but no measurable change in defects found ([arXiv 1805.10978](https://arxiv.org/abs/1805.10978), 2018, re-verify).
- B: best case. Each commit buildable and testable; `git bisect` can land on any commit, so a broken mid-series commit hurts ([kernel](https://www.kernel.org/doc/html/latest/process/submitting-patches.html), [bisect](https://git-scm.com/docs/git-bisect)).
- V: revert one commit. Under "rebase merge" commits stay separate; under squash the whole PR becomes one commit and per-issue revert is lost ([merge methods](https://docs.github.com/en/repositories/configuring-branches-and-merges-in-your-repository/configuring-pull-request-merges/about-merge-methods-on-github)).
- T: per-commit keywords close issues on landing; the PR is not listed as linked for commit-only keywords; the PR itself can link at most 10 issues ([docs](https://docs.github.com/en/issues/tracking-your-work-with-issues/using-issues/linking-a-pull-request-to-an-issue)). With 15-20 issues the 10-link cap applies to PR-description links only.
- X: defects and features ship together unless split; all-or-nothing landing.
- A: one integrator must serialize agent output into a clean series; tooling for rewriting a series exists (`--autosquash`, `git absorb`, `range-diff`) ([git-absorb](https://github.com/tummychow/git-absorb)).

**Option 2. Stack of dependent PRs**
- C: strict order; a real conflict stops the cascading rebase. Squash merging the bottom PR creates artificial conflicts above it unless `rebase --onto` is used; GitHub's tooling automates that ([troubleshooting](https://docs.github.com/en/pull-requests/how-tos/merge-and-close-pull-requests/troubleshooting-stacked-pull-requests)).
- R: each PR small and reviewed alone; middle PR cannot merge in isolation; force-pushes on rebases ([gh-stack FAQ](https://github.github.com/gh-stack/faq/)). GitHub staff: review, not writing, is the bottleneck ([Register](https://www.theregister.com/2026/04/14/github_stacked_prs/)).
- B: depends on merge method (n squashed commits, n merge commits, or all commits rebased) ([stacked PR reference](https://docs.github.com/en/pull-requests/reference/stacked-pull-requests)).
- V: per-PR revert if squash; stack lands atomically via merge queue, and ejecting a PR ejects everything above it.
- T: PR-description keywords work only for PRs targeting the default branch; PRs higher in a stack target a parent branch until retargeted. GitHub's reference page does not cover keywords. Unverified.
- X: dependency chain delays independent urgent fixes unless fixes sit at the bottom.
- A: GitHub says the CLI is designed for AI agents ([Register](https://www.theregister.com/2026/04/14/github_stacked_prs/)); no agent-specific data found. Merge-queue and auto-merge for stacks were still rolling out at GA.

**Option 3. Independent PRs, optionally via merge queue**
- C: highest at merge time. Replay study of agent PRs: 27.67% of 107K agent PRs conflicted ([AgenticFlict](https://arxiv.org/abs/2604.03551)); among co-active pairs 19.8% intra-agent and 41.7% cross-agent textual conflicts; about 42% of conflicts structural; 84.4% of conflicted files were source, not manifests ([arXiv 2607.04697](https://arxiv.org/abs/2607.04697)). Queue tests the combined result and ejects conflicting PRs.
- R: smallest units; N PRs means N review contexts. Small-change merge speed evidence is mixed: neither time-to-merge nor time-to-accept fell with size in one multi-language study ([arXiv 2203.05045](https://arxiv.org/pdf/2203.05045), 2022, re-verify).
- B/V: best isolation; each PR is its own revert unit under squash or rebase.
- T: one PR per issue fits the 10-link cap and the default-branch rule exactly.
- X: urgent fixes ship first by landing first. Merge queue "only merge non-failing" off can hide individual failures in a group ([docs](https://docs.github.com/en/repositories/configuring-branches-and-merges-in-your-repository/configuring-pull-request-merges/managing-a-merge-queue)).
- A: matches worktree-per-agent; ordering and hidden task dependencies are the reported pain ([guide](https://dev.to/sahil_kat/how-to-keep-parallel-coding-agents-from-stepping-on-each-other-e5g)).

**Option 4. Integration branch fed by per-task branches or worktrees, recomposed before review**
- C: conflicts resolved at each feed-in and again at recomposition. Lead agent merges each worker branch from the main worktree "when clean" ([guide](https://dev.to/sahil_kat/how-to-keep-parallel-coding-agents-from-stepping-on-each-other-e5g)). Practitioner advice: merge main into each branch shortly before merging; keep agents off lockfiles and shared config unless that is their task ([guide](https://www.mindstudio.ai/blog/git-worktrees-parallel-ai-coding-agents)). Shared types and cross-cutting code assigned to the lead.
- R: reviewer sees the recomposed result; Gerrit warns that squashing a stack into one commit hides parent content in the patch-set diff ([Gerrit](https://gerrit-review.googlesource.com/Documentation/user-review-ui.html)). `git range-diff` compares old and new versions of a recomposed series ([range-diff](https://git-scm.com/docs/git-range-diff)).
- B: intermediate merge commits on the integration branch make plain bisect land inside side branches; `--first-parent` attributes a bug to the merge ([bisect](https://git-scm.com/docs/git-bisect)). Recomposing to a linear series restores per-commit bisect.
- V: reverting a merge commit leaves its commits "already merged"; re-merge needs a revert of the revert ([howto](https://git-scm.com/docs/howto/revert-a-faulty-merge.html)). Linear recomposition avoids this.
- T: same as Option 1 after recomposition.
- X: one integration gate; a late conflict can invalidate earlier verification.
- A: reported ceiling of about 3-4 parallel tasks before coordination overhead dominates (anecdotal, [guide](https://dev.to/jcamarate/claude-code-worktrees-parallel-agents-without-the-conflicts-3fnl)). Worktrees do not isolate ports, databases, `.env`, or the shared object store and reflogs; one worktree per branch is enforced by git. The git `--update-refs` rebase skips branches checked out in a worktree ([rebase](https://git-scm.com/docs/git-rebase)).

**Option 5. Release urgent defect fixes separately**
- Fix on trunk first, then cherry-pick to the release branch; never fix on the release branch first with a plan to backport ([trunkbaseddevelopment.com](https://trunkbaseddevelopment.com/branch-for-release/)). Release branch needs its own CI; QA may retest.
- SemVer: a patch release is only backward-compatible bug fixes; a minor release may include patch-level changes; 0.y.z means "anything MAY change" ([semver](https://semver.org/)).
- A hotfix can grow into a normal release if unrelated changes are added; keep it narrow (search summary of [woocommerce](https://developer.woocommerce.com/docs/contribution/releases/backporting/), [trivy](https://trivy.dev/dev/community/maintainer/backporting) practice).
- Go-style backport approval: default answer "no", exceptions for security and serious bugs without workaround ([trunkbaseddevelopment.com](https://trunkbaseddevelopment.com/branch-for-release/)).
- Cost: the defect fix must be independent of the feature commits, so it needs its own branch or an order that puts it first. Fits Options 1-4 as a prefix of the series or a separate PR.
- Yanked releases stay in the changelog with a `[YANKED]` tag ([keepachangelog](https://keepachangelog.com/en/1.1.0/)).

## Key Findings

1. Closing keywords: commit-message keywords close on landing on the default branch; PR-description keywords only for PRs targeting the default branch; 10 issues per PR; the docs do not define behaviour per merge method. ([docs](https://docs.github.com/en/issues/tracking-your-work-with-issues/using-issues/linking-a-pull-request-to-an-issue))
2. "Require linear history" allows only squash or rebase merges. ([docs](https://docs.github.com/en/repositories/configuring-branches-and-merges-in-your-repository/managing-protected-branches/about-protected-branches))
3. Rebase merge rewrites every commit SHA; squash discards original SHAs. ([docs](https://docs.github.com/en/repositories/configuring-branches-and-merges-in-your-repository/configuring-pull-request-merges/about-merge-methods-on-github))
4. Kernel: one logical change per patch, each patch must leave the tree building; suggested 15 patches at a time. Git project: no numeric limit, "small and easily digestible", at most one new version of a series per day.
5. Series tooling: `--autosquash` folds `fixup!` commits; `--update-refs` moves stacked branches in one rebase; `git absorb` auto-targets staged hunks (default last 10 commits, no index locking); `range-diff` compares series versions, output not script-stable.
6. jj: conflicts stored in commits; rebase succeeds with conflicts; descendants auto-rebase; one bookmark per change for GitHub.
7. GitHub native stacks GA 2026-10-06: merge, squash, rebase all supported; merge queue treats a stack as one group, ejection cascades upward; unsigned server-side rebases; middle PR cannot merge alone.
8. Agent PR conflict data: 27.67% of 107K agent PRs conflict (AgenticFlict); cross-agent pairs 41.7% vs intra-agent 19.8% (2607.04697). Textual only.
9. Practitioner failure modes with worktrees: conflicts deferred to merge, lockfile and manifest collisions, runtime collisions (ports, DB), hidden task dependencies, divergent agent assumptions, stalled approval prompts, rate limits, stale worktree refs.
10. Partitioning rules in use: lead agent owns shared types and cross-cutting files; workers own bounded tasks; ownership set by prompt, not enforced; reader reports subagents may not inherit ownership constraints unless injected.
11. PR size evidence is mixed. Cisco/SmartBear: review under 200-400 LOC at a time; the figure is vendor-sourced, no independent replication found. Google: about 100 LOC reasonable, 1000 too large (guideline, not data). One 2022 multi-language study found size did not predict time-to-merge. 2018 controlled experiment: decomposition did not change defects found. One 2026 study found a weak, non-monotonic link between PR size and bug rate (Spearman 0.017, [arXiv 2609.22610](https://arxiv.org/pdf/2609.22610), only seen via search snippet).
12. Release checklists: a CLI maintainer's order is gather changes, update help/README/man page, manual feature test and benchmarks, `cargo test`, version bump and lockfile, dry-run publish, CI green before tag, tag, publish, GitHub release, notify packagers ([sharkdp](https://dev.to/sharkdp/my-release-checklist-for-rust-programs-1m33)). Deprecations: warn on stderr, name command, alternative, timeline ([HubSpot CLI](https://developers.hubspot.com/docs/developer-tooling/local-development/hubspot-cli/version-support)). Experimental maturity stages: Kubernetes alpha is off by default and may change or be removed without notice ([feature gates](https://kubernetes.io/docs/reference/command-line-tools-reference/feature-gates/)). Keep a Changelog: Added/Changed/Deprecated/Removed/Fixed/Security, an Unreleased section.

## Recommendation

Not provided: findings only, as requested.

## Sources

| Source | Type | Date | Relevance |
|--------|------|------|-----------|
| https://docs.github.com/en/issues/tracking-your-work-with-issues/using-issues/linking-a-pull-request-to-an-issue | Docs | current | Keyword rules, 10-issue cap |
| https://docs.github.com/en/repositories/configuring-branches-and-merges-in-your-repository/configuring-pull-request-merges/about-merge-methods-on-github | Docs | current | Merge methods |
| https://docs.github.com/en/repositories/configuring-branches-and-merges-in-your-repository/configuring-pull-request-merges/configuring-commit-squashing-for-pull-requests | Docs | current | Squash default message |
| https://docs.github.com/en/repositories/configuring-branches-and-merges-in-your-repository/managing-protected-branches/about-protected-branches | Docs | current | Linear history |
| https://docs.github.com/en/repositories/configuring-branches-and-merges-in-your-repository/configuring-pull-request-merges/managing-a-merge-queue | Docs | current | Merge queue |
| https://blog.github.com/changelog/2026-10-06-stacked-pull-requests-generally-available/ | Changelog | 2026-10-06 | Stacks GA |
| https://docs.github.com/en/pull-requests/reference/stacked-pull-requests | Docs | 2026 | Stack merge methods and queue |
| https://docs.github.com/en/pull-requests/how-tos/merge-and-close-pull-requests/troubleshooting-stacked-pull-requests | Docs | 2026 | Squash-in-stack conflicts (seen via search summary) |
| https://github.github.com/gh-stack/faq/ | Docs | 2026 | gh stack FAQ (search summary only) |
| https://www.theregister.com/2026/04/14/github_stacked_prs/ | News | 2026-04-14 | Stacks motivation, Phabricator history |
| https://www.kernel.org/doc/html/latest/process/submitting-patches.html | Docs | current | Series rules, 15 patches |
| https://git-scm.com/docs/SubmittingPatches | Docs | current | Git project guidelines |
| https://git-scm.com/docs/git-rebase | Docs | current | autosquash, update-refs |
| https://git-scm.com/docs/git-range-diff | Docs | current | Series comparison |
| https://git-scm.com/docs/git-bisect | Docs | current | first-parent, skip |
| https://git-scm.com/docs/howto/revert-a-faulty-merge.html | Docs | old, stable | Revert of merge |
| https://github.com/tummychow/git-absorb | Repo | current | absorb |
| https://gerrit-review.googlesource.com/Documentation/user-review-ui.html | Docs | current | Relation chains |
| http://docs.jj-vcs.dev/latest/conflicts/ and http://docs.jj-vcs.dev/latest/github/ | Docs | current | jj conflicts, GitHub flow |
| https://sapling-scm.com/docs/overview/stacks | Docs | current | Sapling stack editing (no review guidance on page) |
| https://google.github.io/eng-practices/review/developer/small-cls.html | Docs | undated, re-verify | Small CLs |
| https://arxiv.org/abs/1805.10978 | Paper | 2018, re-verify | Decomposition experiment |
| https://arxiv.org/pdf/2203.05045 | Paper | 2022, re-verify | Size vs merge time |
| https://arxiv.org/abs/2606.06752 | Paper | 2026 | Bloomberg small agentic PRs |
| https://arxiv.org/pdf/2609.22610 | Paper | 2026 | PR size vs bug rate (snippet only) |
| https://arxiv.org/abs/2604.03551 | Paper | 2026 | AgenticFlict |
| https://arxiv.org/abs/2607.04697 | Paper | 2026 | Agent PR conflict rates |
| https://arxiv.org/abs/2603.21489 | Paper | 2026 | CAID branch-and-merge |
| https://arxiv.org/pdf/2608.23740 and https://www.arxiv.org/pdf/2510.18893 | Papers | 2026 / 2025 | File claims, CRDT (snippets only; 2510 near 18 months, re-verify) |
| https://dev.to/sahil_kat/how-to-keep-parallel-coding-agents-from-stepping-on-each-other-e5g | Blog | 2025-26 | Lead/worker split, failure modes |
| https://dev.to/jcamarate/claude-code-worktrees-parallel-agents-without-the-conflicts-3fnl and https://www.mindstudio.ai/blog/git-worktrees-parallel-ai-coding-agents | Blogs | 2025-26 | Practitioner failure modes (search summary) |
| https://code.claude.com/docs/en/common-workflows | Vendor docs | current | Worktree-per-session |
| https://trunkbaseddevelopment.com/branch-for-release/ | Site | undated, re-verify | Fix on trunk, cherry-pick |
| https://semver.org/ | Spec | current | Patch vs minor |
| https://keepachangelog.com/en/1.1.0/ | Spec | 2023, re-verify | Changelog format |
| https://dev.to/sharkdp/my-release-checklist-for-rust-programs-1m33 | Blog | undated, re-verify | CLI release checklist |
| https://developers.hubspot.com/docs/developer-tooling/local-development/hubspot-cli/version-support | Docs | current | Deprecation policy |
| https://kubernetes.io/docs/reference/command-line-tools-reference/feature-gates/ | Docs | current | Alpha/beta/GA stages |
| Cisco/SmartBear study via https://www.atlassian.com/blog/git/code-review-best-practices | Vendor blog | about 2006-2013, re-verify | 200-400 LOC guideline, secondary |
