# Review: native vendor keys and the derived OpenCode permission block

## Black-box review

- Base: `f107e8fb256e`
- Head: `9489804527c9`
- Plan: `.agents/plans/plan_native_vendor_keys.md`

An author can now write any harness field grim does not type as
`metadata["native.<client>.<path>"]` on an agent, skill or rule. Command-running and
unclassified fields install only after workspace consent. OpenCode and Kilo agents get a
`permission` block derived from `tools`.

::::interface-change[Artifact frontmatter, native vendor keys]{#ic-native-keys surface=artifact-format kind=added compat=compatible}
| Key | Before | After |
|---|---|---|
| `metadata["native.<client>.<path>"]` | inert metadata | merged into the client's file; stamps the `native-keys` feature token |
| invalid native value at build | packed | exit 65 (E1 to E7, plus a `,` in a path segment) |

:::example[Agent with a native OpenCode field]{#ex-native-after mode=pseudo side=after shape=config}
```text
metadata:
  native.opencode.temperature: "0.2"
grim install -> .opencode/agents/<n>.md carries temperature: 0.2
```
:::
::::

::::interface-change[Claude and Qoder verbatim agent keys]{#ic-verbatim-gate surface=install kind=changed compat=breaking}
| Agent key | Before | After |
|---|---|---|
| top-level `hooks:`, `mcpServers:`, unknown key | copied verbatim | needs `[options.experimental] native_keys` and workspace consent; otherwise the client is skipped |

:::example[Published agent with top-level hooks]{#ex-verbatim-after mode=pseudo side=after shape=config}
```text
grim install (no consent) -> claude skipped, clients_skipped: [{client: claude, reason: ..., fields: [hooks]}]
```
:::
::::

::::interface-change[OpenCode and Kilo derived permission block]{#ic-derived-permission surface=renderer kind=changed compat=compatible}
| Input | Before | After |
|---|---|---|
| agent `tools: Read,Grep` | no `permission` | `permission` with `*: deny`, read, grep, list, question, todowrite, doom_loop ask |
| `options.vendors.opencode.derive_permission = false` | n/a | no block |

:::example[Agent with tools]{#ex-derived-after mode=pseudo side=after shape=config}
```text
tools: Read,Grep -> permission: {"*": deny, read: {...}, grep: allow, list: allow, ...}
```
:::
::::

::::interface-change[JSON reports]{#ic-json-fields surface=cli-json kind=added compat=compatible}
| Report | Field added (last) |
|---|---|
| install, update, add rows | `clients_skipped` |
| build, release, publish | `native_fields` |

:::example[Install row]{#ex-json-after mode=pseudo side=after shape=cli}
```json
{"name": "a", "status": "installed", "clients_skipped": []}
```
:::
::::

:::evidence[Native keys render per client]{#ev-render level=black-box source=cited result=unknown covers=ic-native-keys}
Test: test_a_native_key_reaches_the_agent_file
Cited from the branch; not run by this review (a full gate ran elsewhere).
:::

:::evidence[Consent gate skips gated clients]{#ev-consent level=black-box source=cited result=unknown covers=ic-verbatim-gate}
Test: test_a_command_running_field_is_skipped_for_its_client_only
Agent cases only.
:::

:::evidence[Derived block and opt-out]{#ev-derived level=black-box source=cited result=unknown covers=ic-derived-permission}
Test: test_the_opt_out_writes_no_block
:::

:::evidence[Report fields appended last]{#ev-json level=unit source=cited result=unknown covers=ic-json-fields}
Test: test_native_fields_name_the_kind
:::

:::not-verified{#nv-1}
- No test was run by this review; every evidence entry is cited from the branch.
- The consent gate on skills and rules has no acceptance test.
- MCP `grim_render` writes gated native fields without consent; no test covers it.
- `grim add` reports `clients_skipped: []` even when its install skipped a client.
- A `tools` entry `mcp__doom__loop` or `mcp__external__directory` overwrites the `ask` guards.
- Previews (`grim fetch --vendor`, `grim_render`) ignore `derive_permission = false`.
- OD-1 (the verbatim gate) has no recorded owner answer; queue record `d01M9EABY0642FVM9VHKA0BZZKV` is an auto-proceed.
:::

## Findings

Verdict from `hex review verdict` (call 1, round 1, tier xhigh): Needs Work, 0 block, 14 warn
(8 of them the deterministic gate's agent-config and conditional-skip notices, reviewed and
benign), 19 suggest, 2 deferred. Adversary: `codex exec -m gpt-6.1-sol` ran and completed.

Warn, actionable:

- `src/mcp/render.rs:205`: `grim_render` writes command-running and unknown native fields
  with no flag or consent check, while the same file refuses the hook kind for I1. Fix: run
  the staged canonical through `consent::gated_native_fields` and refuse when any field is gated.
- `src/install/vendor_opencode.rs:112,237`: `mcp_key` maps `mcp__doom__loop` to `doom_loop`
  and `mcp__external__directory` to `external_directory`, and the MCP loop overwrites the
  `ask` guards with `allow`. Fix: skip MCP keys equal to a reserved guard key, with W16.
- `src/api/add_report.rs:75`: `grim add` never fills `clients_skipped`. Fix: copy it from the
  install run's items as `install.rs` and `update.rs` do.
- `src/fetch.rs:1133`, `src/mcp/render.rs:205`: previews use default vendor options. Fix:
  pass the resolved `options.vendors`, or document that previews show the default.
- `src/tui/app.rs`: a TUI install of a gated package skips the client with no visible notice.
- `test/tests/test_native_keys_consent.py`: add skill and rule consent cases.

Deferred (owner):

- OD-1 verbatim-path gate shipped on an auto-proceed record; docs call it owner-authorised.
- `grim build` now exits 65 on `native.*` metadata that built before; path sources activate
  plain `native.*` keys on upgrade. Recorded in the ADR as a residual, not in the queue record.
