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
| TexTeller | image | Apache-2.0 | published, including ONNX encoder and decoder | ~300M | Strong on handwriting benchmarks (CROHME, HME100K, MathWriting). ViT encoder + TrOCR decoder. Runs on CPU in fp32 at roughly a second per formula on an 8-core laptop; faster quantized or on GPU. |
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
- `[files]`: encoder, decoder and tokenizer file names.
- `[input]`: input size, mean, standard deviation, trim threshold.
- `[decoder]`: start and end tokens, maximum output length.
- `[render]`: optional overrides of the rendering rules.

Unknown keys are errors, so a typo does not silently fall back to a
default. TexTeller's manifest is `dist/models/texteller/model.toml`;
`tools/fetch-texteller.sh` downloads the weights at a pinned revision,
checks their hashes, and installs them with the manifest.
`tools/quantize-model.py` derives an int8 model directory from any model
directory (id suffixed `-int8`, priority raised by one).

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
- **Decoding:**
  - Greedy with a KV cache, starting from token 0 (`<s>`), not the
    `decoder_start_token_id` in the model config.
  - Cross-attention cache entries from step 0 are reused for every later
    step.
- **Detokenizing:** the tokenizer is RoBERTa byte-level BPE. Decoding ids to
  text only needs the vocabulary, the added-token list, and the inverse
  GPT-2 byte map, so no tokenizer library is required.
- **Postprocessing:** trim whitespace and remove one outer pair of display
  delimiters (`\[…\]`, `$$…$$`, `$…$`) if the model adds them; the commit
  form decides how a formula is wrapped.
- **Candidates:** greedy decoding gives one candidate, scored by the mean
  log-probability of its tokens. More candidates need beam search.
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
  `inktex-recognizer bench` prints this breakdown. Loading the model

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
