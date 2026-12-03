# SPDX-License-Identifier: Apache-2.0
# Copyright 2026 The Grimoire Authors
"""Shared ``.agents/skills`` pool refcount + Kiro global-scope inertness.

Three guards that need end-to-end proof:

1. **Refcount guard** (``prune::reap_dropped_clients``): Codex, Gemini, Zed,
   Amp, and Antigravity all target the same ``.agents/skills/<name>``
   directory at project scope. Removing one client's record must NOT delete a
   directory another client's output still references — the shared dir
   survives until the LAST referencing client drops it
   (adr_vendor_wave_expansion.md §3).
2. **Antigravity is a PARTIAL pool member**: project skills pool, global
   skills do not — they live under its own ``~/.gemini/config/skills``.
3. **Kiro global scoped rule** is written correctly at global scope but is
   inert until upstream Kiro #9176 closes; grim emits a render-layer warning
   citing the issue (self-heals on the upstream fix, no grim change).
"""

from __future__ import annotations

import json
from pathlib import Path

import pytest

from src.helpers import make_artifact
from src.runner import GrimRunner


# ---------------------------------------------------------------------------
# Shared-pool refcount: a dropped client's reap keeps the shared dir alive
# ---------------------------------------------------------------------------


def test_shared_agents_skills_survives_dropped_client_then_reaps_on_last(
    grim_at, bare_project_dir: Path, registry: str, unique_repo: str
) -> None:
    """Install one skill for codex+zed+amp → a single ``.agents/skills/<name>``
    dir recorded once per client. Narrowing ``[options].clients`` to drop zed
    and running ``update`` reaps zed's record but LEAVES the shared dir (codex
    and amp still reference it). A full uninstall finally removes the dir."""
    sk = make_artifact(
        f"{unique_repo}/shared-skill",
        "skill",
        {
            "shared-skill/SKILL.md": "---\nname: shared-skill\ndescription: d\n---\n# body\n"
        },
        tag="v1",
    )
    shared_dir = bare_project_dir / ".agents/skills/shared-skill"

    # All three pool members select the same .agents/skills target.
    (bare_project_dir / "grimoire.toml").write_text(
        '[options]\nclients = ["codex", "zed", "amp"]\n\n'
        f'[skills]\nshared-skill = "{sk.fq}"\n',
        encoding="utf-8",
        newline="\n",
    )
    runner = grim_at(bare_project_dir)
    runner.run("lock", check=False)
    rows = runner.json("install")["items"]
    assert all(r["status"] in ("installed", "unchanged") for r in rows), rows

    # One physical directory, referenced once per client (3 outputs, 1 path).
    assert (shared_dir / "SKILL.md").is_file(), (
        "the shared skill dir must exist after install"
    )
    status = runner.json("status")["items"]
    item = next(r for r in status if r["name"] == "shared-skill")
    clients = {o["client"] for o in item["outputs"]}
    assert clients == {"codex", "zed", "amp"}, (
        f"all three pool clients must record an output: {clients}"
    )
    paths = {o["path"] for o in item["outputs"]}
    assert len(paths) == 1, f"all pool outputs must point at ONE shared dir: {paths}"

    # Drop zed from the client set; update reaps zed but the dir survives
    # because codex + amp still reference it.
    (bare_project_dir / "grimoire.toml").write_text(
        '[options]\nclients = ["codex", "amp"]\n\n'
        f'[skills]\nshared-skill = "{sk.fq}"\n',
        encoding="utf-8",
        newline="\n",
    )
    update_rows = runner.json("update")["items"]
    row = next(r for r in update_rows if r["name"] == "shared-skill")
    assert "zed" in row.get("reaped_clients", []), (
        f"zed must be reported reaped when dropped from the client set: {row}"
    )
    assert (shared_dir / "SKILL.md").is_file(), (
        "the shared dir MUST survive while codex+amp still reference it (refcount guard)"
    )
    status_after = runner.json("status")["items"]
    item_after = next(r for r in status_after if r["name"] == "shared-skill")
    clients_after = {o["client"] for o in item_after["outputs"]}
    assert clients_after == {"codex", "amp"}, (
        f"zed's output must be gone from status: {clients_after}"
    )

    # Full uninstall removes the last references and the shared dir with them.
    runner.json("uninstall", "skill", "shared-skill")
    assert not shared_dir.exists(), (
        "uninstalling the last references must remove the shared dir"
    )


def test_antigravity_pools_project_skills_but_not_global_ones(
    grim_at, bare_project_dir: Path, registry: str, unique_repo: str
) -> None:
    """Antigravity is the one partial pool member. At PROJECT scope it shares
    ``.agents/skills/<name>`` with codex — one physical dir, two outputs, and
    the refcount guard keeps it alive when codex is dropped."""
    sk = make_artifact(
        f"{unique_repo}/agy-skill",
        "skill",
        {"agy-skill/SKILL.md": "---\nname: agy-skill\ndescription: d\n---\n# body\n"},
        tag="v1",
    )
    shared_dir = bare_project_dir / ".agents/skills/agy-skill"
    (bare_project_dir / "grimoire.toml").write_text(
        '[options]\nclients = ["antigravity", "codex"]\n\n'
        f'[skills]\nagy-skill = "{sk.fq}"\n',
        encoding="utf-8",
        newline="\n",
    )
    runner = grim_at(bare_project_dir)
    runner.run("lock", check=False)
    rows = runner.json("install")["items"]
    assert all(r["status"] in ("installed", "unchanged") for r in rows), rows

    assert (shared_dir / "SKILL.md").is_file(), (
        "project skills must land in the shared pool"
    )
    # NOT `.antigravity/` or `.gemini/` — Antigravity reads neither.
    assert not (bare_project_dir / ".gemini").exists(), (
        "Antigravity does not read .gemini/skills — nothing may be written there"
    )
    item = next(r for r in runner.json("status")["items"] if r["name"] == "agy-skill")
    assert {o["client"] for o in item["outputs"]} == {"antigravity", "codex"}
    assert len({o["path"] for o in item["outputs"]}) == 1, (
        f"both clients must point at ONE shared dir: {item['outputs']}"
    )

    # Dropping codex leaves the dir alive: antigravity still references it.
    (bare_project_dir / "grimoire.toml").write_text(
        f'[options]\nclients = ["antigravity"]\n\n[skills]\nagy-skill = "{sk.fq}"\n',
        encoding="utf-8",
        newline="\n",
    )
    row = next(r for r in runner.json("update")["items"] if r["name"] == "agy-skill")
    assert "codex" in row.get("reaped_clients", []), row
    assert (shared_dir / "SKILL.md").is_file(), (
        "the shared dir must survive while antigravity still references it"
    )


def test_antigravity_global_skills_land_in_gemini_config_not_the_pool(
    grim_binary: Path, grim_home: Path, registry: str, unique_repo: str
) -> None:
    """THE trap this vendor exists to avoid. At GLOBAL scope Antigravity reads
    ``~/.gemini/config/skills`` — its own root — not the ``$HOME/.agents/skills``
    pool the other five members share, and not ``~/.gemini`` (Gemini CLI's
    root). Getting this wrong installs to a path Antigravity never scans."""
    sk = make_artifact(
        f"{unique_repo}/agy-global",
        "skill",
        {"agy-global/SKILL.md": "---\nname: agy-global\ndescription: d\n---\n# body\n"},
        tag="v1",
    )
    (grim_home / "grimoire.toml").write_text(
        f'[skills]\nagy-global = "{sk.fq}"\n', encoding="utf-8", newline="\n"
    )
    runner = GrimRunner(grim_binary, grim_home)
    runner.json("lock", "--global")
    rows = runner.json("install", "--global", "--client", "antigravity")["items"]
    assert rows[0]["status"] == "installed", rows

    assert (runner.home / ".gemini/config/skills/agy-global/SKILL.md").is_file(), (
        "global Antigravity skills must land in ~/.gemini/config/skills"
    )
    assert not (runner.home / ".agents/skills/agy-global").exists(), (
        "global Antigravity skills must NOT go to the shared $HOME/.agents/skills pool"
    )
    assert not (runner.home / ".gemini/skills").exists(), (
        "Antigravity does not read ~/.gemini/skills"
    )
    # The recorded output resolves back to the same place (anchor round-trip).
    item = next(
        r
        for r in runner.json("status", "--global")["items"]
        if r["name"] == "agy-global"
    )
    assert item["outputs"][0]["path"].endswith("agy-global"), item
    assert ".gemini/config/skills" in item["outputs"][0]["path"].replace("\\", "/"), (
        item
    )

    runner.json("uninstall", "--global", "skill", "agy-global")
    assert not (runner.home / ".gemini/config/skills/agy-global").exists()


def test_antigravity_global_detection_needs_gemini_config_not_bare_gemini(
    grim_binary: Path, grim_home: Path
) -> None:
    """Antigravity's global marker is ``~/.gemini/config`` — one level below
    Gemini CLI's ``~/.gemini``. Every Gemini CLI user has the outer directory,
    so detecting on it would make every one of them an Antigravity user. The
    unit test cannot fabricate ``$HOME``; this can, via the isolated home."""
    runner = GrimRunner(grim_binary, grim_home)

    # A bare ~/.gemini is Gemini CLI's marker. Antigravity must stay silent.
    (runner.home / ".gemini").mkdir(parents=True, exist_ok=True)
    runner.json("init", "--global")
    seeded = (grim_home / "grimoire.toml").read_text(encoding="utf-8")
    assert "gemini" in seeded, f"a bare ~/.gemini must still detect gemini: {seeded}"
    assert "antigravity" not in seeded, (
        f"a bare ~/.gemini must NOT detect antigravity — its root is ~/.gemini/config: {seeded}"
    )

    # One level deeper, it does.
    (grim_home / "grimoire.toml").unlink()
    (runner.home / ".gemini/config").mkdir(parents=True, exist_ok=True)
    runner.json("init", "--global")
    reseeded = (grim_home / "grimoire.toml").read_text(encoding="utf-8")
    assert "antigravity" in reseeded, (
        f"~/.gemini/config must detect antigravity: {reseeded}"
    )


def test_antigravity_agent_and_mcp_install_at_both_scopes(
    grim_at, bare_project_dir: Path, registry: str, unique_repo: str
) -> None:
    """Agents are Antigravity's one generated transform and MCP is a brand-new
    ``.agents/mcp_config.json`` splice target no other vendor writes. Both need
    end-to-end proof, including renderer self-heal: re-installing an untouched
    artifact must leave it byte-identical and unmodified."""
    ag = make_artifact(
        f"{unique_repo}/agy-agent",
        "agent",
        {
            "agy-agent.md": "---\nname: agy-agent\ndescription: d\nmodel: pro\ntools: view_file, grep_search\n---\nbody\n"
        },
        tag="v1",
    )
    # MCP descriptors publish through `release --kind mcp`, not make_artifact.
    descriptor = bare_project_dir / "src" / "mcp" / "agy-mcp.toml"
    descriptor.parent.mkdir(parents=True, exist_ok=True)
    descriptor.write_text(
        'description = "d"\n\n[server]\ntransport = "stdio"\ncommand = "grim"\nargs = ["mcp"]\n',
        encoding="utf-8",
        newline="\n",
    )
    mcp_ref = f"{registry}/{unique_repo}/mcp/agy-mcp:1.0.0"
    (bare_project_dir / "grimoire.toml").write_text(
        f'[options]\nclients = ["antigravity"]\n\n[agents]\nagy-agent = "{ag.fq}"\n',
        encoding="utf-8",
        newline="\n",
    )
    runner = grim_at(bare_project_dir)
    runner.json("release", str(descriptor), mcp_ref, "--kind", "mcp")
    runner.json("add", "--no-install", mcp_ref)
    runner.run("lock", check=False)
    rows = runner.json("install")["items"]
    assert all(r["status"] in ("installed", "unchanged") for r in rows), rows

    agent_file = bare_project_dir / ".agents/agents/agy-agent.md"
    assert agent_file.is_file(), (
        "agents land beside the pooled skills under .agents/agents"
    )
    text = agent_file.read_text(encoding="utf-8")
    # `tools` is `string[]` upstream — a comma string would read as one tool.
    assert "- view_file" in text and "- grep_search" in text, (
        f"tools must be a YAML list: {text}"
    )
    assert "generated by grim" in text, f"a transform carries provenance: {text}"

    mcp_file = bare_project_dir / ".agents/mcp_config.json"
    assert mcp_file.is_file(), "MCP registers into .agents/mcp_config.json"
    entry = json.loads(mcp_file.read_text(encoding="utf-8"))["mcpServers"]["agy-mcp"]
    assert entry["command"] == "grim", entry

    # Self-heal: re-materializing an untouched artifact stays not-modified.
    before = agent_file.read_bytes()
    again = runner.json("install")["items"]
    assert all(r["status"] == "unchanged" for r in again), again
    assert agent_file.read_bytes() == before, "regeneration must be byte-identical"
    assert not any(
        o.get("modified") for r in runner.json("status")["items"] for o in r["outputs"]
    ), "an untouched install must not report drift"


def _antigravity_rules(unique_repo: str) -> tuple:
    scoped = make_artifact(
        f"{unique_repo}/agy-scoped",
        "rule",
        {
            "agy-scoped.md": "---\npaths: ['src/**/*.rs', 'Cargo.toml']\n---\n# Rust style\nUse 4 spaces.\n"
        },
        tag="v1",
    )
    unscoped = make_artifact(
        f"{unique_repo}/agy-always",
        "rule",
        {"agy-always.md": "# Always\nBe terse.\n"},
        tag="v1",
    )
    return scoped, unscoped


def _frontmatter(text: str) -> str:
    assert text.startswith("---\n"), text
    return text[4 : text.index("\n---\n", 4)]


def _assert_antigravity_rules(
    rules_dir: Path, runner: GrimRunner, *status_args: str
) -> None:
    scoped = rules_dir / "agy-scoped.md"
    unscoped = rules_dir / "agy-always.md"
    fm = _frontmatter(scoped.read_text(encoding="utf-8"))
    assert "trigger: glob" in fm, fm
    assert "globs: src/**/*.rs,Cargo.toml" in fm, fm
    assert "description: Rust style" in fm, fm
    assert "paths" not in fm, f"canonical paths must not leak: {fm}"
    assert scoped.read_text(encoding="utf-8").endswith("# Rust style\nUse 4 spaces.\n")
    fm = _frontmatter(unscoped.read_text(encoding="utf-8"))
    assert "trigger: always_on" in fm and "globs" not in fm, fm

    # Self-heal: re-installing untouched rules is a byte-identical no-op.
    before = (scoped.read_bytes(), unscoped.read_bytes())
    again = runner.json("install", *status_args, "--client", "antigravity")["items"]
    assert all(r["status"] == "unchanged" for r in again), again
    assert (scoped.read_bytes(), unscoped.read_bytes()) == before
    status = runner.json("status", *status_args)["items"]
    assert all(r["state"] == "installed" for r in status), status
    assert not any(r["outputs_pending"] for r in status), status


def test_antigravity_rules_render_trigger_frontmatter_at_project_scope(
    grim_at, bare_project_dir: Path, registry: str, unique_repo: str
) -> None:
    """A rule with ``paths`` becomes ``trigger: glob`` + comma-joined
    ``globs``; one without becomes ``trigger: always_on``. Both land in
    ``.agents/rules`` beside the pooled skills."""
    scoped, unscoped = _antigravity_rules(unique_repo)
    (bare_project_dir / "grimoire.toml").write_text(
        f'[rules]\nagy-scoped = "{scoped.fq}"\nagy-always = "{unscoped.fq}"\n',
        encoding="utf-8",
        newline="\n",
    )
    runner = grim_at(bare_project_dir)
    runner.run("lock", check=False)
    rows = runner.json("install", "--client", "antigravity")["items"]
    assert all(r["status"] == "installed" for r in rows), rows
    _assert_antigravity_rules(bare_project_dir / ".agents/rules", runner)


def test_antigravity_rules_land_in_gemini_config_at_global_scope(
    grim_binary: Path, grim_home: Path, registry: str, unique_repo: str
) -> None:
    """Global rules live under Antigravity's own ``~/.gemini/config/rules``,
    never Gemini CLI's ``~/.gemini``."""
    scoped, unscoped = _antigravity_rules(unique_repo)
    (grim_home / "grimoire.toml").write_text(
        f'[rules]\nagy-scoped = "{scoped.fq}"\nagy-always = "{unscoped.fq}"\n',
        encoding="utf-8",
        newline="\n",
    )
    runner = GrimRunner(grim_binary, grim_home)
    runner.json("lock", "--global")
    rows = runner.json("install", "--global", "--client", "antigravity")["items"]
    assert all(r["status"] == "installed" for r in rows), rows
    assert not (runner.home / ".gemini/rules").exists()
    _assert_antigravity_rules(runner.home / ".gemini/config/rules", runner, "--global")

    runner.json("uninstall", "--global", "rule", "agy-scoped")
    assert not (runner.home / ".gemini/config/rules/agy-scoped.md").exists()


def test_antigravity_rule_recorded_before_the_kind_flip_heals_on_install(
    grim_at, bare_project_dir: Path, registry: str, unique_repo: str
) -> None:
    """The upgrading.md claim: a rule installed while grim still declined it
    for Antigravity carries no Antigravity output. ``status`` lists that
    output under ``outputs_pending``, and the next ``install`` writes it
    without touching the other client's file. The pre-change record is
    simulated by a Claude-only first install."""
    scoped, _ = _antigravity_rules(unique_repo)
    (bare_project_dir / "grimoire.toml").write_text(
        '[options]\nclients = ["claude", "antigravity"]\n\n'
        f'[rules]\nagy-scoped = "{scoped.fq}"\n',
        encoding="utf-8",
        newline="\n",
    )
    runner = grim_at(bare_project_dir)
    runner.run("lock", check=False)
    runner.json("install", "--client", "claude")
    agy_rule = bare_project_dir / ".agents/rules/agy-scoped.md"
    claude_rule = bare_project_dir / ".claude/rules/agy-scoped.md"
    assert not agy_rule.exists(), "the pre-change record carries no Antigravity output"
    row = next(r for r in runner.json("status")["items"] if r["name"] == "agy-scoped")
    pending = row["outputs_pending"]
    assert [o["client"] for o in pending] == ["antigravity"], pending
    assert (
        pending[0]["path"].replace("\\", "/").endswith(".agents/rules/agy-scoped.md")
    ), pending
    claude_before = claude_rule.read_bytes()

    rows = runner.json("install")["items"]
    assert [r["status"] for r in rows] == ["updated"], rows
    assert "trigger: glob" in agy_rule.read_text(encoding="utf-8")
    assert claude_rule.read_bytes() == claude_before, "the Claude output is untouched"
    row = next(r for r in runner.json("status")["items"] if r["name"] == "agy-scoped")
    assert row["state"] == "installed", row
    assert row["outputs_pending"] == [], row
    assert not any(o.get("modified") for o in row["outputs"]), row


# ---------------------------------------------------------------------------
# Kiro global scoped rule: written correctly, warned as upstream-inert
# ---------------------------------------------------------------------------


def test_kiro_global_scoped_rule_writes_file_and_warns_upstream_inertness(
    grim_binary: Path, grim_home: Path, registry: str, unique_repo: str
) -> None:
    """A scoped rule installed with ``--client kiro --global`` writes correct
    ``fileMatch`` steering to ``$HOME/.kiro/steering/<name>.md`` AND emits a
    render-layer warning citing upstream Kiro #9176 (global fileMatch is inert
    until that bug is fixed). The warning cites the issue number as a stable
    anchor, not exact prose."""
    ru = make_artifact(
        f"{unique_repo}/kiro-scoped",
        "rule",
        {"kiro-scoped.md": "---\npaths: ['**/*.rs']\n---\n# Kiro scoped\n"},
        tag="v1",
    )
    (grim_home / "grimoire.toml").write_text(
        f'[rules]\nkiro-scoped = "{ru.fq}"\n', encoding="utf-8", newline="\n"
    )
    runner = GrimRunner(grim_binary, grim_home)
    runner.json("lock", "--global")

    result = runner.run(
        "install", "--global", "--client", "kiro", format="json", log_level="warn"
    )
    rows = json.loads(result.stdout)["items"]
    assert rows[0]["status"] == "installed", rows

    # Correct output IS written at global scope (self-heals when #9176 closes).
    steering = runner.home / ".kiro/steering/kiro-scoped.md"
    assert steering.is_file(), (
        "global Kiro scoped rule must still be written at $HOME/.kiro/steering/"
    )
    assert "fileMatch" in steering.read_text(encoding="utf-8"), (
        "the global steering file must carry fileMatch scoping"
    )

    # Honest render-layer warning cites the upstream issue as a stable anchor.
    assert "9176" in result.stderr, (
        f"global Kiro scoped rule must warn citing upstream #9176; got: {result.stderr!r}"
    )


# ---------------------------------------------------------------------------
# Junie rules: Degraded at project scope, no surface at all globally
# ---------------------------------------------------------------------------


def _junie_rule(unique_repo: str):
    """A path-scoped rule — scoped so the dropped-``paths`` warning is live."""
    return make_artifact(
        f"{unique_repo}/junie-scoped",
        "rule",
        {"junie-scoped.md": "---\npaths: ['**/*.rs']\n---\n# Junie scoped\nbody\n"},
        tag="v1",
    )


def test_junie_project_rule_installs_with_paths_dropped_and_warns(
    grim_at, bare_project_dir: Path, registry: str, unique_repo: str
) -> None:
    """``.junie/rules/`` IS grim-ownable, so a project-scope rule installs —
    but Junie concatenates every file in that directory unconditionally, so
    ``paths`` has no on-disk target. The file must land with its scoping
    dropped AND a warning saying so; silently installing a rule that looks
    scoped and is not is the outcome this guards against."""
    ru = _junie_rule(unique_repo)
    (bare_project_dir / "grimoire.toml").write_text(
        f'[rules]\njunie-scoped = "{ru.fq}"\n', encoding="utf-8", newline="\n"
    )
    runner = grim_at(bare_project_dir)
    runner.run("lock", check=False)

    result = runner.run("install", "--client", "junie", format="json", log_level="warn")
    rows = json.loads(result.stdout)["items"]
    assert rows[0]["status"] == "installed", rows

    rule = bare_project_dir / ".junie/rules/junie-scoped.md"
    assert rule.is_file(), "a project-scope Junie rule must install to .junie/rules/"
    text = rule.read_text(encoding="utf-8")
    assert "body" in text, f"the rule body must survive: {text!r}"
    assert "paths:" not in text, (
        f"Junie reads the file verbatim — canonical frontmatter must not leak: {text!r}"
    )
    assert "> Applies only when working on files matching `**/*.rs`." in text, (
        f"the dropped scope must be restated as prose so the rule self-gates: {text!r}"
    )
    assert "path scoping" in result.stderr, (
        f"dropping `paths` must be warned, not silent; got: {result.stderr!r}"
    )


def test_junie_global_rule_writes_nothing_and_warns(
    grim_binary: Path, grim_home: Path, registry: str, unique_repo: str
) -> None:
    """There is no ``~/.junie/rules/`` upstream. A global Junie rule must
    record ZERO outputs and leave the filesystem untouched — writing a warned,
    reapable file to a path nothing reads would be worse than declining. The
    warning has to name the client and the scope, because the compat matrix
    tells the user Junie supports rules."""
    ru = _junie_rule(unique_repo)
    (grim_home / "grimoire.toml").write_text(
        f'[rules]\njunie-scoped = "{ru.fq}"\n', encoding="utf-8", newline="\n"
    )
    runner = GrimRunner(grim_binary, grim_home)
    runner.json("lock", "--global")

    result = runner.run(
        "install", "--global", "--client", "junie", format="json", log_level="warn"
    )
    rows = json.loads(result.stdout)["items"]
    assert rows[0]["status"] == "skipped", rows
    assert rows[0]["target"] is None, rows
    assert not (runner.home / ".junie/rules").exists(), (
        "grim must not create ~/.junie/rules/ — Junie never reads it"
    )
    assert "junie" in result.stderr.lower(), (
        f"the skip must name the client; got: {result.stderr!r}"
    )

    status = runner.json("status", "--global")["items"]
    assert status[0]["outputs"] == [], (
        f"a global Junie rule must record zero outputs: {status}"
    )


def test_junie_global_rule_skips_while_a_sibling_client_still_installs(
    grim_binary: Path, grim_home: Path, registry: str, unique_repo: str
) -> None:
    """The gate that actually runs at materialize time. With a *supporting*
    client also selected, the install proceeds — so Junie is dropped by the
    per-client retain rather than by the whole-artifact short-circuit. Claude
    must get its file, Junie must get nothing, and the warning must name Junie
    and say why. Without the scope-aware gate Junie would silently write
    ``~/.junie/rules/<name>.md`` here."""
    ru = _junie_rule(unique_repo)
    (grim_home / "grimoire.toml").write_text(
        f'[rules]\njunie-scoped = "{ru.fq}"\n', encoding="utf-8", newline="\n"
    )
    runner = GrimRunner(grim_binary, grim_home)
    runner.json("lock", "--global")

    result = runner.run(
        "install",
        "--global",
        "--client",
        "claude,junie",
        format="json",
        log_level="warn",
    )
    rows = json.loads(result.stdout)["items"]
    assert rows[0]["status"] == "installed", rows

    assert (runner.home / ".claude/rules/junie-scoped.md").is_file(), (
        "the supporting client must still install"
    )
    assert not (runner.home / ".junie/rules").exists(), (
        "Junie must write nothing at global scope even when the install proceeds"
    )

    clients = {
        out["client"]
        for out in runner.json("status", "--global")["items"][0]["outputs"]
    }
    assert clients == {"claude"}, f"Junie must record no output: {clients}"
    assert "junie" in result.stderr.lower(), result.stderr


# ---------------------------------------------------------------------------
# Junie agents: `.junie/agents/`, never the shared `.agents/`; name grammar
# ---------------------------------------------------------------------------


def _junie_agent(unique_repo: str, name: str):
    """An agent carrying all three ``junie.*`` keys, so the render is a real
    transform and a byte-identity assertion means something."""
    doc = (
        f"---\nname: {name}\ndescription: Reviews.\ntools: Read, Grep\nmetadata:\n"
        "  junie.permission-mode: acceptEdits\n  junie.reasoning-level: high\n"
        '  junie.max-turns: "12"\n---\nYou review.\n'
    )
    return make_artifact(
        f"{unique_repo}/{name}", "agent", {f"{name}.md": doc}, tag="v1"
    )


def test_junie_agent_installs_at_both_scopes_and_self_heals(
    grim_at,
    grim_binary: Path,
    grim_home: Path,
    bare_project_dir: Path,
    registry: str,
    unique_repo: str,
) -> None:
    """Project and global Junie agents land in Junie's own ``agents/`` dir with
    ``tools`` as a YAML list and the ``junie.*`` keys lifted to camelCase. A
    re-install of the untouched artifact stays byte-identical, unmodified and
    with nothing pending."""
    ag = _junie_agent(unique_repo, "rev")
    (bare_project_dir / "grimoire.toml").write_text(
        f'[options]\nclients = ["junie"]\n\n[agents]\nrev = "{ag.fq}"\n',
        encoding="utf-8",
        newline="\n",
    )
    runner = grim_at(bare_project_dir)
    runner.run("lock", check=False)
    rows = runner.json("install")["items"]
    assert rows[0]["status"] == "installed", rows

    agent_file = bare_project_dir / ".junie/agents/rev.md"
    assert agent_file.is_file(), "Junie agents land in .junie/agents/"
    assert not (bare_project_dir / ".agents").exists(), (
        "grim must never write Junie agents to the shared .agents/"
    )
    text = agent_file.read_text(encoding="utf-8")
    assert "- Read" in text and "- Grep" in text, f"tools must be a YAML list: {text}"
    for native in (
        "permissionMode: acceptEdits",
        "reasoningLevel: high",
        "maxTurns: 12",
    ):
        assert native in text, f"{native!r} must be lifted: {text}"
    assert "junie." not in text, f"namespaced keys must not leak: {text}"
    assert "generated by grim" in text, text

    before = agent_file.read_bytes()
    again = runner.json("install")["items"]
    assert again[0]["status"] == "unchanged", again
    assert agent_file.read_bytes() == before, "regeneration must be byte-identical"
    item = runner.json("status")["items"][0]
    assert item["state"] == "installed", item
    assert item["outputs_pending"] == [], item
    assert not any(o.get("modified") for o in item["outputs"]), item

    (grim_home / "grimoire.toml").write_text(
        f'[agents]\nrev = "{ag.fq}"\n', encoding="utf-8", newline="\n"
    )
    global_runner = GrimRunner(grim_binary, grim_home)
    global_runner.json("lock", "--global")
    rows = global_runner.json("install", "--global", "--client", "junie")["items"]
    assert rows[0]["status"] == "installed", rows
    assert (global_runner.home / ".junie/agents/rev.md").is_file(), (
        "global Junie agents land in ~/.junie/agents/"
    )
    assert not (global_runner.home / ".agents/agents").exists()


def test_junie_skips_an_agent_name_it_rejects_without_pending_drift(
    grim_at, bare_project_dir: Path, registry: str, unique_repo: str
) -> None:
    """Junie accepts only ``[a-z][a-z0-9_-]*``. A leading-digit name is valid
    for grim, so Claude still gets the agent while Junie is skipped with a
    warning naming both. The skip is not drift: ``status`` reports nothing
    missing or pending, and a re-install is a no-op."""
    ag = _junie_agent(unique_repo, "2fa-review")
    (bare_project_dir / "grimoire.toml").write_text(
        f'[options]\nclients = ["claude", "junie"]\n\n[agents]\n2fa-review = "{ag.fq}"\n',
        encoding="utf-8",
        newline="\n",
    )
    runner = grim_at(bare_project_dir)
    runner.run("lock", check=False)
    result = runner.run("install", format="json", log_level="warn")
    rows = json.loads(result.stdout)["items"]
    assert rows[0]["status"] == "installed", rows
    assert (bare_project_dir / ".claude/agents/2fa-review.md").is_file()
    assert not (bare_project_dir / ".junie/agents").exists(), "Junie must get nothing"
    assert "2fa-review" in result.stderr and "junie" in result.stderr, result.stderr

    item = runner.json("status")["items"][0]
    assert {o["client"] for o in item["outputs"]} == {"claude"}, item
    assert item["outputs_pending"] == [], item
    assert item["clients_missing"] == [], item
    assert runner.json("install")["items"][0]["status"] == "unchanged"


def test_junie_only_install_of_a_rejected_name_warns_once_with_the_pattern(
    grim_at, bare_project_dir: Path, registry: str, unique_repo: str
) -> None:
    """With Junie the only client, nothing can host the agent, so the install
    skips before any per-client step. The one warning must name the grammar,
    never the false "no native target", and the skip must not be drift."""
    ag = _junie_agent(unique_repo, "2fa-review")
    (bare_project_dir / "grimoire.toml").write_text(
        f'[options]\nclients = ["junie"]\n\n[agents]\n2fa-review = "{ag.fq}"\n',
        encoding="utf-8",
        newline="\n",
    )
    runner = grim_at(bare_project_dir)
    runner.run("lock", check=False)
    result = runner.run("install", format="json", log_level="warn")
    rows = json.loads(result.stdout)["items"]
    assert rows[0]["status"] == "skipped", rows
    warnings = [line for line in result.stderr.splitlines() if "WARN" in line]
    assert len(warnings) == 1, result.stderr
    assert "[a-z][a-z0-9_-]*" in warnings[0] and "2fa-review" in warnings[0], warnings
    assert "no native target" not in result.stderr, result.stderr
    assert not (bare_project_dir / ".junie/agents").exists()

    item = runner.json("status")["items"][0]
    assert item["outputs"] == [], item
    assert item["outputs_pending"] == [], item
    assert item["clients_missing"] == [], item


def test_junie_agent_is_pending_until_the_next_install_writes_it(
    grim_at, bare_project_dir: Path, registry: str, unique_repo: str
) -> None:
    """The upgrade path: a record written before Junie hosted agents covers
    only the other clients. ``status`` names the Junie file under
    ``outputs_pending``, and the next ``install`` writes it and clears it."""
    ag = _junie_agent(unique_repo, "rev")
    config = bare_project_dir / "grimoire.toml"
    config.write_text(
        f'[options]\nclients = ["claude"]\n\n[agents]\nrev = "{ag.fq}"\n',
        encoding="utf-8",
        newline="\n",
    )
    runner = grim_at(bare_project_dir)
    runner.run("lock", check=False)
    runner.json("install")

    config.write_text(
        f'[options]\nclients = ["claude", "junie"]\n\n[agents]\nrev = "{ag.fq}"\n',
        encoding="utf-8",
        newline="\n",
    )
    pending = runner.json("status")["items"][0]["outputs_pending"]
    assert [p["client"] for p in pending] == ["junie"], pending
    assert Path(pending[0]["path"]).as_posix().endswith(".junie/agents/rev.md"), pending

    rows = runner.json("install")["items"]
    assert rows[0]["status"] in ("installed", "updated"), rows
    assert (bare_project_dir / ".junie/agents/rev.md").is_file()
    assert runner.json("status")["items"][0]["outputs_pending"] == []


# ---------------------------------------------------------------------------
# `[options.vendors.<name>].shared_skills` — the rendering opt-in
# ---------------------------------------------------------------------------


def _skill(unique_repo: str, name: str, metadata: str = ""):
    """A skill artifact. ``metadata`` injects frontmatter ``metadata:`` keys —
    pass a tool-namespaced one to force both renderers off the verbatim fast
    path, which is what makes a byte-identity assertion mean anything."""
    body = f"---\nname: {name}\ndescription: d\n{metadata}---\n# body\n"
    return make_artifact(
        f"{unique_repo}/{name}",
        "skill",
        {f"{name}/SKILL.md": body},
        tag="v1",
    )


def test_shared_skills_flips_a_cursor_skill_into_the_pool_and_back(
    grim_at, bare_project_dir: Path, registry: str, unique_repo: str
) -> None:
    """Both directions of the opt-in, end to end. Cursor installs natively at
    ``.cursor/skills/<name>``; setting ``shared_skills = true`` moves it to the
    shared ``.agents/skills/<name>`` pool and reaps the native copy; clearing
    the key moves it back and reaps the pooled copy. ``status`` stays
    ``installed`` throughout and ``uninstall`` round-trips."""
    sk = _skill(unique_repo, "flip-skill")
    native = bare_project_dir / ".cursor/skills/flip-skill"
    pool = bare_project_dir / ".agents/skills/flip-skill"
    config = bare_project_dir / "grimoire.toml"
    config.write_text(
        f'[options]\nclients = ["cursor"]\n\n[skills]\nflip-skill = "{sk.fq}"\n',
        encoding="utf-8",
        newline="\n",
    )
    runner = grim_at(bare_project_dir)
    runner.run("lock", check=False)
    runner.json("install")

    assert (native / "SKILL.md").is_file(), (
        "the resting layout is Cursor's own skills dir"
    )
    assert not pool.exists(), "nothing may reach the pool before the opt-in"

    # ── off → on ──────────────────────────────────────────────────────────
    runner.json("config", "set", "options.vendors.cursor.shared_skills", "true")
    rows = runner.json("install")["items"]
    assert all(r["status"] in ("installed", "unchanged", "updated") for r in rows), rows

    assert (pool / "SKILL.md").is_file(), "the opt-in must render into the shared pool"
    assert not native.exists(), (
        "the old native copy must be reaped, not left as a duplicate"
    )
    item = next(r for r in runner.json("status")["items"] if r["name"] == "flip-skill")
    assert item["state"] == "installed", item
    [output] = item["outputs"]
    assert output["client"] == "cursor"
    assert output["path"].replace("\\", "/").endswith(".agents/skills/flip-skill"), (
        output
    )
    assert not output.get("modified"), "a fresh migration must not report drift"

    # ── on → off ──────────────────────────────────────────────────────────
    runner.json("config", "unset", "options.vendors.cursor.shared_skills")
    runner.json("install")

    assert (native / "SKILL.md").is_file(), "clearing the key must move the skill home"
    assert not pool.exists(), "the pooled copy must be reaped on the reverse flip"
    item = next(r for r in runner.json("status")["items"] if r["name"] == "flip-skill")
    assert item["state"] == "installed", item
    assert (
        item["outputs"][0]["path"]
        .replace("\\", "/")
        .endswith(".cursor/skills/flip-skill")
    )

    runner.json("uninstall", "skill", "flip-skill")
    assert not native.exists() and not pool.exists()


def test_shared_skills_global_flip_reanchors_the_record(
    grim_binary: Path, grim_home: Path, registry: str, unique_repo: str
) -> None:
    """The global-scope half, where the recorded ANCHOR moves rather than just
    the relative path: ``cursor-root`` → ``agents-skills``.

    This is the case the pooled candidate anchor exists for. Without it
    ``from_target`` returns ``UnknownAnchor``, and at an unchanged pin
    ``output_at_current_layout`` reads that as "already current" — so the flip
    silently does nothing at all. Bump the pin too and the same error is
    propagated from the materialize loop, after the files are on disk."""
    sk = _skill(unique_repo, "glob-flip")
    (grim_home / "grimoire.toml").write_text(
        f'[skills]\nglob-flip = "{sk.fq}"\n', encoding="utf-8", newline="\n"
    )
    runner = GrimRunner(grim_binary, grim_home)
    runner.json("lock", "--global")
    runner.json("install", "--global", "--client", "cursor")

    native = runner.home / ".cursor/skills/glob-flip"
    pool = runner.home / ".agents/skills/glob-flip"
    state_path = grim_home / "state/global.json"
    assert (native / "SKILL.md").is_file()

    def anchors() -> list[str]:
        state = json.loads(state_path.read_text(encoding="utf-8"))
        [record] = [r for r in state["records"] if r["name"] == "glob-flip"]
        return [o["target"]["anchor"] for o in record["outputs"]]

    assert anchors() == ["cursor-root"], anchors()

    runner.json(
        "config", "set", "--global", "options.vendors.cursor.shared_skills", "true"
    )
    rows = runner.json("install", "--global", "--client", "cursor")["items"]
    assert all(r["status"] in ("installed", "unchanged", "updated") for r in rows), rows

    assert (pool / "SKILL.md").is_file(), (
        "global skills must land in $HOME/.agents/skills"
    )
    assert not native.exists(), "the stranded native copy must be reaped"
    assert anchors() == ["agents-skills"], f"the record must re-anchor, got {anchors()}"

    item = next(
        r
        for r in runner.json("status", "--global")["items"]
        if r["name"] == "glob-flip"
    )
    assert item["state"] == "installed", item

    runner.json("uninstall", "--global", "skill", "glob-flip")
    assert not pool.exists()


def test_shared_skills_flip_preserves_a_hand_edited_copy_and_warns(
    grim_at, bare_project_dir: Path, registry: str, unique_repo: str
) -> None:
    """ADR sub-decision A7-a. A copy the user edited is never deleted by the
    layout-migration reaper, so the flip leaves both files on disk — and
    because skill scanning is additive, the client would silently see the same
    skill twice. The warning is therefore mandatory and must name both
    absolute paths and the client.

    Driven through ``grim update``, not plain ``install``: a hand-edited
    recorded output trips the integrity gate first and returns ``Refused``."""
    sk = _skill(unique_repo, "edited-skill")
    native_doc = bare_project_dir / ".cursor/skills/edited-skill/SKILL.md"
    pool_doc = bare_project_dir / ".agents/skills/edited-skill/SKILL.md"
    (bare_project_dir / "grimoire.toml").write_text(
        f'[options]\nclients = ["cursor"]\n\n[skills]\nedited-skill = "{sk.fq}"\n',
        encoding="utf-8",
        newline="\n",
    )
    runner = grim_at(bare_project_dir)
    runner.run("lock", check=False)
    runner.json("install")
    assert native_doc.is_file()

    native_doc.write_text(
        "---\nname: edited-skill\ndescription: d\n---\n# MINE\n",
        encoding="utf-8",
        newline="\n",
    )
    runner.json("config", "set", "options.vendors.cursor.shared_skills", "true")

    result = runner.run("update", format="json", log_level="warn")
    assert pool_doc.is_file(), "the new pooled copy must still be written"
    assert native_doc.read_text(encoding="utf-8").endswith("# MINE\n"), (
        "a hand-edited copy at the old path must be preserved verbatim — never deleted"
    )
    stderr = result.stderr
    assert "edited-skill" in stderr and "preserved" in stderr, (
        f"the kept-modified warning is mandatory; got: {stderr!r}"
    )
    for path in (".cursor/skills/edited-skill", ".agents/skills/edited-skill"):
        assert path in stderr.replace("\\", "/"), (
            f"the warning must name both absolute paths ({path} missing); got: {stderr!r}"
        )
    assert "cursor" in stderr, (
        f"the warning must name the client that now sees both; got: {stderr!r}"
    )


def test_an_opted_in_client_joins_the_pool_refcount_without_clobbering_it(
    grim_at, bare_project_dir: Path, registry: str, unique_repo: str
) -> None:
    """An opted-in client becomes a first-class pool member: it shares the ONE
    physical directory with the vendors that pool natively, records its own
    output against it, and the refcount guard keeps the directory alive when
    one of them is dropped. Codex's recorded hash must survive Cursor joining
    — the byte-identical universal render is what makes that true, and it is
    why a vendor declaring ``skill_fields`` may never be pool-capable."""
    # A tool-namespaced metadata key forces BOTH renderers off the verbatim
    # fast path, so the byte-identity this test relies on is actually
    # exercised rather than trivially true for an untransformed document.
    sk = _skill(
        unique_repo, "join-skill", metadata="metadata:\n  claude.user-invocable: true\n"
    )
    pool = bare_project_dir / ".agents/skills/join-skill"
    config = bare_project_dir / "grimoire.toml"
    config.write_text(
        f'[options]\nclients = ["codex"]\n\n[skills]\njoin-skill = "{sk.fq}"\n',
        encoding="utf-8",
        newline="\n",
    )
    runner = grim_at(bare_project_dir)
    runner.run("lock", check=False)
    runner.json("install")
    assert (pool / "SKILL.md").is_file()

    # Cursor joins the same directory via the opt-in.
    config.write_text(
        '[options]\nclients = ["codex", "cursor"]\n\n'
        "[options.vendors.cursor]\nshared_skills = true\n\n"
        f'[skills]\njoin-skill = "{sk.fq}"\n',
        encoding="utf-8",
        newline="\n",
    )
    runner.json("install")

    item = next(r for r in runner.json("status")["items"] if r["name"] == "join-skill")
    assert {o["client"] for o in item["outputs"]} == {"codex", "cursor"}, item
    assert len({o["path"] for o in item["outputs"]}) == 1, (
        f"both clients must record the ONE shared dir: {item['outputs']}"
    )
    assert not any(o.get("modified") for o in item["outputs"]), (
        "a joining pool member must not invalidate the incumbent's content hash"
    )
    assert not (bare_project_dir / ".cursor/skills").exists(), (
        "an opted-in client must not also write its native skills dir"
    )

    # Dropping codex leaves the dir alive — cursor still references it.
    config.write_text(
        '[options]\nclients = ["cursor"]\n\n'
        "[options.vendors.cursor]\nshared_skills = true\n\n"
        f'[skills]\njoin-skill = "{sk.fq}"\n',
        encoding="utf-8",
        newline="\n",
    )
    row = next(r for r in runner.json("update")["items"] if r["name"] == "join-skill")
    assert "codex" in row.get("reaped_clients", []), row
    assert (pool / "SKILL.md").is_file(), (
        "the shared dir must survive while the opted-in client still references it"
    )

    runner.json("uninstall", "skill", "join-skill")
    assert not pool.exists(), "the last reference dropping must remove the shared dir"


def test_a_flip_refuses_to_clobber_a_hand_authored_file_at_the_new_path(
    grim_at, bare_project_dir: Path, registry: str, unique_repo: str
) -> None:
    """The untracked-clobber gate must survive a layout move.

    Regression: the gate keyed on *client* — "does this client have a record
    anywhere?" — while ``shared_skills`` lets the user move that client's
    destination. A client with a record at its native path therefore counted as
    tracked at the pool path it had never written, so the flip silently
    ``remove_path``-ed a hand-authored ``.agents/skills/<name>`` with no
    refusal, no warning, and no ``--force``. The byte-identical file with no
    record at all was correctly refused, which is the tell.

    The gate now compares the recorded ``(anchor, relative)`` pair against the
    one the current layout produces, so a moved destination is untracked until
    grim has actually written it."""
    sk = _skill(unique_repo, "clobber-skill")
    pool_doc = bare_project_dir / ".agents/skills/clobber-skill/SKILL.md"
    native_doc = bare_project_dir / ".cursor/skills/clobber-skill/SKILL.md"
    (bare_project_dir / "grimoire.toml").write_text(
        f'[options]\nclients = ["cursor"]\n\n[skills]\nclobber-skill = "{sk.fq}"\n',
        encoding="utf-8",
        newline="\n",
    )
    runner = grim_at(bare_project_dir)
    runner.run("lock", check=False)
    runner.json("install")
    assert native_doc.is_file()

    # A hand-authored skill of the same name already sitting in the pool —
    # exactly what a user who curates `.agents/skills` by hand would have.
    pool_doc.parent.mkdir(parents=True)
    pool_doc.write_text(
        "---\nname: clobber-skill\ndescription: hand written\n---\n# NOT GRIM'S\n",
        encoding="utf-8",
        newline="\n",
    )

    runner.json("config", "set", "options.vendors.cursor.shared_skills", "true")
    result = runner.run("install", format="json", check=False)
    assert result.returncode == 65, (
        f"flipping onto an untracked destination must be refused, got "
        f"{result.returncode}; {result.stderr}"
    )
    assert pool_doc.read_text(encoding="utf-8").endswith("# NOT GRIM'S\n"), (
        "the hand-authored file must survive the refusal untouched"
    )
    assert native_doc.is_file(), "the refusal must not have moved anything yet"

    # --force is the documented remedy, and it completes the migration.
    runner.json("install", "--force")
    assert "NOT GRIM'S" not in pool_doc.read_text(encoding="utf-8"), (
        "--force must overwrite as it always has"
    )
    assert not native_doc.parent.exists(), (
        "the forced flip still reaps the old native copy"
    )


def test_a_flip_does_not_refuse_a_pool_dir_a_sibling_client_already_records(
    grim_at, bare_project_dir: Path, registry: str, unique_repo: str
) -> None:
    """The other half of the untracked-clobber gate: a destination grim wrote
    for a SIBLING client, in this very record, is not untracked.

    The shared pool is one physical directory that every pool member records
    an output against, so keying "untracked" on the client alone would refuse
    grim's own directory the moment a flip and a content change land together
    — the only combination where the footprints differ and the gate actually
    fires."""
    repo = f"{unique_repo}/sibling-skill"
    v1 = make_artifact(
        repo,
        "skill",
        {
            "sibling-skill/SKILL.md": "---\nname: sibling-skill\ndescription: d\n---\n# v1\n"
        },
        tag="v1",
    )
    pool = bare_project_dir / ".agents/skills/sibling-skill"
    config = bare_project_dir / "grimoire.toml"
    # An explicit `false` keeps cursor native beside codex; unset, it would
    # auto-join the pool on the first install and there would be no flip.
    config.write_text(
        '[options]\nclients = ["codex", "cursor"]\n\n'
        "[options.vendors.cursor]\nshared_skills = false\n\n"
        f'[skills]\nsibling-skill = "{v1.fq}"\n',
        encoding="utf-8",
        newline="\n",
    )
    runner = grim_at(bare_project_dir)
    runner.run("lock", check=False)
    runner.json("install")
    assert (pool / "SKILL.md").read_text(encoding="utf-8").endswith("# v1\n")
    assert (bare_project_dir / ".cursor/skills/sibling-skill/SKILL.md").is_file()

    # New content AND the flip in one step: cursor's destination becomes the
    # pool dir codex owns, and the bytes there no longer match what this
    # install would write.
    v2 = make_artifact(
        repo,
        "skill",
        {
            "sibling-skill/SKILL.md": "---\nname: sibling-skill\ndescription: d\n---\n# v2\n"
        },
        tag="v2",
    )
    config.write_text(
        '[options]\nclients = ["codex", "cursor"]\n\n'
        "[options.vendors.cursor]\nshared_skills = true\n\n"
        f'[skills]\nsibling-skill = "{v2.fq}"\n',
        encoding="utf-8",
        newline="\n",
    )
    runner.run("lock", check=False)
    result = runner.run("install", format="json", check=False)
    assert result.returncode == 0, (
        "grim's own pool directory, recorded by a sibling client, must not be "
        f"treated as untracked; got {result.returncode}: {result.stderr}"
    )
    assert (pool / "SKILL.md").read_text(encoding="utf-8").endswith("# v2\n")
    # Asserted against the record, not `status`: the first install created
    # `.cursor/`, which makes detection non-empty, and `status` reconciles a
    # record against *detected* clients only — codex has no project marker
    # here and would be filtered out for reasons unrelated to this test.
    state = json.loads(
        (bare_project_dir / ".grimoire/state.json").read_text(encoding="utf-8")
    )
    [record] = [r for r in state["records"] if r["name"] == "sibling-skill"]
    assert {o["client"] for o in record["outputs"]} == {"codex", "cursor"}, record
    assert len({o["target"]["relative"] for o in record["outputs"]}) == 1, (
        f"both clients must record the ONE shared dir: {record['outputs']}"
    )
    assert not (bare_project_dir / ".cursor/skills/sibling-skill").exists(), (
        "cursor's old native copy must still be reaped"
    )


def test_a_flip_onto_a_live_symlink_refuses_instead_of_erroring(
    grim_at, bare_project_dir: Path, registry: str, unique_repo: str
) -> None:
    """A symlink where the flip lands must reach the forceable refusal, not a
    hard I/O error.

    ``footprint_hash`` stats with ``symlink_metadata``, so a symlink pointing
    at a *directory* is not ``is_dir()`` and gets hashed as a file — then the
    read follows it into the directory and fails ``EISDIR``, aborting the whole
    install with exit 74. A skill destination is a directory, so that is the
    ordinary shape here. The gate previously refused only a *dangling* link."""
    sk = _skill(unique_repo, "symlink-skill")
    native = bare_project_dir / ".cursor/skills/symlink-skill"
    pool = bare_project_dir / ".agents/skills"
    (bare_project_dir / "grimoire.toml").write_text(
        f'[options]\nclients = ["cursor"]\n\n[skills]\nsymlink-skill = "{sk.fq}"\n',
        encoding="utf-8",
        newline="\n",
    )
    runner = grim_at(bare_project_dir)
    runner.run("lock", check=False)
    runner.json("install")
    assert (native / "SKILL.md").is_file()

    pool.mkdir(parents=True)
    try:
        (pool / "symlink-skill").symlink_to(native, target_is_directory=True)
    except OSError as e:  # WinError 1314: symlinks need a privilege on Windows
        pytest.skip(f"cannot create a symlink here: {e}")

    runner.json("config", "set", "options.vendors.cursor.shared_skills", "true")
    result = runner.run("install", format="json", check=False)
    assert result.returncode == 65, (
        f"a live symlink at the destination must be a forceable refusal, not an "
        f"I/O error; got {result.returncode}: {result.stderr}"
    )
    assert (pool / "symlink-skill").is_symlink(), "the refusal must not touch the link"

    # --force unlinks the link itself and writes a real directory; the link
    # target is never followed into.
    runner.json("install", "--force")
    assert not (pool / "symlink-skill").is_symlink(), "--force must replace the link"
    assert (pool / "symlink-skill/SKILL.md").is_file()


# Droid and Kilo joined the pool roster 2026-09-27: both read `.agents/skills`
# at both scopes upstream, but render natively by default (the Warp shape).
# Cline joined the same day, source-verified against extension v4.1.21 / CLI
# v3.0.65: the CLI's shared SDK and the VS Code extension both scan the pool
# at both scopes, reversing the earlier "confirmed absence" reading.
POOL_OPT_IN_CLIENTS = [
    pytest.param("droid", ".factory", id="droid"),
    pytest.param("kilo", ".kilo", id="kilo"),
    pytest.param("cline", ".cline", id="cline"),
]


@pytest.mark.parametrize(("client", "native_root"), POOL_OPT_IN_CLIENTS)
def test_pool_reader_keeps_native_default_and_accepts_the_opt_in(
    grim_at,
    bare_project_dir: Path,
    registry: str,
    unique_repo: str,
    client: str,
    native_root: str,
) -> None:
    """Joining the roster is additive: the default layout is untouched, and a
    native install re-materializes as ``unchanged``, byte-identical and not
    modified. This proves idempotence of the default render, which stands in
    for upgrade self-heal because no default path or renderer changed. Only
    then does ``shared_skills = true`` — refused before 2026-09-27 — move the
    skill into the pool."""
    name = f"{client}-pool-skill"
    sk = _skill(unique_repo, name)
    native = bare_project_dir / native_root / "skills" / name
    pool = bare_project_dir / ".agents/skills" / name
    (bare_project_dir / "grimoire.toml").write_text(
        f'[options]\nclients = ["{client}"]\n\n[skills]\n{name} = "{sk.fq}"\n',
        encoding="utf-8",
        newline="\n",
    )
    runner = grim_at(bare_project_dir)
    runner.run("lock", check=False)
    runner.json("install")
    assert (native / "SKILL.md").is_file(), "pool-capable must not mean pool-by-default"
    assert not pool.exists()

    # The default render is unchanged by the roster change, so a native
    # install re-materializes as-is.
    before = (native / "SKILL.md").read_bytes()
    again = runner.json("install")["items"]
    assert all(r["status"] == "unchanged" for r in again), again
    assert (native / "SKILL.md").read_bytes() == before, (
        "the default render must be byte-identical"
    )
    item = next(r for r in runner.json("status")["items"] if r["name"] == name)
    assert item["state"] == "installed", item
    assert not any(o.get("modified") for o in item["outputs"]), item

    runner.json("config", "set", f"options.vendors.{client}.shared_skills", "true")
    rows = runner.json("install")["items"]
    assert all(r["status"] in ("installed", "unchanged", "updated") for r in rows), rows
    assert (pool / "SKILL.md").is_file(), "the opt-in must render into the shared pool"
    assert not native.exists(), "the native copy must be reaped"
    item = next(r for r in runner.json("status")["items"] if r["name"] == name)
    assert item["state"] == "installed", item
    [output] = item["outputs"]
    assert output["client"] == client
    assert output["path"].replace("\\", "/").endswith(f".agents/skills/{name}"), output
    assert not output.get("modified"), output


@pytest.mark.parametrize(("client", "native_root"), POOL_OPT_IN_CLIENTS)
def test_pool_reader_global_opt_in_reanchors_the_record(
    grim_binary: Path,
    grim_home: Path,
    registry: str,
    unique_repo: str,
    client: str,
    native_root: str,
) -> None:
    """Global half: both clients read ``~/.agents/skills`` upstream, so the
    opt-in must re-anchor ``<client>-root`` → ``agents-skills`` rather than
    fail with ``UnknownAnchor`` after the files are on disk."""
    name = f"{client}-glob-pool"
    sk = _skill(unique_repo, name)
    (grim_home / "grimoire.toml").write_text(
        f'[skills]\n{name} = "{sk.fq}"\n', encoding="utf-8", newline="\n"
    )
    runner = GrimRunner(grim_binary, grim_home)
    runner.json("lock", "--global")
    runner.json("install", "--global", "--client", client)

    native = runner.home / native_root / "skills" / name
    pool = runner.home / ".agents/skills" / name
    state_path = grim_home / "state/global.json"
    assert (native / "SKILL.md").is_file()

    def anchors() -> list[str]:
        state = json.loads(state_path.read_text(encoding="utf-8"))
        [record] = [r for r in state["records"] if r["name"] == name]
        return [o["target"]["anchor"] for o in record["outputs"]]

    assert anchors() == [f"{client}-root"], anchors()

    runner.json(
        "config", "set", "--global", f"options.vendors.{client}.shared_skills", "true"
    )
    rows = runner.json("install", "--global", "--client", client)["items"]
    assert all(r["status"] in ("installed", "unchanged", "updated") for r in rows), rows
    assert (pool / "SKILL.md").is_file(), (
        "global skills must land in $HOME/.agents/skills"
    )
    assert not native.exists(), "the native copy must be reaped"
    assert anchors() == ["agents-skills"], anchors()
    item = next(
        r for r in runner.json("status", "--global")["items"] if r["name"] == name
    )
    assert item["state"] == "installed", item


# ---------------------------------------------------------------------------
# Copilot pool-gap warning: shared_skills + a diverging COPILOT_HOME
# ---------------------------------------------------------------------------


def test_copilot_pool_gap_warns_on_install_and_on_a_later_already_installed_run(
    grim_binary: Path, grim_home: Path, registry: str, unique_repo: str
) -> None:
    """Copilot CLI stops scanning ``~/.agents/skills`` once its root diverges
    from ``$HOME/.copilot``, so a skill pooled via ``shared_skills`` may go
    unread. grim warns once per run when global scope, ``shared_skills`` for
    copilot, and a diverging ``COPILOT_HOME`` all hold — checked where the
    target is resolved, not inside the per-artifact integrity gate, so the
    warning survives a LATER, already-installed run too (the case the gate
    would otherwise short-circuit to ``AlreadyInstalled`` before ever
    reaching the old per-artifact check)."""
    name = "cp-pool-skill"
    sk = _skill(unique_repo, name)
    (grim_home / "grimoire.toml").write_text(
        f'[skills]\n{name} = "{sk.fq}"\n', encoding="utf-8", newline="\n"
    )
    runner = GrimRunner(grim_binary, grim_home)
    copilot_home = grim_home.parent / "copilot-home-diverged"
    runner.env["COPILOT_HOME"] = str(copilot_home)
    runner.json("lock", "--global")
    runner.json(
        "config", "set", "--global", "options.vendors.copilot.shared_skills", "true"
    )

    pool = runner.home / ".agents/skills" / name

    first = runner.run(
        "install", "--global", "--client", "copilot", format="json", log_level="warn"
    )
    assert (pool / "SKILL.md").is_file(), "the skill must still install into the pool"
    assert "shared_skills" in first.stderr and "copilot" in first.stderr, (
        f"first install must warn about the pool gap; got: {first.stderr!r}"
    )

    # Re-run on an already-installed skill: the integrity gate now returns
    # `AlreadyInstalled` and the materialize loop never runs, so this proves
    # the warning is decoupled from it (finding: the pre-fix check lived only
    # inside that loop and could never fire here).
    second = runner.run(
        "install", "--global", "--client", "copilot", format="json", log_level="warn"
    )
    assert json.loads(second.stdout)["items"][0]["status"] == "unchanged", second.stdout
    assert "shared_skills" in second.stderr and "copilot" in second.stderr, (
        f"a later already-installed run must still warn about the pool gap; got: {second.stderr!r}"
    )

    # `grim update` re-materializes through `install_all_with_progress`
    # directly, bypassing `install_and_persist` — the docs promise the
    # warning on `update` too (configuration.md, the COPILOT_HOME watchlist
    # row), so it must fire here as well. `--client copilot` mirrors the
    # install calls above: with COPILOT_HOME diverged, Copilot's native root
    # never materializes (skills route to the pool instead), so autodetect
    # alone would not select it.
    third = runner.run(
        "update", "--global", "--client", "copilot", format="json", log_level="warn"
    )
    assert "shared_skills" in third.stderr and "copilot" in third.stderr, (
        f"`grim update --global` must still warn about the pool gap; got: {third.stderr!r}"
    )


def test_copilot_pool_gap_warning_absent_without_a_diverging_copilot_home(
    grim_binary: Path, grim_home: Path, registry: str, unique_repo: str
) -> None:
    """Negative case: ``shared_skills`` alone is not enough — with
    ``COPILOT_HOME`` unset (resolves to the default ``$HOME/.copilot``),
    Copilot still scans the pool, so no warning is due."""
    name = "cp-pool-ok-skill"
    sk = _skill(unique_repo, name)
    (grim_home / "grimoire.toml").write_text(
        f'[skills]\n{name} = "{sk.fq}"\n', encoding="utf-8", newline="\n"
    )
    runner = GrimRunner(grim_binary, grim_home)
    runner.json("lock", "--global")
    runner.json(
        "config", "set", "--global", "options.vendors.copilot.shared_skills", "true"
    )

    pool = runner.home / ".agents/skills" / name

    result = runner.run(
        "install", "--global", "--client", "copilot", format="json", log_level="warn"
    )
    assert (pool / "SKILL.md").is_file()
    assert "shared_skills is set for copilot" not in result.stderr, (
        f"no divergence, so the pool-gap warning must not fire; got: {result.stderr!r}"
    )


# ---------------------------------------------------------------------------
# Auto-join: a pool reader beside a pool writer installs once (issue #262)
# ---------------------------------------------------------------------------


def test_opencode_beside_a_pool_writer_installs_a_global_skill_once(
    grim_binary: Path, grim_home: Path, registry: str, unique_repo: str
) -> None:
    """Issue #262: Codex writes ``~/.agents/skills`` unconditionally and
    OpenCode scans that pool too, so a native OpenCode copy is a duplicate
    OpenCode reports as ``duplicate skill name``. With both selected, the
    skill lands once, in the pool, recorded for both clients.

    Both clients are autodetected from the markers a real install leaves, as
    in the report, so ``status`` resolves the same pair install did."""
    name = "oc-codex-skill"
    sk = _skill(unique_repo, name)
    (grim_home / "grimoire.toml").write_text(
        f'[skills]\n{name} = "{sk.fq}"\n', encoding="utf-8", newline="\n"
    )
    runner = GrimRunner(grim_binary, grim_home)
    (runner.home / ".codex").mkdir(parents=True)
    opencode_config = runner.home / ".config/opencode/opencode.json"
    opencode_config.parent.mkdir(parents=True)
    opencode_config.write_text("{}\n", encoding="utf-8", newline="\n")
    runner.json("lock", "--global")
    rows = runner.json("install", "--global")["items"]
    assert all(r["status"] == "installed" for r in rows), rows

    pool = runner.home / ".agents/skills" / name
    native = runner.home / ".config/opencode/skills" / name
    assert (pool / "SKILL.md").is_file(), "the pool copy Codex reads must exist"
    assert not native.exists(), (
        "OpenCode reads the pool, so a native copy duplicates it"
    )

    item = next(
        r for r in runner.json("status", "--global")["items"] if r["name"] == name
    )
    assert item["state"] == "installed", item
    assert item["outputs_pending"] == [], item
    clients = sorted(o["client"] for o in item["outputs"])
    assert clients == ["codex", "opencode"], item
    for output in item["outputs"]:
        assert output["path"].replace("\\", "/").endswith(f".agents/skills/{name}"), (
            output
        )


def _pool_record(project: Path, name: str) -> dict[str, str]:
    """``client -> recorded relative path`` for ``name``, read from the state
    file so the assertion does not depend on which clients ``status`` detects."""
    state = json.loads((project / ".grimoire/state.json").read_text(encoding="utf-8"))
    [record] = [r for r in state["records"] if r["name"] == name]
    return {o["client"]: o["target"]["relative"] for o in record["outputs"]}


def _two_client_project(project: Path, name: str, ref: str, vendors: str = "") -> None:
    (project / ".codex").mkdir(exist_ok=True)
    (project / ".opencode").mkdir(exist_ok=True)
    (project / "grimoire.toml").write_text(
        f'[options]\nclients = ["opencode", "codex"]\n\n{vendors}[skills]\n{name} = "{ref}"\n',
        encoding="utf-8",
        newline="\n",
    )


def test_a_native_opencode_copy_from_an_older_grim_moves_into_the_pool(
    grim_at, bare_project_dir: Path, registry: str, unique_repo: str
) -> None:
    """Upgrade path for issue #262. ``shared_skills = false`` reproduces what
    every earlier grim wrote beside a pool writer: OpenCode recorded at its own
    ``.opencode/skills`` and Codex at the pool. Returning to the automatic
    layout moves OpenCode into the pool, reaps the native duplicate, and leaves
    ``status`` clean; ``uninstall`` then removes the one shared directory."""
    name = "oc-upgrade"
    sk = _skill(unique_repo, name)
    native = bare_project_dir / ".opencode/skills" / name
    pool = bare_project_dir / ".agents/skills" / name
    _two_client_project(
        bare_project_dir,
        name,
        sk.fq,
        "[options.vendors.opencode]\nshared_skills = false\n\n",
    )
    runner = grim_at(bare_project_dir)
    runner.run("lock", check=False)
    runner.json("install")
    assert (native / "SKILL.md").is_file() and (pool / "SKILL.md").is_file()
    assert (
        _pool_record(bare_project_dir, name)["opencode"] == f".opencode/skills/{name}"
    )

    _two_client_project(bare_project_dir, name, sk.fq)
    rows = runner.json("install")["items"]
    assert all(r["status"] in ("installed", "unchanged", "updated") for r in rows), rows
    assert (pool / "SKILL.md").is_file()
    assert not native.exists(), "the native duplicate must be reaped"
    assert set(_pool_record(bare_project_dir, name).values()) == {
        f".agents/skills/{name}"
    }

    item = next(r for r in runner.json("status")["items"] if r["name"] == name)
    assert item["state"] == "installed", item
    assert item["outputs_pending"] == [], item

    runner.json("uninstall", "skill", name)
    assert not pool.exists() and not native.exists()


def test_an_explicit_false_keeps_both_copies_without_pending_drift(
    grim_at, bare_project_dir: Path, registry: str, unique_repo: str
) -> None:
    """``shared_skills = false`` is the opt-out: OpenCode stays native beside
    Codex's pool copy, and ``status`` reports no pending move."""
    name = "oc-optout"
    sk = _skill(unique_repo, name)
    _two_client_project(
        bare_project_dir,
        name,
        sk.fq,
        "[options.vendors.opencode]\nshared_skills = false\n\n",
    )
    runner = grim_at(bare_project_dir)
    runner.run("lock", check=False)
    runner.json("install")
    assert (bare_project_dir / ".opencode/skills" / name / "SKILL.md").is_file()
    assert (bare_project_dir / ".agents/skills" / name / "SKILL.md").is_file()

    item = next(r for r in runner.json("status")["items"] if r["name"] == name)
    assert item["state"] == "installed", item
    assert item["outputs_pending"] == [], item
    again = runner.json("install")["items"]
    assert all(r["status"] == "unchanged" for r in again), again


def test_auto_join_preserves_an_edited_native_copy_and_warns(
    grim_at, bare_project_dir: Path, registry: str, unique_repo: str
) -> None:
    """The move into the pool never deletes a copy the user edited: the edit
    survives, the warning names both paths, and the run is not refused."""
    name = "oc-edited"
    sk = _skill(unique_repo, name)
    native_doc = bare_project_dir / ".opencode/skills" / name / "SKILL.md"
    _two_client_project(
        bare_project_dir,
        name,
        sk.fq,
        "[options.vendors.opencode]\nshared_skills = false\n\n",
    )
    runner = grim_at(bare_project_dir)
    runner.run("lock", check=False)
    runner.json("install")
    native_doc.write_text(
        f"---\nname: {name}\ndescription: d\n---\n# MINE\n",
        encoding="utf-8",
        newline="\n",
    )

    _two_client_project(bare_project_dir, name, sk.fq)
    result = runner.run("update", format="json", log_level="warn", check=False)
    assert result.returncode == 0, result.stderr
    assert native_doc.read_text(encoding="utf-8").endswith("# MINE\n"), (
        "an edited copy must never be deleted"
    )
    stderr = result.stderr.replace("\\", "/")
    assert "preserved" in stderr, stderr
    for path in (f".opencode/skills/{name}", f".agents/skills/{name}"):
        assert path in stderr, f"{path} missing from: {stderr!r}"


def test_dropping_the_pool_writer_never_leaves_two_copies(
    grim_at, bare_project_dir: Path, registry: str, unique_repo: str
) -> None:
    """Removing Codex from ``[options].clients`` converges OpenCode back to its
    native directory. Each ``update`` leaves exactly one copy on disk."""
    name = "oc-drop"
    sk = _skill(unique_repo, name)
    native = bare_project_dir / ".opencode/skills" / name
    pool = bare_project_dir / ".agents/skills" / name
    _two_client_project(bare_project_dir, name, sk.fq)
    runner = grim_at(bare_project_dir)
    runner.run("lock", check=False)
    runner.json("install")
    assert pool.is_dir() and not native.exists()

    (bare_project_dir / "grimoire.toml").write_text(
        f'[options]\nclients = ["opencode"]\n\n[skills]\n{name} = "{sk.fq}"\n',
        encoding="utf-8",
        newline="\n",
    )
    for _ in range(2):
        runner.json("update")
        assert native.is_dir() != pool.is_dir(), (
            f"exactly one copy must exist: native={native.is_dir()} pool={pool.is_dir()}"
        )
    assert native.is_dir() and not pool.exists(), (
        "OpenCode must end up native once Codex is gone"
    )
    assert _pool_record(bare_project_dir, name) == {
        "opencode": f".opencode/skills/{name}"
    }


def test_kilo_with_external_skills_disabled_stays_native(
    grim_at, bare_project_dir: Path, registry: str, unique_repo: str
) -> None:
    """Kilo does not scan the pool under ``KILO_DISABLE_EXTERNAL_SKILLS``, so a
    joined skill would be invisible to it: it keeps its native copy."""
    name = "kilo-gated"
    sk = _skill(unique_repo, name)
    (bare_project_dir / "grimoire.toml").write_text(
        f'[options]\nclients = ["kilo", "codex"]\n\n[skills]\n{name} = "{sk.fq}"\n',
        encoding="utf-8",
        newline="\n",
    )
    runner = grim_at(bare_project_dir)
    runner.env["KILO_DISABLE_EXTERNAL_SKILLS"] = "1"
    runner.run("lock", check=False)
    runner.json("install")
    assert (bare_project_dir / ".kilo/skills" / name / "SKILL.md").is_file()
    assert (bare_project_dir / ".agents/skills" / name / "SKILL.md").is_file()


def test_copilot_with_a_diverging_home_stays_native_at_global_scope(
    grim_binary: Path, grim_home: Path, registry: str, unique_repo: str
) -> None:
    """A diverging ``COPILOT_HOME`` stops Copilot scanning ``~/.agents/skills``,
    so its global skill stays under ``$COPILOT_HOME/skills``."""
    name = "cp-gated"
    sk = _skill(unique_repo, name)
    (grim_home / "grimoire.toml").write_text(
        f'[skills]\n{name} = "{sk.fq}"\n', encoding="utf-8", newline="\n"
    )
    runner = GrimRunner(grim_binary, grim_home)
    copilot_home = grim_home.parent / "copilot-home-diverged"
    runner.env["COPILOT_HOME"] = str(copilot_home)
    runner.json("lock", "--global")
    runner.json("install", "--global", "--client", "copilot,codex")
    assert (copilot_home / "skills" / name / "SKILL.md").is_file()
    assert (runner.home / ".agents/skills" / name / "SKILL.md").is_file()


def test_antigravity_and_opencode_share_one_project_pool_copy(
    grim_at, bare_project_dir: Path, registry: str, unique_repo: str
) -> None:
    """Antigravity writes the project pool, so OpenCode joins it there."""
    name = "ag-oc"
    sk = _skill(unique_repo, name)
    (bare_project_dir / "grimoire.toml").write_text(
        f'[skills]\n{name} = "{sk.fq}"\n', encoding="utf-8", newline="\n"
    )
    runner = grim_at(bare_project_dir)
    runner.run("lock", check=False)
    runner.json("install", "--client", "antigravity,opencode")
    assert (bare_project_dir / ".agents/skills" / name / "SKILL.md").is_file()
    assert not (bare_project_dir / ".opencode/skills" / name).exists()
    assert set(_pool_record(bare_project_dir, name).values()) == {
        f".agents/skills/{name}"
    }
