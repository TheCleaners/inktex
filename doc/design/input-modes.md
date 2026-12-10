# Input modes

## TeX mode

TeX mode is the default whenever InkTeX is the active input method.

- Typing `\` starts a preedit. Each further character narrows the
  candidates: `\al` offers `α \alpha`, `ℵ \aleph`, and so on.
- When the command is complete and unambiguous, typing a terminator commits
  the symbol. Terminators are space, punctuation, or another `\`.
  - Tab or the number keys pick a candidate.
  - Escape commits the literal text.
  - Shift+Space commits the command's text unconverted.
- `^` and `_` followed by a character or a `{…}` group produce Unicode
  superscripts and subscripts where they exist (`x^2` → `x²`, `a_i` → `aᵢ`).
  When some character in the group has no Unicode form, the group is
  committed as literal LaTeX.
- Combining accents work the same way: `\hat{x}` → `x̂`, `\vec{v}` → `v⃗`.
- Outside a preedit, keys pass through unchanged. TeX mode should not get in
  the way of ordinary typing.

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
