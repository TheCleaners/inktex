# Open questions

These are the assumptions the design rests on that have not been checked by
experiment yet. Each one is listed with how it will be settled.

| Question | Why it matters | How to settle |
|---|---|---|
| How fast is TexTeller on the GPU (fp16 through Vulkan or WebGPU)? On the CPU, int8 takes about 0.45 s for a 30-token formula and 0.27 s for a short one. | Whether a GPU tier is worth its packaging cost for TexTeller | `inktex-recognizer bench` once a GPU backend exists |
| Why does the int8 TexTeller (0.37 GB of files) take about 760 MB resident, plus a fixed 68 MB arena after the first recognitions? Prepacked weight copies and the CPU memory arena are suspects. | Memory on small machines; the service idles out, but holds this while active | Compare with prepacking and the arena disabled (session options) |
| Does int8 quantization cost TexTeller accuracy on real ink? | Whether the int8 variant can be the default | Evaluation set, fp32 against int8 |
| How well does TexTeller read real pen, touch and mouse ink, beyond the synthetic fixtures in `tests/data/ink`? | Whether the rendering rules (fixed ink height and stroke width) suit the model | Evaluation set; compare rendering settings |
| Can an own 20–40M model come close to TexTeller's accuracy on mouse-drawn input? | The CPU default depends on it | Train, then evaluate on the InkTeX evaluation set |
| What does ibus-daemon do with a commit when no input context is focused? | Correctness of the commit-on-refocus fallback | Test against IBus directly |
| Does the GNOME Shell extension pad keep application focus across apps (GTK, Qt, Electron, XWayland)? | GNOME pad viability | Milestone 4 prototype |
| Keys injected microseconds apart, faster than fcitx5 sees the application acknowledge each change (input-method-v2 `done`), sometimes lose a commit between sway and GTK4. At typing speed (the tests type 15 ms apart) nothing is lost. Is there a real typing pattern, such as a key repeat or a paste through the input method, that is that fast? | Commit reliability on wlroots | Stress test with key repeat |
| Do some toolkits drop text committed in the same moment as focus-in, so that held text needs a short delay (as IBus's emoji picker uses)? GTK4 under sway takes it at once, and fcitx5 commits held text at focus-in without a delay. A commit made at the focus-in that a newly added keyboard device triggered was seen dropped, which a real keyboard does not cause | Commit-on-refocus reliability | Milestone 4, across toolkits |
| Does Mutter respect `accept-focus = false` for XWayland windows? | Possible simpler GNOME fallback | Quick test |
| Can ONNX Runtime's WebGPU provider be built and shipped as an add-on runtime? | Choice of cross-vendor GPU route | Build experiment |
| Which NPU runtimes support a split encoder (NPU) / decoder (CPU) setup on Linux? | NPU tier feasibility | Test on Intel and AMD NPU hardware |
| Can the default model be trained without non-commercial data and still be good enough? | Licensing of the default install | Ablation without MathWriting |
| What is the iOS keyboard extension memory ceiling on current devices? | iOS ink mode | Device test, when iOS work starts |
| How reliable is geometric layout analysis (line splits, alignment columns, matrix cells) on crude mouse input and dense e-ink writing? | Whether structured blocks need explicit user structure most of the time | Evaluation set with matrices, `aligned` and `cases` blocks |
| Do open models (TexTeller and others) recognize whole matrices and multi-line blocks well enough to offer as a whole-block candidate? | Value of the whole-block fallback | Evaluate on structured samples |
