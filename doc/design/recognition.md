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
- Normalize the stroke coordinates.
- Render anti-aliased black on white, with stroke width scaled to the
  formula's bounding box.
- Crop to the ink and pad the margins.
- Resize to the model's input size, preserving aspect ratio.
- The rendering code lives in inktex-core, so every backend sees identical
  input.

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
