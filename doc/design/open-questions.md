# Open questions

These are the assumptions the design rests on that have not been checked by
experiment yet. Each one is listed with how it will be settled.

| Question | Why it matters | How to settle |
|---|---|---|
| How much do long formulas gain from the GPU encoder? Short ones (5–7 tokens) go from ~250 ms to ~125 ms; decoding (~15 ms a token, on the CPU) dominates long ones. | Whether the decoder is worth optimizing next (for example an fp16 decoder on the GPU with the cache kept there) | `inktex-recognizer bench` on 30-token fixtures |
| Can pen capture read tablets under SELinux for confined user domains (`user_t`, `staff_t`), or only for unconfined users, as on a default Fedora? Input device files are labelled `event_device_t`. | Pen capture on hardened systems: the pad says it has no access, and the pen works as without capture | Trying it as a confined user on Fedora with a tablet; `ausearch -m avc` for the denial |
| Should the recognizer service run with a fixed `malloc` mmap threshold (`GLIBC_TUNABLES=glibc.malloc.mmap_threshold=1048576`)? It returns about 100 MB of heap the C library keeps after recognitions (int8 TexTeller: ~450 MB resident down to ~360 MB), but each large tensor then costs an `mmap` and fresh pages. | Memory on small machines; the service idles out, but holds this while active | Timing over many runs on a quiet machine, and on a slow one |
| Does int8 quantization cost TexTeller accuracy on real ink? | Whether the int8 variant can be the default | Evaluation set, fp32 against int8 |
| How well does TexTeller read real pen, touch and mouse ink, beyond the synthetic fixtures in `tests/data/ink`? Its published handwriting scores do not answer this: its training data includes those benchmarks' test sets. | Whether the rendering rules (fixed ink height and stroke width) suit the model | Evaluation set; compare rendering settings |
| Can an own 20–40M model come close to TexTeller's accuracy on mouse-drawn input? | The CPU default depends on it | Train, then evaluate on the InkTeX evaluation set |
| Does the GNOME Shell extension pad work with Qt, Electron and XWayland applications, as it does with GTK4, Firefox and Chromium (`gnome_firefox`, `gnome_chromium`)? Electron is Chromium inside; XWayland applications are not reached by the shell's input method, only by IBus | GNOME pad coverage | Test with each toolkit |
| Keys injected microseconds apart, faster than fcitx5 sees the application acknowledge each change (input-method-v2 `done`), sometimes lose a commit between sway and GTK4. At typing speed (the tests type 15 ms apart) nothing is lost. Is there a real typing pattern, such as a key repeat or a paste through the input method, that is that fast? | Commit reliability on wlroots | Stress test with key repeat |
| Do some toolkits drop text committed in the same moment as focus-in, so that held text needs a short delay (as IBus's emoji picker uses)? GTK4 under sway takes it at once, and fcitx5 commits held text at focus-in without a delay. A commit made at the focus-in that a newly added keyboard device triggered was seen dropped, which a real keyboard does not cause | Commit-on-refocus reliability | Milestone 4, across toolkits |
| Does Mutter respect `accept-focus = false` for XWayland windows? | Possible simpler GNOME fallback | Quick test |
| Will distributions build ONNX Runtime with the WebGPU provider (Debian packages Dawn already)? Until one does, the GPU encoder needs a runtime from elsewhere | Whether users get the GPU without extra steps | Ask the ONNX Runtime packagers |
| Which NPU runtimes support a split encoder (NPU) / decoder (CPU) setup on Linux? | NPU tier feasibility | Test on Intel and AMD NPU hardware |
| Can the default model be trained without non-commercial data and still be good enough? | Licensing of the default install | Ablation without MathWriting |
| Does moving and resizing the layer-shell pad work on KDE Plasma? The tests check it on sway only: headless KWin sends no frame callbacks, so the pad never redraws there | The pad on Plasma | Try in a Plasma session |
| What is the iOS keyboard extension memory ceiling on current devices? | iOS ink mode | Device test, when iOS work starts |
| How reliable is geometric layout analysis (line splits, alignment columns, matrix cells) on crude mouse input and dense e-ink writing? | Whether structured blocks need explicit user structure most of the time | Evaluation set with matrices, `aligned` and `cases` blocks |
| Do open models (TexTeller and others) recognize whole matrices and multi-line blocks well enough to offer as a whole-block candidate? | Value of the whole-block fallback | Evaluate on structured samples |
