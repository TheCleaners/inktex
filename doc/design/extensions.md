# Extensions

InkTeX is meant to be extended by people other than its authors: their own
symbols and macros, their own recognition models, other output formats,
integrations with other tools. Extensions come in three tiers, from the
simplest and safest to the most powerful. An extension uses the lowest tier
that can do its job.

| Tier | What | Mechanism | Runs where | Status |
|---|---|---|---|---|
| 1. Data | Symbols, macros, models, keymaps | Files in XDG data and config directories | Read by the core and the recognizer | Models: in place. Symbol overlays: planned |
| 2. Services | Recognizers, converters, integrations | D-Bus interfaces, any language | Their own process | `org.inktex.Recognizer1`: in place |
| 3. Scripts | Small hooks on candidates and commits | Embedded, sandboxed scripting | Inside the core | Planned |

In-process native plugins (`.so` files loaded by InkTeX) are not offered.
Rust has no stable ABI, a native plugin crashing inside fcitx5 takes the
user's input method down with it, and native plugins break with every
distribution's compiler and library versions. Tier 2 gives the same power
with crash isolation and any language.

## Tier 1: data

- **Models:** a directory with a `model.toml` manifest (see
  [recognition.md](recognition.md#models-on-disk)). A model built with any
  training stack works if it can run under an existing backend.
- **Symbol overlays:** user TSV files adding or overriding TeX commands
  (`\R` → `ℝ`, personal macros), read from
  `$XDG_CONFIG_HOME/inktex/symbols.d/`. Overlays are data, so they cannot
  break the input method.
- **Versioned formats:** every data format carries a version (manifests,
  ink files) and unknown keys are errors, so a newer file fails loudly
  instead of half-working.

## Tier 2: services

D-Bus interfaces are InkTeX's plugin API. A service is an ordinary program
in any language (Python with PyTorch, C++, Rust) that owns a bus name and
implements a versioned interface.

- **Recognizers:** a third-party recognizer implements
  `org.inktex.Recognizer1` under its own bus name
  (`org.inktex.Recognizer.<id>`), with a D-Bus activation file. The core
  selects recognizers by bus name; the built-in one is the default. This is
  how a research model, a cloud service a user chooses to run themselves,
  or a commercial engine plugs in without InkTeX linking it.
- **Converters and integrations** (planned): LaTeX to MathML, Typst or
  plain Unicode; sending a formula to a computer algebra system; snippet
  libraries. Each gets a small versioned interface when the first real use
  appears.
- **Isolation:** a service crash or hang costs one request (calls have
  timeouts), never the input method.

## Tier 3: scripts

For hooks too small to deserve a process: reordering or filtering
candidates, rewriting committed text (`\dfrac` instead of `\frac`,
spacing rules), personal shortcuts.

- **Interface first:** hooks are pure functions over data (candidates in,
  candidates out; commit text in, commit text out). They get no I/O, no
  clock, and a time and memory budget, so a script cannot stall typing or
  read files. The core stays synchronous and free of I/O.
- **Language:** Lua, the established choice for input method scripting
  (Rime, fcitx5's own Lua module), small, and easy to sandbox. The Rust
  binding (mlua) is not packaged in Debian, so it would be vendored behind
  an off-by-default feature; Rhai, which Debian packages, is the
  alternative if staying with packaged crates matters more than a familiar
  language. Because hooks are a narrow data interface, the language can be
  changed without changing the hooks.
- **Not Python in-process:** an embedded interpreter in the fcitx5 or IBus
  engine process brings startup cost, a global lock, and version coupling
  with the system Python. Python extensions are services (tier 2).

## Python bindings

Separate from plugins: a Python package exposing InkTeX's library side
(rendering ink, the TeX matcher, model manifests, the recognizer
pipeline), for training, evaluation and data tooling. It would be built
with PyO3 (packaged in Debian) directly over the Rust crates. pybind11 and
nanobind bind C++ to Python and would only add a detour through the C ABI.
