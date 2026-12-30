# ALIR — Adaptive Local AI Runtime

**Windows-first Local Inference | Final Plan – Version 1**

*A Lightweight, Adaptive, and Secure Local AI Runtime for Windows. Dynamic hardware profiling, user-controlled resources, and honest, transparent adaptation.*

> **Note:** Concept specification capabilities are subject to Phase 0 validation. V1 is **local-only** (no Ollama, no `llama.cpp`, no cloud inference, and no API keys). Remote/cloud inference is deferred to V2.

---

## 1. Product Definition

ALIR is a Windows desktop application that profiles the computer on which it is installed, checks which local AI models and inference backends are feasible, and manages inference within user-defined CPU, RAM, and per-GPU permissions. The developer's laptop is only one validation target; it is not the product's hardware baseline.

### Product Promise

**Detect the PC. Explain what it can run. Let the user set limits. Adapt within those limits. Be transparent about what is measured and enforced.**

### Non-Negotiable Principles

* **Local-only V1:** Download model assets with explicit consent; generation must work offline afterward.
* **No external servers:** No Ollama, no `llama.cpp`, and no external inference server dependency.
* **Established framework:** Use an established Rust-accessible inference framework; do not implement neural inference from scratch.
* **Continuous monitoring:** Profile hardware on every launch and monitor changing resource conditions during operation.
* **Independent permissions:** CPU, RAM, and every detected GPU have independent permissions/budgets.
* **User authority:** User permissions always outrank automatic optimization. A disabled GPU is never silently re-enabled.
* **Honest claims:** No promise that every PC can run every model or that software can guarantee thermal safety.

### Platform Target

V1 target is supported Windows $10/11$ x64 systems. ARM64 support is a separate validation target, not an assumed guarantee. ALIR should explain unsupported hardware and degrade gracefully rather than claim universal compatibility.

### Included vs. Deferred

| Included in V1 | Deferred / Excluded |
| :--- | :--- |
| Hardware profiler; local model library; chat; CPU/RAM/per-GPU controls; telemetry; adaptive controller; benchmarks; installer. | Cloud inference; hosted GPUs; API keys; Ollama/LM Studio; `llama.cpp`; marketplace; ML controller; overclocking/voltage/fan control; multi-model concurrency. |

---

## 2. System Architecture

The UI and inference worker are isolated. Hardware profiling, resource management, and adaptive control communicate through typed, validated events. A separate privileged sensor service is not the default; introduce a helper only if real hardware testing proves it necessary.

### Component Responsibilities

| Component | Responsibility |
| :--- | :--- |
| **Desktop shell** | Tauri 2 + Svelte + TypeScript; UI, lifecycle, settings, and event presentation. |
| **Hardware profiler** | CPU/RAM/OS/storage/GPU enumeration, driver/backend capabilities, and sensor availability. |
| **Resource manager** | Validate budgets, reserve system headroom, estimate model fit, and enforce supported limits. |
| **Inference worker** | Load/unload one model, stream tokens, cancel generation, report metrics, and acknowledge runtime changes. |
| **Adaptive controller** | Deterministic policies, hysteresis, protection, and recovery within user limits. |
| **Model manager + telemetry** | Local model catalog, metadata, downloads with consent, compatibility, history, and benchmarks. |

### IPC and Security

* Use private current-user Windows named pipes or an audited equivalent.
* Validate message schema, size, request IDs, and lifecycle.
* No listening HTTP API in V1.
* Worker crashes must not crash the desktop.
* The worker runs without administrator privileges.
* Treat model paths/metadata as untrusted; never execute shell commands based on model output.

---

## 3. Dynamic Hardware Profiling

Every launch performs a fresh scan. Resource availability is refreshed while the application runs because other applications, power modes, and thermal conditions change.

| Domain | Detect / Measure | Caveat |
| :--- | :--- | :--- |
| **CPU** | Vendor/model, architecture, cores/threads, instruction sets, clocks/utilization where available. | Core count does not determine safe thread count or CPU percentage. |
| **RAM** | Physical total, available memory, commit, process working set/private bytes. | App budget is not total system memory use. |
| **GPU** | Every adapter, vendor/model, device ID, integrated/discrete, memory type, driver, and backend compatibility. | Missing telemetry is unknown, not zero; list devices individually. |
| **Storage** | Free space and model directory; read speed only if measured. | Preflight download and model-load needs. |
| **Thermals** | CPU/GPU temperature and sensor validity/timestamp; clocks/fans if exposed. | Missing/stale sensor never means safe temperature. |
| **OS / drivers** | Windows build/architecture and relevant runtime prerequisites. | Backend support is device- and version-specific. |

### Profiler Output & Refresh Schedule

* Create a machine-readable `HardwareCapabilityReport` containing device identities, capabilities, sensor quality, unsupported features, and timestamps. Present a readable compatibility report. Do not classify a PC from RAM alone or a simplistic low/mid/high label.
* **At launch:** Enumerate hardware and create capability report.
* **Before model load:** Refresh available RAM/VRAM and validate settings.
* **During inference:** Sample telemetry around once per second; measure monitoring overhead.
* **After events:** After sleep/resume, driver change, or sensor loss, invalidate stale readings and re-check affected capabilities.

---

## 4. Inference Engine and Model Strategy

The explicit exclusions are Ollama and `llama.cpp`. V1 candidates are **mistral.rs** and **Hugging Face Candle**. They are not identical turnkey solutions; benchmark model coverage, Windows build paths, and GPU support before selecting a primary engine.

| Candidate | Strength | Validation Risk |
| :--- | :--- | :--- |
| **mistral.rs** | Rust inference framework; documents Rust SDK, GGUF loading, quantization, and offline operation. | Current hardware matrix lists Windows x64 CPU prebuilt support; Windows NVIDIA CUDA uses source-build path. Verify Intel/AMD acceleration and exact model support. |
| **Candle** | Rust ML framework with CPU and GPU device support; flexible Rust integration. | May require more model/inference integration work. Validate model architectures and Windows CUDA/other device paths. |

### Engine Selection Gate

Benchmark both with the same supported model, quantization, context, prompt, and comparable limits. Measure load time, tokens/sec, peak RAM/VRAM, CPU/GPU usage, cancellation latency, sustained stability, offline operation, and Windows packaging effort. Select one primary backend for V1; keep an internal backend abstraction for future expansion.

### Model Rules

* One active model loaded at a time in V1.
* Check model architecture, format, quantization, and backend/device support before download/load.
* Estimate weights + KV cache/context + compute buffers + tokenizer/projector assets + runtime overhead.
* Downloads require user consent. Keep all required assets local for offline generation.
* Model or quantization changes require unload/reload; never switch quantization mid-generation.
* **No universal compatibility claim:** Publish a tested compatibility matrix and show CPU fallback only when the user has permitted it and the model fits.

---

## 5. CPU, RAM and Per-GPU Controls

Resource permissions are separate from adaptive behavior. The user sets what ALIR may access and the maximum budget. The controller may use less, but never exceed the configured ceiling or silently grant new device access.

* **CPU:** Allow/deny CPU inference; maximum inference threads; automatic or fixed policy. Use Windows Job Objects CPU rate controls/process priority where appropriate and tested. Thread count is not a guaranteed CPU percentage; report observed usage separately.
* **RAM:** Set maximum AI memory budget and optional reserve for Windows/other apps. Preflight model load against current available memory and safety margin. Job Object memory limits can cause allocation failure/worker termination and do not perfectly account for all shared/mapped allocations.

### Independent GPU Controls

| Control | Rule |
| :--- | :--- |
| **Permission** | Independent On/Off per adapter. Disabled GPU must never be passed to inference or used as fallback. |
| **Selection** | Show each adapter, integrated/discrete type, memory type, driver, and backend compatibility. |
| **Memory budget** | Per-device VRAM budget for discrete GPUs; shared-memory budget for iGPU. Label soft budgets honestly if not strictly enforced. |
| **Compute target** | Optional desired utilization target. Hard cap only if backend/driver genuinely enforces it; otherwise label best-effort/unsupported. |
| **Multi-GPU** | Independent permission is V1. Splitting one model across multiple GPUs is optional and only enabled if reliably supported on Windows. |

* **GPU rules:** No GPU detected $\rightarrow$ CPU path. Unsupported GPU $\rightarrow$ show reason. GPU permission off $\rightarrow$ never use it. If model exceeds GPU budget, partial offload or CPU fallback is allowed only when supported and permitted; otherwise refuse with an explanation.

---

## 6. Adaptive Controller

The user-selected profile is persistent; the safety state is independent and automatic. Safety can temporarily constrain inference without changing the user's selected profile.

### User Profiles

| User Profile | Intent |
| :--- | :--- |
| **Performance** | Use permitted resources more aggressively within user budgets and safety policy. |
| **Balanced** | Balance speed, responsiveness, and resource headroom. |
| **Eco** | Prefer lower resource use and conservative inference settings. |

### Safety States

| State | Behavior |
| :--- | :--- |
| **Normal** | Operate under selected profile and configured limits. |
| **Throttled** | Reduce supported inference pressure and restrict new requests. |
| **Protection / Stopped** | Cancel generation; unload model or stop unhealthy worker if necessary. |
| **Recovering** | Wait for sustained stability and restore settings gradually after cooldown. |

### Inputs, Rules & Safety Limitations

* **Inputs:** CPU load/clocks, available RAM/commit, process memory, per-GPU utilization/memory/temperature where exposed, temperature validity/trend, tokens/sec, latency, queue depth, worker health, user budgets, and sensor freshness.
* Deterministic rules-based controller; separate enter/exit thresholds, hysteresis, dwell times, and cooldowns. Rate-limit adjustments to prevent oscillation.
* Missing/stale/invalid temperature is unknown; use conservative policy and report degraded sensor confidence.
* Every action must be acknowledged by worker/backend and logged with reason and observed effect.
* Escalation path: Restrict new requests $\rightarrow$ reduce supported threads/concurrency/work settings $\rightarrow$ genuine backend backpressure if available $\rightarrow$ cancel $\rightarrow$ unload/stop if necessary.
* Delaying displayed tokens while backend continues decoding is **not** throttling.
* **Safety limitation:** Software can reduce inference pressure but cannot guarantee prevention of overheating. ALIR must not manipulate voltage, clocks, or fans, and must not override firmware/OS protections.

---

## 7. GUI Specification (Six Separate Panels)

1. **Dashboard:** At-a-glance CPU/RAM/GPU use, available memory, sensor validity, active model, profile, safety state, and inference status. Missing temperature must show `"Unavailable"`, not green/safe.
2. **Chat / AI Workspace:** Local chat, model selection, streamed response, stop/cancel, tokens/sec, time-to-first-token, context use, and resource warnings. No cloud/API fallback.
3. **Resource Control / Settings:** Independent CPU, RAM, and per-GPU permissions/budgets. Show each adapter separately, detected memory type, and whether each limit is hard-enforced, backend-enforced, best-effort, or unsupported. Separate user profile from safety state.
4. **Model Library:** Downloaded/local models with architecture, format, quantization, disk size, estimated RAM/VRAM for selected context, compatible backend/device combinations, integrity status, load/unload, and delete actions. Downloads require explicit consent. Statuses: `Compatible`, `Test recommended`, `Incompatible`.
5. **Monitoring / Performance:** Detailed live telemetry and history for CPU, RAM, and every GPU, temperatures/clocks where available, inference throughput, model memory, sensor quality, and controller actions. Do not combine shared GPU memory with dedicated VRAM.
6. **About & Diagnostics / Compatibility:** Explain what the PC supports and why a feature is unavailable. Include Windows build, CPU instruction support, adapters/drivers, available backend builds, model compatibility, sensor health, disk space, and actionable diagnostics. No hardware inventory or logs are uploaded.

### First-Run Onboarding

Welcome/privacy statement $\rightarrow$ hardware scan $\rightarrow$ capability report $\rightarrow$ choose CPU/GPU permissions and budgets $\rightarrow$ choose/download compatible model $\rightarrow$ short benchmark $\rightarrow$ Dashboard/Chat. Settings remain editable later.

### UI Rules

* Use explicit units and distinguish current use from configured maximum.
* Keep per-GPU identity visible; never collapse hybrid GPUs into one generic meter.
* Explain why a model is blocked or downgraded; never silently alter user choices.
* Keep UI responsive if worker crashes or sensors disappear.

---

## 8. Development Roadmap

| Phase | Work | Exit Gate |
| :--- | :--- | :--- |
| **0 – Feasibility** | Windows build baseline; hardware/sensor probe; test CPU path; benchmark mistral.rs vs Candle; inspect per-device GPU feasibility. | Engine decision based on repeatable measurements; documented compatibility matrix. |
| **1 – Foundation** | Workspace, config, protocol, logs, profiler, telemetry, UI shell, worker lifecycle, and crash isolation. | Idle overhead measured; worker failure does not crash UI. |
| **2 – Local inference** | One model; streaming; cancellation; offline generation; model metadata and memory estimator. | Model runs offline on supported CPU baseline; UI responsive. |
| **3 – Resource controls** | CPU/RAM limits; per-GPU permission/budget; Job Objects where appropriate; backend acknowledgements. | Disabled GPUs never used; limits accurately reported. |
| **4 – Adaptive controller** | Profiles, safety states, hysteresis, cooldown, protection/recovery, and action logs. | Transition and failure-injection tests pass. |
| **5 – GUI completion** | Dashboard, Chat, Models, Resource Control, Monitoring, Diagnostics, and onboarding. | New user can profile, load compatible model, and chat unaided. |
| **6 – Hardware validation** | Low/mid/high RAM; CPU-only; Intel/AMD/NVIDIA where supported; hybrid/multi-GPU; missing sensors; low disk. | Published tested compatibility matrix; safe degradation. |
| **7 – Release** | Installer, documentation, clean-install, offline/privacy, dependency/license/security audits. | Reproducible release and known limitations documented. |

### Testing Matrix

* Different PC tiers: low-memory laptop, mainstream laptop/desktop, high-memory workstation.
* GPU cases: none, Intel iGPU, AMD iGPU/dGPU, NVIDIA GPU, and hybrid/multiple adapters where available.
* Failure cases: stale sensor, worker crash/hang, model load failure, low RAM/VRAM, driver unavailable, cancellation, shutdown mid-generation, disk full.
* Compare controller ON/OFF using same model, context, workload, and starting conditions; keep independent emergency protection active in both runs.
* Measure tokens/sec, peak memory, temperature trend, responsiveness, time-to-first-token, cancellation latency, and controller actions.

---

## 9. V1 Acceptance Criteria

| Area | Acceptance Requirement |
| :--- | :--- |
| **Portability** | Runs on declared supported Windows x64 baseline without relying on developer-PC specifications. |
| **Detection** | Detects CPU, RAM, OS, storage, and all visible GPU adapters; unknown sensor states are explicit. |
| **Model fit** | Checks architecture/backend and estimates memory before loading; refuses infeasible configuration with reason. |
| **CPU/RAM** | User budgets and supported enforcement validated; actual use reported separately. |
| **GPU permissions** | Each GPU has independent permission; disabled devices are never passed to inference or used as fallback. |
| **GPU budgets** | Per-device memory and compute controls labelled hard/backend-enforced/best-effort/unsupported accurately. |
| **Adaptive control** | Deterministic, hysteretic controller respects ceilings, acknowledges actions, and records reasons. |
| **Offline/privacy** | After download, inference works offline; no prompts, telemetry, or hardware inventory uploaded. |
| **Reliability** | Worker/sensor failure does not crash UI; cancellation/shutdown safe; stale sensors cause conservative behavior. |
| **Usability** | All six panels show real values and explain unavailable/unsupported features. |

---

## 10. Technical Limitations & V2 Deferrals

### Limitations to State Honestly

* No backend supports every Windows GPU vendor, generation, model architecture, and quantization. Publish a tested compatibility matrix.
* An app RAM budget cannot perfectly cap all OS, mapped-file, and shared allocations.
* GPU memory allocation is not equivalent to GPU compute percentage; hard compute caps are backend/driver-specific.
* Integrated GPUs use shared system RAM, not dedicated VRAM.
* CPU thread count does not guarantee a CPU percentage.
* Temperature sensors can be absent, inaccessible, or inaccurate; missing is unknown, never safe.
* Software adaptation cannot guarantee prevention of overheating.
* Model compatibility estimates are estimates; controlled loading and runtime checks remain necessary.

### V2 (Explicitly Deferred)

Remote/cloud inference, hosted GPU providers, failover, and a Cloud/This PC toggle are outside V1. Keep the inference interface extensible, but do not add cloud code, API-key flows, or hosted inference dependencies to the V1 implementation.

---

## 11. Official Technical References

*Reviewed on 29 December 2026. Re-check at Phase 0 before pinning versions or publishing compatibility promises.*

| Reference | Relevance |
| :--- | :--- |
| [mistral.rs GGUF/offline](https://docs.mistralrs.dev/guides/models/run-gguf/) | Rust integration, GGUF, and offline local assets. |
| [mistral.rs hardware support](https://docs.mistralrs.dev/reference/hardware-support/) | Windows x64 CPU prebuilt and platform-specific GPU build paths. |
| [mistral.rs supported models](https://docs.mistralrs.dev/reference/supported-models/) | Architecture and format compatibility must be checked. |
| [Hugging Face Candle](https://github.com/huggingface/candle) | Rust ML framework with CPU and GPU support. |
| [Candle installation](https://huggingface.github.io/candle/guide/installation.html) | CUDA toolchain prerequisites; validate target Windows build path. |
| [Tauri 2 architecture](https://v2.tauri.app/concept/architecture/) | Rust backend + webview frontend integration. |
| [Windows Job Objects](https://learn.microsoft.com/en-us/windows/win32/procthread/job-objects) | Process grouping, limits, accounting, and termination; test exact semantics. |