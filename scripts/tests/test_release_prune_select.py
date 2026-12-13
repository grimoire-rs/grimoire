"""`release_prune_select.py`: which canary tags a prune may delete, and which tags it never touches."""

from __future__ import annotations

import io
import sys
from pathlib import Path

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))
import release_prune_select as sel

OLD = "0.17.1-canary_20261201000000"
A = "0.17.2-canary_20261210000000"
B = "0.17.2-canary_20261211000000"
C = "0.17.2-canary_20261212000000"
RELEASES = ["0.17.2_20261211094640", "0.17.2", "0.17", "0", "latest"]


def test_everything_but_the_newest_builds_is_selected_across_versions() -> None:
    listing = [B, OLD, C, A, "0.17.2-canary", *RELEASES]
    assert sel.select_canary(listing, 2) == [OLD, A]


def test_a_rolling_tag_goes_only_when_every_build_of_its_version_goes() -> None:
    listing = [OLD, "0.17.1-canary", A, B, C, "0.17.2-canary"]
    assert sel.select_canary(listing, 3) == ["0.17.1-canary", OLD]
    assert "0.17.2-canary" not in sel.select_canary(listing, 1)


def test_nothing_is_selected_at_or_under_the_keep_count() -> None:
    assert sel.select_canary([A, B, C, "0.17.2-canary"], 3) == []


def test_a_tag_that_is_no_canary_build_is_never_selected() -> None:
    odd = [
        "0.17.2-canary_2026121",  # short stamp
        "0.17.2-canary_20261399000000",  # no such month
        "0.17.2-rc1_20261210000000",
        "v0.17.2-canary_20261210000000",
        "__ocx.keep.sha256-abc",
    ]
    assert sel.select_canary([*RELEASES, *odd], 1) == []


def run(argv: list[str], stdin: str, monkeypatch: pytest.MonkeyPatch) -> int:
    monkeypatch.setattr(sys, "stdin", io.StringIO(stdin))
    return sel.main(argv)


def test_main_prints_one_selected_tag_per_line(
    monkeypatch: pytest.MonkeyPatch, capsys: pytest.CaptureFixture[str]
) -> None:
    assert run(["--keep", "1"], f"{A}\n\n{C}\n{B}\nlatest\n", monkeypatch) == 0
    assert capsys.readouterr().out == f"{A}\n{B}\n"


def test_main_refuses_to_keep_no_build(
    monkeypatch: pytest.MonkeyPatch, capsys: pytest.CaptureFixture[str]
) -> None:
    assert run(["--keep", "0"], f"{A}\n", monkeypatch) == 64
    assert capsys.readouterr().out == ""
