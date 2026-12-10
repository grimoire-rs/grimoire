# SPDX-License-Identifier: Apache-2.0
# Copyright 2026 The Grimoire Authors
"""What grim 0.17.0 does with an artifact the grim under test stamped ``native-keys``.

``GRIM_OLD_BIN_0_17_0`` is the v0.17.0 release binary, checked by
``src.old_grim``; the module skips when it is unset.  The artifacts are built
and released by the grim under test, so the row also proves the stamping end to
end.  0.17.0 does not know the token, so it refuses each kind with exit 65 and
the "update grim" text, and writes nothing.  A plain artifact released the same
way installs, which shows the refusal comes from the token.
"""

from __future__ import annotations

import os
from pathlib import Path

import pytest
from src.helpers import write_config
from src.old_grim import OLD_BIN_0_17_0, checked_old_grim_0_17_0
from src.registry import fetch_manifest
from src.runner import GrimRunner

pytestmark = pytest.mark.skipif(
    not OLD_BIN_0_17_0, reason="GRIM_OLD_BIN_0_17_0 names no grim 0.17.0 binary"
)

FEATURES_KEY = "com.grimoire.requires-features"
NATIVE_METADATA = "metadata:\n  native.opencode.permission: |\n    question: allow\n"


def _write(p: Path, body: str) -> None:
    p.parent.mkdir(parents=True, exist_ok=True)
    p.write_text(body, encoding="utf-8", newline="\n")


def _source(root: Path, kind: str, name: str, metadata: str) -> Path:
    if kind == "skill":
        path = root / name
        _write(
            path / "SKILL.md",
            f"---\nname: {name}\ndescription: A skill.\n{metadata}---\n# {name}\n",
        )
    elif kind == "rule":
        path = root / f"{name}.md"
        _write(path, f"---\npaths: ['**/*.md']\n{metadata}---\n# {name}\nBody.\n")
    else:
        path = root / f"{name}.md"
        _write(
            path,
            f"---\nname: {name}\ndescription: An agent.\n{metadata}---\nYou help.\n",
        )
    return path


def _snapshot(project: Path) -> dict[str, bytes | None]:
    return {
        str(p.relative_to(project)): p.read_bytes() if p.is_file() else None
        for p in sorted(project.rglob("*"))
    }


@pytest.fixture(scope="module")
def old_bin(tmp_path_factory: pytest.TempPathFactory) -> Path:
    return checked_old_grim_0_17_0(tmp_path_factory.mktemp("old-grim-identity"))


@pytest.mark.skipif(os.name == "nt", reason="the 0.17.0 release binary is POSIX-only")
@pytest.mark.parametrize("kind", ["skill", "rule", "agent"])
def test_grim_0_17_0_refuses_a_native_keys_artifact(
    old_bin: Path,
    grim_at,
    project_dir: Path,
    registry: str,
    unique_repo: str,
    kind: str,
) -> None:
    current = grim_at(project_dir)
    kind_args = ("--kind", kind) if kind != "skill" else ()
    plain = _source(project_dir / "src", kind, "plain-art", "")
    tokened = _source(project_dir / "src", kind, "native-art", NATIVE_METADATA)
    for path, name in ((plain, "plain-art"), (tokened, "native-art")):
        current.run(
            "release", str(path), f"{registry}/{unique_repo}/{name}:1", *kind_args
        )

    manifest = fetch_manifest(f"{unique_repo}/native-art", "1")
    assert manifest["annotations"][FEATURES_KEY] == "native-keys"
    assert (
        FEATURES_KEY
        not in fetch_manifest(f"{unique_repo}/plain-art", "1")["annotations"]
    )

    old = GrimRunner(old_bin, current.grim_home, cwd=project_dir)
    write_config(project_dir)
    before = _snapshot(project_dir)

    refused = old.run(
        "add",
        f"{registry}/{unique_repo}/native-art:1",
        "--name",
        "x",
        *kind_args,
        check=False,
    )

    assert refused.returncode == 65, refused.stderr
    assert (
        "requires features this grim does not support (native-keys)" in refused.stderr
    ), refused.stderr
    assert "update grim" in refused.stderr
    assert _snapshot(project_dir) == before

    control = old.run(
        "add",
        f"{registry}/{unique_repo}/plain-art:1",
        "--name",
        "y",
        *kind_args,
        check=False,
    )
    assert control.returncode == 0, control.stderr
