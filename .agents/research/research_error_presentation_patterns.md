# Research: Error presentation patterns (VS Code extension and ratatui TUI)

## Metadata

**Date:** 2026-11-30
**Domain:** cli
**Triggered by:** Design of one error presenter for the `grim` VS Code extension and the `grim` TUI, driven by the CLI's machine-readable error (`code`, `reason`, `retryable`, `forceable`).
**Expires:** 2027-05-30 (VS Code notification behaviour and TUI projects move; re-verify earlier if VS Code changes its notification UI).

Web access worked (WebFetch and WebSearch). Claims marked **(unverified memory)** could not be confirmed from a fetched page. Several VS Code API facts sit in a 2.4 MB page that the fetcher truncated, so they are cited from search results or marked unverified.

## Direct Answer

- **VS Code:** use a non-modal error notification by default, with at most 3 action buttons, and put the single most likely fix first. Use `{ modal: true }` only when the user must decide right now and the command was one they started. Do not make plain failures modal.
- **TUI:** the error is a styled status line plus a kept last error (so the next refresh cannot erase it). Open a dialog only on request or for a blocking failure. The dialog shows the full text, Close, and at most one fix action.
- **Severity marker:** colour plus a text or glyph marker such as `error:` or `[!]`. Honour `NO_COLOR`.
- **Batch:** aggregate. One notification or one dialog with a count and a list, never one per item.
- **Never offer** a one-click button that grants trust, runs a downloaded or workspace-supplied command, or overwrites or deletes user data (forceable actions need an explicit confirm naming what is lost).

## Technology Landscape

### Trending (gaining momentum)

| Tool/Pattern | Adoption Signal | Key Benefit | Relevance to Grimoire |
|-------------|----------------|-------------|-------------------|
| Error plus one remedy action in the same surface | VS Code guideline asks for an action on errors: https://code.visualstudio.com/api/ux-guidelines/notifications | Removes a search step | Core of the planned presenter |
| "Go to output" or "Open logs" as the escape hatch | `vscode-languageclient` shared helper uses `'Go to output'`: https://raw.githubusercontent.com/microsoft/vscode-languageserver-node/main/client/src/common/client.ts | One known place for full detail | Use "Show Output" as the universal last button |

### Established (proven, widely accepted)

| Tool/Pattern | Status | Notes |
|-------------|--------|-------|
| Non-modal toast for failures, modal only for must-decide | Standard (VS Code guideline) | https://code.visualstudio.com/api/ux-guidelines/notifications |
| Severity-styled status message with a bottom-row message line (helix) | Mature | Helix picks the `error` theme style for `Severity::Error`, else `ui.text`: https://raw.githubusercontent.com/helix-editor/helix/master/helix-term/src/ui/editor.rs |
| Timed flash with levels (k9s) | Mature | `FlashInfo/Warn/Err`, `DefaultFlashDelay = 6s`, new message restarts the timer: https://raw.githubusercontent.com/derailed/k9s/master/internal/model/flash.go |
| Blocking message popup for errors (gitui) | Mature | `InternalEvent::ShowErrorMsg` opens `MsgPopup::show_error`: https://raw.githubusercontent.com/gitui-org/gitui/master/src/app.rs |
| Colour never the only signal | W3C WCAG 1.4.1 Level A | https://w3.org/WAI/WCAG22/Understanding/use-of-color.html |
| `NO_COLOR` | De facto CLI standard | https://no-color.org/ |

### Emerging (early but promising)

| Tool/Pattern | Signal | Worth Watching Because |
|-------------|--------|----------------------|
| Workspace Trust as the gate for anything that runs workspace code | VS Code docs: Restricted Mode disables tasks, debugging, terminal, executable-path settings: https://code.visualstudio.com/docs/editing/workspaces/workspace-trust | Frames why a "trust this" fix button is a security smell |

### Declining (losing mindshare)

| Tool/Pattern | Signal | Avoid Because |
|-------------|--------|---------------|
| Modal "OK" error dialogs for routine failures | KDE HIG: people learn to dismiss common modals without reading: https://develop.kde.org/hig/components/assistance/message | Click-through training |
| Error text only in a transient flash that the next refresh erases | Pattern in k9s is timed clear (6 s), which loses the error if the user looked away | Our TUI today does this on every refresh; keep a last error |

## Design Patterns Worth Considering

- **One shared notify helper with a default escape action.** `vscode-languageclient` routes every message through one `showNotificationMessage` helper that appends `'Go to output'`; its init-failure path also offers a `Retry` item. Used by: every LSP extension. https://raw.githubusercontent.com/microsoft/vscode-languageserver-node/main/client/src/common/client.ts
- **Modal only with a close affordance.** `MessageItem.isCloseAffordance` is a hint for modal dialogs for the item triggered on cancel (Esc), and it is ignored for non-modal messages. `MessageOptions.detail` is only shown for modal messages. https://raw.githubusercontent.com/microsoft/vscode/main/src/vscode-dts/vscode.d.ts
- **Modal confirm for risky warnings.** rust-analyzer uses a modal warning with one action ("Open rust-toolchain file") for a toolchain mismatch. https://raw.githubusercontent.com/rust-lang/rust-analyzer/master/editors/code/src/ctx.ts
- **Log then reveal.** rust-analyzer's `Log.error` writes to the output channel and reveals it rather than raising a notification. https://raw.githubusercontent.com/rust-lang/rust-analyzer/master/editors/code/src/util.ts
- **Level-tagged flash with a timer reset** (k9s). Newest message wins, buffered channel of 3. https://raw.githubusercontent.com/derailed/k9s/master/internal/model/flash.go
- **Error as event on a queue** (gitui): code pushes `ShowErrorMsg`, the app owns the popup. This keeps the presenter in one place. https://raw.githubusercontent.com/gitui-org/gitui/master/src/app.rs
- **Azure extension helper** shows single-line errors as notifications and multi-line errors in the Output window (from a package summary, secondary source). https://socket.dev/npm/package/@microsoft/vscode-azext-utils/overview/2.2.0

## Key Findings

1. VS Code's UX page types errors as "a failure, with an action to resolve it" and warnings as "an issue ... that needs user input, include actions". It sets no numeric action limit. https://code.visualstudio.com/api/ux-guidelines/notifications
2. VS Code asks to show one notification at a time, combine several into one, send only when "absolutely necessary", and offer "Do not show again" on every notification. Modals only when immediate input is needed and the flow is not multi-step; never for messages needing no action or actions the user did not start. Same page.
3. `showErrorMessage` returns "a thenable that resolves to the selected item or `undefined` when being dismissed". https://code.visualstudio.com/api/references/vscode-api (the `.md` variant). One community report says Esc left the promise pending, and an extension author saw non-modal toasts hide after roughly 20 seconds (anecdote, unverified). A Retry button must treat `undefined` as "no action" and must not await the promise as a blocking step. https://gitlab.com/fatihacet/gitlab-vscode-extension/-/merge_requests/24
4. NOT confirmed from a primary source: the maximum visible action buttons before overflow, and the exact `modal: true` rendering per OS (native dialog versus custom dialog depends on `window.dialogStyle`, whose current default could not be verified). Treat as **unverified memory**: the toast shows a few buttons and tucks extra ones in an overflow; keep to 3 or fewer so it never matters. Test on a real build before relying on it.
5. Real extensions: `vscode-languageclient` shows errors with `'Go to output'` and offers `Retry` on init failure; rust-analyzer shows bare `showErrorMessage` for two failures (no action) and a modal warning with one action for another. Pylance, GitLens, Docker and GitHub Pull Requests examples were **not verified** by fetch; do not cite them as conventions. The only stated convention found is the languageclient shared helper.
6. TUIs: gitui blocks on an error popup (no severity colour found, no in-popup fix action seen). k9s uses a coloured timed flash (6 s) with three levels. Helix colours an error status line with the theme's `error` style. lazygit confirmation helper shows an `ErrorToast` for small input errors and logs when a popup is already open (the new popup is dropped, only logged). https://raw.githubusercontent.com/jesseduffield/lazygit/master/pkg/gui/controllers/helpers/confirmation_helper.go . Lazygit's main error popup and command log are **unverified memory**. None of the four was seen offering a fix action inside the error surface, so a single fix button is a differentiator, not an established norm.
7. NN/g error-message guidance, as summarised by search: inline cues, toasts or banners suit minor issues; modals are for severe ones. KDE HIG: modals must offer choices, simple info or warnings should be inline, and users habituate and click through common modals. https://www.nngroup.com/articles/error-message-guidelines/ and https://develop.kde.org/hig/components/assistance/message
8. WCAG 1.4.1: colour must not be the only way to convey information, and identifying errors by colour alone is a listed failure. https://w3.org/WAI/WCAG22/Understanding/use-of-color.html . `NO_COLOR` set and non-empty means no ANSI colour. https://no-color.org/
9. Workspace Trust exists because VS Code cannot tell whether a folder is safe; Restricted Mode disables tasks, the terminal, debugging and executable-path settings, and the docs note it cannot stop a malicious extension. A fix button that trusts a workspace, or runs something the workspace named, undercuts that gate. https://code.visualstudio.com/docs/editing/workspaces/workspace-trust

## Recommendation

**VS Code**
- Non-modal `showErrorMessage` for every failure. Modal only for a command the user just started that needs a decision (for example a forceable overwrite), with `detail` for the long text and `isCloseAffordance` on the Cancel item.
- Max 3 buttons: one primary remedy chosen from `code`, then `Retry` only if `retryable`, then `Show Output` last. Rationale: the guideline demands an action on errors but gives no cap, and three cannot hit overflow; `Show Output` mirrors the languageclient convention.
- Treat a resolved `undefined` as dismissal, never as consent. Do not hold a command open on the thenable.
- Add "Do not show again" only for repeatable, low-severity remedies such as "Install grim"; never for a failure that blocks the command.
- Batch: aggregate into one notification ("3 of 12 failed") with `Show Output`; per-item detail goes to the Output channel. The guideline says combine notifications.

**TUI**
- Error-styled status line plus a kept last error that no refresh clears, only the next success or an explicit acknowledge. Add a key to reopen the last error (a minimal log view; k9s and gitui lack one, so this is our addition).
- Dialog on demand, auto-opened only when the failure leaves the user with a required decision. Contents: full text, Close, and at most one fix action. Rationale: one fix keeps Enter unambiguous and avoids click-through on a multi-button dialog.
- Batch: one dialog with a count and the first few reasons; never a dialog per item (lazygit drops a second popup, which shows the cost of stacking).
- Severity marker: always a text or glyph prefix (`error:` or `[!]`) plus the error style; under `NO_COLOR`, bold or reverse video is enough as long as the prefix remains. Success keeps a different prefix (`ok:`), so success and error never share a style.

**Never offer as a one-click fix:** trust this workspace or enable hooks or settings (consent must come from the explicit flag or a deliberate dialog, never an error button); run a command taken from the error text or workspace files; install software from a URL carried in an error; `--force`, overwrite, delete or reset user data without a confirm that names what is lost; any button whose label hides the effect. "Install grim" should open the install page or run a pinned, known command, not an arbitrary one.

## Sources

| Source | Type | Date | Relevance |
|--------|------|------|-----------|
| https://code.visualstudio.com/api/ux-guidelines/notifications | Docs | undated (current) | Error/warning/modal rules, spam, do-not-show-again |
| https://raw.githubusercontent.com/microsoft/vscode/main/src/vscode-dts/vscode.d.ts | Repo | main, fetched 2026-11-30 | `MessageOptions.modal/detail`, `isCloseAffordance` |
| https://code.visualstudio.com/api/references/vscode-api | Docs | undated | `showErrorMessage` resolves to item or `undefined` |
| https://gitlab.com/fatihacet/gitlab-vscode-extension/-/merge_requests/24 | Forum/MR | older than 18 months likely, re-verify | Anecdote: toast hides after ~20 s |
| https://raw.githubusercontent.com/microsoft/vscode-languageserver-node/main/client/src/common/client.ts | Repo | main | Shared helper with `Go to output`, `Retry` item |
| https://raw.githubusercontent.com/rust-lang/rust-analyzer/master/editors/code/src/ctx.ts | Repo | master | Modal warning with one action, bare errors |
| https://raw.githubusercontent.com/rust-lang/rust-analyzer/master/editors/code/src/util.ts | Repo | master | Log then reveal output |
| https://socket.dev/npm/package/@microsoft/vscode-azext-utils/overview/2.2.0 | Package page | undated | Single-line vs multi-line error display |
| https://raw.githubusercontent.com/derailed/k9s/master/internal/model/flash.go | Repo | master | Flash levels, 6 s delay |
| https://raw.githubusercontent.com/gitui-org/gitui/master/src/app.rs | Repo | master | Error popup via queued event |
| https://raw.githubusercontent.com/jesseduffield/lazygit/master/pkg/gui/controllers/helpers/confirmation_helper.go | Repo | master | `ErrorToast`, dropped second popup |
| https://raw.githubusercontent.com/helix-editor/helix/master/helix-term/src/ui/editor.rs | Repo | master | Severity-styled status line |
| https://www.nngroup.com/articles/error-message-guidelines/ | Article | re-verify (older than 18 months possible) | Modal for severe, toast for minor |
| https://develop.kde.org/hig/components/assistance/message | Docs | undated | Habituation to modals |
| https://w3.org/WAI/WCAG22/Understanding/use-of-color.html | Spec | WCAG 2.2 | Colour not sole signal |
| https://no-color.org/ | Spec | undated | `NO_COLOR` rule |
| https://code.visualstudio.com/docs/editing/workspaces/workspace-trust | Docs | undated | Trust gate, why not to auto-trust |

## Gaps (re-verify before relying)

- Max visible toast buttons and overflow behaviour; per-OS `modal: true` rendering; whether an auto-hidden toast keeps the promise pending.
- Pylance, GitLens, Docker, GitHub Pull Requests examples; lazygit error popup and command log; gitui and k9s severity colours in detail; btop and zellij not examined.
