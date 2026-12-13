"""Regression guards for the OCX signing identity.

The signing certificate names the workflow file that defines the signing job
(`release-ocx.yml`), and that holds only while `release.yml` stays pure
cargo-dist output and `id-token: write` stays where a certificate is minted.
Plain text checks: no YAML parser is a dependency of this suite.

Run:
    cd .claude/tests && uv run pytest test_workflows.py -v
"""

from __future__ import annotations

import re
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
WORKFLOWS = ROOT / ".github" / "workflows"

# Every place `id-token: write` may appear. Each mints an OIDC token: a new one
# is a new signing identity and must be a decision, not a drive-by.
ALLOWED_ID_TOKEN = {
    ("backfill.yml", "backfill"),  # second signing identity
    ("docs.yml", "<workflow>"),  # GitHub Pages deploy
    ("release.yml", "build-local-artifacts"),  # cargo-dist build provenance
    ("release.yml", "custom-release-ocx"),  # generated grant for the signing workflow
    ("release-ocx.yml", "<workflow>"),  # the signing workflow itself
}


def test_dist_still_checks_release_yml() -> None:
    # Without `allow-dirty`, the release's own `dist` plan step fails on a hand-edited release.yml.
    assert "allow-dirty" not in (ROOT / "dist-workspace.toml").read_text()


def _id_token_sites() -> set[tuple[str, str]]:
    sites: set[tuple[str, str]] = set()
    files = [
        *WORKFLOWS.glob("*.y*ml"),
        *(ROOT / ".github" / "actions").glob("**/*.y*ml"),
    ]
    for path in files:
        job = "<workflow>"
        for line in path.read_text().splitlines():
            if line.lstrip().startswith("#"):
                continue
            if line.startswith("jobs:"):
                job = ""
            elif (m := re.match(r"^  ([\w-]+):\s*$", line)) and job != "<workflow>":
                job = m.group(1)
            if re.search(r"""["']?id-token["']?\s*:\s*["']?write""", line):
                sites.add((path.name, job or "<workflow>"))
    return sites


def test_id_token_write_only_where_a_certificate_is_minted() -> None:
    assert _id_token_sites() == ALLOWED_ID_TOKEN


def test_release_ocx_starts_with_the_main_only_guard_and_uses_the_action() -> None:
    text = (WORKFLOWS / "release-ocx.yml").read_text()
    steps = text.split("\n    steps:\n", 1)[1]
    # The first list item of the job; comments before it are not items.
    first = re.split(r"(?m)^      - ", steps, maxsplit=2)[1]
    assert "Require the main branch" in first
    assert "refs/heads/main" in first and "::error::" in first
    assert "uses: ./.github/actions/release-ocx" in text


def _code(name: str) -> str:
    """A workflow without its comment lines."""
    lines = (WORKFLOWS / name).read_text().splitlines()
    return "\n".join(line for line in lines if not line.lstrip().startswith("#")) + "\n"


def _steps(name: str, job: str) -> list[str]:
    """The step items of one job, as text."""
    text = (WORKFLOWS / name).read_text()
    body = re.split(
        r"(?m)^  [\w-]+:\s*$", text.split(f"\n  {job}:\n", 1)[1], maxsplit=1
    )[0]
    return re.split(r"(?m)^      - ", body.split("\n    steps:\n", 1)[1])[1:]


def test_canary_only_dispatches_and_runs_no_repository_code() -> None:
    # `workflow_run` runs with a write token in the base repository: a checkout
    # or any action here would run beside it on a fork-triggered event.
    code = _code("canary.yml")
    assert "uses:" not in code
    assert "\npermissions: {}\n" in code
    granted = re.findall(r"(?m)^      (\w[\w-]*): (\w+)$", code)
    assert granted == [("actions", "write"), ("contents", "read")]
    assert re.findall(r"gh workflow run .*", code) == [
        "gh workflow run release.yml --ref main -f tag=dry-run",
        'gh workflow run release-ocx.yml --ref main -f mode=canary -f run_id="$RUN_ID"',
    ]
    # `branches: [main]` also matches a fork pull request whose head branch is `main`.
    same_repo = "workflow_run.head_repository.full_name == github.repository"
    assert same_repo in code
    assert "github.event.workflow_run.event == 'push'" in code
    # A run dispatched with `GITHUB_TOKEN` raises no `workflow_run` event, so a
    # job waiting for the dry run's own event never starts: the job polls.
    assert '    workflows: ["Basic Verification"]\n' in code


def test_a_canary_is_published_ephemeral_and_unpinned() -> None:
    # A keep tag or a durable index row makes a canary impossible to prune.
    action = (ROOT / ".github" / "actions" / "release-ocx" / "action.yml").read_text()
    assert 'if [[ "$MODE" != release ]]; then push_flags+=(--no-keep-tag); fi' in action
    assert 'if [[ "$MODE" != release ]]; then flags+=(--ephemeral); fi' in action
    assert 'build="${version}-canary"' in action
    # The dry run a canary names is checked before anything is signed.
    for guard in (
        '"$event" != "workflow_dispatch"',
        '"$branch" != "main"',
        '"$host" != "skipped"',
    ):
        assert guard in action


def test_prune_guards_main_and_announces_before_it_prunes() -> None:
    text = _code("prune.yml")
    steps = _steps("prune.yml", "canary")
    assert "refs/heads/main" in steps[0] and "REPOSITORY_ID" in steps[0]
    order = [
        i
        for i, step in enumerate(steps)
        if "ocx package announce --ephemeral --tags-file" in step
    ]
    prune = [i for i, step in enumerate(steps) if "ocx package prune " in step]
    assert len(order) == 1 and len(prune) == 1 and order[0] < prune[0]
    assert "ocx package announce --refresh" in steps[-1] and "!cancelled()" in steps[-1]
    # `--force` deletes durable release tags too.
    assert "--force" not in text
    assert "continue-on-error" not in text
