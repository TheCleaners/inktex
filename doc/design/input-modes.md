# Input modes

## TeX mode

TeX mode is the default whenever InkTeX is the active input method.

- **Typing `\` starts a preedit.** Each further character narrows the
  candidates: `\al` offers `α \alpha`, `ℵ \aleph`, and so on. An exact match
  is listed first, then shorter commands before longer ones.
- **A command name is a run of letters, as in TeX.** Letters always extend
  it, even past a complete command: `\nota` is not `\not` followed by `a`.
  Other characters extend it only where the table has such a command
  (`\^2`, `\_+`).
- **Any other character ends the command and is typed as usual.** This
  includes space, punctuation and digits that extend nothing.
  - If a candidate is highlighted, it is committed.
  - Otherwise an exact match is committed.
  - Otherwise the command's text is committed unchanged (`\alph,` stays as
    typed).
  - A following `\`, `^` or `_` starts the next composition straight away
    (`\alpha\beta` → `αβ`).
- **Picking and editing candidates:**
  - **Tab** completes to the highlighted or first candidate.
  - **Number keys** pick from the current page. They act as picks only when
    no command continues with that digit.
  - **Up, Down, Page Up and Page Down** move the highlight.
  - **Enter** commits like a terminator but types nothing.
  - **Escape** and **Shift+Space** commit the command's text unconverted.
  - **Backspace** edits the command. Deleting the `\` ends the composition.
- **Shortcuts end the composition.** A key with Control, Alt or Super, or a
  key TeX mode has no use for, commits the composition's unconverted text
  and then passes through to the application.
- **Superscripts and subscripts:** `^` and `_`, followed by a character or a
  `{…}` group, produce Unicode superscripts and subscripts where they exist
  (`x^2` → `x²`, `a_i` → `aᵢ`, `x^{10}` → `x¹⁰`). If any character in the
  group has no Unicode form, the group is committed as literal LaTeX. This
  conversion can be turned off.
- **Combining accents:** `\hat{x}` → `x̂`, `\vec{v}` → `v⃗`. A group of more
  than one character stays literal, because Unicode has no wide accents.
- **Focus loss:** when focus moves away mid-composition, the composition's
  text is committed unconverted, so nothing typed is lost.
- **Ordinary typing:** outside a preedit, keys pass through unchanged. TeX
  mode should not get in the way of ordinary typing.

The symbol table is generated at build time from a permissively licensed
source. Julia's LaTeX-completion table (MIT) is the first choice. User
additions go in a separate overlay file.

## Ink mode

- A configurable hotkey or the input method menu opens the drawing pad. The
  pad shows:
  - the canvas
  - a candidate strip (rendered formula plus LaTeX source)
  - controls for undo, clear, and commit form (LaTeX or Unicode)
- Recognition runs after a pause following pen-up, or immediately when the
  user asks. It does not run on every point.
- Choosing a candidate commits it and clears the canvas. The pad stays open
  for the next formula until the user dismisses it.
- **Commit form:**
  - **LaTeX:** the source text, for example `\frac{a}{b}`, with an option
    to wrap it in `$…$`.
  - **Unicode:** the LaTeX runs through the TeX-mode converter. This form is
    offered only when the whole formula converts losslessly. `\frac{a}{b}`
    becomes `a/b` only if the user enables lossy linearization.
- The pad must work with a mouse or touchpad as well as with a pen or touch.
  Crude, jagged strokes are expected input, not an edge case.

## Switching between modes

- The two modes do not compete for keys. TeX mode reacts only to typing, and
  ink mode only to the pad. Both stay available at the same time, so no
  global mode toggle is needed.
- A user who only wants one mode can disable the other in settings. For
  example, a pen-only user can turn off TeX-mode key handling, so that InkTeX
  stays out of the way until the pad is opened.
