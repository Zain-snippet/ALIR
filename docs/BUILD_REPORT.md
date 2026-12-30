# ALIR V1 build report

## ALIR 0.3.0 projects and model formats

The portable build uses `E:\ALIR\ALIR-App-0.3.0` and keeps the 0.2.1 deployment in its existing folder. Both use the saved chat and settings directory. Version 0.3 reads the 0.2.1 import list and writes its expanded manifest to a separate file.

| Area | Implementation |
| --- | --- |
| GGUF | Qwen2, dense Qwen3, Llama, Mistral, and Gemma 3 text paths. An adjacent `tokenizer.json` can supply the matching vocabulary where the embedded format is unsupported. The Gemma 3 loader uses the requested context for rotary allocations, shares them by attention type, and applies the sliding window at inference. |
| Safetensors | Standard F32, F16, and BF16 checkpoints for the supported dense text families. Import accepts a single weight file or the local `model.safetensors.index.json`. The filename manifest, `config.json`, `tokenizer.json`, and each shard are checked locally. Preflight estimates decoded tensor size. The worker verifies each asset and uses the same RAM and device limits as GGUF. |
| Project files | Open a local folder with the Windows picker. Browse and preview files, attach excerpts to existing chats, or draft one file using the loaded model. The editor saves on explicit action, rejects paths outside the project or through linked entries, and verifies an existing file's revision before replacing its content. Chat replies and other text can be exported through Save As. New text and basic DOCX files can be created. |
| Extraction | Plain text with BOM-aware decoding, PNG and JPEG OCR in projects, PDF OCR on the first four pages, text from DOCX, XLSX, PPTX, and OpenDocument ZIP packages, and a ZIP member listing. Extracted text, not the original binary data, enters the model context. Unknown binaries expose metadata. Binary editing, rich document round-trip editing, and audio or video transcription are outside this build. |

The current PC has a single Intel GPU, so staged CUDA execution and CUDA model variants still require validation on an NVIDIA-equipped machine. Only the existing Qwen3 0.6B weights were available locally. Synthetic inference fixtures exercise the new loaders and token handling on CPU. They do not measure the quality or resource requirements of a full checkpoint.

### 0.3.0 verification

| Check | Result |
| --- | --- |
| Frontend | Svelte reported zero warnings and errors. All five frontend tests and the Vite production build passed. The packaged JavaScript was 35.74 kB gzipped. |
| Inference | All 20 runtime unit tests, two real named-pipe tests, and crash and hang fixtures passed. Synthetic GGUF models exercised Llama, Mistral, and Gemma 3 generation. Synthetic Safetensors exercised sharded Llama and Mistral and single-file Gemma, Gemma 2, and Gemma 3 text generation. The downloaded Qwen3 model passed catalog and import inference, cancellation, context compaction, and the two-stage CPU comparison. The 32-token worker benchmark measured 11.61 tokens/s with 2,254 MiB peak worker commit. |
| Desktop | All 11 Windows desktop tests passed, including Office extraction, Word round trip, OCR on an image and a rendered PDF, scoped project writes, stale revision rejection, and session and model import persistence. The existing GNU linker warning about multiple manifests remains. |
| Project smoke test | In the staged app, the Qwen3 model read an excerpt from the selected test project, drafted a replacement, and saved it only after it was applied and reviewed. Save As created a separate DOCX, whose structure and text were verified from disk. |
| Rollback | The previous 0.2.1 desktop, worker and loader matched their pre-update SHA-256 digests. The 0.3.0 worker and desktop use their own portable folder. |
| Hosted Windows | The final 0.3.0 MSVC workflow passed the frontend and runtime suites, model-format fixtures, CUDA routing typecheck, desktop and worker builds, and desktop tests. The staged executable launched successfully on this PC. [Windows workflow](https://github.com/Zain-snippet/ALIR/actions/runs/52788009141) |

### User-supplied Qwen3 8B follow-up

The local `Qwen_Qwen3-8B-Q4_K_M.gguf` was 5,027,784,224 bytes. Its metadata identified Qwen3 8B, Q4_K_M, 36 layers, and a 32,768-token model context. ALIR 0.3.0's native CPU preflight estimates 10,125 MiB for this file at 4,096 tokens. This exceeds the requested 7 GB cap. The native engine uses a different cache and prefill path, so the requested settings were tested separately with the installed llama.cpp CLI (build 13171), offline on two CPU threads for the i5-7200U's two physical cores. That runner is independent of the ALIR executable.

The test set zero GPU layers, no offload device, a 4,096-token context, 512-token batch and microbatch, and Q8_0 for both cache tensors with flash attention enabled. The output was limited by the context and end of turn. A Windows Job Object capped committed process memory at 7,000,000,000 bytes. The test also monitored resident memory and stopped if available system RAM stayed below the 384 MiB reserve. [Runner flag reference](https://github.com/ggml-org/llama.cpp/blob/master/tools/cli/README.md)

| Run | Result |
| --- | --- |
| 4,096, default weight buffering | Stopped on low available system RAM before output. Peak sampled resident use was 3,839 MiB, peak worker commit was 3,303 MiB, and available system RAM fell to 279 MiB. |
| 4,096, mapped weights with repacking disabled | Private commit fell to 597 MiB, with peak sampled resident use of 3,902 MiB. Windows available RAM fell to 256 MiB. The reserve stopped this run before output. |
| 4,096, mapped weights with a 3,357 MiB resident ceiling | A larger resident ceiling still left too little physical RAM for Windows. The reserve stopped this run before output at a minimum of 302 MiB available. |
| 4,096, mapped and paged weights | Completed the HTML request with peak resident use of 4,786 MiB, peak commit of 600 MiB, and at least 1,002 MiB of available system RAM. The working-set ceiling started at 2,610 MiB and was raised to 5,464 MiB after the user freed memory. Elapsed time was 845 seconds, mostly while paging weights from the SATA hard drive. The model output was validated as static HTML and saved to the user's Desktop. |
| 8,192, mapped weights with repacking disabled | Replied `42` to a short arithmetic prompt. Elapsed time was 17.38 seconds, including startup. Peak resident use was 5,187 MiB, peak commit was 910 MiB, and at least 1,335 MiB remained available to Windows. |
| 8,192, prompt longer than one batch | A 560-word test buffer followed by the arithmetic prompt returned `42`. The runner reported 7.4 prompt tokens/s. The run took 86.34 seconds, with peak resident use of 5,285 MiB, peak commit of 916 MiB, and at least 1,160 MiB available to Windows. |
| 16,384, mapped weights with repacking disabled | Replied `42` to the same short prompt. Elapsed time was 9.50 seconds with a warmer file cache. Peak resident use was 5,799 MiB, peak commit was 1,531 MiB, and at least 772 MiB remained available to Windows. |

The short-prompt runs check context allocation and generation. They do not measure inference speed on a nearly full context. The 8,192-token short-prompt run left more system headroom than 16,384.

## ALIR 0.2.1 local model import

Model Library can register an existing single-file GGUF through a native Windows picker. The import reads a bounded metadata header, checks the architecture and tokenizer family, and records model dimensions, path, and SHA-256 in the per-user model library. Hashing runs on a background thread. The worker checks the stored fingerprint on the handle it uses to load the model. **Remove from library** removes only the saved reference. The 0.2.1 portable executable has a separate folder and uses the same chat and settings directory as 0.2.0.

The supported import paths are text-only Qwen2 and dense Qwen3 GGUF with a compatible embedded tokenizer and Candle-supported tensor types. Imported models inherit the RAM cap, device permissions, per-model context limit, and the one-loaded-model policy. CUDA layer splitting still uses the built-in 0.6B model. Safetensors, model shards, and additional GGUF architectures need their own loaders or compatibility work.

| Check | Result |
| --- | --- |
| Frontend | Production build and all five frontend tests passed. Svelte reported zero errors and zero warnings. |
| Imported-model inference | ALIR read the supplied Qwen3 0.6B GGUF as a new model, calculated its memory requirement and fingerprint, loaded it in the Windows worker under a 2,560 MiB cap, and generated `2 + 2 = 4.` through the named pipe. |
| Worker regression | The existing catalog model passed streaming, context overflow and compaction, cancellation and reuse. The real GGUF continued to produce the same result through two CPU stages as through the single backend. The named-pipe and worker failure checks passed. |
| Desktop and portability | All seven desktop tests passed, including import persistence, deduplication, removal without deleting weights, and OCR. The native picker imported the supplied GGUF in the portable app, and Model Library loaded it on CPU. The rebuilt `E:\ALIR\ALIR-App-0.2.1\ALIR-0.2.1.exe` launched successfully with its worker and WebView2 loader. The existing MinGW multiple-manifest linker warning remains. |
| Import speed | The portable build optimizes its SHA-256 dependency. The final desktop suite, which imports and fingerprints the 378 MiB model twice, completed in 12.87 seconds on this PC. |
| Hosted Windows | The import and model selection workflow passed frontend checks, runtime tests, the CUDA routing typecheck, and the MSVC desktop and worker builds. [Windows workflow](https://github.com/Zain-snippet/ALIR/actions/runs/52747468923) |

The supplied file is a Qwen3 asset. No local Qwen2 weights were available for a real-model inference test. Physical CUDA execution and a fresh Windows installation remain outside the hardware tested here.

## ALIR 0.2.0

The 0.2.0 portable build stages separately from 0.1.0 and uses its own Windows app-data directory. Each chat is stored in a separate `chats/<id>.jsonl` file with a versioned header and a transcript. Startup reads headers. Opening a chat reads its transcript. Changes use the same atomic file replacement as the existing preferences. Attachments are stored as text within the corresponding transcript and are never sent to a cloud service.

### Context, attachments, and models

The loaded context can be set from 256 to 4,096 tokens. The 768-token default remains the fit-tested starting point for this PC. The previous 512-token output ceiling was removed. The requested reply, latest prompt and attachments, and included history share the loaded context. ALIR limits the serialized IPC payload, then uses the model tokenizer to keep a fitting suffix of complete turns. The transcript is preserved and the app reports omission. No extra model call is made for summarization. The newest message is rejected if it cannot fit after reserving the requested output.

Text and source files use local UTF-8 or BOM-marked UTF-16 decoding. Images use the installed Windows OCR language and are represented by their extracted text. The asset bytes stay in memory while processing, and the app saves the text in the chat file. Native image reasoning, audio, video, and binary document extraction are outside this text-model build. [Windows OCR API](https://learn.microsoft.com/en-us/uwp/api/windows.media.ocr.ocrengine)

The catalog now includes the existing Qwen3 0.6B Q4_K_M baseline and a digest-pinned Qwen3 1.7B Q4_K_M option. Model Library loads one verified asset at a time and preserves saved sessions when the model changes. The 1.7B option needs more headroom and has no measured performance result for this PC. [1.7B publisher file listing](https://huggingface.co/unsloth/Qwen3-1.7B-GGUF/blob/main/Qwen3-1.7B-Q4_K_M.gguf)

### Multi-GPU backend

The optional CUDA build implements staged execution for the cataloged 0.6B model. It assigns all 28 layers to contiguous ranges across two to eight selected, allowed NVIDIA adapters. The first adapter holds the embedding and output projection. Weights, rotary tensors, and KV caches live on the stage's device. Only activations move at stage boundaries. The worker recomputes the plan against current per-process DXGI memory headroom, opens devices by exact LUID match, and checks each budget during generation. It never automatically adds another adapter. Splitting uses sequential model stages and does not promise a speedup.

This Intel-only host cannot exercise NVIDIA CUDA or cross-device transfers. The planned hardware test selects two real DXGI adapter identities through `ALIR_TEST_CUDA_IDS`, uses `ALIR_TEST_MODEL` with the supplied GGUF, and runs the ignored `two_nvidia_adapters_run_the_same_model` integration test with `--features cuda`. Verify same-model output, alternative device order, denied and insufficient-budget adapters, mid-generation budget pressure, and cancellation. The staged loader is adapted from Candle under its MIT license. [Upstream Candle source](https://github.com/huggingface/candle/blob/59f8e903ca80a32ea7f8514b39748fc979e69e82/candle-transformers/src/models/quantized_qwen3.rs)

### 0.2.0 verification

| Check | Result |
| --- | --- |
| Frontend | Svelte typecheck and Vite production build passed. Five tests passed for independent chat state, context trimming, and file decoding. The frontend JS was 88.2 kB before compression. |
| Worker and model | Eighteen runtime unit tests and the two actual named-pipe tests passed. The 0.6B model accepted a 540-token output budget, compacted a test history, cancelled a generation, and continued in the same worker. The measured 32-token benchmark ran at 11.50 tokens/s with two threads and 2,254 MiB of peak worker commit on this PC. |
| Layered Qwen3 | The real GGUF produced the same greedy reply and token count through two 14-layer stages on CPU as through the existing single backend. Planner tests covered duplicates, insufficient budgets, and uneven placement. This verifies model execution across stage boundaries on CPU. CUDA devices and peer transfers still require hardware. |
| Desktop and OCR | The local Windows GNU desktop build and all six desktop tests passed, including session persistence and recognition of `ALIR TEST` from a PNG by the installed Windows OCR engine. The GNU linker emitted the existing multiple-manifest resource warning. |
| Portable deployment | `E:\ALIR\ALIR-App-0.2.0\ALIR-0.2.0.exe` started with the worker and WebView2 loader in its directory. The app found the supplied GGUF, accepted the default 2,560 MiB memory cap, and generated `2 + 2 equals 4.` on CPU with a 768-token context. Two test chats appeared in the sidebar and were stored in separate JSONL files. Switching to the empty chat showed an empty transcript. SHA-256 comparisons confirmed that the original 0.1.0 executable, worker, and loader are byte-for-byte unchanged. |
| Hosted Windows MSVC checks | Passed frontend checks, runtime tests, the desktop and worker build, and desktop persistence tests. The CUDA routing typecheck ran with SDK-independent bindings. CUDA kernels and a full 0.2.0 installer were outside this workflow run. [Windows workflow](https://github.com/Zain-snippet/ALIR/actions/runs/52738436063) |

The Windows smoke test used the 0.6B weights already on disk. The 1.7B model, full CUDA kernel build and physical two-GPU execution, and clean Windows installation remain unverified. File decoding and native image OCR passed automated tests. The attachment picker still needs a full desktop walkthrough.

## ALIR 0.1.0 local Qwen3 deployment

The current implementation recognizes the Unsloth Qwen3 0.6B Q4_K_M file supplied under the workspace's `Models` directory. Its size is 396,705,472 bytes and its SHA-256 is `ac2d97712095a558e31573f62f466a3f9d93990898b0ec79d7c974c1780d524a`. The worker verifies this digest on the file handle used to load the weights. The tokenizer is read from GGUF metadata. The model artifact is excluded from Git and installers. [Publisher file listing](https://huggingface.co/unsloth/Qwen3-0.6B-GGUF/blob/main/Qwen3-0.6B-Q4_K_M.gguf)

The CPU path uses Candle 0.11.1. The Windows worker runs as the current unelevated user over authenticated, bounded named pipes. The desktop process has no transformer dependency in its standalone build. Loading requires opt-in CPU and RAM permission, caps worker committed memory with a Windows Job Object, and checks the estimated weights, float embeddings, context cache, and workspace against current headroom. The worker streams text, checks for cancellation between prefill chunks and decoding steps, and refuses requests that exceed the selected context.

The CPU build covers this PC's Intel Core i5-7200U, 12 GB installed RAM, Windows 10 build 19045, and Intel HD Graphics 620. The available GPU has no Candle CUDA path. The optional Windows CUDA build uses exact DXGI LUID matching and a dedicated-memory preflight plus runtime monitoring. The model uses a single explicitly permitted device. Windows 11, CUDA execution, multiple physical adapters, and clean-install acceptance require separate validation. Intel and AMD GPU inference, layer splitting, GPU compute-rate enforcement, and temperature providers remain unsupported. [Candle quantized Qwen3 API](https://docs.rs/candle-transformers/0.11.1/candle_transformers/models/quantized_qwen3/struct.ModelWeights.html) · [CUDA Device Management](https://docs.nvidia.com/cuda/cuda-driver-api/cuda_driver_api/group__CUDA__DEVICE.html)

The portable deployment passed a desktop smoke test with the desktop and worker in the same directory. ALIR picked up the GGUF from the sibling `Models` directory, displayed the Intel HD 620 and Microsoft Basic Render Driver separately, and labeled their dedicated and shared memory independently. It accepted the CPU and RAM settings and loaded the model with the default 768-token context. Chat Workspace returned the correct result for `2 + 2`. With one inference thread, a 2,560 MiB RAM cap, a 384 MiB system reserve, and GPU inference disabled, Monitoring reported 7.9 tokens/s, 986 ms to first token, 10.81 seconds to load, and 2,257 MiB peak worker commit. The automated worker benchmark below used two threads.

### Desktop and dependency checks

| Check | Result |
| --- | --- |
| `npm run check`, `npm run build` | Passed, with zero Svelte typecheck errors or warnings. |
| Local Windows GNU desktop build | Passed. MinGW emitted the existing multiple-manifest resource warning. |
| Local desktop tests | Passed settings persistence, offline download rejection before file creation, and simulated memory-pressure stop and recovery. |
| Local runtime tests | Passed 15 unit tests, two Windows named-pipe tests, worker crash and hang injection, and the real-model integration test under the default RAM cap. |
| Hosted Windows MSVC checks | Passed runtime unit tests, the CUDA routing typecheck with the SDK-independent bindings, and the desktop and worker build. This was not a CUDA kernel build or a GPU execution test. [Windows CI](https://github.com/Zain-snippet/ALIR/actions/runs/52696506489) |
| Offline installer | The updated Windows x64 NSIS package built and uploaded successfully. Clean installation on a fresh image remains unverified. [Installer workflow and artifact](https://github.com/Zain-snippet/ALIR/actions/runs/52699270444) |
| Dependency audits | npm and RustSec reported zero known vulnerabilities. RustSec flagged the transitive `paste 1.0.15` macro crate as unmaintained. [RustSec advisory](https://rustsec.org/advisories/RUSTSEC-2024-0436.html) |

### Implementation and release status

| Area | This deployment |
| --- | --- |
| Models and privacy | Versioned model catalog, SHA-256 gate, refusal when RAM headroom is too low, and offline generation verified. A consent-gated managed download and removal path is implemented. The online download and removal flow still needs an end-to-end test. |
| Chat and worker lifecycle | Desktop reply, real worker streaming, cancellation and reuse after cancellation, context overflow, and injected crash and hang detection verified. |
| Resource and adaptive control | CPU/RAM permission and Windows worker commit cap verified. Memory-pressure stop and recovery passed with simulated samples. Hardware temperature remains unavailable in this build, so inference uses conservative settings. |
| GPU support | Adapters have independent permissions. The CPU build showed the Intel adapter and did not use it for inference. The optional CUDA route selects one NVIDIA adapter by its Windows identity. Multi-adapter routing and CUDA memory checks still require a physical test. Model sharding across GPUs is unsupported. |
| Desktop and packaging | Model Library, Resource Control, Chat Workspace, and the local Monitoring benchmark verified on the deployed desktop. Guided setup and diagnostic export are implemented. The installer was packaged in CI. A clean install and a complete onboarding and export walkthrough remain open. |

### CPU engine measurements

The initial 1,536 MiB cap stopped the worker during loading. A 2,304 MiB test then loaded the verified GGUF and produced `2 + 2 = 4.`. The 2,560 MiB default-cap test on this PC loaded in 7.98 seconds. It generated 32 benchmark tokens at 11.35 tokens/s during decode, reached the first token in 773 ms, and recorded 2,254 MiB of peak worker commit. That run used two inference threads and a 768-token context. It also refused an overlong request, cancelled an active response, and accepted a follow-up in the same worker. The app reserves 384 MiB for the system by default. Preflight estimates 2,432 MiB for this model at the default context.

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

The sections below preserve the results and open work at the earlier foundation checkpoint. The current deployment and remaining hardware tests are documented above.

### Scope

This checkpoint covers Phase 0 environment discovery, the ticket 001 foundation, the ticket 002 hardware diagnostics and telemetry foundation, and the permission-settings portion of ticket 003. The desktop shell takes its sidebar, dashboard, colors, and panel names from the supplied HTML. The [reference UI](../ui/ALIR%20Interactive%20Desktop%20GUI.html) stays outside the packaged frontend.

### Environment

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

### Phase 0

The V1 release gate requires Windows 10 and 11, different memory tiers, and several GPU configurations. The available host exposes one Intel integrated adapter. Validating discrete and hybrid adapters, disabled-device behavior on a multi-adapter system, per-device memory limits, and a clean install on the target matrix requires access to other machines.

Candle and mistral.rs were reviewed as CPU candidates. The engine selection gate remains open. It requires both engines running the same local model, quantization, context, and prompt, with load time, time to first token, tokens per second, peak memory, cancellation latency, sustained stability, and offline behavior measured on a comparable baseline. The current worker only performs an IPC probe. [Candle installation](https://huggingface.github.io/candle/guide/installation.html) and [mistral.rs hardware support](https://docs.mistralrs.dev/reference/hardware-support/) describe their toolchain and hardware requirements.

### Checks

| Check | Result |
| --- | --- |
| `cargo fmt --all -- --check` | Passed. |
| `npm run check` and `npm run build` | Passed locally and in CI for the resource settings checkpoint. Local typecheck reported zero errors and zero warnings. |
| `cargo +stable-x86_64-pc-windows-gnu test -p alir-runtime` | Passed 11 unit tests, two named-pipe integration tests, and a failure-injection program that checks worker exit and timeout. The unit tests include independent CPU/RAM consent, denial of disabled and unknown adapters, and RAM reserve handling. |
| `cargo +stable-x86_64-pc-windows-gnu build --workspace --offline --locked` | Passed. The local GNU linker warned `.rsrc merge failure: multiple non-default manifests`. |
| `cargo +stable-x86_64-pc-windows-gnu test --offline --locked -p alir-desktop --bin alir-desktop` | Passed the settings persistence test. The GNU linker emitted the same manifest warning when linking the test binary. |
| Local MSVC linker probe | Blocked by missing `link.exe` and Windows SDK. |
| GitHub Actions MSVC workflow | The [foundation build](https://github.com/Zain-snippet/ALIR/actions/runs/52689028882), [diagnostics build](https://github.com/Zain-snippet/ALIR/actions/runs/52689773739), and [resource settings build](https://github.com/Zain-snippet/ALIR/actions/runs/52690486213) passed. The final run built the desktop and worker, passed runtime unit tests, and verified the desktop settings file can be replaced and preserves CPU and RAM settings while discarding session GPU choices. GitHub emitted a Node.js 20 action-runtime deprecation annotation for checkout and setup-node. |

### Acceptance review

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

### Work remaining at the foundation checkpoint

- Complete ticket 002 with driver and sensor providers, refresh on Windows hardware and power events, and live per-adapter counters.
- Complete ticket 003 with runtime enforcement and verify separate adapter permissions and fallback on a multi-adapter host.
- Implement and validate tickets 004–007. Model catalog, integrity-checked downloads, offline inference, streaming and cancellation, adaptive control, onboarding, installer, and release audit remain open.
- Run the engine comparison and the Windows hardware and clean-install matrix required by Phase 0 and the release gate.
