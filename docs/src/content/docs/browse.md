---
title: Browse the index
description: Find and install an artifact from the terminal, the website, or VS Code.
---
<!-- doc_type: how-to -->
<!-- doc_tier: first-steps -->

Find one artifact worth installing and get it into a project. There are three
ways in, and this page walks all of them: the terminal browser, the website,
and the VS Code extension. Each one ends with an artifact installed.

## See it run

<div data-cast="/casts/browse-tui.cast" data-cast-poster="npt:0:03"></div>
<noscript><a href="/casts/browse-tui.cast">Download the recording</a></noscript>

## Browse in the terminal

`grim tui` opens a browser over every configured source. It draws a tree
grouped by browse source, the live install state of each row, and a detail
pane for the row you are on.

1. Launch it from inside the project you want to install into.

   ```sh
   grim tui
   ```

   If the project has no `grimoire.toml` yet, the browser opens your global
   setup instead. Press `g` and confirm to create the project config.

2. Press `/` and type part of a name to narrow the list.
3. Press `f` to show one kind at a time, or `F` to pick several kinds in the [filter and sort popup](#filter-sort). Press `C` to [change settings](#tui-config) without leaving the browser.
4. Move to the row you want with the arrow keys.
5. Press `i` to install it.

The row you installed changes state in place, so you see the result without
leaving the browser. Beside each row's tag sit its `Rating` and `Downloads`
counts when the browse source [publishes them](./ratings.md); a source that
publishes neither shows `-` in both cells — a dash means unknown, never zero. The browser has its own state words, and they are not the
set `grim status` prints. The two share `installed`, `outdated` and `modified`
and nothing else. Every word from both is defined once at
[artifact states](./commands.md#artifact-states).

A failed action opens an error dialog with the cause, a remedy where grim knows one,
and a `Retry`, `Relock` or `Set up project` button where a fix applies. The status
line marks the error with a leading `! `. See [when an action fails](./commands.md#tui-errors).

## Choose a theme {#themes}

The browser ships 14 built-in themes. The value set is closed: any other name
is rejected.

| Theme value | Background | Notes |
|---|---|---|
| `terminal` | Your terminal's own | The default. Uses your terminal's text and background colors and its ANSI palette. Marks the selected row with one solid bar in the accent color. |
| `dark` | Painted, neutral | Fixed 256-color palette for dark backgrounds. |
| `light` | Painted, neutral | Fixed 256-color palette for light backgrounds. |
| `catppuccin-latte` | Painted, light | [Catppuccin][catppuccin] light flavor. |
| `catppuccin-frappe` | Painted, dark | Catppuccin dark flavor. |
| `catppuccin-macchiato` | Painted, dark | Catppuccin dark flavor. |
| `catppuccin-mocha` | Painted, dark | Catppuccin darkest flavor. |
| `gruvbox-dark` | Painted, dark | [Gruvbox][gruvbox] dark variant. |
| `gruvbox-light` | Painted, light | Gruvbox light variant. |
| `solarized-dark` | Painted, dark | [Solarized][solarized] dark variant. |
| `solarized-light` | Painted, light | Solarized light variant. |
| `tokyo-night` | Painted, dark | [Tokyo Night][tokyo-night]. |
| `nord` | Painted, dark | [Nord][nord]. |
| `dracula` | Painted, dark | [Dracula][dracula]. |

`terminal` follows whatever light or dark profile your terminal uses and
never paints a background. Every other theme is a fixed palette that paints
its own background across the whole browser, so it looks the same on any
terminal profile. It draws the selected row as a subtle raised bar.

Pick one for a single run with `grim tui --theme nord`, or keep it with
`grim config set options.tui.theme nord`. The flag wins over the config key.

The 11 named themes use 24-bit color. When the terminal does not announce
24-bit color, the browser approximates them with the nearest 256 colors. It
checks that `COLORTERM` contains `truecolor` or `24bit`, and assumes Windows
consoles support it.

If `NO_COLOR` is set, the browser drops its colors. With `terminal`, the
selected row stays bold and in reverse video. A fixed theme loses its painted
background and its selection bar, and only bold remains.

## Key map

This key map belongs to `grim tui` alone, and pressing `?` shows it inside the
app. The help lists the keys below in two columns, with sibling keys such as
`i / u / d` sharing a row. It fits an 80×24 terminal, and it scrolls on a
shorter one. The website and the VS Code extension have no key map.

| Key | What it does |
|---|---|
| `↑` / `↓` | Move the selection |
| `home` / `end` | Jump to the first or last row, in both views — also inside the version picker |
| `j` / `k` | Scroll the detail pane by line |
| `pgup` / `pgdn` | Scroll the detail pane by page |
| `space` | Mark or unmark a row |
| `a` | Mark all visible rows |
| `c` | Clear the marks |
| `i` | Install the marked set, or the selection. More than one artifact asks to [confirm](./commands.md#tui) first |
| `u` | Update the marked set, or the selection. More than one artifact asks to [confirm](./commands.md#tui) first |
| `d` | Uninstall the marked set, or the selection, with the dependencies only it needed, as `grim uninstall` does. More than one artifact asks to [confirm](./commands.md#tui) first |
| `v` | Pick a specific version for the selected row |
| `o` | Open the selected entry's repository URL |
| `g` | Toggle scope between project and global. With no project config yet, it offers to create one |
| `s` | Cycle the sort order: default, name, updated, rating, downloads. The Catalog title names the active one, and the cursor returns to the top |
| `S` | Flip the active order between ascending and descending |
| `f` | Cycle a kind filter through the kinds in the catalog, one kind at a time. A wider selection from the popup collapses to the next single kind. The Catalog title names it, and the cursor returns to the top |
| `F` | Open the [filter and sort popup](#filter-sort). In a `/` search, `F` is query text |
| `C` | Open the [config popup](#tui-config). In a `/` search, `C` is query text |
| `t` | Toggle tree and flat view |
| `→` / `←` | Expand and collapse a group, in tree view. On a collapsed group or a leaf, `←` jumps to the parent |
| `z` | Fold the whole tree, in tree view. Expands everything, or collapses back to the [`expand_levels`](./configuration.md#options-tui) depth |
| `enter` | Open the detail pane, or fold a group in tree view. The only way to retry a readme or changelog that failed to load |
| `tab` / `shift-tab` | Switch the detail panel between overview, readme and changelog |
| `h` | Show or hide deprecated artifacts |
| `r` | Refresh the catalog |
| `e` | Reopen the last [error dialog](./commands.md#tui-errors). The status line ends with `(e: details)` while one is kept |
| `/` | Start a search. `enter` keeps the query. `esc` clears it, and a second `esc` leaves the search |
| `esc` | Quit, on the first press outside a search |
| `?` | Open this help |
| `q` | Quit |

## Filter and sort popup {#filter-sort}

Press `F` to open the **Filter & sort** popup. It holds seven kind
checkboxes, five sort rows (default, name, updated, rating, downloads), an
`order: asc|desc` row and a `hide deprecated` checkbox. Check two or more
kinds to see, for example, skills and rules together.

Move with `↑` and `↓`, `j` and `k`, `Home` and `End`. Press `space` or
`enter` to apply the row at once; the catalog behind the popup updates live.
`esc` or `F` closes the popup and keeps your changes. `q` quits.

The `s`, `S`, `f` and `h` keys act on the same state outside the popup. With
several kinds checked, the Catalog title names up to three (`kind: skill,
rule`) and counts more (`kind: 4 kinds`). The choice is not saved, and no
command-line flag sets it.

## Change settings in the browser {#tui-config}

Press `C` to open the **Config** popup. It lists the settings that
[`grim config list --all`](./commands.md#config) shows for the scope the
browser is on, project or global, which `g` switches. The popup edits that
scope's `grimoire.toml` and has no scope switch of its own. Its title names the
scope and the file. A global file that does not exist yet reads `not created
yet`, and the first edit creates it.

Each edit is one save, written through the same code as `grim config set`,
`unset`, `registry add` and `registry set`. Validation and messages match the
command line, and comments in the file survive. Rows sit in groups: General,
TUI, Experimental, Vendors, Registries and Plugin. Plugin rows show after you
press `A` and exist at project scope only. [Configuration](./configuration.md)
says what each key means.

| Row | Keys |
|---|---|
| Boolean | `space` or `enter` toggles it |
| Enum | `←` and `→` step through the values; `enter` opens a pick list |
| `options.clients` | `enter` opens a checklist: `space` toggles, `x` unchecks everything, `enter` saves, and nothing checked clears the key |
| Text or number | `enter` opens a one-line field: `enter` saves, an empty value clears the key, `esc` cancels. Typing appends and `backspace` deletes; there is no cursor movement or paste |
| Any set key | `x` resets it to its default |

**Reset buttons.** A row of three buttons sits under the list: **Reset**,
**Reset all** and **Close**. `tab` or `shift-tab` moves focus between the list
and the buttons, and `↓` on the last row reaches them too. `←` and `→` choose a
button, `↑` returns to the list, and `enter` or `space` runs it. While a button
has focus, the list keeps its place but highlights no row.

**Reset** does what `x` does on the row the list kept. A registry row or the
add row only says that reset applies to settings. **Reset all**, or `X` in the
list, counts the settings that are set and asks first. `enter` unsets them
all in one save, and any other key keeps them. Registries and plugin rows stay.
**Close** does what `esc` does.

`esc` or `C` closes the popup. `q` does nothing inside it. The popup is as tall
as its rows need, up to the screen, and keeps that size in every view.

**Registries.** The Registries group has one row per declared registry, with
the default marked. `enter` opens an edit form, `space` makes the registry the
default or clears the default, and `x` then `enter` removes it; any other key
keeps it. The last row adds a registry. The form holds the alias (fixed once
saved), the kind (`oci` or `index`), the locator, `default` (add only),
`insecure` (`oci` only), the include and exclude pattern lists, and the Save and
Cancel buttons. Patterns are stored as typed, and a comma is glob alternation,
not a separator. An entry with no alias is read-only here.

**When an edit applies.** A saved edit takes effect in the running browser at
once. That covers clients, the tree options, the relevance cutoff, the theme,
the default view, the sort order and direction, and deprecated visibility. A
changed registry list or filter reloads the catalog. Only a registry's
`insecure` waits for the next start, and the popup says so. Under `--registry`,
registry edits are saved but the browse set stays what the flag selected.

A saved setting replaces your live choice for that one key. Saving an unrelated
key leaves the `s`, `S`, `h` and `t` choices and any launch flag as they are.

**Preview.** In the pick list for `options.tui.theme`, the whole browser,
popup included, repaints in the highlighted theme as you move. The pick lists
for `default_view`, `sort` and `sort_order` preview the same way. `enter`
saves the value. `esc`, closing the popup or a failed save puts back what was
showing before the list opened, and a preview writes no file.

A terminal under 44 columns or 12 rows shows a one-line notice in place of the
form. Enlarge it to continue.

## Badge legend

Every row carries a badge for its install state. A group row carries the badge
of the worst state below it, so a collapsed tree still shows what needs
attention. Each state name is defined once at
[artifact states](./commands.md#artifact-states).

| Badge | Means |
|---|---|
| `✓` | Installed |
| `◆` | Via bundle, or via dependency: present only because a bundle lists it or an installed artifact requires it |
| `·` | Not installed |
| `↑` | Outdated |
| `✱` | Modified |
| `+` | Pending |
| `✘` | Integrity missing |
| `▾` / `▸` | An expanded or collapsed group, in tree view |
| `▣` | A marked row, or a group whose every descendant is marked |
| `▨` | A group with only some descendants marked |
| `3/8` | How many of a group's artifacts are installed |

## Index filters

A filter narrows one source down to the repositories your team should see. A
shared index of two thousand packages can then show a team the forty it cares
about.

A source entry may declare `include` and `exclude` glob patterns. Both
`grim search` and `grim tui` then show only the repositories those patterns
admit. A source whose filter admits nothing keeps its tree root and rolls up
as `0/0`.

A filter is read once at startup. Editing it while the browser is open changes
nothing until you quit and reopen.

The `--registry` flag is not a filter. It collapses the browse to the sources
it names, and it applies no filter at all.

A filter that admits nothing says so. `grim search` prints
`registry '<name>': filter admitted 0 of N repositories` to stderr, with a link
to the pattern rules. The TUI cannot print it, because its log goes to
`$GRIM_HOME/tui.log` while the alternate screen is up. What the browser shows
instead is a `filtered:` clause in its status line.

If a source looks empty in the TUI, run `grim search` with no query to see the
reason. The diagnostic is reported only for a bare listing, not for a search
term.

The full mechanics live in [configuration](./configuration.md). For the reason
to narrow what you see in the first place, read
[registries](./guides/registries.md).

## Browse on the website

[index.grimoire.rs](https://index.grimoire.rs) is the same catalog in a
browser. It is also the browse fallback `grim` uses when nothing else is
configured, so it is what you are searching before you configure anything.

1. Open [index.grimoire.rs](https://index.grimoire.rs) and find an artifact.
2. Follow its deep link into VS Code, then install it there.

An index site can also offer an `add-registry` deep link, which hands the
source to the extension instead of a single artifact.

## Browse in VS Code

The extension is [`grimoire-rs.grimoire-vscode`](https://marketplace.visualstudio.com/items?itemName=grimoire-rs.grimoire-vscode) on the marketplace. Its **Browse** tab
searches every configured source and puts a chip row of kinds above the
results. **Installed** lists what this workspace already has, and **Updates**
lists what has moved ahead of your lock.

1. Install [`grimoire-rs.grimoire-vscode`](https://marketplace.visualstudio.com/items?itemName=grimoire-rs.grimoire-vscode) from the marketplace.
2. Trust the workspace, because install actions run `grim`.
3. Open the **Browse** tab and search for an artifact.
4. Narrow the results with a kind chip.
5. Install it, then confirm it under **Installed**.

`Grimoire: Show Info` reports which `grim` the extension would spawn, how it
resolved that path, and what version it is.

## When grim is not on your PATH

Install actions run `grim`, so the extension has to find a binary first. When
`grim` is not on your `PATH`, the extension offers to download the release
from GitHub and verifies its checksum. Run `Grimoire: Install grim` to take
the offer. The extension's own README carries the details, so this page does
not repeat them.

## Next steps

Once you have found something worth installing,
[write your first skill](./first-skill.md) by hand and install it from a
path. To put a company registry beside the public one,
read [registries](./guides/registries.md). To decide whether an artifact lands
in one project or on the whole machine, read
[scopes and clients](./guides/scopes-and-clients.md).

<!-- external -->
[catppuccin]: https://catppuccin.com
[gruvbox]: https://github.com/morhetz/gruvbox
[solarized]: https://ethanschoonover.com/solarized/
[tokyo-night]: https://github.com/folke/tokyonight.nvim
[nord]: https://www.nordtheme.com
[dracula]: https://draculatheme.com
