# SPDX-License-Identifier: Apache-2.0
# Copyright 2026 The Grimoire Authors
"""Acceptance tests for the `grim mcp` local STDIO server.

Drives the server over a real JSON-RPC-over-stdio handshake (the same wire
protocol an MCP client speaks) and asserts the advertised tool surface and
that a read tool's payload matches the equivalent `grim ... --format json`
output. The server ends the session on stdin EOF, so the driver holds stdin
open until every request in the batch is answered.
"""

from __future__ import annotations

import json
import uuid
from collections.abc import Callable
from pathlib import Path

from src.helpers import (
    make_artifact,
    make_description,
    make_gzip_artifact,
    paged_namespace,
)
from src.index_fixture import index_config, package, write_all_json
from src.registry import REGISTRY_HOST
from src.runner import GrimRunner
from src.stdio_drivers import drive_until_answered as _drive
from src.stdio_drivers import initialize as _initialize


def test_mcp_initialize_and_lists_read_tools(
    grim_at: Callable[[Path], GrimRunner], project_dir: Path
) -> None:
    (project_dir / "grimoire.toml").write_text(
        "[skills]\n", encoding="utf-8", newline="\n"
    )
    runner = grim_at(project_dir)

    responses = _drive(
        runner,
        project_dir,
        [
            _initialize(1),
            {"jsonrpc": "2.0", "method": "notifications/initialized"},
            {"jsonrpc": "2.0", "id": 2, "method": "tools/list"},
        ],
    )

    assert responses[1]["result"]["serverInfo"]["name"] == "grim"
    names = {t["name"] for t in responses[2]["result"]["tools"]}
    assert "grim_search" in names
    assert "grim_status" in names
    # Read-only by default: mutating tools are not advertised.
    assert not (names & {"grim_add", "grim_install", "grim_update", "grim_uninstall"})


def test_mcp_search_tool_matches_cli_json(
    grim_at: Callable[[Path], GrimRunner], project_dir: Path
) -> None:
    (project_dir / "grimoire.toml").write_text(
        "[skills]\n", encoding="utf-8", newline="\n"
    )
    runner = grim_at(project_dir)

    responses = _drive(
        runner,
        project_dir,
        [
            _initialize(1),
            {"jsonrpc": "2.0", "method": "notifications/initialized"},
            {
                "jsonrpc": "2.0",
                "id": 2,
                "method": "tools/call",
                "params": {"name": "grim_search", "arguments": {"query": "review"}},
            },
        ],
    )

    call = responses[2]["result"]
    assert call["isError"] is False
    mcp_payload = json.loads(call["content"][0]["text"])

    # The MCP tool reuses `command::search::run`, so its JSON equals the CLI's
    # `grim search --format json` output for the same scope/query.
    cli_payload = runner.json("--offline", "search", "review")
    assert mcp_payload == cli_payload


def test_mcp_status_tool_returns_payload(
    grim_at: Callable[[Path], GrimRunner], project_dir: Path
) -> None:
    """``grim_status`` MCP tool returns a valid payload matching ``grim status --format json``.

    Drives initialize + tools/call grim_status over stdio and asserts:
    - ``isError`` is ``False``
    - The content parses as a JSON array (the same shape ``grim status``
      emits)
    - The payload exactly equals what ``grim status --format json`` returns
      for the same scope (same GRIM_HOME, same project dir)

    Both the MCP server and the CLI route through ``command::status::run``,
    so they are one source of truth.
    """
    (project_dir / "grimoire.toml").write_text(
        "[skills]\n", encoding="utf-8", newline="\n"
    )
    runner = grim_at(project_dir)

    responses = _drive(
        runner,
        project_dir,
        [
            _initialize(1),
            {"jsonrpc": "2.0", "method": "notifications/initialized"},
            {
                "jsonrpc": "2.0",
                "id": 2,
                "method": "tools/call",
                "params": {"name": "grim_status", "arguments": {}},
            },
        ],
    )

    call = responses[2]["result"]
    assert call["isError"] is False, (
        f"grim_status tool must not return an error, got: {call!r}"
    )
    # Content is a JSON string wrapping the status array.
    mcp_payload = json.loads(call["content"][0]["text"])["items"]
    assert isinstance(mcp_payload, list), (
        f"grim_status payload must be a JSON array, got: {mcp_payload!r}"
    )

    # The MCP payload must exactly match the CLI's --format json output for
    # the same scope. Both go through command::status::run; one source of truth.
    cli_payload = runner.json("status")["items"]
    assert mcp_payload == cli_payload, (
        f"MCP grim_status payload must equal CLI grim status --format json;\n"
        f"  MCP: {mcp_payload!r}\n"
        f"  CLI: {cli_payload!r}"
    )


def test_mcp_describe_tool_matches_cli_json(
    grim_at: Callable[[Path], GrimRunner],
    project_dir: Path,
    registry: str,
    unique_repo: str,
) -> None:
    """``grim_describe`` MCP tool returns the same payload as
    ``grim describe --format json`` for the same reference. Both route
    through ``fetch::describe_artifact``; one source of truth. Needs the
    network (a manifest lookup), so the server runs non-offline."""
    repo = f"{unique_repo}/skills/mcp-desc"
    make_artifact(
        repo,
        "skill",
        {"mcp-desc/SKILL.md": "---\nname: mcp-desc\ndescription: d\n---\n# d\n"},
        tag="latest",
        annotations={"com.grimoire.replaced-by": "ghcr.io/acme/skills/mcp-desc-2"},
    )
    (project_dir / "grimoire.toml").write_text(
        "[skills]\n", encoding="utf-8", newline="\n"
    )
    runner = grim_at(project_dir)
    ref = f"{registry}/{repo}:latest"

    responses = _drive(
        runner,
        project_dir,
        [
            _initialize(1),
            {"jsonrpc": "2.0", "method": "notifications/initialized"},
            {
                "jsonrpc": "2.0",
                "id": 2,
                "method": "tools/call",
                "params": {"name": "grim_describe", "arguments": {"ref": ref}},
            },
        ],
        offline=False,
    )

    call = responses[2]["result"]
    assert call["isError"] is False, f"grim_describe must not error: {call!r}"
    mcp_payload = json.loads(call["content"][0]["text"])
    cli_payload = runner.json("describe", ref)
    assert mcp_payload == cli_payload, (
        "MCP grim_describe must equal CLI describe --format json"
    )
    assert mcp_payload["replaced_by"] == "ghcr.io/acme/skills/mcp-desc-2"

    # A gzip layer: MCP and CLI agree on `compression: "gzip"`.
    gz_repo = f"{unique_repo}/skills/mcp-desc-gz"
    make_gzip_artifact(
        gz_repo,
        "skill",
        {"mcp-desc-gz/SKILL.md": "---\nname: mcp-desc-gz\ndescription: d\n---\n# d\n"},
    )
    gz_ref = f"{registry}/{gz_repo}:latest"
    responses = _drive(
        runner,
        project_dir,
        [
            _initialize(1),
            {"jsonrpc": "2.0", "method": "notifications/initialized"},
            {
                "jsonrpc": "2.0",
                "id": 2,
                "method": "tools/call",
                "params": {"name": "grim_describe", "arguments": {"ref": gz_ref}},
            },
        ],
        offline=False,
    )
    gz_mcp = json.loads(responses[2]["result"]["content"][0]["text"])
    assert gz_mcp["compression"] == "gzip"
    assert gz_mcp["compression"] == runner.json("describe", gz_ref)["compression"]


def test_mcp_fetch_description_and_digest_only_match_cli(
    grim_at: Callable[[Path], GrimRunner],
    project_dir: Path,
    registry: str,
    unique_repo: str,
) -> None:
    """``grim_fetch`` accepts the new ``description`` / ``digest_only`` args and
    returns the same payloads as the equivalent CLI ``grim fetch`` calls — the
    tri-shaped outcome routes through one core (``fetch::fetch_outcome``), so
    MCP and CLI never drift. Needs the network (manifest + layer), so the
    server runs non-offline."""
    repo = f"{unique_repo}/skills/mcp-desc-fetch"
    make_artifact(
        repo,
        "skill",
        {
            "mcp-desc-fetch/SKILL.md": "---\nname: mcp-desc-fetch\ndescription: d\n---\n# d\n"
        },
        tag="latest",
    )
    make_description(
        repo,
        {
            "README.md": b"# Repo\n",
            "assets/logo.png": bytes([0x89, 0x50, 0x4E, 0x47, 0x00, 0xFF]),
        },
    )
    (project_dir / "grimoire.toml").write_text(
        "[skills]\n", encoding="utf-8", newline="\n"
    )
    runner = grim_at(project_dir)
    ref = f"{registry}/{repo}:latest"

    responses = _drive(
        runner,
        project_dir,
        [
            _initialize(1),
            {"jsonrpc": "2.0", "method": "notifications/initialized"},
            {
                "jsonrpc": "2.0",
                "id": 2,
                "method": "tools/call",
                "params": {
                    "name": "grim_fetch",
                    "arguments": {"ref": ref, "description": True},
                },
            },
            {
                "jsonrpc": "2.0",
                "id": 3,
                "method": "tools/call",
                "params": {
                    "name": "grim_fetch",
                    "arguments": {"ref": ref, "digest_only": True},
                },
            },
        ],
        offline=False,
    )

    desc_call = responses[2]["result"]
    assert desc_call["isError"] is False, (
        f"grim_fetch --description must not error: {desc_call!r}"
    )
    desc_payload = json.loads(desc_call["content"][0]["text"])
    assert desc_payload["kind"] == "desc"
    assert desc_payload == runner.json("fetch", ref, "--description"), (
        "MCP grim_fetch(description) must equal CLI fetch --description --format json"
    )

    probe_call = responses[3]["result"]
    assert probe_call["isError"] is False, (
        f"grim_fetch --digest-only must not error: {probe_call!r}"
    )
    probe_payload = json.loads(probe_call["content"][0]["text"])
    assert set(probe_payload) == {"ref", "digest"}
    assert probe_payload == runner.json("fetch", ref, "--digest-only"), (
        "MCP grim_fetch(digest_only) must equal CLI fetch --digest-only --format json"
    )


def test_mcp_allow_writes_gates_grim_render(
    grim_at: Callable[[Path], GrimRunner], project_dir: Path
) -> None:
    """Tool-surface change-detector: ``--allow-writes`` adds exactly ``grim_render``.

    Read-only mode advertises the three read tools; ``--allow-writes`` adds
    the one write tool. Calling ``grim_render`` without the flag must be a
    JSON-RPC error (rmcp ``disable_route`` hides AND rejects — advertising
    and enforcement cannot drift). When the tool surface changes again,
    update these sets deliberately.
    """
    (project_dir / "grimoire.toml").write_text(
        "[skills]\n", encoding="utf-8", newline="\n"
    )
    runner = grim_at(project_dir)

    list_request = [
        _initialize(1),
        {"jsonrpc": "2.0", "method": "notifications/initialized"},
        {"jsonrpc": "2.0", "id": 2, "method": "tools/list"},
    ]

    read_only = {"grim_search", "grim_status", "grim_fetch", "grim_describe"}

    read_only_responses = _drive(runner, project_dir, list_request, allow_writes=False)
    read_only_names = {t["name"] for t in read_only_responses[2]["result"]["tools"]}
    assert read_only_names == read_only, (
        f"read-only surface must be exactly {sorted(read_only)}, got {sorted(read_only_names)}"
    )

    allow_writes_responses = _drive(
        runner, project_dir, list_request, allow_writes=True
    )
    allow_writes_names = {
        t["name"] for t in allow_writes_responses[2]["result"]["tools"]
    }
    assert allow_writes_names == read_only | {"grim_render"}, (
        f"--allow-writes must add exactly grim_render, got {sorted(allow_writes_names)}"
    )

    # Calling the gated tool without the flag is a JSON-RPC error, not a
    # silent success.
    call_request = [
        _initialize(1),
        {"jsonrpc": "2.0", "method": "notifications/initialized"},
        {
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {
                "name": "grim_render",
                "arguments": {
                    "ref": "skills/x",
                    "vendor": "claude",
                    "dest_dir": str(project_dir / "out"),
                },
            },
        },
    ]
    responses = _drive(runner, project_dir, call_request, allow_writes=False)
    msg = responses[2]
    assert "error" in msg or msg["result"].get("isError") is True, (
        f"grim_render without --allow-writes must be rejected, got: {msg!r}"
    )
    assert not (project_dir / "out").exists(), (
        "the gated call must not touch the filesystem"
    )


def test_mcp_search_ignores_agent_supplied_registry(
    grim_at: Callable[[Path], GrimRunner], project_dir: Path
) -> None:
    """An agent-supplied ``registry`` argument is inert (CWE-918 boundary).

    ``grim_search`` deliberately exposes no per-call registry override — the
    server browses only its configured registry set. A prompt-injected agent
    that adds a ``registry`` pointing at an unconfigured host must not be able
    to redirect the browse: the extra argument is harmlessly ignored, so the
    result is identical to a call without it.
    """
    (project_dir / "grimoire.toml").write_text(
        "[skills]\n", encoding="utf-8", newline="\n"
    )
    runner = grim_at(project_dir)

    def _search(arguments: dict) -> dict:
        responses = _drive(
            runner,
            project_dir,
            [
                _initialize(1),
                {"jsonrpc": "2.0", "method": "notifications/initialized"},
                {
                    "jsonrpc": "2.0",
                    "id": 2,
                    "method": "tools/call",
                    "params": {"name": "grim_search", "arguments": arguments},
                },
            ],
        )
        return responses[2]["result"]

    baseline = _search({"query": "review"})
    injected = _search({"query": "review", "registry": "evil.example.com"})

    # The injected registry must not turn into an error that reveals a reach
    # to the unconfigured host, and must not change the result: the field is
    # simply not part of the tool's input surface.
    assert injected["isError"] is False, (
        f"an extra registry arg must be ignored, not error; got: {injected!r}"
    )
    assert injected["content"][0]["text"] == baseline["content"][0]["text"], (
        "an agent-supplied registry must have no effect on the browse result"
    )


def test_mcp_status_default_call_leaves_checked_false(
    grim_at: Callable[[Path], GrimRunner], project_dir: Path
) -> None:
    """Default ``grim_status`` call (no ``check`` argument) is unchanged: the
    top-level ``checked`` stays ``false``. The new ``check`` arg defaults
    off, so an existing harness that never sends it keeps behaving exactly
    as before.
    """
    (project_dir / "grimoire.toml").write_text(
        "[skills]\n", encoding="utf-8", newline="\n"
    )
    runner = grim_at(project_dir)

    responses = _drive(
        runner,
        project_dir,
        [
            _initialize(1),
            {"jsonrpc": "2.0", "method": "notifications/initialized"},
            {
                "jsonrpc": "2.0",
                "id": 2,
                "method": "tools/call",
                "params": {"name": "grim_status", "arguments": {}},
            },
        ],
    )

    call = responses[2]["result"]
    assert call["isError"] is False, f"grim_status must not error: {call!r}"
    payload = json.loads(call["content"][0]["text"])
    assert payload["checked"] is False, (
        f"default call must leave checked false, got: {payload!r}"
    )


def test_mcp_status_check_true_forwards_to_command_status_run(
    grim_at: Callable[[Path], GrimRunner],
    project_dir: Path,
    registry: str,
    unique_repo: str,
) -> None:
    """``{"check": true}`` forwards to ``command::status::run``'s live
    catalog re-check (issue #43), same as CLI ``grim status --check``: the
    top-level ``checked`` flips to ``true`` and the matching row picks up
    ``deprecated`` / ``replaced_by`` / ``update_available`` from a fresh
    registry lookup. Needs the network, so the server runs non-offline; the
    registry is declared directly in ``grimoire.toml`` (scoped to this
    test's throwaway namespace) since the MCP tool exposes no per-call
    registry override.
    """
    repo = f"{unique_repo}/old-skill"
    make_artifact(
        repo,
        "skill",
        {"old-skill/SKILL.md": "---\nname: old-skill\n---\n# old\n"},
        tag="stable",
        annotations={
            "com.grimoire.deprecated": "use new-skill instead",
            "com.grimoire.replaced-by": "ghcr.io/acme/new-skill",
        },
    )
    (project_dir / "grimoire.toml").write_text(
        f"[[registries]]\n"
        f'alias = "reg"\n'
        f'oci = "{REGISTRY_HOST}/{unique_repo}"\n'
        f"default = true\n"
        f"\n"
        f"[skills]\n"
        f'old-skill = "{REGISTRY_HOST}/{repo}:stable"\n',
        encoding="utf-8",
        newline="\n",
    )
    runner = grim_at(project_dir)
    runner.run("lock", check=False)

    responses = _drive(
        runner,
        project_dir,
        [
            _initialize(1),
            {"jsonrpc": "2.0", "method": "notifications/initialized"},
            {
                "jsonrpc": "2.0",
                "id": 2,
                "method": "tools/call",
                "params": {"name": "grim_status", "arguments": {"check": True}},
            },
        ],
        offline=False,
    )

    call = responses[2]["result"]
    assert call["isError"] is False, f"grim_status --check must not error: {call!r}"
    mcp_payload = json.loads(call["content"][0]["text"])
    assert mcp_payload["checked"] is True, (
        f"check:true must flip checked, got: {mcp_payload!r}"
    )

    cli_payload = runner.json("status", "--check")
    assert mcp_payload == cli_payload, (
        "MCP grim_status(check=true) must equal CLI status --check --format json;\n"
        f"  MCP: {mcp_payload!r}\n  CLI: {cli_payload!r}"
    )

    row = next(r for r in mcp_payload["items"] if r["name"] == "old-skill")
    assert row["deprecated"] == "use new-skill instead"
    assert row["replaced_by"] == "ghcr.io/acme/new-skill"
    assert row["update_available"] is False


def _call_status(runner: GrimRunner, cwd: Path, arguments: dict) -> list:
    """Drive one offline ``grim_status`` tool call, return the parsed payload."""
    responses = _drive(
        runner,
        cwd,
        [
            _initialize(1),
            {"jsonrpc": "2.0", "method": "notifications/initialized"},
            {
                "jsonrpc": "2.0",
                "id": 2,
                "method": "tools/call",
                "params": {"name": "grim_status", "arguments": arguments},
            },
        ],
    )
    call = responses[2]["result"]
    assert call["isError"] is False, f"grim_status must not error, got: {call!r}"
    payload = json.loads(call["content"][0]["text"])["items"]
    assert isinstance(payload, list), (
        f"grim_status payload must be a JSON array, got {payload!r}"
    )
    return payload


def test_mcp_status_config_param_redirects_scope(
    grim_at: Callable[[Path], GrimRunner], project_dir: Path, tmp_path: Path
) -> None:
    """A per-call ``config`` redirects the tool to another project's scope.

    The server runs in project A (empty declaration); the tool call names
    project B's config, which declares a skill. The payload must equal the
    CLI's ``grim status --config B/grimoire.toml`` output — B's declared
    skill, not A's empty set.
    """
    (project_dir / "grimoire.toml").write_text(
        "[skills]\n", encoding="utf-8", newline="\n"
    )
    other = tmp_path / "other-project"
    other.mkdir()
    other_cfg = other / "grimoire.toml"
    other_cfg.write_text(
        f'[skills]\nredirected = "{REGISTRY_HOST}/grim-test/redirected:latest"\n',
        encoding="utf-8",
        newline="\n",
    )
    runner = grim_at(project_dir)

    payload = _call_status(runner, project_dir, {"config": str(other_cfg)})

    cli_payload = runner.json("status", "--config", str(other_cfg))["items"]
    assert payload == cli_payload, (
        f"MCP grim_status with config param must equal CLI --config output;\n"
        f"  MCP: {payload!r}\n  CLI: {cli_payload!r}"
    )
    names = {row.get("name") for row in payload}
    assert "redirected" in names, (
        f"expected project B's declared skill, got: {payload!r}"
    )


def test_mcp_status_workspace_param_walks_up(
    grim_at: Callable[[Path], GrimRunner], project_dir: Path, tmp_path: Path
) -> None:
    """A per-call ``workspace`` seeds the project-config walk-up.

    The seed points at a nested directory of project B; the walk-up must
    find B's config at the ancestor — while the server's own cwd (project A)
    declares nothing.
    """
    (project_dir / "grimoire.toml").write_text(
        "[skills]\n", encoding="utf-8", newline="\n"
    )
    other = tmp_path / "other-project"
    nested = other / "src" / "deep"
    nested.mkdir(parents=True)
    (other / "grimoire.toml").write_text(
        f'[skills]\nwalked-up = "{REGISTRY_HOST}/grim-test/walked-up:latest"\n',
        encoding="utf-8",
        newline="\n",
    )
    runner = grim_at(project_dir)

    payload = _call_status(runner, project_dir, {"workspace": str(nested)})

    names = {row.get("name") for row in payload}
    assert "walked-up" in names, (
        f"workspace seed must walk up to project B's config, got: {payload!r}"
    )


def test_mcp_status_global_param_selects_global_scope(
    grim_at: Callable[[Path], GrimRunner], project_dir: Path, grim_home: Path
) -> None:
    """``{"global": true}`` selects the global scope, matching the CLI's ``--global``."""
    (project_dir / "grimoire.toml").write_text(
        "[skills]\n", encoding="utf-8", newline="\n"
    )
    (grim_home / "grimoire.toml").write_text(
        f'[skills]\nglobal-skill = "{REGISTRY_HOST}/grim-test/global-skill:latest"\n',
        encoding="utf-8",
        newline="\n",
    )
    runner = grim_at(project_dir)

    payload = _call_status(runner, project_dir, {"global": True})

    cli_payload = runner.json("status", "--global")["items"]
    assert payload == cli_payload, (
        f"MCP grim_status with global param must equal CLI --global output;\n"
        f"  MCP: {payload!r}\n  CLI: {cli_payload!r}"
    )
    names = {row.get("name") for row in payload}
    assert "global-skill" in names, f"expected the global declaration, got: {payload!r}"


def test_mcp_launch_scope_flags_removed(
    grim_at: Callable[[Path], GrimRunner], project_dir: Path
) -> None:
    """``grim mcp --global`` / ``--config`` are gone: unknown flag ⇒ exit 64.

    Scope moved into the per-tool-call parameters (v2, breaking); the launch
    flags must fail parse so stale harness configs surface loudly instead of
    silently pinning a scope that no longer exists.
    """
    (project_dir / "grimoire.toml").write_text(
        "[skills]\n", encoding="utf-8", newline="\n"
    )
    runner = grim_at(project_dir)

    for flag in (["--global"], ["--config", str(project_dir / "grimoire.toml")]):
        result = runner.plain("mcp", *flag, check=False)
        assert result.returncode == 64, (
            f"grim mcp {' '.join(flag)} must exit 64 (usage error), "
            f"got {result.returncode}: {result.stderr}"
        )


def _two_registry_config(project_dir: Path, ns1: str, ns2: str) -> None:
    """Write a grimoire.toml declaring two ``[[registries]]`` (two namespaces).

    Mirrors ``test_registries.py::_two_namespace_config``: the shared
    ``localhost:5000`` registry stands in for two independent registries via
    two distinct namespace prefixes declared as two ``[[registries]]`` entries.
    """
    (project_dir / "grimoire.toml").write_text(
        f"[[registries]]\n"
        f'alias = "reg1"\n'
        f'oci = "{REGISTRY_HOST}/{ns1}"\n'
        f"default = true\n"
        f"\n"
        f"[[registries]]\n"
        f'alias = "reg2"\n'
        f'oci = "{REGISTRY_HOST}/{ns2}"\n'
        f"\n"
        f"[skills]\n"
        f"\n"
        f"[rules]\n",
        encoding="utf-8",
        newline="\n",
    )


def _call_search(runner: GrimRunner, project_dir: Path, arguments: dict) -> dict:
    """Drive a live (non-offline) ``grim_search`` tool call, return its result.

    Asserts that the MCP server emitted a response for the ``tools/call``
    request (id=2) and that the response carries a ``"result"`` field (not an
    error object).  Both assertions produce a descriptive failure message so
    that test failures are diagnosable without diving into raw protocol bytes.
    """
    responses = _drive(
        runner,
        project_dir,
        [
            _initialize(1),
            {"jsonrpc": "2.0", "method": "notifications/initialized"},
            {
                "jsonrpc": "2.0",
                "id": 2,
                "method": "tools/call",
                "params": {"name": "grim_search", "arguments": arguments},
            },
        ],
        offline=False,
    )
    assert 2 in responses, (
        f"grim mcp did not emit a response for the tools/call request (id=2); "
        f"received response ids: {sorted(responses)}. "
        f"This can indicate a subprocess timeout or an unhandled server crash."
    )
    msg = responses[2]
    assert "result" in msg, (
        f"grim mcp returned a JSON-RPC error for the tools/call request (id=2) "
        f"instead of a result: {msg.get('error', msg)!r}"
    )
    return msg["result"]


def test_mcp_search_browses_all_declared_registries(
    grim_at: Callable[[Path], GrimRunner], project_dir: Path, registry: str
) -> None:
    """``grim_search`` browses ALL declared ``[[registries]]``, like the CLI.

    The MCP tool sets ``registry: None`` and routes through the shared
    ``command::search::run`` -> ``registries_for_scope`` seam, so a project
    declaring two ``[[registries]]`` makes the tool surface artifacts from
    BOTH. This pins the MCP path of the multi-registry feature (the CLI path
    is covered by ``test_registries.py``); a regression that defaulted the MCP
    browse to a single registry would surface here.

    Driven non-offline with ``refresh: true`` so the server performs a real
    walk of both registries from a cold per-test cache.
    """
    ns1 = f"grim-test/{uuid.uuid4().hex[:12]}"
    ns2 = f"grim-test/{uuid.uuid4().hex[:12]}"

    make_artifact(
        f"{ns1}/mcp-skill-ns1",
        "skill",
        {
            "mcp-skill-ns1/SKILL.md": "---\nname: mcp-skill-ns1\ndescription: from ns1\n---\n# S1\n"
        },
        tag="latest",
        annotations={"org.opencontainers.image.description": "Skill from namespace 1"},
    )
    make_artifact(
        f"{ns2}/mcp-rule-ns2",
        "rule",
        {"mcp-rule-ns2.md": "---\npaths: ['**/*.rs']\n---\n# R2\n"},
        tag="latest",
        annotations={"org.opencontainers.image.description": "Rule from namespace 2"},
    )

    _two_registry_config(project_dir, ns1, ns2)
    runner = grim_at(project_dir)

    call = _call_search(runner, project_dir, {"refresh": True})
    assert call["isError"] is False, (
        f"multi-registry grim_search must not error, got: {call!r}"
    )
    rows = json.loads(call["content"][0]["text"])["items"]
    assert isinstance(rows, list), (
        f"grim_search payload must be a JSON array, got {rows!r}"
    )

    repos = [r.get("repo", "") for r in rows]
    assert any("mcp-skill-ns1" in repo for repo in repos), (
        f"grim_search must surface the artifact from registry 1 (reg1), got repos: {repos}"
    )
    assert any("mcp-rule-ns2" in repo for repo in repos), (
        f"grim_search must surface the artifact from registry 2 (reg2), got repos: {repos}"
    )


def test_mcp_search_partial_registry_failure_degrades(
    grim_at: Callable[[Path], GrimRunner], project_dir: Path, registry: str
) -> None:
    """A single unreachable ``[[registries]]`` entry must not error the tool.

    With two registries declared — one reachable, one pointing at a dead port
    — ``grim_search`` degrades the unreachable registry to an empty group and
    still returns the reachable registry's rows. The tool result must report
    ``isError: false`` (the per-registry failure never propagates), matching
    the CLI's exit-0 contract in ``test_registries.py``.
    """
    ns_good = f"grim-test/{uuid.uuid4().hex[:12]}"

    (project_dir / "grimoire.toml").write_text(
        f"[[registries]]\n"
        f'alias = "good"\n'
        f'oci = "{REGISTRY_HOST}/{ns_good}"\n'
        f"default = true\n"
        f"\n"
        f"[[registries]]\n"
        f'alias = "bad"\n'
        f'oci = "localhost:9999/grim-test/unreachable"\n'
        f"\n"
        f"[skills]\n"
        f"\n"
        f"[rules]\n",
        encoding="utf-8",
        newline="\n",
    )
    runner = grim_at(project_dir)

    make_artifact(
        f"{ns_good}/mcp-reachable",
        "skill",
        {
            "mcp-reachable/SKILL.md": "---\nname: mcp-reachable\ndescription: works\n---\n# OK\n"
        },
        tag="latest",
    )

    call = _call_search(runner, project_dir, {"refresh": True})
    assert call["isError"] is False, (
        f"grim_search must not error when one registry is unreachable, got: {call!r}"
    )
    rows = json.loads(call["content"][0]["text"])["items"]
    assert isinstance(rows, list), (
        f"grim_search payload must be a JSON array, got {rows!r}"
    )

    repos = [r.get("repo", "") for r in rows]
    assert any("mcp-reachable" in repo for repo in repos), (
        f"grim_search must still surface the reachable registry's artifact, got repos: {repos}"
    )


def test_mcp_search_limit_matches_cli_json(
    grim_at: Callable[[Path], GrimRunner], project_dir: Path, http_index
) -> None:
    """``grim_search`` takes the CLI's ``--limit``: it caps ``items`` and
    reports ``total``/``truncated`` exactly as ``grim search --limit`` does."""
    root, base = http_index
    write_all_json(
        root,
        [
            package(f"pkg-{i}", "skill", f"ghcr.io/acme/skills/pkg-{i}", "Helper")
            for i in range(3)
        ],
    )
    index_config(project_dir, base)
    runner = grim_at(project_dir)

    call = _call_search(runner, project_dir, {"refresh": True, "limit": 1})
    assert call["isError"] is False, (
        f"grim_search with a limit must not error, got: {call!r}"
    )
    mcp_payload = json.loads(call["content"][0]["text"])

    assert len(mcp_payload["items"]) == 1, (
        f"limit must cap items; got {mcp_payload['items']}"
    )
    assert mcp_payload["total"] == 3
    assert mcp_payload["truncated"] is True
    assert mcp_payload == runner.json("search", "--refresh", "--limit", "1")


def test_mcp_search_offset_matches_cli_json(
    grim_at: Callable[[Path], GrimRunner], project_dir: Path, http_index
) -> None:
    """``grim_search`` takes the CLI's ``--offset``: with ``limit`` it pages
    exactly as ``grim search --offset N --limit M`` does, byte for byte."""
    root, base = http_index
    write_all_json(
        root,
        [
            package(f"pkg-{i}", "skill", f"ghcr.io/acme/skills/pkg-{i}", "Helper")
            for i in range(5)
        ],
    )
    index_config(project_dir, base)
    runner = grim_at(project_dir)

    call = _call_search(runner, project_dir, {"refresh": True, "offset": 2, "limit": 2})
    assert call["isError"] is False, (
        f"grim_search with an offset must not error, got: {call!r}"
    )
    mcp_payload = json.loads(call["content"][0]["text"])

    assert [r["repo"] for r in mcp_payload["items"]] == [
        "ghcr.io/acme/skills/pkg-2",
        "ghcr.io/acme/skills/pkg-3",
    ]
    assert mcp_payload["total"] == 5
    assert mcp_payload["truncated"] is True
    assert mcp_payload == runner.json(
        "search", "--refresh", "--offset", "2", "--limit", "2"
    )

    past = _call_search(runner, project_dir, {"refresh": True, "offset": 99})
    assert past["isError"] is False
    empty = json.loads(past["content"][0]["text"])
    assert empty["items"] == [] and empty["total"] == 5


def test_mcp_search_rejects_a_negative_or_non_integer_offset(
    grim_at: Callable[[Path], GrimRunner], project_dir: Path, http_index
) -> None:
    root, base = http_index
    write_all_json(root, [package("one", "skill", "ghcr.io/acme/skills/one", "First")])
    index_config(project_dir, base)
    runner = grim_at(project_dir)

    for bad in (-1, 1.5, "ten"):
        responses = _drive(
            runner,
            project_dir,
            [
                _initialize(1),
                {"jsonrpc": "2.0", "method": "notifications/initialized"},
                {
                    "jsonrpc": "2.0",
                    "id": 2,
                    "method": "tools/call",
                    "params": {
                        "name": "grim_search",
                        "arguments": {"refresh": True, "offset": bad},
                    },
                },
            ],
            offline=False,
        )
        reply = responses[2]
        failed = "error" in reply or reply.get("result", {}).get("isError") is True
        assert failed, (
            f"offset {bad!r} must be an invalid-params failure, got: {reply!r}"
        )


def test_grim_search_pages_an_oci_scope_like_the_cli(
    grim_at: Callable[[Path], GrimRunner], project_dir: Path, registry: str
) -> None:
    """``grim_search`` offset/limit over a configured ``oci`` source (not an
    index) return the CLI's pages byte for byte."""
    ns = paged_namespace(150)
    (project_dir / "grimoire.toml").write_text(
        f'[[registries]]\nalias = "reg"\noci = "{REGISTRY_HOST}/{ns}"\n\n[skills]\n\n[rules]\n',
        encoding="utf-8",
        newline="\n",
    )
    runner = grim_at(project_dir)

    seen: list[str] = []
    for offset, limit in ((0, 100), (100, 100)):
        call = _call_search(
            runner, project_dir, {"refresh": True, "offset": offset, "limit": limit}
        )
        assert call["isError"] is False, f"oci page at {offset} errored: {call!r}"
        payload = json.loads(call["content"][0]["text"])
        assert payload == runner.json(
            "search", "--refresh", "--offset", str(offset), "--limit", str(limit)
        )
        assert payload["total"] == 150
        seen += [r["repo"] for r in payload["items"]]

    assert len(seen) == 150 and len(set(seen)) == 150


def test_mcp_search_kind_argument_filters(
    grim_at: Callable[[Path], GrimRunner], project_dir: Path, registry: str
) -> None:
    """``grim_search`` with ``kind: ["agent"]`` returns agents only."""
    ns1 = f"grim-test/{uuid.uuid4().hex[:12]}"
    ns2 = f"grim-test/{uuid.uuid4().hex[:12]}"

    make_artifact(
        f"{ns1}/mcp-kind-agent",
        "agent",
        {
            "mcp-kind-agent.md": "---\nname: mcp-kind-agent\ndescription: An agent.\nmodel: sonnet\n---\n# A\n"
        },
        tag="latest",
    )
    make_artifact(
        f"{ns2}/mcp-kind-rule",
        "rule",
        {"mcp-kind-rule.md": "---\npaths: ['**/*.rs']\n---\n# R\n"},
        tag="latest",
    )

    _two_registry_config(project_dir, ns1, ns2)
    runner = grim_at(project_dir)

    call = _call_search(runner, project_dir, {"kind": ["agent"], "refresh": True})
    assert call["isError"] is False, (
        f"kind-filtered grim_search must not error, got: {call!r}"
    )
    rows = json.loads(call["content"][0]["text"])["items"]
    assert rows, "the agent must be returned"
    assert all(r["kind"] == "agent" for r in rows), rows


def test_mcp_initialize_declares_the_tools_capability(
    grim_at: Callable[[Path], GrimRunner], project_dir: Path
) -> None:
    (project_dir / "grimoire.toml").write_text(
        "[skills]\n", encoding="utf-8", newline="\n"
    )
    runner = grim_at(project_dir)

    responses = _drive(runner, project_dir, [_initialize(1)])

    capabilities = responses[1]["result"]["capabilities"]
    assert "tools" in capabilities, capabilities
    assert not (capabilities.keys() - {"tools"}), capabilities
