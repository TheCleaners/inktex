# Recognition: ink to LaTeX

## Strokes or images

- **Strokes (online) recognition** reads the ink as a sequence of points
  with timing.
  - It uses stroke order and speed, and does well on clean pen input.
  - It generalizes poorly to mouse and touchpad drawing, whose stroke order
    and speed look unlike the training data.
- **Image (offline) recognition** renders the strokes to an image first.
  - It ignores drawing dynamics, so it is robust to crude input.
  - Nearly all strong open models are image-based.

**Decision:** recognize rendered images first. Always keep the raw strokes,
so that a stroke-based or hybrid model can be added later without changing
what is captured.

### Rendering rules
- Scale the ink so its bounding box is a fixed height (96 px by default).
  Flat ink (a minus sign, a fraction bar) is scaled by a quarter of its
  width instead, so it does not blow up; very wide ink is capped at a
  maximum width (1600 px).
- Render anti-aliased black on white with a fixed stroke width in output
  pixels (3 px), round caps and joins. A single-point stroke is a dot.
- Pad with a white margin (12 px).
- The same shape drawn at any size gives the same image, so the input
  device's resolution does not matter.
- Models may override these values in their manifests.
- The rendering code lives in inktex-core (`render.rs`), so every backend
  sees identical input. Resizing to the model's input happens in the
  recognizer, as model-specific preprocessing.

## Candidate models

| Model | Input | License | Weights | Size | Notes |
|---|---|---|---|---|---|
| TexTeller | image | Apache-2.0 | published, including ONNX encoder and decoder | ~300M | Trained on 80M image–formula pairs, whose handwritten part includes the training *and test* sets of public handwriting datasets: its scores on those benchmarks (CROHME, HME100K, MathWriting) overstate how it reads unseen handwriting, which only InkTeX's own evaluation set measures. ViT encoder + TrOCR decoder. On 8 CPU threads, about 0.45 s per short formula in fp32 and 0.25 s in int8. |
| pix2tex / LaTeX-OCR | image | MIT | published | small | Trained mainly on printed formulas. Weak on handwriting. |
| CoMER, BTTR, ICAL, TAMER, PosFormer | image | varies, check each | CROHME checkpoints | small | Research models. Lower accuracy than TexTeller. Beam search needs reimplementing outside the ONNX graph. |
| Small VLMs fine-tuned for math (Qwen-VL-based) | image | base-model license | some | billions of params | Accurate but too heavy for interactive use. |
| MyScript iink | strokes | commercial | on-device SDK | — | The fallback if a commercial-grade engine is ever required. |
| Detexify | strokes | MIT | — | tiny | Single symbols only. Useful for a symbol-lookup feature, not for formulas. |

**Plan:**
- Use **TexTeller** to bring up the pipeline, as a usable CPU model, and
  as the large GPU model.
- Use **InkTeX's own small model** as the CPU default.

## Models on disk

A model is a directory holding a `model.toml` manifest, the model files, the
tokenizer, and the license. The recognizer searches `$INKTEX_MODEL_PATH`,
then `$XDG_DATA_HOME/inktex/models`, then `inktex/models` under each of
`$XDG_DATA_DIRS`; the first directory holding an id wins.

The manifest carries everything model-specific, so code does not hard-code
any one model:

- `format`: the manifest format version; a newer one is refused.
- `id`, `name`, `license` (SPDX), `license_file`.
- `priority`: when no model is chosen, the installed model with the
  highest priority is used (ties: first id).
- `architecture`: picks the decoding code (`vision-encoder-decoder`).
- `block_kinds`: which block kinds the model recognizes whole (see
  [structured-input.md](structured-input.md)).
- `[files]`: encoder, decoder and tokenizer file names, and optionally
  `encoder_gpu`: a floating-point (fp16) encoder used instead of `encoder`
  when ONNX Runtime has a GPU execution provider (see
  [inference-backends.md](inference-backends.md#gpu-through-vulkan-or-webgpu-any-vendor)).
- `[input]`: input size, mean, standard deviation, trim threshold.
- `[decoder]`: start and end tokens, maximum output length.
- `[render]`: optional overrides of the rendering rules.

Unknown keys are errors, so a typo does not silently fall back to a
default. TexTeller's manifests are in `dist/models/` (`texteller`, fp32,
and `texteller-int8`). `tools/quantize-model.py` derives an int8 model
directory from any model directory (id suffixed `-int8`, priority raised
by one), with the weights in external data files next to the graphs (see
resident memory below) and an fp16 copy of the encoder for the GPU.
TexTeller's int8 directory is published, converted once, at
`TheCleaners/texteller-int8-onnx` on Hugging Face, so installing needs no
Python. `tools/fetch-texteller.sh` downloads it (or with `--fp32`,
TexTeller's original) at a pinned revision, checks every file's hash, and
installs it with its manifest.

## TexTeller pipeline

- **ONNX files:**
  - The upstream export provides an encoder and a merged decoder with a KV
    cache, in fp32.
  - Community exports add fp16, int8 and 4-bit variants, but without a KV
    cache. Those decoders rerun the whole prefix each step.
  - InkTeX re-exports with a KV cache, then quantizes.
- **Preprocessing:**
  1. Trim borders.
  2. Convert to grayscale.
  3. Bicubic resize so the longest side is 448.
  4. Normalize with the model's mean and standard deviation.
  5. Zero-pad right and bottom to 448×448.

  These parameters live in the model manifest, not in code.
- **Decoding:** with a KV cache, starting from token 0 (`<s>`), not the
  `decoder_start_token_id` in the model config. Cross-attention cache
  entries from the first step are reused for every later step.
  - **One answer:** greedy decoding that checks a draft, the previous
    answer. While the user writes, each answer is mostly the previous one
    with a little more. Every decoder run feeds the last accepted token and
    up to 12 tokens the draft proposes, and goes on along the proposal while
    the model's own choice agrees with it. After a difference, the last 3
    accepted tokens find the place in the draft again (the nearest
    occurrence). The answer is the same as plain greedy decoding; a good
    draft only means fewer runs. On the CPU a run is bound by reading the
    weights: with int8, checking 8 tokens takes 10 ms against 9 ms for one.
    Replaying the pad's recognitions of MathWriting formulas (a request at
    every pause of 350 ms or more between strokes) needs about half as many
    decoder runs as plain greedy decoding (1.9 times fewer).
  - **Several candidates:** beam search, at most 3 beams decoded as one
    batch, scored by the mean log-probability of their tokens. Once the
    first hypothesis ends after n tokens, the others get at most n/2 + 2
    more steps: a mean score can never rule out a beam that keeps repeating
    a confident token. Unfinished hypotheses rank after finished ones.
- **Detokenizing:** the tokenizer is RoBERTa byte-level BPE. Decoding ids to
  text only needs the vocabulary, the added-token list, and the inverse
  GPT-2 byte map, so no tokenizer library is required.
- **Postprocessing:** trim whitespace and remove one outer pair of display
  delimiters (`\[…\]`, `$$…$$`, `$…$`) if the model adds them; the commit
  form decides how a formula is wrapped.
- **Candidates:** a request for one candidate is decoded greedily; a
  request for more, by beam search. The pad asks in two rounds: one answer
  as soon as the pen rests, three candidates once it has rested longer (see
  [architecture.md](architecture.md)). The recognizer keeps the last
  single-answer image's encoding, so the second round only decodes.
  On 1,000 MathWriting test formulas (int8), three beams put the right
  answer (after normalizing) among the candidates for 64.0%, against 50.9%
  for greedy decoding; their best candidate is right as often as greedy
  decoding's (51.1%), so the first answer stays greedy. No output of greedy
  decoding there has unbalanced braces, so decoding needs no syntax
  constraint.
- **Accuracy on MathWriting's test set** (7,644 handwritten formulas,
  converted with `tools/inkml-to-ink.py`, int8, `inktex-recognizer eval`):
  17.7% exact, 50.5% after normalizing, token error rate 10.0%. About 240
  of the remaining misses differ only in notation (braces, `\mathrm`, dot
  styles); the rest are misreadings. TexTeller trained on this test set, so
  this overstates it on unseen handwriting; it is a baseline for comparing
  rendering settings and models. Its exact-match rate is held down by the
  labels' style (MathWriting's normalized LaTeX) more than by reading.
- **Cost on the CPU** (8 threads, a formula of about 30 tokens):

  | Weights | Size | Encode | Decode per token | Total | Load |
  |---|---|---|---|---|---|
  | fp32 | 1.25 GB | 250 ms | 24 ms | ~0.95 s | 1.7 s |
  | int8 (dynamic, MatMul/Gemm) | 0.37 GB | 170 ms | 10 ms | ~0.45 s | 0.8 s |

  Each token reads all of the decoder's weights, so decoding is bound by
  memory bandwidth: it stops improving beyond about 4 threads, while
  encoding keeps scaling with threads. A short formula (7 tokens) takes
  about 270 ms with int8. The int8 model gives the same results on the test
  fixtures; its accuracy on real ink needs the evaluation set.
  `inktex-recognizer bench` prints this breakdown, with the load time and
  the resident memory.
- **Resident memory** (int8, after recognitions):

  | Weights stored | CPU arena | Resident |
  |---|---|---|
  | inside the graph files | on | ~830 MB |
  | inside the graph files | off | ~630 MB |
  | external data files | on | ~590 MB |
  | external data files | off (the recognizer's setting) | ~450 MB |

  - ONNX Runtime's CPU arena grows in power-of-two chunks and never gives
    memory back. The recognizer turns it off; recognition is no slower
    without it.
  - When the weights are inside a graph file, ONNX Runtime parses them
    with the graph and copies them into its tensors. The parsed copy is
    freed, but the C library keeps most of that heap. With the weights in
    an external data file (`NAME.onnx.data`, which ONNX Runtime finds next
    to the graph) they are read straight into the tensors.
    `tools/quantize-model.py` writes the int8 model that way; the manifest
    still names only the graph files.
  - Prepacking (weights copied into the layout the matrix kernels want)
    costs about 50 MB at load, but turning it off makes recognition about a
    fifth slower, so it stays on. The memory pattern planner, the thread
    count, and loading from memory instead of a path make no real
    difference.
  - The remaining ~100 MB over the weights is heap the C library keeps
    after recognitions. A fixed `malloc` mmap threshold of 1 MB
    (`GLIBC_TUNABLES=glibc.malloc.mmap_threshold=1048576`) returns it, at
    a small cost in speed.
  - fp32 takes about 2.1 GB resident with the arena off (2.3 GB with it).

## Own model

Goals:
- 20–40M parameters, int8-quantized.
- Interactive latency on a typical laptop CPU (target under 200 ms per
  formula, against roughly a second for TexTeller in fp32).
- Accuracy close to TexTeller on handwriting test sets.
- Static input shapes, so the encoder can run on NPUs (see
  [inference-backends.md](inference-backends.md)).

Shape:
- A small CNN or ViT encoder with a shallow transformer decoder (around 3
  layers).
- Greedy or small-beam decoding with a KV cache.
- Exported to ONNX.

Training data:

| Dataset | What it is | License |
|---|---|---|
| MathWriting | Large online-ink set with human and synthetic samples. Rendered to images. | CC BY-NC-SA (see below) |
| CROHME (all editions) | Online ink in InkML format. | check before use |
| HME100K | Photographed handwriting. | check before use |
| Large printed-formula corpora (for example TexTeller's training set) | Teaches the decoder LaTeX syntax. | per corpus |

Augmentation simulates the inputs InkTeX actually receives:
- jitter
- stroke-width variation
- polyline simplification, to imitate mouse input
- low sample rates
- aspect-ratio distortion

Distilling from TexTeller is an option for generating more labels.

### Licensing constraint

- MathWriting is CC BY-NC-SA. A model trained on it is likely subject to
  the non-commercial and share-alike terms.
- Before shipping weights, decide whether the default model must be free of
  NC data.
- If it must, train it on permissively licensed data plus synthetic ink.
  Models trained with MathWriting can then be offered as an optional
  download.

## Output validation

- **Check every candidate:** parse it with a LaTeX math parser (a KaTeX-
  compatible grammar) before showing it. Drop candidates that fail to parse.
- **Rank them:** order candidates by model score.
- **Allow a custom vocabulary:** user-defined macros can be whitelisted.
