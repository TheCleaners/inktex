# Formal models

TLA+ specifications of the parts of InkTeX where concurrency can lose
data, stall or deadlock. Each models one protocol together with the
assumptions it makes about its environment, and is checked with TLC.

| Specification | Protocol | Assumptions |
|---|---|---|
| [RecognizerIdle.tla](RecognizerIdle.tla) | The recognizer exiting when idle while D-Bus activation may start a new instance. It releases its bus name, drains the calls routed to it before the release, then exits. | The bus delivers calls to an owner in order and answers `ReleaseName` on the same stream; calls held during activation reach the new owner when it acquires the name; reading a call and starting its handler takes less than the drain period (2 s). |

Each specification has a configuration for the protocol as implemented
(`NAME.cfg`, every property must hold) and, where a simpler protocol was
wrong, one for that (`NAME*Old.cfg`, which must fail), so the model keeps
showing the bug it rules out.

The implementation follows the specification step by step; comments in
the code name it (`crates/inktex-recognizer/src/main.rs`, `serve`). An
integration test reproduces the old protocol's failure against the real
service (`recognizer_dbus`, "call during idle exit answered").

## Checking

TLC needs Java and the TLA+ tools (1.8 or newer), which are not packaged
in Debian:

```sh
tools/check-models.sh ~/Downloads/tla2tools.jar
```

or configure CMake with `-DTLA2TOOLS_JAR=/path/to/tla2tools.jar` and run
`ctest -L formal`. Change a specification and its implementation in the
same commit.

## Candidates

Further protocols to model as they are built: the pad and frontend
handshake for commit-on-refocus (a commit must reach the right input
context exactly once, whichever side loses focus or exits first), and
recognition results arriving after the ink they belong to has changed.
