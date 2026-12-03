# SPDX-License-Identifier: Apache-2.0
# Copyright 2026 The Grimoire Authors
"""`grim search` acceptance tests — catalog query over the real registry.

The catalog build is *bounded* (a registry-wide manifest walk is an
explicit cut-line) and `grim search` builds the same unscoped browse
window the TUI loads, filtering the query in memory. On the shared test
registry that window can miss this suite's UUID repos, so tests scope the
build deterministically via a namespaced ``--registry``
(``host/<unique_repo>``). State is data:
`search` always exits 0 (no results ⇒ empty array). The interactive TUI
render loop is not acceptance-tested (its decision logic is covered by
headless Rust unit tests); only the non-TTY guard of `grim tui` is
smoke-checked here.
"""

from __future__ import annotations

import json
from pathlib import Path

from src.helpers import make_artifact, make_bundle, write_config
from src.registry import REGISTRY_HOST


def test_search_finds_matching_entries_with_kind_and_status(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    make_artifact(
        f"{unique_repo}/code-review",
        "skill",
        {"code-review/SKILL.md": "---\nname: code-review\n---\n# CR\n"},
        tag="latest",
        annotations={
            "com.grimoire.keywords": "review,quality",
            "org.opencontainers.image.description": "Review code quality",
        },
    )
    make_artifact(
        f"{unique_repo}/rust-style",
        "rule",
        {"rust-style.md": "---\npaths: ['**/*.rs']\n---\n# rust\n"},
        tag="latest",
        annotations={
            "com.grimoire.keywords": "rust,lint",
            "org.opencontainers.image.description": "Rust style rules",
        },
    )
    runner = grim_at(project_dir)

    # The namespaced registry scopes the bounded build to just this
    # test's repos (deterministic on the shared registry).
    rows = runner.json(
        "search",
        unique_repo,
        "--registry",
        f"{REGISTRY_HOST}/{unique_repo}",
        "--refresh",
    )["items"]
    by_repo = {r["repo"]: r for r in rows}
    sk = next(v for k, v in by_repo.items() if k.endswith(f"{unique_repo}/code-review"))
    ru = next(v for k, v in by_repo.items() if k.endswith(f"{unique_repo}/rust-style"))
    assert sk["kind"] == "skill"
    assert sk["status"] == "not-installed"
    assert sk["description"] == "Review code quality"
    assert ru["kind"] == "rule"


def test_search_exposes_summary_and_full_description(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """`com.grimoire.summary` surfaces in JSON alongside the full,
    untruncated `description`."""
    long_desc = (
        "A deliberately long description that would wrap a narrow "
        "terminal but must round-trip in full through the JSON output."
    )
    make_artifact(
        f"{unique_repo}/with-summary",
        "skill",
        {"with-summary/SKILL.md": "---\nname: with-summary\n---\n# WS\n"},
        tag="latest",
        annotations={
            "com.grimoire.summary": "short blurb",
            "org.opencontainers.image.description": long_desc,
        },
    )
    make_artifact(
        f"{unique_repo}/no-summary",
        "skill",
        {"no-summary/SKILL.md": "---\nname: no-summary\n---\n# NS\n"},
        tag="latest",
        annotations={
            "org.opencontainers.image.description": "only a description",
        },
    )
    runner = grim_at(project_dir)

    rows = runner.json(
        "search",
        unique_repo,
        "--registry",
        f"{REGISTRY_HOST}/{unique_repo}",
        "--refresh",
    )["items"]
    by_repo = {r["repo"]: r for r in rows}
    with_summary = next(
        v for k, v in by_repo.items() if k.endswith(f"{unique_repo}/with-summary")
    )
    no_summary = next(
        v for k, v in by_repo.items() if k.endswith(f"{unique_repo}/no-summary")
    )
    # Summary is exposed; the long description is preserved verbatim.
    assert with_summary["summary"] == "short blurb"
    assert with_summary["description"] == long_desc
    # Absent summary serializes as null, description still present.
    assert no_summary["summary"] is None
    assert no_summary["description"] == "only a description"


def test_search_exposes_repository_url_with_https_guard(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """An HTTPS `org.opencontainers.image.source` annotation surfaces as the
    JSON `repository` field; a legacy release-ref value (pre-repository
    artifacts) is dropped by the guard and serializes as null."""
    make_artifact(
        f"{unique_repo}/with-repo",
        "skill",
        {"with-repo/SKILL.md": "---\nname: with-repo\n---\n# WR\n"},
        tag="latest",
        annotations={
            "org.opencontainers.image.source": "https://github.com/acme/with-repo",
        },
    )
    make_artifact(
        f"{unique_repo}/legacy-ref",
        "skill",
        {"legacy-ref/SKILL.md": "---\nname: legacy-ref\n---\n# LR\n"},
        tag="latest",
        annotations={
            "org.opencontainers.image.source": f"{registry}/{unique_repo}/legacy-ref",
        },
    )
    runner = grim_at(project_dir)

    rows = runner.json(
        "search",
        unique_repo,
        "--registry",
        f"{REGISTRY_HOST}/{unique_repo}",
        "--refresh",
    )["items"]
    by_repo = {r["repo"]: r for r in rows}
    with_repo = next(
        v for k, v in by_repo.items() if k.endswith(f"{unique_repo}/with-repo")
    )
    legacy = next(
        v for k, v in by_repo.items() if k.endswith(f"{unique_repo}/legacy-ref")
    )
    assert with_repo["repository"] == "https://github.com/acme/with-repo"
    assert legacy["repository"] is None, "non-URL source ref must be dropped"


def test_search_surfaces_replaced_by(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """`com.grimoire.replaced-by` surfaces as the JSON `replaced_by` field
    (always present — null when the artifact names no successor)."""
    make_artifact(
        f"{unique_repo}/superseded",
        "skill",
        {"superseded/SKILL.md": "---\nname: superseded\n---\n# S\n"},
        tag="latest",
        annotations={"com.grimoire.replaced-by": "ghcr.io/acme/skills/successor"},
    )
    make_artifact(
        f"{unique_repo}/current",
        "skill",
        {"current/SKILL.md": "---\nname: current\n---\n# C\n"},
        tag="latest",
    )
    runner = grim_at(project_dir)

    rows = runner.json(
        "search",
        unique_repo,
        "--registry",
        f"{REGISTRY_HOST}/{unique_repo}",
        "--refresh",
    )["items"]
    by_repo = {r["repo"]: r for r in rows}
    superseded = next(
        v for k, v in by_repo.items() if k.endswith(f"{unique_repo}/superseded")
    )
    current = next(
        v for k, v in by_repo.items() if k.endswith(f"{unique_repo}/current")
    )
    assert superseded["replaced_by"] == "ghcr.io/acme/skills/successor"
    assert current["replaced_by"] is None, "always-present null when no replacement"


def test_search_flag_registry_reports_unaliased_source(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """A `--registry` browse carries no configured alias, so every item's
    `source` is `{alias: null, locator: <the flag value>}` — populated from the
    forced entry, never guessed from the row's own reference."""
    make_artifact(
        f"{unique_repo}/flagged",
        "skill",
        {"flagged/SKILL.md": "---\nname: flagged\n---\n# f\n"},
        tag="latest",
    )
    runner = grim_at(project_dir)
    locator = f"{REGISTRY_HOST}/{unique_repo}"

    rows = runner.json("search", unique_repo, "--registry", locator, "--refresh")[
        "items"
    ]
    assert rows, "the published artifact must be browsed"
    for row in rows:
        assert row["source"] == {"alias": None, "locator": locator}


def test_search_query_miss_is_empty_array_exit_0(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    make_artifact(
        f"{unique_repo}/thing",
        "skill",
        {"thing/SKILL.md": "---\nname: thing\n---\n# t\n"},
        tag="latest",
    )
    runner = grim_at(project_dir)

    result = runner.run(
        "--format",
        "json",
        "search",
        "zzz-no-such-repo-zzz-",
        "--registry",
        REGISTRY_HOST,
        "--refresh",
        check=False,
    )
    assert result.returncode == 0
    arr = json.loads(result.stdout)["items"]
    assert isinstance(arr, list)
    assert arr == []


def test_search_refresh_repopulates(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    runner = grim_at(project_dir)
    # Cold catalog before the artifact exists (namespace-scoped).
    rows = runner.json(
        "search",
        unique_repo,
        "--registry",
        f"{REGISTRY_HOST}/{unique_repo}",
        "--refresh",
    )["items"]
    assert rows == []

    make_artifact(
        f"{unique_repo}/late",
        "skill",
        {"late/SKILL.md": "---\nname: late\n---\n# l\n"},
        tag="latest",
    )
    rows = runner.json(
        "search",
        unique_repo,
        "--registry",
        f"{REGISTRY_HOST}/{unique_repo}",
        "--refresh",
    )["items"]
    assert [r for r in rows if r["repo"].endswith(f"{unique_repo}/late")], (
        f"--refresh must repopulate the catalog, got {rows}"
    )


def test_search_status_flips_to_installed_after_install(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    art = make_artifact(
        f"{unique_repo}/installable",
        "skill",
        {"installable/SKILL.md": "---\nname: installable\n---\n# i\n"},
        tag="latest",
    )
    write_config(project_dir, skills={"installable": art.fq})
    runner = grim_at(project_dir)

    runner.run("lock", check=False)
    runner.run("install", check=False)

    rows = runner.json(
        "search",
        unique_repo,
        "--registry",
        f"{REGISTRY_HOST}/{unique_repo}",
        "--refresh",
    )["items"]
    match = [r for r in rows if r["repo"].endswith(f"{unique_repo}/installable")]
    assert match, f"expected the installed repo in results, got {rows}"
    assert match[0]["status"] == "installed", match[0]


def test_search_status_of_an_installed_bundle_is_installed(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    member = make_artifact(
        f"{unique_repo}/member",
        "skill",
        {"member/SKILL.md": "---\nname: member\n---\n# m\n"},
        tag="1",
    )
    suite = make_bundle(
        f"{unique_repo}/suite", [("skill", "member", member.fq)], tag="1"
    )
    write_config(project_dir, bundles={"suite": suite.fq})
    runner = grim_at(project_dir)
    runner.run("lock", check=False)
    runner.run("install", check=False)

    rows = runner.json(
        "search",
        unique_repo,
        "--registry",
        f"{REGISTRY_HOST}/{unique_repo}",
        "--refresh",
    )["items"]

    match = [r for r in rows if r["repo"].endswith(f"{unique_repo}/suite")]
    assert match, f"expected the bundle in results, got {rows}"
    assert match[0]["status"] == "installed", match[0]


def test_search_status_reports_pending_for_a_client_added_after_install(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """S-008: `derive_badge`'s `Pending` arm, reached only through
    `target.is_some_and(...)` with a non-empty `pending_outputs` — copying
    `test_search_status_flips_to_installed_after_install` verbatim never
    leaves `installed`. Trigger is `test_status.py`'s
    `test_status_reports_pending_outputs_for_a_client_added_after_install`
    mechanic: autodetect with one client present at install, then a second
    client directory appears with no re-install. The artifact is
    byte-intact at its locked pin, so `outdated`/`modified` do not apply —
    only `pending` describes an install that would still write something.
    """
    art = make_artifact(
        f"{unique_repo}/installable",
        "skill",
        {"installable/SKILL.md": "---\nname: installable\n---\n# i\n"},
        tag="latest",
    )
    write_config(project_dir, skills={"installable": art.fq})
    runner = grim_at(project_dir)

    # Autodetect (no options.clients): only claude is present at install.
    (project_dir / ".claude").mkdir(exist_ok=True)
    runner.run("lock", check=False)
    runner.run("install", check=False)

    rows = runner.json(
        "search",
        unique_repo,
        "--registry",
        f"{REGISTRY_HOST}/{unique_repo}",
        "--refresh",
    )["items"]
    match = [r for r in rows if r["repo"].endswith(f"{unique_repo}/installable")]
    assert match, f"expected the installed repo in results, got {rows}"
    assert match[0]["status"] == "installed", match[0]

    # A second client appears after install. Nothing about the artifact
    # changed — no re-lock, no re-install.
    (project_dir / ".cursor").mkdir(exist_ok=True)

    rows = runner.json(
        "search",
        unique_repo,
        "--registry",
        f"{REGISTRY_HOST}/{unique_repo}",
        "--refresh",
    )["items"]
    match = [r for r in rows if r["repo"].endswith(f"{unique_repo}/installable")]
    assert match, f"expected the installed repo in results, got {rows}"
    assert match[0]["status"] == "pending", match[0]


def test_search_offline_serves_cached_exit_0(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    make_artifact(
        f"{unique_repo}/cached",
        "skill",
        {"cached/SKILL.md": "---\nname: cached\n---\n# c\n"},
        tag="latest",
    )
    runner = grim_at(project_dir)
    # Warm the catalog cache online (namespace-scoped).
    warm = runner.json(
        "search",
        unique_repo,
        "--registry",
        f"{REGISTRY_HOST}/{unique_repo}",
        "--refresh",
    )["items"]
    assert [r for r in warm if r["repo"].endswith(f"{unique_repo}/cached")]

    result = runner.run(
        "--format",
        "json",
        "--offline",
        "search",
        unique_repo,
        "--registry",
        f"{REGISTRY_HOST}/{unique_repo}",
        check=False,
    )
    assert result.returncode == 0, (
        f"offline search must exit 0, got {result.returncode}; {result.stderr}"
    )
    arr = json.loads(result.stdout)["items"]
    assert [r for r in arr if r["repo"].endswith(f"{unique_repo}/cached")], (
        f"offline must serve the warm cache, got {arr}"
    )


def test_search_multi_term_is_and(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """A whitespace-split query ANDs its terms: every term must match an
    entry (across repo / summary / description / keywords) for it to surface.

    The catalog build is the capped browse window, so on the shared test
    registry the build is scoped via the namespaced registry. We warm that
    scoped catalog with ``--refresh``, then run the two-term query
    ``--offline`` so the in-memory AND narrows the warm cache.
    """
    # Two repos under the same unique segment; only one carries `lint`.
    make_artifact(
        f"{unique_repo}/rust-lint",
        "rule",
        {"rust-lint.md": "---\npaths: ['**/*.rs']\n---\n# rust\n"},
        tag="latest",
        annotations={
            "com.grimoire.keywords": "rust,lint",
            "org.opencontainers.image.description": "Rust lint rules",
        },
    )
    make_artifact(
        f"{unique_repo}/rust-fmt",
        "rule",
        {"rust-fmt.md": "---\npaths: ['**/*.rs']\n---\n# fmt\n"},
        tag="latest",
        annotations={
            "com.grimoire.keywords": "rust,format",
            "org.opencontainers.image.description": "Rust format rules",
        },
    )
    runner = grim_at(project_dir)

    # Warm a catalog scoped to this test's repos (namespaced registry).
    warm = runner.json(
        "search",
        unique_repo,
        "--registry",
        f"{REGISTRY_HOST}/{unique_repo}",
        "--refresh",
    )["items"]
    warm_repos = {r["repo"].split("/")[-1] for r in warm}
    assert {"rust-lint", "rust-fmt"} <= warm_repos, (
        f"warm catalog must hold both repos, got {warm_repos}"
    )

    # `<unique_repo> lint` over the warm cache: `lint` ANDs in memory and
    # matches only rust-lint (rust-fmt's keywords/description lack `lint`).
    rows = runner.json(
        "--offline",
        "search",
        f"{unique_repo} lint",
        "--registry",
        f"{REGISTRY_HOST}/{unique_repo}",
    )["items"]
    repos = [r["repo"] for r in rows]
    assert any(r.endswith(f"{unique_repo}/rust-lint") for r in repos), (
        f"the entry matching both terms must surface, got {repos}"
    )
    assert not any(r.endswith(f"{unique_repo}/rust-fmt") for r in repos), (
        f"the entry missing the second term must be filtered out, got {repos}"
    )


def test_search_is_fuzzy_and_ranks_a_name_hit_first(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """Terms match as subsequences, and results come back ranked.

    ``kubctl`` never appears literally anywhere, so this query returns
    nothing under substring matching. Two entries match it fuzzily — one
    through its repository *name*, one only through a *keyword* — and the
    name hit must sort first. (A description never matches fuzzily: prose
    matches by word prefix, so the decoy's hit has to be its keyword.)

    Same warm-then-``--offline`` shape as the AND test above: the build is
    the capped browse window, so the scoped catalog is warmed with
    ``--refresh`` and the fuzzy query then narrows the warm cache.
    """
    make_artifact(
        f"{unique_repo}/kube-control",
        "skill",
        {"kube-control/SKILL.md": "---\nname: kube-control\n---\n# k\n"},
        tag="latest",
        annotations={"org.opencontainers.image.description": "unrelated blurb"},
    )
    # Sorts FIRST alphabetically, so a pass here cannot be luck: only
    # relevance ranking can put `kube-control` ahead of it.
    make_artifact(
        f"{unique_repo}/aaa-decoy",
        "skill",
        {"aaa-decoy/SKILL.md": "---\nname: aaa-decoy\n---\n# d\n"},
        tag="latest",
        annotations={
            "org.opencontainers.image.description": "unrelated blurb",
            "com.grimoire.keywords": "kube-control",
        },
    )
    runner = grim_at(project_dir)

    warm = runner.json(
        "search",
        unique_repo,
        "--registry",
        f"{REGISTRY_HOST}/{unique_repo}",
        "--refresh",
    )["items"]
    warm_repos = {r["repo"].split("/")[-1] for r in warm}
    assert {"kube-control", "aaa-decoy"} <= warm_repos, (
        f"warm catalog must hold both repos, got {warm_repos}"
    )

    rows = runner.json(
        "--offline", "search", "kubctl", "--registry", f"{REGISTRY_HOST}/{unique_repo}"
    )["items"]
    repos = [r["repo"] for r in rows]
    assert any(r.endswith(f"{unique_repo}/kube-control") for r in repos), (
        f"`kubctl` must fuzzy-match `kube-control`, got {repos}"
    )
    assert any(r.endswith(f"{unique_repo}/aaa-decoy") for r in repos), (
        f"the keyword hit must survive the cutoff, or the ranking is vacuous; got {repos}"
    )
    assert repos[0].endswith(f"{unique_repo}/kube-control"), (
        f"the name hit must rank above the keyword-only hit, got {repos}"
    )


def test_search_fuzzy_does_not_forgive_a_mistyped_letter(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """Subsequence matching tolerates a *missing* letter, not a wrong one.

    Pins the documented boundary of the fuzzy contract: a transposition
    (`kuberentes` for `kubernetes`) is still a miss, so the widening has a
    stated edge rather than matching everything.
    """
    make_artifact(
        f"{unique_repo}/kubernetes",
        "skill",
        {"kubernetes/SKILL.md": "---\nname: kubernetes\n---\n# k\n"},
        tag="latest",
    )
    runner = grim_at(project_dir)

    runner.json(
        "search",
        unique_repo,
        "--registry",
        f"{REGISTRY_HOST}/{unique_repo}",
        "--refresh",
    )
    rows = runner.json(
        "--offline",
        "search",
        "kuberentes",
        "--registry",
        f"{REGISTRY_HOST}/{unique_repo}",
    )["items"]
    assert rows == [], f"a transposed query must not match, got {rows}"


def test_search_kind_keyword_filters(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """A bare kind keyword (`skill`/`rule`) filters by kind, not as a text
    term, ANDed with the rest of the query.

    The catalog build is the capped browse window, so on the shared test
    registry the build is scoped via the namespaced registry. We warm that
    scoped catalog with ``--refresh`` first, then run the kind-filter query
    ``--offline`` so the in-memory matcher narrows the warm cache
    deterministically — exactly the offline-serves-cache path the matcher
    is designed to support.
    """
    make_artifact(
        f"{unique_repo}/a-skill",
        "skill",
        {"a-skill/SKILL.md": "---\nname: a-skill\n---\n# s\n"},
        tag="latest",
    )
    make_artifact(
        f"{unique_repo}/a-rule",
        "rule",
        {"a-rule.md": "---\npaths: ['**/*.rs']\n---\n# r\n"},
        tag="latest",
    )
    runner = grim_at(project_dir)

    # Warm a catalog scoped to this test's repos (namespaced registry).
    warm = runner.json(
        "search",
        unique_repo,
        "--registry",
        f"{REGISTRY_HOST}/{unique_repo}",
        "--refresh",
    )["items"]
    warm_repos = {r["repo"].split("/")[-1] for r in warm}
    assert {"a-skill", "a-rule"} <= warm_repos, (
        f"warm catalog must hold both kinds, got {warm_repos}"
    )

    # `<unique_repo> rule` over the warm cache ⇒ only the rule survives.
    rule_rows = runner.json(
        "--offline",
        "search",
        f"{unique_repo} rule",
        "--registry",
        f"{REGISTRY_HOST}/{unique_repo}",
    )["items"]
    rule_repos = [r["repo"] for r in rule_rows]
    assert all(r["kind"] == "rule" for r in rule_rows), rule_rows
    assert any(r.endswith(f"{unique_repo}/a-rule") for r in rule_repos), rule_repos
    assert not any(r.endswith(f"{unique_repo}/a-skill") for r in rule_repos), (
        f"the `rule` kind keyword must filter out the skill, got {rule_repos}"
    )

    # `<unique_repo> skill` over the warm cache ⇒ only the skill survives.
    skill_rows = runner.json(
        "--offline",
        "search",
        f"{unique_repo} skill",
        "--registry",
        f"{REGISTRY_HOST}/{unique_repo}",
    )["items"]
    skill_repos = [r["repo"] for r in skill_rows]
    assert all(r["kind"] == "skill" for r in skill_rows), skill_rows
    assert any(r.endswith(f"{unique_repo}/a-skill") for r in skill_repos), skill_repos
    assert not any(r.endswith(f"{unique_repo}/a-rule") for r in skill_repos), (
        f"the `skill` kind keyword must filter out the rule, got {skill_repos}"
    )


def test_search_kind_agent_keyword_filters_to_agents_only(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """The ``agent`` kind keyword filters search results to agent artifacts only.

    Follows the same warm-cache / offline pattern as the skill/rule kind-filter
    test above — warm the catalog scoped to ``unique_repo``, then run the
    kind-filter query ``--offline``.
    """
    # Publish one agent and one rule under the same unique_repo segment.
    make_artifact(
        f"{unique_repo}/my-agent",
        "agent",
        {
            "my-agent.md": "---\nname: my-agent\ndescription: An agent.\nmodel: sonnet\n---\n# Agent\n"
        },
        tag="latest",
    )
    make_artifact(
        f"{unique_repo}/my-rule",
        "rule",
        {"my-rule.md": "---\npaths: ['**/*.rs']\n---\n# Rule\n"},
        tag="latest",
    )
    runner = grim_at(project_dir)

    # Warm the catalog scoped to this test's repos.
    warm = runner.json(
        "search",
        unique_repo,
        "--registry",
        f"{REGISTRY_HOST}/{unique_repo}",
        "--refresh",
    )["items"]
    warm_repos = {r["repo"].split("/")[-1] for r in warm}
    assert {"my-agent", "my-rule"} <= warm_repos, (
        f"warm catalog must hold both kinds, got {warm_repos}"
    )

    # `<unique_repo> agent` over the warm cache ⇒ only the agent survives.
    agent_rows = runner.json(
        "--offline",
        "search",
        f"{unique_repo} agent",
        "--registry",
        f"{REGISTRY_HOST}/{unique_repo}",
    )["items"]
    agent_repos = [r["repo"] for r in agent_rows]
    assert all(r["kind"] == "agent" for r in agent_rows), agent_rows
    assert any(r.endswith(f"{unique_repo}/my-agent") for r in agent_repos), agent_repos
    assert not any(r.endswith(f"{unique_repo}/my-rule") for r in agent_repos), (
        f"the `agent` kind keyword must filter out the rule, got {agent_repos}"
    )


def test_tui_non_tty_exits_0_with_message(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """`grim tui` under a non-TTY stdout must not enter raw mode."""
    runner = grim_at(project_dir)
    result = runner.run("tui", "--registry", REGISTRY_HOST, check=False)
    assert result.returncode == 0, (
        f"non-TTY tui must exit 0, got {result.returncode}; {result.stderr}"
    )
    assert "not a TTY" in result.stdout or "interactive terminal" in result.stdout


def test_tui_refresh_flag_non_tty_exits_0(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """`grim tui --refresh` parses and still honours the non-TTY guard: the
    new flag governs only the initial load and never changes the exit guard.
    """
    runner = grim_at(project_dir)
    result = runner.run(
        "tui", "--registry", f"{REGISTRY_HOST}/{unique_repo}", "--refresh", check=False
    )
    assert result.returncode == 0, (
        f"non-TTY tui --refresh must exit 0, got {result.returncode}; {result.stderr}"
    )
    assert "not a TTY" in result.stdout or "interactive terminal" in result.stdout


def test_search_json_reports_a_healthy_source(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """The `sources` sibling is always present, not only when something failed.

    A consumer must be able to read it unconditionally: one entry per browsed
    source, `ok: true` and an explicit `error: null` on the happy path. A
    `--registry` browse declares no alias, so `alias` is null and `locator` is
    the flag value verbatim — the same two halves each row's own `source`
    carries, so rows join to sources with no extra rule.
    """
    make_artifact(
        f"{unique_repo}/healthy",
        "skill",
        {"healthy/SKILL.md": "---\nname: healthy\ndescription: fine\n---\n# H\n"},
        tag="latest",
    )
    runner = grim_at(project_dir)
    locator = f"{REGISTRY_HOST}/{unique_repo}"

    doc = runner.json("search", unique_repo, "--registry", locator, "--refresh")

    assert doc["sources"] == [
        {"alias": None, "locator": locator, "ok": True, "error": None, "capped": False}
    ], (
        f"a healthy `--registry` browse reports exactly one clean source: {doc['sources']!r}"
    )
    # Each row's `source` is the same alias/locator pair, so the join is direct.
    for row in doc["items"]:
        assert row["source"] == {"alias": None, "locator": locator}


def _catalog_files(grim_home: Path) -> list[Path]:
    """The catalog cache files; a ``*.sync.json`` sidecar beside one is not."""
    return [
        p
        for p in (grim_home / "catalog").glob("*.json")
        if not p.name.endswith(".sync.json")
    ]


def test_search_offline_ignores_a_sync_sidecar_beside_the_cache(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """A sidecar next to a cache never changes what the offline browse serves,
    even when it is garbage."""
    make_artifact(
        f"{unique_repo}/sidecar",
        "skill",
        {"sidecar/SKILL.md": "---\nname: sidecar\ndescription: s\n---\n# S\n"},
        tag="latest",
    )
    runner = grim_at(project_dir)
    locator = f"{REGISTRY_HOST}/{unique_repo}"
    warm = runner.json("search", "--registry", locator, "--refresh")
    assert warm["items"]
    caches = _catalog_files(runner.grim_home)
    assert caches, "the browse must have written a catalog cache"
    for cache in caches:
        cache.with_suffix(".sync.json").write_text(
            "{ not json at all", encoding="utf-8", newline="\n"
        )

    offline = runner.json("search", "--offline", "--registry", locator)

    assert offline["items"] == warm["items"]
    assert offline["sources"][0]["ok"] is True, offline["sources"]


def test_search_json_names_a_source_whose_cache_will_not_parse(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """A cache this binary cannot read is named in `sources`, not just on stderr.

    This is the shape issue #108 was reported against: a catalog cache written
    by a newer grim, read by an older one. Online the read is forgiving —
    `Catalog::load_or_cold` rebuilds an unreadable cache rather than wedging
    the source to an empty browse forever — so the failure only stands
    `--offline`, where there is nothing to rebuild from. That is exactly the
    case that used to render as an empty catalog with a well-formed envelope
    and exit 0.
    """
    make_artifact(
        f"{unique_repo}/cached",
        "skill",
        {"cached/SKILL.md": "---\nname: cached\ndescription: c\n---\n# C\n"},
        tag="latest",
    )
    runner = grim_at(project_dir)
    locator = f"{REGISTRY_HOST}/{unique_repo}"

    # Warm the per-locator cache, then corrupt it.
    assert runner.json("search", "--registry", locator, "--refresh")["items"]
    cached = _catalog_files(runner.grim_home)
    assert cached, "the browse must have written a catalog cache"
    for f in cached:
        f.write_text("{ not json at all", encoding="utf-8", newline="\n")

    result = runner.run(
        "--format", "json", "search", "--offline", "--registry", locator, check=False
    )
    assert result.returncode == 0, (
        f"an unreadable cache is data, not a failure — exit stays 0; got "
        f"{result.returncode}, stderr: {result.stderr}"
    )
    doc = json.loads(result.stdout)
    assert doc["items"] == [], f"nothing loaded, so nothing is listed: {doc['items']!r}"
    assert len(doc["sources"]) == 1, f"one browsed source, got {doc['sources']!r}"
    source = doc["sources"][0]
    assert source["ok"] is False, (
        f"the unreadable source must be marked failed: {source!r}"
    )
    assert source["error"] == "invalid catalog file", (
        f"the parse failure is reported verbatim as the kind — the same wording "
        f"the stderr warning carries, with no local path: {source!r}"
    )
    assert str(runner.grim_home) not in source["error"], (
        f"no machine-local path leaks into the frozen document: {source!r}"
    )
    assert source["locator"] == locator, f"the failed source is named: {source!r}"


def test_search_kind_flag_filters(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """``--kind`` keeps only the named kinds; repeats and commas are equivalent."""
    make_artifact(
        f"{unique_repo}/a-skill",
        "skill",
        {"a-skill/SKILL.md": "---\nname: a-skill\n---\n# s\n"},
        tag="latest",
    )
    make_artifact(
        f"{unique_repo}/a-rule",
        "rule",
        {"a-rule.md": "---\npaths: ['**/*.rs']\n---\n# r\n"},
        tag="latest",
    )
    make_artifact(
        f"{unique_repo}/an-agent",
        "agent",
        {
            "an-agent.md": "---\nname: an-agent\ndescription: An agent.\nmodel: sonnet\n---\n# Agent\n"
        },
        tag="latest",
    )
    runner = grim_at(project_dir)
    scoped = ["--registry", f"{REGISTRY_HOST}/{unique_repo}"]

    warm = runner.json("search", unique_repo, *scoped, "--refresh")["items"]
    warm_repos = {r["repo"].split("/")[-1] for r in warm}
    assert {"a-skill", "a-rule", "an-agent"} <= warm_repos, (
        f"warm catalog must hold all three kinds, got {warm_repos}"
    )

    def leaves(*flags: str) -> set[str]:
        rows = runner.json("--offline", "search", unique_repo, *scoped, *flags)["items"]
        return {r["repo"].split("/")[-1] for r in rows}

    assert leaves("--kind", "agent") == {"an-agent"}
    assert leaves("--kind", "skill,rule") == {"a-skill", "a-rule"}
    assert leaves("-k", "skill", "-k", "rule") == {"a-skill", "a-rule"}


def test_search_kind_flag_makes_a_kind_word_text(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """With ``--kind``, the word ``settings`` matches as text, not as a kind."""
    make_artifact(
        f"{unique_repo}/vscode-settings",
        "skill",
        {"vscode-settings/SKILL.md": "---\nname: vscode-settings\n---\n# s\n"},
        tag="latest",
    )
    make_artifact(
        f"{unique_repo}/unrelated",
        "skill",
        {"unrelated/SKILL.md": "---\nname: unrelated\n---\n# u\n"},
        tag="latest",
    )
    runner = grim_at(project_dir)
    scoped = ["--registry", f"{REGISTRY_HOST}/{unique_repo}"]

    runner.json("search", unique_repo, *scoped, "--refresh")

    bare = runner.json("--offline", "search", "settings", *scoped)["items"]
    assert not any(r["repo"].endswith("vscode-settings") for r in bare), (
        f"bare `settings` is the kind keyword, got {bare}"
    )

    rows = runner.json("--offline", "search", "--kind", "skill", "settings", *scoped)[
        "items"
    ]
    leaves = {r["repo"].split("/")[-1] for r in rows}
    assert "vscode-settings" in leaves, leaves
    assert "unrelated" not in leaves, leaves


def test_search_kind_flag_rejects_unknown_kind(grim_at, project_dir: Path) -> None:
    """An unknown ``--kind`` value is a usage error (exit 64)."""
    runner = grim_at(project_dir)
    result = runner.run("search", "--kind", "bogus", check=False)
    assert result.returncode == 64, (result.returncode, result.stderr)


def test_search_unquoted_words_equal_one_quoted_argument(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """Several positional words search exactly as the same words in one
    quoted argument; every older invocation keeps its meaning."""
    for name, kind, files in (
        (
            "code-review",
            "skill",
            {"code-review/SKILL.md": "---\nname: code-review\n---\n# c\n"},
        ),
        (
            "rust-review",
            "rule",
            {"rust-review.md": "---\npaths: ['**/*.rs']\n---\n# r\n"},
        ),
        (
            "vscode-settings",
            "skill",
            {"vscode-settings/SKILL.md": "---\nname: vscode-settings\n---\n# s\n"},
        ),
    ):
        make_artifact(f"{unique_repo}/{name}", kind, files, tag="latest")
    runner = grim_at(project_dir)
    scoped = ["--registry", f"{REGISTRY_HOST}/{unique_repo}"]
    runner.json("search", unique_repo, *scoped, "--refresh")

    def leaves(*argv: str) -> list[str]:
        return [
            r["repo"].split("/")[-1]
            for r in runner.json("--offline", "search", *argv)["items"]
        ]

    assert sorted(leaves("review", *scoped)) == [
        "code-review",
        "rust-review",
    ]  # one word, unchanged
    quoted = leaves("skill review", *scoped)
    assert quoted == ["code-review"], quoted  # bare kind keyword first filters by kind
    assert leaves("skill", "review", *scoped) == quoted
    assert leaves(*scoped, "skill", "review") == quoted  # flags before the words
    assert leaves("skill", *scoped, "review") == quoted  # flags between the words
    both = leaves(unique_repo, "review", *scoped)
    assert sorted(both) == ["code-review", "rust-review"], both
    assert leaves(f"{unique_repo} review", *scoped) == both
    kinded = leaves("--kind", "skill", "settings", *scoped)
    assert kinded == ["vscode-settings"], kinded
    assert leaves("--kind=skill", "settings", *scoped) == kinded
    assert sorted(leaves(*scoped)) == sorted(
        leaves("", *scoped)
    )  # empty query lists everything
    assert len(leaves(*scoped)) == 3
