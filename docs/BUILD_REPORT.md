# ALIR V1 build report

## Scope

This checkpoint covers Phase 0 environment discovery and ticket 001. The desktop shell exposes a worker connection check using the reference prototype's dark sidebar and dashboard. The original HTML in [ui](../ui) is retained as a design reference outside the packaged frontend.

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

The host cannot validate the Windows hardware matrix. It exposes one integrated graphics adapter and cannot cover discrete Intel, AMD, NVIDIA, or hybrid systems, Windows 11, or the required memory tiers. Candle and mistral.rs were reviewed as CPU candidates. A shared-model runtime comparison, sustained offline run, and resource measurements remain open. [Candle installation](https://huggingface.github.io/candle/guide/installation.html) and [mistral.rs hardware support](https://docs.mistralrs.dev/reference/hardware-support/) describe their respective toolchain and hardware requirements.

## Checks

Results are recorded below as the checkpoint is verified.

## Acceptance review

| Area | Status |
| --- | --- |
| Portability | Local and CI build checks cover one configuration each. Clean installation on the Windows 10/11 baseline remains open. |
| Hardware detection | Ticket 002 pending. |
| Model fit and offline/privacy | Tickets 004 and 005 pending. |
| CPU, RAM, and GPU permissions and budgets | Ticket 003 pending. |
| Adaptive control | Ticket 006 pending. |
| Reliability | Ticket 001 implements a probe deadline and process cleanup. Inference cancellation, sustained worker sessions, shutdown during generation, and sensor-loss behavior remain open. |
| Usability | Prototype-inspired dashboard shell is present. The six runtime panels and onboarding remain open. |

The protocol caps message size before allocating and rejects malformed schemas, unknown commands, unsupported versions, and mismatched request IDs. The pipe uses an explicit current-user DACL, rejects remote clients, and checks the peer process on each side. [Microsoft named-pipe security reference](https://learn.microsoft.com/en-us/windows/win32/ipc/named-pipe-security-and-access-rights).
