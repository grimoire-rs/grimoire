// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The Grimoire Authors

//! The one per-`(vendor, event)` response-projection table.

use crate::event::CanonicalEvent;

/// The **vendor tokens** one verdict target accepts, per canonical verdict.
///
/// **Added by WP-K's Implement phase (its Specify finding F-E), because the
/// table gated field *names* and nothing held the per-pair *value*.** The
/// vocabulary genuinely differs per target, and the differences are not
/// derivable from the field name:
///
/// | Target | allow | deny | ask |
/// |---|---|---|---|
/// | claude·`PreToolUse` `permissionDecision` | `allow` | `deny` | `ask` |
/// | claude·`PostToolUse` / `Stop` `decision` | ⊘ (absence allows) | `block` | ⊘ |
/// | codex·`PreToolUse` `decision` | ⊘ | `block` | ⊘ |
/// | codex·`PreToolUse` `permissionDecision` | `allow` (with a rewrite) | `deny` | ⊘ |
/// | copilot·`Stop` `decision` | `allow` | `block` | ⊘ |
///
/// So codex's `PreToolUse` row spells one canonical `deny` as **`block` in one
/// field and `deny` in the other**, and a projector working from the field name
/// alone would write the wrong literal into the coarse channel. `None` means the
/// target has no spelling for that verdict: absence is how every one of them
/// says "allow", which is why a permissive verdict with no token is dropped
/// while a **restrictive** one is refused outright (see
/// [`ProjectionError`](crate::command::hook::projector::ProjectionError)).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VerdictTokens {
    /// The token that lets the operation proceed — and, on claude and copilot,
    /// **suppresses the client's own approval prompt**, which is why it is a
    /// privilege statement rather than a no-op.
    pub allow: Option<&'static str>,
    /// The token that blocks the operation. Present at every verdict target of
    /// every shipped row, which is what makes "all verdict targets are written
    /// together, never a subset" true of a `deny` by data rather than by hope.
    pub deny: Option<&'static str>,
    /// The token that escalates to the user. Only the `permissionDecision`
    /// targets have one.
    pub ask: Option<&'static str>,
}

/// The field that echoes the **firing** event's native name, where a client
/// requires it.
///
/// Declared beside the table rather than in the runtime projector (WP-K's stub
/// finding F-6): it is a projection fact, and a projection fact spelled outside
/// [`RESPONSE_PROJECTION`] is a second, one-fact table — exactly the drift C-021
/// exists to prevent. Which clients require it is now
/// [`ProjectionRow::event_echo`], because it is **not** derivable from a row:
/// keying on "some field nested under `hookSpecificOutput`" would wrongly
/// include copilot's `PreToolUse`.
pub const EVENT_ECHO_FIELD: &str = "hookSpecificOutput.hookEventName";

/// One row of the per-`(vendor, event)` response-projection table.
///
/// Field values are the **vendor's own** JSON spellings, dotted from the root
/// of that vendor's hook response object. `None` (and, for
/// [`verdict`](Self::verdict), the empty slice) is the ADR's `⊘`: the canonical
/// field has no equivalent, so it is dropped with a one-time warning
/// (`Degraded`) — and a tier that *requires* it is `Declined`, never degraded.
///
/// **Eight columns, because a projection needs eight facts** — six for C-004's
/// field names, and two the runtime projector proved were missing the moment it
/// was written (WP-K's F-E and F-6). A row that carried only
/// verdict/context/mutation could not express four things the table actually
/// says, and a consumer that needs one would have to build a second
/// hand-maintained `(vendor, event)` map — the exact duplicate C-021 exists to
/// prevent:
///
/// - **A verdict can be two fields.** codex·`PreToolUse` blocks through the
///   top-level `decision` **and** `hookSpecificOutput.permissionDecision`, so
///   [`verdict`](Self::verdict) is a slice, not a single name.
/// - **Every verdict has a differently-spelled reason companion**, and the
///   spelling varies per pair ([`reason`](Self::reason)). Codex enforces its
///   presence in its *output parser* rather than its JSON schema, which is the
///   fail-closed bug this column exists to keep the projector out of.
/// - **The field name does not determine the verdict's *value*.** One canonical
///   `deny` is `block` in codex's coarse `decision` and `deny` in its
///   `permissionDecision` — on the *same row* — so
///   [`verdict_tokens`](Self::verdict_tokens) is per target.
/// - **The event echo is per row, not per client**
///   ([`event_echo`](Self::event_echo)), because "some field nested under
///   `hookSpecificOutput`" would wrongly include copilot's `PreToolUse`.
///
/// Columns are **append-only** and their positions are frozen: every reader
/// consults the row through [`projection_for`], and a removed column is a
/// consumer that starts guessing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProjectionRow {
    /// `Vendor::name()` of the client this row describes.
    pub client: &'static str,
    /// The canonical event.
    pub event: CanonicalEvent,
    /// Every field a blocking verdict must be written to, in the vendor's own
    /// spelling. **All** of them are written together, never a subset — codex's
    /// `PreToolUse` carries the verdict in two places and honours neither half
    /// alone. Empty ⇒ `⊘` ⇒ this client cannot block here, so `gatekeeper` is
    /// `Declined` for the pair (and [`admits_verdict`] is the query over it).
    ///
    /// [`admits_verdict`]: CanonicalEvent::admits_verdict
    pub verdict: &'static [&'static str],
    /// Every field the human-readable justification accompanying a verdict is
    /// written to. Empty exactly when [`verdict`](Self::verdict) is empty — a
    /// reason with no verdict to explain is not a thing any v1 client accepts.
    pub reason: &'static [&'static str],
    /// Where added context goes; `None` ⇒ dropped with a warning.
    pub context: Option<&'static str>,
    /// Where a rewritten tool input goes; `None` ⇒ `mutator` is `Declined` for
    /// the pair.
    pub mutation: Option<&'static str>,
    /// Fields that **fail the render** if emitted for this pair. Closed sets,
    /// not advisory: Codex reserves some upstream and fails **closed** when it
    /// sees them.
    pub forbidden: &'static [&'static str],
    /// The vendor token vocabulary of each [`verdict`](Self::verdict) target,
    /// **index-aligned** with it (`verdict_tokens[i]` describes `verdict[i]`).
    ///
    /// Index-aligned rather than a map, because a map would key on the field
    /// name — the one thing that does *not* determine the vocabulary (codex's
    /// `PreToolUse` proves it: two targets, two different token sets). The
    /// alignment is pinned by `verdict_tokens_align_with_their_targets` below,
    /// so a row that grows a target without its tokens fails a test rather than
    /// silently writing nothing there.
    pub verdict_tokens: &'static [VerdictTokens],
    /// Where the firing event's native name must be echoed
    /// ([`EVENT_ECHO_FIELD`]), or `None` when this pair requires no echo.
    ///
    /// Constant across a client's four rows today, and still a per-row column:
    /// the alternative is the per-client list the runtime used to carry, which is
    /// a second table keyed on a client name (C-021).
    pub event_echo: Option<&'static str>,
    /// When true, an `allow` token is written only in an answer that also
    /// rewrites the tool input, and a rewrite writes the row's `allow` token.
    /// Codex honours an `allow` only alongside `updatedInput`.
    pub allow_requires_mutation: bool,
    /// Where a message aimed at the user goes; `None` ⇒ dropped with a warning.
    pub user_message: Option<&'static str>,
    /// Path that receives JSON `false` to stop the run; `None` ⇒ dropped with
    /// a warning.
    pub stop: Option<&'static str>,
    /// Where the reason for a stop goes; `None` ⇒ dropped with a warning.
    pub stop_reason: Option<&'static str>,
    /// Where a rewritten tool result goes; `None` ⇒ no mutator may rewrite a
    /// result for the pair.
    pub result_rewrite: Option<ResultTarget>,
    /// How the client reads this pair's answer: a JSON document, or plain text.
    pub body: ResponseBody,
}

/// The shape of an answer a client reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResponseBody {
    /// A JSON document on stdout.
    Json,
    /// Plain text on stdout, taken as context.
    PlainContext,
}

impl ProjectionRow {
    /// The base every table row spreads: a row names its client, its event and
    /// the columns that differ from the no-capability default.
    pub const BASE: Self = Self {
        client: "",
        event: CanonicalEvent::PreToolUse,
        verdict: &[],
        reason: &[],
        context: None,
        mutation: None,
        forbidden: &[],
        verdict_tokens: &[],
        event_echo: None,
        allow_requires_mutation: false,
        user_message: None,
        stop: None,
        stop_reason: None,
        result_rewrite: None,
        body: ResponseBody::Json,
    };
}

const BASE: ProjectionRow = ProjectionRow::BASE;

/// How a rewritten tool result is written at its target.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResultWrap {
    /// The rewritten value is written at the path as is.
    Verbatim,
    /// Copilot's result object: `{path}.resultType` is `"success"` and
    /// `{path}.textResultForLlm` is the string, or the JSON text of a
    /// non-string value.
    CopilotTextResult,
}

/// Where a rewritten tool result goes, and in what shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResultTarget {
    /// Dotted path of the target in the client's response.
    pub path: &'static str,
    /// The shape written at `path`.
    pub wrap: ResultWrap,
}

const DECISION: &[&str] = &["decision"];
const REASON: &[&str] = &["reason"];
const NESTED_CONTEXT: Option<&str> = Some("hookSpecificOutput.additionalContext");
const ALLOW_DENY_ASK: &[VerdictTokens] = &[VerdictTokens {
    allow: Some("allow"),
    deny: Some("deny"),
    ask: Some("ask"),
}];
const ALLOW_DENY: &[VerdictTokens] = &[VerdictTokens {
    allow: Some("allow"),
    deny: Some("deny"),
    ask: None,
}];
const DENY: &[VerdictTokens] = &[VerdictTokens {
    allow: None,
    deny: Some("deny"),
    ask: None,
}];
const BLOCK: &[VerdictTokens] = &[VerdictTokens {
    allow: None,
    deny: Some("block"),
    ask: None,
}];

/// The one instance of the `(vendor, event)` projection table (C-004, C-021).
///
/// Consumed by both the render-time refusal and the runtime projector. Adding a
/// client means adding rows **here**; a second copy anywhere else is the defect
/// C-021 exists to prevent.
///
/// Two rules follow from the table rather than from any client's docs. Grim
/// registers **PascalCase** event names on Copilot, because Copilot's stdin
/// payload shape differs by the casing used in config and the PascalCase path
/// is the Claude-shaped one. And `hookSpecificOutput.hookEventName` must echo
/// the *firing* event on claude and codex, so the projector needs the native
/// event name and not only the canonical one.
///
/// Native-only moments (codex's `PermissionRequest`) are deliberately **absent**:
/// they are not canonical events, so they are reached through a `<vendor>.event`
/// override and projected by that vendor's native passthrough, not by this
/// table.
pub const RESPONSE_PROJECTION: &[ProjectionRow] = &[
    ProjectionRow {
        client: "claude",
        event: CanonicalEvent::PreToolUse,
        // `hookSpecificOutput.hookEventName` is additionally a required const
        // here; it echoes the *firing* event and is emitted by the projector
        // for every claude/codex row, so it is not a per-row column.
        verdict: &["hookSpecificOutput.permissionDecision"],
        reason: &["hookSpecificOutput.permissionDecisionReason"],
        context: Some("hookSpecificOutput.additionalContext"),
        mutation: Some("hookSpecificOutput.updatedInput"),
        verdict_tokens: &[VerdictTokens {
            allow: Some("allow"),
            deny: Some("deny"),
            ask: Some("ask"),
        }],
        event_echo: Some(EVENT_ECHO_FIELD),
        user_message: Some("systemMessage"),
        stop: Some("continue"),
        stop_reason: Some("stopReason"),
        ..BASE
    },
    ProjectionRow {
        client: "claude",
        event: CanonicalEvent::PostToolUse,
        verdict: &["decision"],
        reason: &["reason"],
        context: Some("hookSpecificOutput.additionalContext"),
        forbidden: &["updatedInput"],
        verdict_tokens: &[VerdictTokens {
            allow: None,
            deny: Some("block"),
            ask: None,
        }],
        event_echo: Some(EVENT_ECHO_FIELD),
        user_message: Some("systemMessage"),
        stop: Some("continue"),
        stop_reason: Some("stopReason"),
        result_rewrite: Some(ResultTarget {
            path: "hookSpecificOutput.updatedToolOutput",
            wrap: ResultWrap::Verbatim,
        }),
        ..BASE
    },
    ProjectionRow {
        client: "claude",
        event: CanonicalEvent::SessionStart,
        context: Some("hookSpecificOutput.additionalContext"),
        forbidden: &["decision", "updatedInput"],
        event_echo: Some(EVENT_ECHO_FIELD),
        user_message: Some("systemMessage"),
        stop: Some("continue"),
        stop_reason: Some("stopReason"),
        ..BASE
    },
    ProjectionRow {
        client: "claude",
        event: CanonicalEvent::Stop,
        // C-004 documents a second, equivalent blocking form here —
        // `continue: false` + `stopReason`. Grim projects the `decision` form
        // only: one shape per pair is what makes the render-time forbidden-set
        // check decidable, and both forms block identically.
        verdict: &["decision"],
        reason: &["reason"],
        forbidden: &["updatedInput"],
        verdict_tokens: &[VerdictTokens {
            allow: None,
            deny: Some("block"),
            ask: None,
        }],
        event_echo: Some(EVENT_ECHO_FIELD),
        context: Some("hookSpecificOutput.additionalContext"),
        user_message: Some("systemMessage"),
        stop: Some("continue"),
        stop_reason: Some("stopReason"),
        ..BASE
    },
    ProjectionRow {
        client: "codex",
        event: CanonicalEvent::PreToolUse,
        // Two fields, both required: Codex reads the top-level `decision` and
        // the nested `permissionDecision`, and honours neither half alone.
        verdict: &["decision", "hookSpecificOutput.permissionDecision"],
        // Codex reads the nested reason for the nested verdict; the top-level
        // one stays for the legacy `decision`.
        reason: &["reason", "hookSpecificOutput.permissionDecisionReason"],
        context: Some("hookSpecificOutput.additionalContext"),
        mutation: Some("hookSpecificOutput.updatedInput"),
        verdict_tokens: &[
            VerdictTokens {
                allow: None,
                deny: Some("block"),
                ask: None,
            },
            VerdictTokens {
                allow: Some("allow"),
                deny: Some("deny"),
                ask: None,
            },
        ],
        event_echo: Some(EVENT_ECHO_FIELD),
        allow_requires_mutation: true,
        user_message: Some("systemMessage"),
        ..BASE
    },
    ProjectionRow {
        client: "codex",
        event: CanonicalEvent::PostToolUse,
        verdict: &["decision"],
        reason: &["reason"],
        context: Some("hookSpecificOutput.additionalContext"),
        // No `result_rewrite`: Codex fails the hook on `updatedMCPToolOutput`, so the
        // mutator is declined here.
        forbidden: &["updatedInput"],
        verdict_tokens: &[VerdictTokens {
            allow: None,
            deny: Some("block"),
            ask: None,
        }],
        event_echo: Some(EVENT_ECHO_FIELD),
        user_message: Some("systemMessage"),
        stop: Some("continue"),
        stop_reason: Some("stopReason"),
        ..BASE
    },
    ProjectionRow {
        client: "codex",
        event: CanonicalEvent::SessionStart,
        context: Some("hookSpecificOutput.additionalContext"),
        forbidden: &["decision", "updatedInput"],
        event_echo: Some(EVENT_ECHO_FIELD),
        user_message: Some("systemMessage"),
        stop: Some("continue"),
        stop_reason: Some("stopReason"),
        ..BASE
    },
    ProjectionRow {
        client: "codex",
        event: CanonicalEvent::Stop,
        verdict: &["decision"],
        // REQUIRED when blocking — enforced in Codex's output parser, not in
        // its JSON schema, so an omitted `reason` fails **closed** rather than
        // validating. This column is where the projector reads it from.
        reason: &["reason"],
        // No echo: Codex fails the Stop hook on any `hookSpecificOutput` member.
        forbidden: &["updatedInput", "hookSpecificOutput"],
        verdict_tokens: &[VerdictTokens {
            allow: None,
            deny: Some("block"),
            ask: None,
        }],
        user_message: Some("systemMessage"),
        stop: Some("continue"),
        stop_reason: Some("stopReason"),
        ..BASE
    },
    ProjectionRow {
        client: "copilot",
        event: CanonicalEvent::PreToolUse,
        verdict: &["hookSpecificOutput.permissionDecision"],
        reason: &["hookSpecificOutput.permissionDecisionReason"],
        context: Some("hookSpecificOutput.additionalContext"),
        // C-130 live gate, re-run 2026-09-28 on copilot 1.0.88
        // (`research_hooks_qoder_copilot_schemas.md` § 6): a PascalCase
        // `PreToolUse` hook returning `hookSpecificOutput.updatedInput` made
        // Copilot run the rewritten command, not the original. So this is the
        // field, and the top-level `modifiedArgs` spelling (the camelCase
        // dialect's, contested in github/copilot-cli#2013) is never emitted
        // here (C-132): one field per pair, the probe-selected one.
        mutation: Some("hookSpecificOutput.updatedInput"),
        verdict_tokens: &[VerdictTokens {
            allow: Some("allow"),
            deny: Some("deny"),
            ask: Some("ask"),
        }],
        ..BASE
    },
    ProjectionRow {
        client: "copilot",
        event: CanonicalEvent::PostToolUse,
        context: Some("additionalContext"),
        forbidden: &["updatedInput"],
        result_rewrite: Some(ResultTarget {
            path: "modifiedResult",
            wrap: ResultWrap::CopilotTextResult,
        }),
        ..BASE
    },
    ProjectionRow {
        client: "copilot",
        event: CanonicalEvent::SessionStart,
        // C-131 live probe, 2026-09-28, copilot 1.0.88: the FLAT top-level
        // `additionalContext` reached the session; the Claude-shaped
        // `hookSpecificOutput.additionalContext` did not.
        context: Some("additionalContext"),
        forbidden: &["decision"],
        ..BASE
    },
    ProjectionRow {
        client: "copilot",
        // Runaway guard: 8 consecutive blocks and the CLI forces the turn to
        // end. Grim does not model that; it is the client's own ceiling.
        event: CanonicalEvent::Stop,
        verdict: &["decision"],
        reason: &["reason"],
        forbidden: &["updatedInput"],
        verdict_tokens: &[VerdictTokens {
            allow: Some("allow"),
            deny: Some("block"),
            ask: None,
        }],
        ..BASE
    },
    // Qoder (ADR amendment A8, C-122) — every cell read off `qodercli`
    // 1.1.64's own hook-output schema (`research_hooks_qoder_copilot_schemas.md`
    // § 5), not the IDE page. `hookSpecificOutput` is a union discriminated on
    // `hookEventName`, so the echo is required on every row (Stop's variant
    // accepts the echo alone). The mutator is declined whatever the schema
    // says: `updatedInput` exists there, but no live run proved it applies,
    // and an ignored rewrite is the silent-guardrail class (C-025).
    ProjectionRow {
        client: "qoder",
        event: CanonicalEvent::PreToolUse,
        verdict: &["hookSpecificOutput.permissionDecision"],
        reason: &["hookSpecificOutput.permissionDecisionReason"],
        context: Some("hookSpecificOutput.additionalContext"),
        verdict_tokens: &[VerdictTokens {
            allow: Some("allow"),
            deny: Some("deny"),
            ask: Some("ask"),
        }],
        event_echo: Some(EVENT_ECHO_FIELD),
        user_message: Some("systemMessage"),
        stop: Some("continue"),
        stop_reason: Some("stopReason"),
        ..BASE
    },
    ProjectionRow {
        client: "qoder",
        event: CanonicalEvent::PostToolUse,
        context: Some("hookSpecificOutput.additionalContext"),
        forbidden: &["updatedInput"],
        event_echo: Some(EVENT_ECHO_FIELD),
        user_message: Some("systemMessage"),
        stop: Some("continue"),
        stop_reason: Some("stopReason"),
        result_rewrite: Some(ResultTarget {
            path: "hookSpecificOutput.updatedToolOutput",
            wrap: ResultWrap::Verbatim,
        }),
        ..BASE
    },
    ProjectionRow {
        client: "qoder",
        event: CanonicalEvent::SessionStart,
        context: Some("hookSpecificOutput.additionalContext"),
        forbidden: &["decision", "updatedInput"],
        event_echo: Some(EVENT_ECHO_FIELD),
        user_message: Some("systemMessage"),
        ..BASE
    },
    ProjectionRow {
        client: "qoder",
        event: CanonicalEvent::Stop,
        forbidden: &["updatedInput"],
        event_echo: Some(EVENT_ECHO_FIELD),
        user_message: Some("systemMessage"),
        stop: Some("continue"),
        stop_reason: Some("stopReason"),
        ..BASE
    },
    ProjectionRow {
        client: "droid",
        event: CanonicalEvent::PreToolUse,
        verdict: &["hookSpecificOutput.permissionDecision"],
        reason: &["hookSpecificOutput.permissionDecisionReason"],
        mutation: Some("hookSpecificOutput.updatedInput"),
        verdict_tokens: ALLOW_DENY_ASK,
        event_echo: Some(EVENT_ECHO_FIELD),
        user_message: Some("systemMessage"),
        stop: Some("continue"),
        stop_reason: Some("stopReason"),
        ..BASE
    },
    ProjectionRow {
        client: "droid",
        event: CanonicalEvent::PostToolUse,
        verdict: DECISION,
        reason: REASON,
        forbidden: &["updatedInput"],
        verdict_tokens: BLOCK,
        event_echo: Some(EVENT_ECHO_FIELD),
        user_message: Some("systemMessage"),
        stop: Some("continue"),
        stop_reason: Some("stopReason"),
        ..BASE
    },
    ProjectionRow {
        client: "droid",
        event: CanonicalEvent::SessionStart,
        context: NESTED_CONTEXT,
        forbidden: &["decision", "updatedInput"],
        event_echo: Some(EVENT_ECHO_FIELD),
        user_message: Some("systemMessage"),
        stop: Some("continue"),
        stop_reason: Some("stopReason"),
        ..BASE
    },
    ProjectionRow {
        client: "droid",
        event: CanonicalEvent::Stop,
        verdict: DECISION,
        reason: REASON,
        forbidden: &["updatedInput"],
        verdict_tokens: BLOCK,
        event_echo: Some(EVENT_ECHO_FIELD),
        user_message: Some("systemMessage"),
        stop: Some("continue"),
        stop_reason: Some("stopReason"),
        ..BASE
    },
    ProjectionRow {
        client: "cursor",
        event: CanonicalEvent::PreToolUse,
        verdict: &["permission"],
        reason: &["agent_message", "user_message"],
        mutation: Some("updated_input"),
        verdict_tokens: ALLOW_DENY,
        ..BASE
    },
    ProjectionRow {
        client: "cursor",
        event: CanonicalEvent::PostToolUse,
        context: Some("additional_context"),
        result_rewrite: Some(ResultTarget {
            path: "updated_mcp_tool_output",
            wrap: ResultWrap::Verbatim,
        }),
        ..BASE
    },
    ProjectionRow {
        client: "cursor",
        event: CanonicalEvent::SessionStart,
        context: Some("additional_context"),
        ..BASE
    },
    ProjectionRow {
        client: "cursor",
        event: CanonicalEvent::Stop,
        ..BASE
    },
    ProjectionRow {
        client: "junie",
        event: CanonicalEvent::PreToolUse,
        verdict: DECISION,
        reason: REASON,
        context: Some("additionalContext"),
        mutation: Some("updatedInput"),
        verdict_tokens: ALLOW_DENY_ASK,
        ..BASE
    },
    ProjectionRow {
        client: "junie",
        event: CanonicalEvent::PostToolUse,
        verdict: DECISION,
        reason: REASON,
        context: NESTED_CONTEXT,
        verdict_tokens: BLOCK,
        result_rewrite: Some(ResultTarget {
            path: "hookSpecificOutput.updatedToolOutput",
            wrap: ResultWrap::Verbatim,
        }),
        ..BASE
    },
    ProjectionRow {
        client: "junie",
        event: CanonicalEvent::SessionStart,
        ..BASE
    },
    ProjectionRow {
        client: "junie",
        event: CanonicalEvent::Stop,
        verdict: DECISION,
        reason: REASON,
        verdict_tokens: BLOCK,
        ..BASE
    },
    ProjectionRow {
        client: "antigravity",
        event: CanonicalEvent::PreToolUse,
        verdict: DECISION,
        reason: REASON,
        verdict_tokens: ALLOW_DENY_ASK,
        ..BASE
    },
    ProjectionRow {
        client: "antigravity",
        event: CanonicalEvent::PostToolUse,
        ..BASE
    },
    ProjectionRow {
        client: "antigravity",
        event: CanonicalEvent::Stop,
        verdict: DECISION,
        reason: REASON,
        // Stop's `decision: "continue"` keeps the agent running, which is how
        // Antigravity spells a block here; it has no `allow` or `ask` token.
        verdict_tokens: &[VerdictTokens {
            allow: None,
            deny: Some("continue"),
            ask: None,
        }],
        ..BASE
    },
    ProjectionRow {
        client: "gemini",
        event: CanonicalEvent::PreToolUse,
        verdict: DECISION,
        reason: REASON,
        verdict_tokens: ALLOW_DENY,
        event_echo: Some(EVENT_ECHO_FIELD),
        ..BASE
    },
    ProjectionRow {
        client: "gemini",
        event: CanonicalEvent::PostToolUse,
        verdict: DECISION,
        reason: REASON,
        context: NESTED_CONTEXT,
        verdict_tokens: DENY,
        event_echo: Some(EVENT_ECHO_FIELD),
        ..BASE
    },
    ProjectionRow {
        client: "gemini",
        event: CanonicalEvent::SessionStart,
        context: NESTED_CONTEXT,
        event_echo: Some(EVENT_ECHO_FIELD),
        ..BASE
    },
    ProjectionRow {
        client: "gemini",
        event: CanonicalEvent::Stop,
        verdict: DECISION,
        reason: REASON,
        verdict_tokens: DENY,
        event_echo: Some(EVENT_ECHO_FIELD),
        ..BASE
    },
    ProjectionRow {
        client: "kiro",
        event: CanonicalEvent::PreToolUse,
        mutation: Some("hookSpecificOutput.updatedInput"),
        ..BASE
    },
    ProjectionRow {
        client: "kiro",
        event: CanonicalEvent::PostToolUse,
        ..BASE
    },
    ProjectionRow {
        client: "kiro",
        event: CanonicalEvent::SessionStart,
        body: ResponseBody::PlainContext,
        ..BASE
    },
    ProjectionRow {
        client: "kiro",
        event: CanonicalEvent::Stop,
        verdict: DECISION,
        reason: REASON,
        verdict_tokens: BLOCK,
        ..BASE
    },
];

/// The projection row for a `(client, event)` pair, or `None` when that client
/// hosts no hook at that event (⇒ `Declined`, warn, zero outputs).
///
/// The one lookup into [`RESPONSE_PROJECTION`]; both the render-time refusal
/// and the runtime projector go through it rather than scanning the table
/// themselves (C-021).
pub fn projection_for(client: &str, event: CanonicalEvent) -> Option<&'static ProjectionRow> {
    RESPONSE_PROJECTION
        .iter()
        .find(|row| row.client == client && row.event == event)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A row that kept `BASE`'s empty client, or repeated a `(client, event)`
    /// pair, would be found by `projection_for` in an order-dependent way.
    #[test]
    fn no_row_keeps_the_base_client_or_is_duplicated() {
        for (i, row) in RESPONSE_PROJECTION.iter().enumerate() {
            assert_ne!(row.client, "", "row {i} kept the BASE client");
            assert!(
                RESPONSE_PROJECTION[..i]
                    .iter()
                    .all(|earlier| (earlier.client, earlier.event) != (row.client, row.event)),
                "{}/{} appears twice",
                row.client,
                row.event
            );
        }
    }

    /// Qoder's Stop verdict stays empty (the CLI docs say `deny`, the SDK docs
    /// say `block`), and only PostToolUse rewrites a result, verbatim, at the
    /// CLI-documented field.
    #[test]
    fn qoder_stop_has_no_verdict_and_only_post_tool_use_rewrites_a_result() {
        let row = |event| projection_for("qoder", event).expect("row");
        let stop = row(CanonicalEvent::Stop);
        assert!(stop.verdict.is_empty() && stop.reason.is_empty());
        assert!(stop.verdict_tokens.is_empty());
        for event in [
            CanonicalEvent::PreToolUse,
            CanonicalEvent::SessionStart,
            CanonicalEvent::Stop,
        ] {
            assert!(row(event).result_rewrite.is_none(), "{event}");
        }
        let target = row(CanonicalEvent::PostToolUse).result_rewrite.expect("rewrite target");
        assert_eq!(target.path, "hookSpecificOutput.updatedToolOutput");
        assert_eq!(target.wrap, ResultWrap::Verbatim);
    }

    /// The four copilot rows cell by cell: nested verdict and `updatedInput`
    /// at PreToolUse, flat context elsewhere, a text-wrapped result rewrite at
    /// PostToolUse, and a `block` verdict at Stop. No echo field on any row.
    #[test]
    fn copilot_rows_are_pinned_cell_by_cell() {
        let row = |event| projection_for("copilot", event).expect("row");
        let pre = row(CanonicalEvent::PreToolUse);
        assert_eq!(pre.verdict, &["hookSpecificOutput.permissionDecision"]);
        assert_eq!(pre.reason, &["hookSpecificOutput.permissionDecisionReason"]);
        assert_eq!(pre.context, Some("hookSpecificOutput.additionalContext"));
        assert_eq!(pre.mutation, Some("hookSpecificOutput.updatedInput"));
        assert!(pre.result_rewrite.is_none() && pre.forbidden.is_empty());
        assert_eq!(
            pre.verdict_tokens,
            &[VerdictTokens {
                allow: Some("allow"),
                deny: Some("deny"),
                ask: Some("ask")
            }]
        );

        let post = row(CanonicalEvent::PostToolUse);
        assert!(post.verdict.is_empty() && post.reason.is_empty() && post.mutation.is_none());
        assert_eq!(post.context, Some("additionalContext"));
        assert_eq!(post.forbidden, &["updatedInput"]);
        let target = post.result_rewrite.expect("rewrite target");
        assert_eq!(target.path, "modifiedResult");
        assert_eq!(target.wrap, ResultWrap::CopilotTextResult);

        let start = row(CanonicalEvent::SessionStart);
        assert!(start.verdict.is_empty() && start.mutation.is_none());
        assert_eq!(start.context, Some("additionalContext"));
        assert_eq!(start.forbidden, &["decision"]);
        assert!(start.result_rewrite.is_none());

        let stop = row(CanonicalEvent::Stop);
        assert_eq!(stop.verdict, &["decision"]);
        assert_eq!(stop.reason, &["reason"]);
        assert!(stop.context.is_none() && stop.mutation.is_none() && stop.result_rewrite.is_none());
        assert_eq!(stop.forbidden, &["updatedInput"]);
        assert_eq!(
            stop.verdict_tokens,
            &[VerdictTokens {
                allow: Some("allow"),
                deny: Some("block"),
                ask: None
            }]
        );

        for event in [
            CanonicalEvent::PreToolUse,
            CanonicalEvent::PostToolUse,
            CanonicalEvent::SessionStart,
            CanonicalEvent::Stop,
        ] {
            assert_eq!(row(event).event_echo, None, "{event}");
        }
    }

    fn cell(client: &str, event: CanonicalEvent) -> &'static ProjectionRow {
        projection_for(client, event).unwrap_or_else(|| panic!("no row for {client}/{event}"))
    }

    fn tok(allow: Option<&'static str>, deny: Option<&'static str>, ask: Option<&'static str>) -> VerdictTokens {
        VerdictTokens { allow, deny, ask }
    }

    /// One cell: verdict path, its tokens, reason paths, context, mutation, result rewrite path.
    #[expect(
        clippy::too_many_arguments,
        reason = "a cell is eight facts; a struct would restate the row"
    )]
    fn pin(
        client: &str,
        event: CanonicalEvent,
        verdict: &[&str],
        tokens: &[VerdictTokens],
        reason: &[&str],
        context: Option<&str>,
        mutation: Option<&str>,
        rewrite: Option<&str>,
    ) {
        let row = cell(client, event);
        let at = format!("{client}/{event}");
        assert_eq!(row.verdict, verdict, "{at} verdict");
        assert_eq!(row.verdict_tokens, tokens, "{at} tokens");
        assert_eq!(row.reason, reason, "{at} reason");
        assert_eq!(row.context, context, "{at} context");
        assert_eq!(row.mutation, mutation, "{at} mutation");
        assert_eq!(row.result_rewrite.map(|t| t.path), rewrite, "{at} result_rewrite");
        assert_eq!(row.body, ResponseBody::Json, "{at} body");
    }

    const NESTED_CTX: Option<&str> = Some("hookSpecificOutput.additionalContext");
    const NESTED_VERDICT: &[&str] = &["hookSpecificOutput.permissionDecision"];
    const NESTED_REASON: &[&str] = &["hookSpecificOutput.permissionDecisionReason"];
    const NESTED_INPUT: Option<&str> = Some("hookSpecificOutput.updatedInput");

    #[test]
    fn droid_rows_are_claude_shaped_with_context_at_session_start_only() {
        use CanonicalEvent::*;
        let block = [tok(None, Some("block"), None)];
        let all = [tok(Some("allow"), Some("deny"), Some("ask"))];
        pin(
            "droid",
            PreToolUse,
            NESTED_VERDICT,
            &all,
            NESTED_REASON,
            None,
            NESTED_INPUT,
            None,
        );
        pin(
            "droid",
            PostToolUse,
            &["decision"],
            &block,
            &["reason"],
            None,
            None,
            None,
        );
        pin("droid", SessionStart, &[], &[], &[], NESTED_CTX, None, None);
        pin("droid", Stop, &["decision"], &block, &["reason"], None, None, None);
        for event in CanonicalEvent::ALL {
            assert_eq!(cell("droid", event).event_echo, Some(EVENT_ECHO_FIELD), "{event}");
        }
    }

    #[test]
    fn cursor_rows_have_a_pre_verdict_without_ask_and_flat_snake_case_fields() {
        use CanonicalEvent::*;
        let t = [tok(Some("allow"), Some("deny"), None)];
        pin(
            "cursor",
            PreToolUse,
            &["permission"],
            &t,
            &["agent_message", "user_message"],
            None,
            Some("updated_input"),
            None,
        );
        pin(
            "cursor",
            PostToolUse,
            &[],
            &[],
            &[],
            Some("additional_context"),
            None,
            Some("updated_mcp_tool_output"),
        );
        pin(
            "cursor",
            SessionStart,
            &[],
            &[],
            &[],
            Some("additional_context"),
            None,
            None,
        );
        pin("cursor", Stop, &[], &[], &[], None, None, None);
        let target = cell("cursor", PostToolUse).result_rewrite.expect("rewrite");
        assert_eq!(target.wrap, ResultWrap::Verbatim);
    }

    #[test]
    fn junie_rows_carry_a_post_block_and_a_result_rewrite_but_no_session_start_context() {
        use CanonicalEvent::*;
        let block = [tok(None, Some("block"), None)];
        let all = [tok(Some("allow"), Some("deny"), Some("ask"))];
        pin(
            "junie",
            PreToolUse,
            &["decision"],
            &all,
            &["reason"],
            Some("additionalContext"),
            Some("updatedInput"),
            None,
        );
        pin(
            "junie",
            PostToolUse,
            &["decision"],
            &block,
            &["reason"],
            NESTED_CTX,
            None,
            Some("hookSpecificOutput.updatedToolOutput"),
        );
        pin("junie", SessionStart, &[], &[], &[], None, None, None);
        pin("junie", Stop, &["decision"], &block, &["reason"], None, None, None);
        let target = cell("junie", PostToolUse).result_rewrite.expect("rewrite");
        assert_eq!(target.wrap, ResultWrap::Verbatim);
    }

    /// Antigravity has no SessionStart row; its Stop verdict spells `deny` as
    /// `continue` and has no `allow` or `ask` token.
    #[test]
    fn antigravity_stop_inverts_deny_and_session_start_has_no_row() {
        use CanonicalEvent::*;
        let all = [tok(Some("allow"), Some("deny"), Some("ask"))];
        pin(
            "antigravity",
            PreToolUse,
            &["decision"],
            &all,
            &["reason"],
            None,
            None,
            None,
        );
        pin("antigravity", PostToolUse, &[], &[], &[], None, None, None);
        pin(
            "antigravity",
            Stop,
            &["decision"],
            &[tok(None, Some("continue"), None)],
            &["reason"],
            None,
            None,
            None,
        );
        assert!(projection_for("antigravity", SessionStart).is_none());
    }

    #[test]
    fn gemini_rows_echo_the_event_and_decline_the_mutator() {
        use CanonicalEvent::*;
        let deny = [tok(None, Some("deny"), None)];
        let pre = [tok(Some("allow"), Some("deny"), None)];
        pin("gemini", PreToolUse, &["decision"], &pre, &["reason"], None, None, None);
        pin(
            "gemini",
            PostToolUse,
            &["decision"],
            &deny,
            &["reason"],
            NESTED_CTX,
            None,
            None,
        );
        pin("gemini", SessionStart, &[], &[], &[], NESTED_CTX, None, None);
        pin("gemini", Stop, &["decision"], &deny, &["reason"], None, None, None);
        for event in CanonicalEvent::ALL {
            assert_eq!(cell("gemini", event).event_echo, Some(EVENT_ECHO_FIELD), "{event}");
        }
    }

    #[test]
    fn kiro_rows_are_plain_context_at_session_start_and_a_stop_block_elsewhere_json() {
        use CanonicalEvent::*;
        pin("kiro", PreToolUse, &[], &[], &[], None, NESTED_INPUT, None);
        pin("kiro", PostToolUse, &[], &[], &[], None, None, None);
        pin(
            "kiro",
            Stop,
            &["decision"],
            &[tok(None, Some("block"), None)],
            &["reason"],
            None,
            None,
            None,
        );
        let start = cell("kiro", SessionStart);
        assert_eq!(start.body, ResponseBody::PlainContext);
        assert!(start.verdict.is_empty() && start.mutation.is_none());
    }

    /// Plain-text answers are the exception: a row without a JSON answer
    /// (no verdict, no reason) is the only kind that may use them.
    #[test]
    fn only_rows_without_json_answers_use_plain_context() {
        for row in RESPONSE_PROJECTION {
            if row.body == ResponseBody::PlainContext {
                assert!(
                    row.verdict.is_empty() && row.reason.is_empty(),
                    "{}/{} has JSON targets and a plain body",
                    row.client,
                    row.event
                );
            }
        }
    }
}
