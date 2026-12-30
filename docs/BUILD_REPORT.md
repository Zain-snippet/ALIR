# ALIR V1 build report

## Local Qwen3 deployment

The current implementation recognizes the Unsloth Qwen3 0.6B Q4_K_M file supplied under the workspace's `Models` directory. Its size is 396,705,472 bytes and its SHA-256 is `ac2d97712095a558e31573f62f466a3f9d93990898b0ec79d7c974c1780d524a`. The worker verifies this digest on the file handle used to load the weights. The tokenizer is read from GGUF metadata. The model artifact is excluded from Git and installers. [Publisher file listing](https://huggingface.co/unsloth/Qwen3-0.6B-GGUF/blob/main/Qwen3-0.6B-Q4_K_M.gguf)

The CPU path uses Candle 0.11.1. The Windows worker runs as the current unelevated user over authenticated, bounded named pipes. The desktop process has no transformer dependency in its standalone build. Loading requires opt-in CPU and RAM permission, caps worker committed memory with a Windows Job Object, and checks the estimated weights, float embeddings, context cache, and workspace against current headroom. The worker streams text, checks for cancellation between prefill chunks and decoding steps, and refuses requests that exceed the selected context.

The CPU build covers this PC's Intel Core i5-7200U, 12 GB installed RAM, Windows 10 build 19045, and Intel HD Graphics 620. The available GPU has no Candle CUDA path. The optional Windows CUDA build uses exact DXGI LUID matching and a dedicated-memory preflight plus runtime monitoring. The model uses a single explicitly permitted device. Windows 11, CUDA execution, multiple physical adapters, and clean-install acceptance require separate validation. Intel and AMD GPU inference, layer splitting, GPU compute-rate enforcement, and temperature providers remain unsupported. [Candle quantized Qwen3 API](https://docs.rs/candle-transformers/0.11.1/candle_transformers/models/quantized_qwen3/struct.ModelWeights.html) · [CUDA Device Management](https://docs.nvidia.com/cuda/cuda-driver-api/cuda_driver_api/group__CUDA__DEVICE.html)

### Desktop and dependency checks

| Check | Result |
| --- | --- |
| `npm run check`, `npm run build` | Passed, with zero Svelte typecheck errors or warnings. |
| Local Windows GNU desktop build | Passed. MinGW emitted the existing multiple-manifest resource warning. |
| Local desktop tests | Passed settings persistence and offline download rejection before the app creates a model directory. |
| Hosted Windows MSVC checks | Passed runtime unit tests, the CUDA routing typecheck with the SDK-independent bindings, and the desktop and worker build. This was not a CUDA kernel build or a GPU execution test. [Windows CI](https://github.com/Zain-snippet/ALIR/actions/runs/52696506489) |
| Dependency audits | npm and RustSec reported zero known vulnerabilities. RustSec flagged the transitive `paste 1.0.15` macro crate as unmaintained. [RustSec advisory](https://rustsec.org/advisories/RUSTSEC-2024-0436.html) |

### CPU engine measurements

The local Candle worker loaded the verified GGUF in 13.3 seconds under a 2,304 MiB Windows process commit cap. It returned `2 + 2 = 4.`, refused a request that exceeded the 768-token context, cancelled an active response, and accepted another request in the same worker. The 32-token warm benchmark recorded 971 ms to first token, 5.53 tokens/s during decode, and 2,253 MiB peak worker commit with two inference threads. The initial 1,536 MiB test lost the worker during load. The revised defaults use a 2,560 MiB cap and reserve 384 MiB for the system. The preflight uses a conservative 2,432 MiB estimate at the default context.

The official Windows mistral.rs 0.9.5 CPU artifact matched the SHA-256 published in its release metadata. Its offline benchmark loaded the existing GGUF with a 768-token context limit. One measured pass produced 6.53 seconds to first token for 24 synthetic input tokens and 3.4 tokens/s for a 16-token decode at context depth 24. This was a smoke measurement on a workstation that was also compiling. It does not establish a like-for-like throughput ranking for the two engines. [mistral.rs benchmark options](https://docs.mistralrs.dev/reference/cli/bench/)

### Follow-up hardware matrix

| Setup | Verify on the device |
| --- | --- |
| Windows 11 x64 clean install | Run setup without network access on a clean test image, then load a verified local GGUF and restart the desktop. |
| NVIDIA plus Intel or AMD graphics | Select the NVIDIA adapter with only that GPU and RAM permitted. Confirm its Windows identity matches the CUDA device. The integrated or unsupported adapter must be refused for inference and must remain visible in diagnostics. |
| Two NVIDIA adapters | Allow A and deny B, then reverse the permissions and reload. Confirm placement and local committed memory independently on each adapter. An absent, disabled, ambiguous, or linked-node identity must fail before inference starts. |
| CUDA memory pressure | Set a budget below the fit estimate, then test a legitimate runtime budget reduction. Check that the worker refuses the first load and stops the second request without silently changing devices. |
| Sensors and recovery | Test an unavailable sensor, an interrupted worker, and simulated low available RAM. Check Eco caps, cancellation, explicit stopped status, and manual reload after recovery. |

## Previous foundation checkpoint

## Scope

This checkpoint covers Phase 0 environment discovery, the ticket 001 foundation, the ticket 002 hardware diagnostics and telemetry foundation, and the permission-settings portion of ticket 003. The desktop shell takes its sidebar, dashboard, colors, and panel names from the supplied HTML. The [reference UI](../ui/ALIR%20Interactive%20Desktop%20GUI.html) stays outside the packaged frontend.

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
| `npm run check` and `npm run build` | Passed locally and in CI for the resource settings checkpoint. Local typecheck reported zero errors and zero warnings. |
| `cargo +stable-x86_64-pc-windows-gnu test -p alir-runtime` | Passed 11 unit tests, two named-pipe integration tests, and a failure-injection program that checks worker exit and timeout. The unit tests include independent CPU/RAM consent, denial of disabled and unknown adapters, and RAM reserve handling. |
| `cargo +stable-x86_64-pc-windows-gnu build --workspace --offline --locked` | Passed. The local GNU linker warned `.rsrc merge failure: multiple non-default manifests`. |
| `cargo +stable-x86_64-pc-windows-gnu test --offline --locked -p alir-desktop --bin alir-desktop` | Passed the settings persistence test. The GNU linker emitted the same manifest warning when linking the test binary. |
| Local MSVC linker probe | Blocked by missing `link.exe` and Windows SDK. |
| GitHub Actions MSVC workflow | The [foundation build](https://github.com/Zain-snippet/ALIR/actions/runs/52689028882), [diagnostics build](https://github.com/Zain-snippet/ALIR/actions/runs/52689773739), and [resource settings build](https://github.com/Zain-snippet/ALIR/actions/runs/52690486213) passed. The final run built the desktop and worker, passed runtime unit tests, and verified the desktop settings file can be replaced and preserves CPU and RAM settings while discarding session GPU choices. GitHub emitted a Node.js 20 action-runtime deprecation annotation for checkout and setup-node. |

## Acceptance review

| Area | Status |
| --- | --- |
| Portability | Local and CI build checks cover one configuration each. Clean installation on the Windows 10/11 baseline remains open. |
| Hardware detection | [Native Windows profiler](../crates/alir-runtime/src/hardware.rs) reads OS build, CPU model and instruction sets, processor count, RAM, app-data volume space, and DXGI adapters. Adapter rows separate dedicated video memory from shared system memory. Driver versions, per-GPU counters, thermal providers, and hardware change event handling remain open. |
| Model fit and offline/privacy | Tickets 004 and 005 pending. |
| CPU, RAM, and GPU permissions and budgets | [Permission policy](../crates/alir-runtime/src/resources.rs) defaults CPU, RAM, and GPUs to denied and evaluates CPU/RAM headroom independently. [Resource Control](../src/ResourcePanel.svelte) applies or resets changes and labels enforcement unsupported. Job Object and backend enforcement remain open. No GPU is selected for inference by this checkpoint. |
| Adaptive control | Ticket 006 pending. |
| Reliability | Ticket 001 implements a probe deadline and process cleanup. Inference cancellation, sustained worker sessions, shutdown during generation, and sensor-loss behavior remain open. |
| Usability | Dashboard and About & Diagnostics show live CPU and RAM and the actual worker probe result. About & Diagnostics adds a hardware rescan and per-adapter inventory. Resource Control edits local permissions and budgets. Chat, Model Library, Monitoring, and onboarding remain open. |

The protocol caps message size before allocating and rejects malformed schemas, unknown commands, unsupported versions, and mismatched request IDs. The pipe uses an explicit current-user DACL, rejects remote clients, and checks the peer process on each side. [Microsoft named-pipe security reference](https://learn.microsoft.com/en-us/windows/win32/ipc/named-pipe-security-and-access-rights).

Telemetry keeps up to 60 one-second samples in memory. The platform supplies CPU and RAM counters. Temperature reads as Unavailable because this checkpoint has no thermal provider. A sampling gap marks the preceding CPU/RAM sample stale and resets the CPU-load baseline. The probe worker does not receive the hardware report, and the UI assets have no remote runtime dependency.

CPU and RAM settings persist locally in a versioned settings file written through a same-directory temporary file. GPU decisions are session-scoped because DXGI adapter LUIDs do not provide a stable hardware identity across restarts. Settings validation rejects disabled and unknown devices at the permission gate and does not grant CPU or RAM access as a fallback. The worker can currently process only the connection probe, so permission checks have no inference or allocation side effects.

## Work remaining

- Complete ticket 002 with driver and sensor providers, refresh on Windows hardware and power events, and live per-adapter counters.
- Complete ticket 003 with runtime enforcement and verify separate adapter permissions and fallback on a multi-adapter host.
- Implement and validate tickets 004–007. Model catalog, integrity-checked downloads, offline inference, streaming and cancellation, adaptive control, onboarding, installer, and release audit remain open.
- Run the engine comparison and the Windows hardware and clean-install matrix required by Phase 0 and the release gate.
