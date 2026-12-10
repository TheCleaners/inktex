# Open questions

These are the assumptions the design rests on that have not been checked by
experiment yet. Each one is listed with how it will be settled.

| Question | Why it matters | How to settle |
|---|---|---|
| How long does TexTeller take per formula on a CPU, and on a GPU through Vulkan or WebGPU? | Decides whether it can ever be a CPU option, or is GPU-only | Milestone 2 benchmark |
| Can an own 20–40M model come close to TexTeller's accuracy on mouse-drawn input? | The CPU default depends on it | Train, then evaluate on the InkTeX evaluation set |
| What does ibus-daemon do with a commit when no input context is focused? | Correctness of the commit-on-refocus fallback | Test against IBus directly |
| Does the GNOME Shell extension pad keep application focus across apps (GTK, Qt, Electron, XWayland)? | GNOME pad viability | Milestone 4 prototype |
| Does KWin honor `keyboard_interactivity = none` for layer surfaces that receive pointer and touch input? | KDE pad viability | Milestone 4 prototype |
| Does Mutter respect `accept-focus = false` for XWayland windows? | Possible simpler GNOME fallback | Quick test |
| Does fcitx5 support out-of-process engines? | Whether the fcitx5 frontend must be C++ in-process | Check the fcitx5 source |
| Can ONNX Runtime's WebGPU provider be built and shipped as an add-on runtime? | Choice of cross-vendor GPU route | Build experiment |
| Which NPU runtimes support a split encoder (NPU) / decoder (CPU) setup on Linux? | NPU tier feasibility | Test on Intel and AMD NPU hardware |
| Can the default model be trained without non-commercial data and still be good enough? | Licensing of the default install | Ablation without MathWriting |
| What is the iOS keyboard extension memory ceiling on current devices? | iOS ink mode | Device test, when iOS work starts |
