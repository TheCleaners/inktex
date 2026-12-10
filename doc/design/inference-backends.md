# Inference backends

The user chooses how recognition runs, by picking a backend and a model.
Both are settings of inktex-recognizer, so the frontends and pads never
need to know which is in use.

## Backend interface

Inside the recognizer, each backend implements one Rust trait:

```rust
trait Backend {
    fn id(&self) -> &str;
    fn available(&self) -> Availability;              // probe hardware/runtime
    fn load(&mut self, model: &ModelSpec) -> Result<()>;
    fn recognize(&mut self, image: &GrayImage, opts: &Options)
        -> Result<Vec<Candidate>>;
}
```

- **Model packages:** a model is a directory with a manifest naming its
  ONNX files, input size, vocabulary, decoding parameters, and the
  backends known to work with it.
- **Built-in vs plugins:** the CPU backend is compiled into the
  recognizer. The other backends are compiled in behind cargo features, or
  later loaded as plugins, so that each can ship as a separate package.

## Tiers

| Tier | Backend | Typical model | Runtime source |
|---|---|---|---|
| Default | ONNX Runtime, CPU | own small model, int8 | Distribution package |
| GPU, any vendor | Vulkan or WebGPU compute | TexTeller fp16, or own model | Mesa or vendor Vulkan drivers |
| GPU, vendor-specific | ONNX Runtime with CUDA/TensorRT or ROCm/MIGraphX | TexTeller | Vendor repositories |
| NPU | OpenVINO (Intel), Ryzen AI / XRT (AMD) | own model, int8, static shapes | Vendor repositories |
| Pure Rust | tract or candle | own small model | Bundled. No native runtime needed. |

### CPU (default)
- **Linking:** uses ONNX Runtime through the `ort` crate with
  `default-features = false`. It links the distribution's `libonnxruntime`
  through pkg-config, and the `api-N` feature matches the oldest ONNX
  Runtime version supported. Newer runtime versions remain
  ABI-compatible.
- **Optional linking modes:** downloaded runtime binaries and runtime
  `dlopen` (`load-dynamic`) are off-by-default features. They are used
  for add-on runtimes that carry GPU execution providers.
- **Isolation from ort:** `ort` is still a release candidate, so it is
  pinned exactly. The backend wraps it behind a thin internal adapter, so
  dropping down to `ort-sys` (pre-generated C API bindings) stays
  possible.
- **Decoder interface:** the decoder runs through an internal seq2seq
  interface, `encode(image)` then `step(cache, token) -> logits`. Greedy
  and small-beam decoding are written once on top of it. IO binding is used
  to hand the KV cache back without copies.
- **Distribution builds of ONNX Runtime are typically CPU-only.** Debian's
  build, for example, includes the oneDNN CPU provider and no GPU
  providers. So the default must perform well on the CPU, which is why the
  default model is the small quantized one.

### GPU through Vulkan or WebGPU (any vendor)
- **Why this route:** Vulkan compute works across AMD, Intel and NVIDIA,
  through Mesa or the vendor drivers that desktops already have. That makes
  it the GPU route with the fewest packaging problems.
- **Candidate implementations:**
  - ONNX Runtime's WebGPU execution provider (Dawn on Vulkan). Not in
    distribution builds, so it ships as a separate runtime built by InkTeX.
  - The pure-Rust `burn` with a `wgpu` backend, importing the ONNX model.
  - `ncnn` (Vulkan), which would need its own model conversion.
- **Decision deferred:** choose between these after a latency comparison
  with TexTeller.

### Vendor GPU stacks
- **CUDA/TensorRT and ROCm/MIGraphX** are the fastest on their own
  hardware, but they are large and their packaging and licensing differ by
  vendor.
- **Supported as optional add-ons** built against the vendor's runtime.
  Not part of the default install.

### NPUs
- **Kernel side:** the drivers are upstream (`intel_vpu` for Intel,
  `amdxdna` for AMD XDNA).
- **Userspace:** OpenVINO with the NPU plugin, or AMD's XRT and Ryzen AI
  stack. These mostly come from vendor repositories rather than
  distributions.
- **What NPUs run well:** convolutional or transformer encoders with fixed
  input shapes, quantized to int8 or fp16. Autoregressive decoders, which
  emit one token at a time with a growing KV cache, map poorly onto them.
- **Plan:**
  - Run the encoder on the NPU and the decoder on the CPU.
  - Design the own model for this split: fixed input resolution, an
    encoder that dominates the compute, and a shallow decoder.
- **Status:** best effort. Supported where a working vendor runtime exists
  and has been validated. Never required.

### Pure Rust (tract or candle)
- **What it gives:** a recognizer with no native ML runtime at all, which
  is useful for minimal installs, sandboxed builds and later for mobile and
  WASM.
- **Limits:** expected to handle the small own model. Not expected to
  handle TexTeller.

## Selection

- **Settings:** `backend = auto | cpu | vulkan | cuda | rocm | openvino | …`
  and `model = <id>`.
- **What `auto` does:**
  1. It probes the available backends.
  2. It picks the fastest backend validated for the chosen model.
  3. It falls back to the CPU on any load or runtime failure.
- **Reporting:** `ListBackends` on the recognizer's D-Bus interface reports
  what is installed and usable, so a settings UI can show it.
- **Benchmark:** a `inktex-recognizer bench` subcommand times every
  available backend and model pair on a fixed set of inputs. The results
  feed `auto` and help users choose.
