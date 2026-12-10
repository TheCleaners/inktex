# Structured input: matrices, multi-line derivations, long proofs

Users draw more than single expressions:
- **Matrices:** grids of entries inside brackets, possibly with dots
  (`\cdots`, `\vdots`, `\ddots`).
- **Multi-line derivations:** chains of steps that line up on a relation
  symbol (`=`, `\le`, `\iff`). These become an `align` environment.
- **Cases and piecewise definitions.**
- **Long proofs:** built up over several minutes on a large canvas. On e-ink
  tablets this is the normal way of working.

Recognition models are trained mostly on single expressions. Their accuracy
drops quickly as the input grows, so InkTeX does not send a whole page to
the model as one image. Instead, a **layout layer** splits the ink into
regions, recognizes each region on its own, and assembles the LaTeX.

## Staging

The first version recognizes a single expression. Structured input comes
later, once it can be evaluated on real samples. The first version still
builds the following extension points, so that adding structure is
additive rather than a rewrite.

| Extension point | First version | Later |
|---|---|---|
| `InkDocument` → `Block` → `Region` model | Always one block with one region, kind `Expression` | Several blocks, with kinds `Lines`, `Matrix` and `Cases` |
| Stroke IDs | Every stroke gets a stable ID, used by undo and erase | Regions reference strokes by ID |
| `Layout` trait in inktex-core | Identity: the whole canvas is one region | Geometric analysis, user hints, and blends of the two |
| Assembly step (regions → LaTeX) | Returns the single region's LaTeX | Builds `aligned`, matrix and `cases` environments |
| Dirty-region tracking | The single region is always dirty | Only regions whose strokes changed are recognized again |
| Candidates and commits keyed by block ID | One block | Many blocks |
| `block_kind` in recognizer options and model manifests | Always `Expression` | Whole-block candidates from models that support them |
| Multi-line commit path in frontends | Exists, even if only single lines are produced | Used by `aligned` and matrix output |
| Pad UI layer for structure hints | Absent | Templates, guides, alignment markers |

Rules that keep this open:
- **Model-agnostic placement:** layout and assembly live in inktex-core,
  never in the recognizer or in a frontend. The recognizer always sees one
  region at a time.
- **Extensible wire formats:**
  - Stroke and point formats carry a version, and the D-Bus interfaces
    reserve an `a{sv}` options or extras argument.
  - New fields go into these extras: tilt, rotation, pen button, eraser
    end.
  - When a breaking change is needed, the interface gets a new number
    (`Recognizer2`). It never changes in place.
- **The InkDocument is the source of truth.** The pad renders it and
  frontends commit from it. Neither keeps a separate copy of the strokes.

## Ink document model

The canvas holds a document, not a single list of strokes:

```
InkDocument
 └─ Block                      one formula, matrix, or aligned group
     ├─ kind: Expression | Lines | Matrix | Cases
     ├─ strokes                 for Expression blocks
     └─ children                for Lines (rows) and Matrix (cells)
         └─ Region              strokes + recognition result + candidates
```

- **Every region keeps its own result and candidates.** Correcting one
  matrix entry or one line of a proof does not re-recognize, or disturb,
  the rest of the block.
- **Edits mark regions dirty.** Adding, erasing or moving strokes marks
  the affected regions dirty, and only dirty regions are sent for
  recognition again.
- **The model lives in inktex-core.** It is serializable, so a session can
  be saved, reloaded, or contributed as evaluation data.

## Layout analysis

Layout analysis runs in inktex-core, before any recognition. It is
geometric and does not depend on the model.

1. **Line segmentation:** splits the ink into rows. It projects strokes
   onto the vertical axis and looks for gaps, with tolerance for tall
   symbols (`\sum`, fractions, integrals) that reach into the gap.
2. **Alignment detection:** within a group of lines, finds relation
   symbols that share roughly the same x-position, then emits
   `\begin{aligned} … & = … \\ … \end{aligned}`. A row that starts with a
   relation is a continuation line (`& = …`).
3. **Matrix detection:**
   - Finds tall bracket strokes on the left and right.
   - Clusters the ink between them into rows and columns.
   - Recognizes each cell, and chooses the environment from the bracket
     shape: `pmatrix`, `bmatrix`, `vmatrix`, `Bmatrix`.
4. **Cases detection:** a single tall left brace followed by rows, giving
   `cases`.
5. **Fallback:** if layout analysis is unsure, the block is recognized as
   one image. The user can then choose between the structured candidate and
   the whole-block candidate.

## Explicit structure from the user

Automatic analysis guesses. The pad also lets the user state the structure
directly, which is faster and more reliable for large inputs:

- **Matrix template:** choose rows × columns and a bracket style. The pad
  draws faint cell guides, and each cell's ink is recognized on its own.
- **Line guides:** ruled lines like lined paper. Each line is one row of an
  `aligned` block.
- **Alignment marker:** tap a symbol in a line to mark it as that row's
  alignment point (`&`).
- **Split and merge:** draw a separator to split a region, or select two
  regions to merge them.

Explicit structure always wins over automatic detection.

## Output

- **What a block produces:** one LaTeX string, either the whole environment
  or just its body, as the user configures. Commit options:
  - the environment alone
  - wrapped in `$$…$$` or `\[…\]`
  - inside a full `align*` environment
- **Committing multi-line output:** one commit with embedded newlines. Most
  applications accept this. For targets that do not (single-line fields),
  the frontend can join the rows with spaces instead.
- **Unicode form:** only for blocks that convert losslessly. Matrices and
  aligned blocks generally do not, so they are offered as LaTeX only.

## Large canvases and e-ink

- **The canvas can grow.** The pad can be resized or made fullscreen, and
  the canvas scrolls vertically for long proofs. Recognition works on
  blocks, so canvas size does not affect latency.
- **E-ink mode:**
  - **Display:** no animations, high-contrast monochrome rendering, and
    large touch targets.
  - **Redraws:** minimal. Draw strokes once and avoid full-surface
    repaints, which trigger slow full refreshes.
  - **Candidates:** a candidate strip that updates in place, rather than
    popups.
- **Pen features:** a pen eraser end and pen barrel buttons can act as erase
  and select.
- **Devices:** Linux e-ink devices run the same Linux pad. Android-based
  e-ink tablets are covered by the Android frontend, whose input view is
  the canvas (see [platforms.md](platforms.md)).

## Recognizer interface

The recognizer still recognizes one region image at a time. Layout analysis
and assembly happen in inktex-core, so they work the same with every model
and backend.

There is one exception: models that handle whole blocks well, for example
a large GPU model recognizing a full matrix. A model can declare which block
kinds it supports in its manifest. For those kinds, the core also requests a
whole-block candidate, alongside the structured result.
