# ALIR V1 build report

## Scope

This checkpoint covers Phase 0 environment discovery, the ticket 001 foundation, and the ticket 002 hardware diagnostics and telemetry foundation. The desktop shell takes its sidebar, dashboard, colors, and panel names from the supplied HTML. The [reference UI](../ui/ALIR%20Interactive%20Desktop%20GUI.html) stays outside the packaged frontend.

## Environment

| Component | Local observation |
| --- | --- |
| OS | Windows 10 x64, build 19045 |
| Rust and Cargo | 1.100.0, active target x86_64-pc-windows-gnu; stable MSVC Rust is also installed |
| GNU toolchain | MinGW GCC, windres, dlltool, and ld under C:\tools\mingw64; compiled and linked a trivial Rust executable |
| MSVC and SDK | The trivial MSVC link probe failed with `link.exe not found`. Visual Studio Installer and Windows SDK library paths were absent. The local WinGet alias could not launch in the sandbox. |
| WebView2 | 159.0.4402.78 |
| Node and npm | 26.13.1 and 11.20.0 |
| Tauri CLI | 2.13.1 through npm, as resolved in package-lock.json |
| Hardware | Intel Core i5-7200U; one visible Intel HD Graphics 620 adapter with driver 31.0.101.2140. No vendor GPU SDK detected. |
| Dependency access | npm and crates.io were reachable through the network-enabled runner. |

Tauri documents [the full Windows MSVC prerequisites](https://v2.tauri.app/start/prerequisites/). The repository includes a Windows MSVC workflow to provide a repeatable build path.

## Phase 0

The V1 release gate requires Windows 10 and 11, different memory tiers, and several GPU configurations. The available host exposes one Intel integrated adapter. Validating discrete and hybrid adapters, disabled-device behavior on a multi-adapter system, per-device memory limits, and a clean install on the target matrix requires access to other machines.

Candle and mistral.rs were reviewed as CPU candidates. The engine selection gate remains open. It requires both engines running the same local model, quantization, context, and prompt, with load time, time to first token, tokens per second, peak memory, cancellation latency, sustained stability, and offline behavior measured on a comparable baseline. The current worker only performs an IPC probe. [Candle installation](https://huggingface.github.io/candle/guide/installation.html) and [mistral.rs hardware support](https://docs.mistralrs.dev/reference/hardware-support/) describe their toolchain and hardware requirements.

## Checks

| Check | Result |
| --- | --- |
| `cargo fmt --all -- --check` | Passed. |
| `npm run check` and `npm run build` | Passed for the foundation with zero typecheck errors or warnings. |
| `cargo +stable-x86_64-pc-windows-gnu test -p alir-runtime` | Passed eight unit tests, two named-pipe integration tests, and a failure-injection program that checks worker exit and timeout. |
| Local MSVC linker probe | Blocked by missing `link.exe` and Windows SDK. |
| GitHub Actions MSVC workflow | The [foundation build](https://github.com/Zain-snippet/ALIR/actions/runs/52689028882) passed formatting, frontend typecheck and build, protocol unit tests, and the desktop and worker build. |

## Acceptance review

| Area | Status |
| --- | --- |
| Portability | Local and CI build checks cover one configuration each. Clean installation on the Windows 10/11 baseline remains open. |
| Hardware detection | [Native Windows profiler](../crates/alir-runtime/src/hardware.rs) reads OS build, CPU model and instruction sets, processor count, RAM, app-data volume space, and DXGI adapters. Adapter rows separate dedicated video memory from shared system memory. Driver versions, per-GPU counters, thermal providers, and hardware change event handling remain open. |
| Model fit and offline/privacy | Tickets 004 and 005 pending. |
| CPU, RAM, and GPU permissions and budgets | Ticket 003 pending. |
| Adaptive control | Ticket 006 pending. |
| Reliability | Ticket 001 implements a probe deadline and process cleanup. Inference cancellation, sustained worker sessions, shutdown during generation, and sensor-loss behavior remain open. |
| Usability | Dashboard and About & Diagnostics show live CPU and RAM and the actual worker probe result. About & Diagnostics adds a hardware rescan and per-adapter inventory. Chat, Model Library, Resource Control, Monitoring, and onboarding remain open. |

The protocol caps message size before allocating and rejects malformed schemas, unknown commands, unsupported versions, and mismatched request IDs. The pipe uses an explicit current-user DACL, rejects remote clients, and checks the peer process on each side. [Microsoft named-pipe security reference](https://learn.microsoft.com/en-us/windows/win32/ipc/named-pipe-security-and-access-rights).

Telemetry keeps up to 60 one-second samples in memory. The platform supplies CPU and RAM counters. Temperature reads as Unavailable because this checkpoint has no thermal provider. A sampling gap marks the preceding CPU/RAM sample stale and resets the CPU-load baseline. The probe worker does not receive the hardware report, and the UI assets have no remote runtime dependency.
