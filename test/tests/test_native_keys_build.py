# SPDX-License-Identifier: Apache-2.0
# Copyright 2026 The Grimoire Authors
"""``native.<client>.<field>`` metadata keys at build time.

``grim build``, ``grim release``, ``grim publish`` (dry run included) and a dev
install share one scan: a malformed native key exits 65 with the error text of
the key grammar, and a well-formed one is listed in ``native_fields`` and on
stderr (plain output only), sorted by the raw metadata key.
"""

from __future__ import annotations

import json
import urllib.error
from pathlib import Path

import pytest
from src.helpers import write_config
from src.registry import list_tags

KINDS = ("skill", "rule", "agent")
NAME = "nk-art"


def _write(p: Path, body: str) -> None:
    p.parent.mkdir(parents=True, exist_ok=True)
    p.write_text(body, encoding="utf-8", newline="\n")


def _metadata(entries: dict[str, str]) -> str:
    """A ``metadata:`` block; JSON strings are valid YAML double-quoted scalars."""
    lines = ["metadata:"] + [f"  {key}: {json.dumps(v)}" for key, v in entries.items()]
    return "\n".join(lines) + "\n"


def _source(root: Path, kind: str, entries: dict[str, str]) -> Path:
    """Write one artifact of ``kind`` carrying ``entries`` and return its path."""
    meta = _metadata(entries) if entries else ""
    if kind == "skill":
        path = root / "skills" / NAME
        _write(
            path / "SKILL.md",
            f"---\nname: {NAME}\ndescription: A skill.\n{meta}---\n# {NAME}\n",
        )
    elif kind == "rule":
        path = root / "rules" / f"{NAME}.md"
        _write(path, f"---\npaths: ['**/*.md']\n{meta}---\n# {NAME}\nBody.\n")
    else:
        path = root / "agents" / f"{NAME}.md"
        _write(
            path, f"---\nname: {NAME}\ndescription: An agent.\n{meta}---\nYou help.\n"
        )
    return path


def _kind_args(kind: str) -> tuple[str, ...]:
    return ("--kind", kind) if kind != "skill" else ()


def _publish_manifest(root: Path, registry: str, prefix: str, kind: str) -> Path:
    table = {"skill": "skills", "rule": "rules", "agent": "agents"}[kind]
    manifest = root / "publish.toml"
    # A manifest `registry` is a bare host; the repository is the entry name.
    _write(
        manifest,
        f'registry = "{registry}"\n\n[{table}.{NAME}]\nversion = "0.1.0"\n',
    )
    return manifest


# Each refusal: the metadata key, its value, and the fragment of the error text.
E1 = ("native.opencode", "x", "'native.opencode' alone is not supported")
E2 = ("native.opencode..x", "x", "has an empty path segment")
E3 = ("native.opencode.x", "a: [\n", "is not valid YAML")
E4_TAG = ("native.opencode.x", "!tag a", "YAML tag or a '<<' merge key")
E4_MERGE = (
    "native.opencode.x",
    "a: &a {b: 1}\nc:\n  <<: *a\n",
    "YAML tag or a '<<' merge key",
)
E5 = ("native.codex.x", "~", "TOML cannot hold")
E6 = ("native.claude.name", "x", "cannot set")
E7 = ("native.opencode.x", "1: a", "mapping key that is not a string")

# A comma would read as two fields in the consent record's entry.
ECOMMA = ("native.claude.foo,claude.hooks", "x", "has a ',' in a path segment")

REFUSED = {
    "E1": E1,
    "E2": E2,
    "E3": E3,
    "E4-tag": E4_TAG,
    "E4-merge": E4_MERGE,
    "E5": E5,
    "E6": E6,
    "E7": E7,
    "comma": ECOMMA,
}


def _cases() -> list[pytest.param]:
    params = []
    for kind in KINDS:
        for label, case in REFUSED.items():
            if label == "E5" and kind != "agent":
                continue  # only a Codex agent is TOML
            params.append(pytest.param(kind, case, id=f"{label}-{kind}"))
    return params


@pytest.mark.parametrize(("kind", "case"), _cases())
def test_build_refuses_a_malformed_native_key(
    grim_at, project_dir: Path, kind: str, case: tuple[str, str, str]
) -> None:
    key, value, fragment = case
    path = _source(project_dir, kind, {key: value})

    result = grim_at(project_dir).run(
        "build", str(path), *_kind_args(kind), check=False
    )

    assert result.returncode == 65, result.stderr
    assert fragment in result.stderr, result.stderr
    assert "native field " not in result.stderr


def test_a_codex_null_is_fine_outside_a_codex_agent(grim_at, project_dir: Path) -> None:
    for kind in ("skill", "rule"):
        path = _source(project_dir, kind, {"native.codex.x": "~"})
        out = grim_at(project_dir).json("build", str(path), *_kind_args(kind))
        assert out["status"] == "built"


def test_build_warns_where_a_native_field_will_be_dropped(
    grim_at, project_dir: Path
) -> None:
    """A rule for OpenCode and a skill for a pool writer lose the field, and the build says so."""
    rule = _source(project_dir, "rule", {"native.opencode.color": "blue"})
    result = grim_at(project_dir).run("build", str(rule), "--kind", "rule")
    assert (
        f"rule '{NAME}' for opencode: native field 'color' dropped, "
        "opencode writes no frontmatter for rules"
    ) in result.stderr, result.stderr

    skill = _source(project_dir, "skill", {"native.codex.sandbox": "x"})
    result = grim_at(project_dir).run("build", str(skill))
    assert (
        f"skill '{NAME}': native field 'sandbox' dropped wherever codex writes the "
        "shared .agents/skills file; set options.vendors.codex.shared_skills = false to apply it"
    ) in result.stderr, result.stderr


@pytest.mark.parametrize("kind", KINDS)
@pytest.mark.parametrize("case", [E1, E3], ids=["E1", "E3"])
def test_release_dry_run_refuses_a_malformed_native_key(
    grim_at,
    project_dir: Path,
    registry: str,
    unique_repo: str,
    kind: str,
    case: tuple[str, str, str],
) -> None:
    key, value, fragment = case
    path = _source(project_dir, kind, {key: value})

    result = grim_at(project_dir).run(
        "release",
        str(path),
        f"{registry}/{unique_repo}/{NAME}:1.0.0",
        "--dry-run",
        *_kind_args(kind),
        check=False,
    )

    assert result.returncode == 65, result.stderr
    assert fragment in result.stderr, result.stderr


@pytest.mark.parametrize("kind", KINDS)
@pytest.mark.parametrize("case", [E1, E3], ids=["E1", "E3"])
def test_publish_dry_run_refuses_a_malformed_native_key(
    grim_at,
    project_dir: Path,
    registry: str,
    unique_repo: str,
    kind: str,
    case: tuple[str, str, str],
) -> None:
    key, value, fragment = case
    _source(project_dir, kind, {key: value})
    manifest = _publish_manifest(project_dir, registry, unique_repo, kind)

    result = grim_at(project_dir).run(
        "publish", "--manifest", str(manifest), "--dry-run", check=False
    )

    assert result.returncode == 65, result.stderr
    assert fragment in result.stderr, result.stderr


def test_publish_refuses_a_malformed_native_key_before_any_push(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """An earlier valid entry is not left live behind a later refused one."""
    _write(
        project_dir / "skills" / "nk-ok" / "SKILL.md",
        "---\nname: nk-ok\ndescription: A skill.\n---\n# nk-ok\n",
    )
    agent = _source(project_dir, "agent", {E1[0]: E1[1]})
    manifest = project_dir / "publish.toml"
    _write(
        manifest,
        f'registry = "{registry}"\nrepository_prefix = "{unique_repo}"\nversion = "0.1.0"\n\n'
        f"[skills.nk-ok]\n[agents.{NAME}]\n",
    )

    result = grim_at(project_dir).run(
        "publish", "--manifest", str(manifest), check=False
    )

    assert result.returncode == 65, result.stderr
    assert E1[2] in result.stderr, result.stderr
    with pytest.raises(urllib.error.HTTPError):
        list_tags(f"{unique_repo}/nk-ok")

    # Positive control: the same manifest with the key fixed pushes both entries.
    agent.write_text(
        f"---\nname: {NAME}\ndescription: An agent.\n---\nYou help.\n",
        encoding="utf-8",
        newline="\n",
    )
    grim_at(project_dir).run("publish", "--manifest", str(manifest))
    assert "0.1.0" in list_tags(f"{unique_repo}/nk-ok")


@pytest.mark.parametrize("kind", KINDS)
@pytest.mark.parametrize("case", [E1, E3], ids=["E1", "E3"])
def test_dev_install_refuses_a_malformed_native_key(
    grim_at, project_dir: Path, kind: str, case: tuple[str, str, str]
) -> None:
    key, value, fragment = case
    write_config(project_dir)
    path = _source(project_dir, kind, {key: value})
    runner = grim_at(project_dir)
    runner.env["GRIM_OFFLINE"] = "1"

    result = runner.run(
        "install", str(path), *_kind_args(kind), "--client", "claude", check=False
    )

    assert result.returncode == 65, result.stderr
    assert fragment in result.stderr, result.stderr
    assert not (project_dir / ".claude" / "agents" / f"{NAME}.md").exists()


def test_a_source_that_built_before_now_fails_build_and_leaves_no_artifact(
    grim_at, project_dir: Path
) -> None:
    """A plain ``native.opencode: x`` is a grammar error from this release on."""
    path = _source(project_dir, "agent", {"native.opencode": "x"})
    result = grim_at(project_dir).run(
        "build", str(path), "--kind", "agent", check=False
    )
    assert result.returncode == 65, result.stderr
    assert "'native.opencode' alone is not supported" in result.stderr


# ── native_fields ────────────────────────────────────────────────────────────

AGENT_KEYS = {
    "native.opencode.permission": "question: allow\n",
    "native.claude.hooks": "PreToolUse: []\n",
    "native.claude.frobnicate": "1",
    "native.claude.model": "opus",
    "keywords": "a,b",
}

# Sorted by the raw metadata key; ``class`` from the building grim's tables.
EXPECTED_FIELDS = [
    {
        "client": "claude",
        "kind": "agent",
        "key": "native.claude.frobnicate",
        "field": "frobnicate",
        "class": "unknown",
    },
    {
        "client": "claude",
        "kind": "agent",
        "key": "native.claude.hooks",
        "field": "hooks",
        "class": "command-running",
    },
    {
        "client": "claude",
        "kind": "agent",
        "key": "native.claude.model",
        "field": "model",
        "class": "harmless",
    },
    {
        "client": "opencode",
        "kind": "agent",
        "key": "native.opencode.permission",
        "field": "permission",
        "class": "harmless",
    },
]

GATED_NOTE = ": consumers need [options.experimental] native_keys and workspace consent"
EXPECTED_LINES = [
    f"native field claude 'frobnicate' (unknown) in agent '{NAME}'{GATED_NOTE}",
    f"native field claude 'hooks' (command-running) in agent '{NAME}'{GATED_NOTE}",
    f"native field claude 'model' (harmless) in agent '{NAME}'",
    f"native field opencode 'permission' (harmless) in agent '{NAME}'",
]


def _native_lines(stderr: str) -> list[str]:
    return [line for line in stderr.splitlines() if line.startswith("native field ")]


def test_build_plain_prints_one_line_per_native_field_in_key_order(
    grim_at, project_dir: Path
) -> None:
    path = _source(project_dir, "agent", AGENT_KEYS)

    result = grim_at(project_dir).run("build", str(path), "--kind", "agent")

    assert _native_lines(result.stderr) == EXPECTED_LINES, result.stderr
    assert "native field" not in result.stdout


def test_build_json_carries_native_fields_and_prints_no_line(
    grim_at, project_dir: Path
) -> None:
    path = _source(project_dir, "agent", AGENT_KEYS)

    result = grim_at(project_dir).run(
        "build", str(path), "--kind", "agent", format="json"
    )

    assert json.loads(result.stdout)["native_fields"] == EXPECTED_FIELDS
    assert _native_lines(result.stderr) == [], result.stderr


@pytest.mark.parametrize("kind", KINDS)
def test_native_fields_is_an_empty_array_without_native_keys(
    grim_at, project_dir: Path, kind: str
) -> None:
    path = _source(project_dir, kind, {"keywords": "a,b", "native.opencod.x": "y"})

    result = grim_at(project_dir).run(
        "build", str(path), *_kind_args(kind), format="json"
    )

    assert json.loads(result.stdout)["native_fields"] == []
    assert _native_lines(result.stderr) == []


@pytest.mark.parametrize("kind", ("skill", "rule"))
def test_native_fields_name_the_kind(grim_at, project_dir: Path, kind: str) -> None:
    # `paths` is harmless in Claude's skill table and its rule table alike.
    path = _source(project_dir, kind, {"native.claude.paths": "src/**"})

    out = grim_at(project_dir).json("build", str(path), *_kind_args(kind))

    assert out["native_fields"] == [
        {
            "client": "claude",
            "kind": kind,
            "key": "native.claude.paths",
            "field": "paths",
            "class": "harmless",
        }
    ]


def test_build_warns_about_an_unknown_client_and_keeps_it_plain(
    grim_at, project_dir: Path
) -> None:
    path = _source(project_dir, "agent", {"native.opencod.permission": "x"})

    result = grim_at(project_dir).run(
        "build", str(path), "--kind", "agent", format="json"
    )

    assert "native.opencod.permission" in result.stderr
    assert "no client grim knows" in result.stderr
    assert json.loads(result.stdout)["native_fields"] == []


def test_build_warns_when_a_native_value_parses_as_null(
    grim_at, project_dir: Path
) -> None:
    path = _source(project_dir, "agent", {"native.opencode.color": "#ff0000"})

    result = grim_at(project_dir).run("build", str(path), "--kind", "agent")

    assert result.returncode == 0
    assert "native.opencode.color" in result.stderr
    assert "null" in result.stderr


def test_build_warns_when_a_native_key_sets_description(
    grim_at, project_dir: Path
) -> None:
    path = _source(project_dir, "agent", {"native.opencode.description": "other"})

    result = grim_at(project_dir).run("build", str(path), "--kind", "agent")

    assert result.returncode == 0
    assert "native.opencode.description" in result.stderr
    assert "description" in result.stderr


def test_build_warns_when_a_native_key_sets_a_typed_field(
    grim_at, project_dir: Path
) -> None:
    path = _source(
        project_dir, "agent", {"native.opencode.model": "x", "opencode.model": "y"}
    )

    result = grim_at(project_dir).run("build", str(path), "--kind", "agent")

    assert result.returncode == 0
    assert "prefer 'opencode.model'" in result.stderr, result.stderr


def test_build_warns_about_an_opencode_two_field(grim_at, project_dir: Path) -> None:
    path = _source(
        project_dir,
        "agent",
        {"native.opencode.permissions": "x: 1", "native.opencode.permission": "y: 1"},
    )

    result = grim_at(project_dir).run("build", str(path), "--kind", "agent")

    assert result.returncode == 0
    assert "OpenCode 2.x" in result.stderr, result.stderr


def test_build_is_silent_about_a_lone_opencode_v2_key(
    grim_at, project_dir: Path
) -> None:
    # Default format is V2, so `permissions` alone is the format grim writes.
    path = _source(project_dir, "agent", {"native.opencode.permissions": "x: 1"})

    result = grim_at(project_dir).run("build", str(path), "--kind", "agent")

    assert result.returncode == 0
    assert "OpenCode 2.x" not in result.stderr, result.stderr


def test_release_dry_run_reports_native_fields(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    path = _source(project_dir, "agent", AGENT_KEYS)
    runner = grim_at(project_dir)
    args = (
        "release",
        str(path),
        f"{registry}/{unique_repo}/{NAME}:1.0.0",
        "--kind",
        "agent",
        "--dry-run",
    )

    as_json = runner.run(*args, format="json")
    as_plain = runner.run(*args)

    assert json.loads(as_json.stdout)["native_fields"] == EXPECTED_FIELDS
    assert _native_lines(as_json.stderr) == []
    assert _native_lines(as_plain.stderr) == EXPECTED_LINES, as_plain.stderr


def test_release_dry_run_reports_an_empty_native_fields_without_keys(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    path = _source(project_dir, "skill", {})

    out = grim_at(project_dir).json(
        "release", str(path), f"{registry}/{unique_repo}/{NAME}:1.0.0", "--dry-run"
    )

    assert out["native_fields"] == []


def test_publish_dry_run_reports_native_fields_on_each_item(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    _source(project_dir, "agent", AGENT_KEYS)
    manifest = _publish_manifest(project_dir, registry, unique_repo, "agent")
    runner = grim_at(project_dir)
    args = ("publish", "--manifest", str(manifest), "--dry-run")

    as_json = runner.run(*args, format="json")
    as_plain = runner.run(*args)

    items = json.loads(as_json.stdout)["items"]
    assert [item["native_fields"] for item in items] == [EXPECTED_FIELDS]
    assert _native_lines(as_json.stderr) == []
    assert _native_lines(as_plain.stderr) == EXPECTED_LINES, as_plain.stderr


def test_publish_dry_run_reports_an_empty_native_fields_without_keys(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    _source(project_dir, "skill", {})
    manifest = _publish_manifest(project_dir, registry, unique_repo, "skill")

    out = grim_at(project_dir).json("publish", "--manifest", str(manifest), "--dry-run")

    assert [item["native_fields"] for item in out["items"]] == [[]]
