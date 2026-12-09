# Re-print: a goal file as the source

Loaded by [`SKILL.md` § Re-print](../SKILL.md#re-print) when the source is
a goal file. The links below are relative to this file's skill directory.

A goal file source writes nothing. It checks, each failure a halt naming
the section and the fix: the template's seven fixed `##` headings; with
`issues` off, a `### Would-be issues` heading under § Issue resolution;
§ Loop shape's entry reads `Run the /hex-<mode> skill on <x>.` on one line,
`<mode>` one of architect, plan, execute, review, finalize and `<x>` not
empty; none of the template's own placeholder strings (`<title>`,
`<pointer>`, `<N>` and the rest) left outside an HTML comment, while other
`<…>` text such as `Vec<T>`, and text inside a quoted echo, is content;
every `- [ ]` / `- [x]` item under § Definition of done (continuation lines
and HTML comments skipped) in the line format; `Refinement rounds:` a
positive integer. A PR `Source:` binds only when the file was never
committed, or when the human passes that same PR ref, because a run may have
edited a committed file; else halt with `Fix:` pass the PR ref, or run
`/hex-loop <the PR>` for a fresh goal file. A bound PR is re-fetched and
put through the PR checks, with the note `— re-print: PR binding <url> →
"<branch>"`. Grants come only from this invocation's extras, the permission answer and the hint;
§ Autonomy's mirror is no source, so mirrored grants not re-supplied get
`— re-print: grants recorded in § Autonomy not re-supplied: <list>` and
narrowings that qualified a finalize act get `— re-print: narrowings
recorded in § Autonomy not re-supplied: <list>`. § Autonomy's forbidden
finalize acts still pass `--withhold`, with `— re-print: finalize acts
withheld: <list>`, since narrowing is safe from any source. A re-print takes widening extras,
restrictions on a grant or a finalize act, and the bound PR ref; any other
extras sentence halts (`Fix:` edit <goal file>, then `/hex-loop <goal file>
<widening extras>`).
