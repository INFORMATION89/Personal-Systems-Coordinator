# A2 · Rust host-binding feasibility

**Status:** Throwaway Phase A prototype in review.

**Prepared with:** Codex (GPT-6, tier C). Human review pending.

The experiment passes when the Swift, Kotlin and C# clients each await the
same Rust function, receive the transformed value from their own synchronous
callback, and catch the expected Rust exception on a separate call. The Rust
future yields once before either outcome so the check exercises wake-up and
completion across the language boundary.

Run the platform-specific commands in the [A2 workflow](../../.github/workflows/a2-host-bindings.yml)
from this directory. CI uses Swift on macOS, Kotlin/JVM on Linux and .NET on
Windows. The experiment does not cover Android/Swift app packaging, mobile
devices, cancellation, callback lifetime under concurrent work or product sync.

## CI results

On 2026-11-29, [run 46311170199](https://github.com/INFORMATION89/Personal-Systems-Coordinator/actions/runs/46311170199) passed both host checks on Swift (macOS 15), Kotlin/JVM (Ubuntu 24.04), and C#/.NET (Windows Server 2025). Each caller awaited Rust, received its callback result, and caught the typed Rust error on a separate call.

[The first run](https://github.com/INFORMATION89/Personal-Systems-Coordinator/actions/runs/46310800312) exposed a Swift compile error: the generated callback protocol requires a class. The passing run used a final class for the Swift callback.

## Dependencies and comparison

Sources checked 2026-11-29.

| Tool | Evidence and scope |
| --- | --- |
| Mozilla UniFFI 0.29.4 | **[Official]** Its [package manifest](https://github.com/mozilla/uniffi-rs/blob/v0.29.4/uniffi/Cargo.toml) records MPL-2.0. Mozilla maintains the [Swift and Kotlin generators](https://github.com/mozilla/uniffi-rs); this experiment uses the version matched to the C# generator. |
| Nord Security `uniffi-bindgen-cs` 0.10.0+v0.29.4 | **[Official]** The [tagged release documentation](https://github.com/NordSecurity/uniffi-bindgen-cs/tree/v0.10.0%2Bv0.29.4) documents the UniFFI version coupling and .NET requirements. This third-party generator is MPL-2.0. |
| JNA 5.17.0 and kotlinx.coroutines 1.10.2 | **[Official]** [JNA](https://github.com/java-native-access/jna/tree/5.17.0) is maintained by the JNA project and available under Apache-2.0 or LGPL-2.1-or-later. [kotlinx.coroutines](https://github.com/Kotlin/kotlinx.coroutines/tree/1.10.2) is maintained by JetBrains under Apache-2.0. Only the Linux JVM client uses them here. |
| Cysharp `csbindgen` fallback | **[Official]** The [MIT-licensed generator](https://github.com/Cysharp/csbindgen) produces .NET P/Invoke declarations from a Rust C ABI and can expose callbacks as function pointers. **[Inference]** This route would need a small wrapper to define async completion, callback lifetime and error translation explicitly. **[Untested]** The fallback is documented only. If the Windows run exposes a generator limitation, test the same two cases on the fallback before recommending a change. |

The MPL tools and their generated files are used here only for a standalone
experiment. Keep generated files out of the repository and review the MPL
obligations before reusing the tooling or generated code in a shipping package.
