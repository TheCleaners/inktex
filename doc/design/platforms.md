# Future platforms

These frontends are not being built yet. They are recorded here so that
current decisions keep them possible.

All of them link inktex-core through its C ABI, or through uniffi-generated
bindings.

| Platform | IME API | Frontend language | Drawing surface |
|---|---|---|---|
| Windows | Text Services Framework (TSF): an in-process COM DLL | Rust (`windows` crate) | Popup window that does not activate (`WS_EX_NOACTIVATE`), owned by a helper process |
| macOS | InputMethodKit (`IMKInputController`) | Swift | `NSPanel` with the non-activating style mask |
| Android | `InputMethodService` | Kotlin, core over JNI | The keyboard view itself |
| iOS | Custom keyboard extension (`UIInputViewController`) | Swift | The keyboard view itself |

## Windows
- **Why the recognizer stays out of the DLL:** a TSF text service is loaded
  into every application that takes text. So, as on Linux, recognition
  runs in a separate process. The text service DLL only holds the core and
  an IPC client.
- **Rust is practical here:** windows-chewing-tsf is a shipping TSF text
  service written mostly in Rust on the `windows` crate, and is the
  reference for this frontend.

## macOS
- **Structure:** an input method is an app bundle containing an
  `IMKServer`.
- **The pad:** a custom candidate window and drawing pad as a
  non-activating `NSPanel`, which accepts input without stealing focus.
  Squirrel, the macOS frontend of the Rime engine, uses this same
  approach.

## Android
- **The pad:** the input view is an ordinary `View`, so the drawing canvas
  is just the keyboard. The focus problem does not exist on Android.
- **Inference:** runs in-process or in a bound service. ONNX Runtime's
  Android build provides the NNAPI execution provider.

## iOS
- **Memory constraint:** keyboard extensions run under a low memory
  ceiling. It is undocumented, and reported values are tens of megabytes.
  The small model with a pure-Rust or ONNX Runtime Mobile backend might
  fit. Anything larger will not.
- **Fallback:** keep TeX mode in the extension, and do ink recognition in
  the containing app (handed over through an app group) when the model does
  not fit.
- **Network:** extensions have no network access unless the user grants
  "Full Access". This does not affect InkTeX, which recognizes locally.
