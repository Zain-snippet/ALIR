# ALIR V1 — Complete GPT Codex Handoff Specification

This single file consolidates all locked decisions from the ALIR V1 planning and grilling rounds so you can hand it straight to **GPT Codex** with zero extra babysitting.

---

## 1. `AGENTS.md` (Hard Rules & Non-Negotiables)

* **Source of truth:** `docs/ALIR_FINAL_V1_PLAN.md` and `SPEC.md`.
* **Local-only V1:** Windows 10/11 x64 only. Never add cloud inference, API key flows, Ollama, `llama.cpp`, or any external inference server.
* **No listening HTTP API:** All communication between the Tauri 2 + Svelte desktop shell and the isolated non-admin inference worker uses private current-user Windows named pipes with strict schema, size, and request-ID validation.
* **Crash isolation:** Worker crashes or hangs must never crash the desktop UI. Crashes transition cleanly to `Stopped` with a manual **Reload Model** action.
* **Permission supremacy:** CPU, RAM, and every detected GPU have independent opt-in permissions/budgets. User choices always outrank automatic optimization. A disabled GPU must **never** be enabled or used as fallback.
* **Honest telemetry & labels:** Missing/stale temperature sensors are `Unavailable` / `Stale` (never green/safe). Never collapse hybrid GPUs into one meter. Label all limits honestly: `hard-enforced`, `backend-enforced`, `best-effort`, or `unsupported`.
* **No mock shipping & no suppressed errors:** Keep the frontend strictly behind the typed IPC contract (use in-process test doubles only inside unit/integration tests). Never suppress compiler/type warnings to force a green build; document real failures in `docs/BUILD_REPORT.md`.

---

## 2. `GLOSSARY.md` (Domain Vocabulary)

* **HardwareCapability Report:** Launch-time and refresh-gated hardware inventory covering CPU, RAM, storage, OS/drivers, per-GPU adapters, and sensor freshness.
* **Permission Gate:** User-owned allow/deny boundary for CPU and each GPU adapter; user choices always outrank automatic optimization.
* **User Profile:** Persistent preference (`Performance`, `Balanced`, `Eco`); never silently mutated by safety states.
* **Safety State:** Independent runtime protection state (`Normal`, `Throttled`, `Stopped`, `Recovering`).
* **Sensor Confidence:** Explicit validity state (`Valid`, `Stale`, `Unavailable`); unknown/missing thermals are never treated as safe.
* **Enforcement Label:** Honest capability tag (`hard-enforced`, `backend-enforced`, `best-effort`, `unsupported`).

---

## 3. Architecture Decision Records (ADRs)

* **ADR-001 — Local-Only V1:** No cloud inference, no API keys, no Ollama, no `llama.cpp`, no listening HTTP API.
* **ADR-002 — Default Backend Seam:** `Candle` is the default Windows x64 trait target with CPU fallback; `mistral.rs` is kept behind the same internal abstraction for Phase 0 benchmarking. GPU acceleration is gated behind explicit build flags.
* **ADR-003 — IPC & Crash Isolation:** Tauri 2 + Svelte + TypeScript desktop shell communicating with an isolated non-admin inference worker over private current-user Windows named pipes. Worker crashes stay stopped with a clear banner and manual **Reload Model** action.
* **ADR-004 — GPU Isolation & Preflight:** Disabled GPUs are never passed to inference or spilled into. Exceeding VRAM refuses model load with an explicit explanation unless CPU/RAM fallback is separately permitted by the user.
* **ADR-005 — Privacy, Integrity & Context:** Versioned JSON model catalog with mandatory SHA-256 verification and explicit consent before downloads; hard Offline Mode lock; in-memory ring-buffer telemetry by default with opt-in local diagnostic export; block send on context overflow with **New Chat / Trim** (no silent truncation).

---

## 4. `SPEC.md` (Locked Build Specification)

* **Primary Testing Seam:** Rust IPC/worker protocol boundary (framed named-pipe messages, cancellation, crash isolation, state transitions) tested before Tauri command wrappers.
* **Six Required UI Panels** (all wired to typed IPC/state models, no mock-only final screens):
  1. **Dashboard** — CPU/RAM/GPU meters, active model, profile switcher, safety banner, 60s chart.
  2. **Chat Workspace** — local streaming chat, stop/cancel, TTFT, tokens/sec, context counter, overflow block with Trim/New Chat.
  3. **Model Library** — versioned JSON manifest, offline lock, explicit consent + SHA-256 gate, preflight fit badges (`Compatible`, `Test Recommended`, `Incompatible`), load/unload/delete.
  4. **Resource Control** — independent CPU/RAM/per-GPU toggles & budgets, honest enforcement labels, apply/reset with unsaved indicator.
  5. **Monitoring** — per-device live telemetry & history, sensor confidence, adaptive controller action log (never combining iGPU shared RAM with dGPU VRAM).
  6. **About & Diagnostics** — OS/CPU/RAM/per-GPU compatibility report, sensor health, opt-in sanitized diagnostic bundle export.
* **Thermal Degradation Policy:** When temperature sensors are `Unavailable` or `Stale`, cap adaptive behavior to conservative/`Eco` (preventing `Performance` mode from engaging), display `Unavailable` in neutral/amber (never green), and log degraded sensor confidence.
* **Onboarding Gate:** Welcome/privacy $\rightarrow$ hardware scan $\rightarrow$ capability report $\rightarrow$ permissions/budgets $\rightarrow$ compatible model $\rightarrow$ skippable benchmark (shows `Unbenchmarked` badge if skipped) $\rightarrow$ Dashboard/Chat.
* **Reporting & Review Gate:** Record toolchain findings and blockers in `docs/BUILD_REPORT.md`; run a two-axis self-review (spec compliance vs. code quality/security/scope) with zero stubbed "done" claims.

---

## 5. Tracer-Bullet Tickets (`.scratch/issues/`)

Execute strictly in dependency order:

1. **`001-workspace-ipc-seam.md`** *(no blockers)*

   * Cargo workspace, Tauri 2 + Svelte + TypeScript shell, `AGENTS.md`/`GLOSSARY.md`/`SPEC.md` wiring.
   * Private current-user Windows named-pipe framing, schema/size/request-ID validation, and automated IPC protocol tests.
   * Keep frontend strictly behind the typed IPC contract (in-process test double only inside unit/integration tests).

2. **`002-profiler-and-diagnostics-slice.md`** *(blocked by `001`)*

   * Launch/refresh hardware profiler outputting `HardwareCapabilityReport`.
   * Explicit `Valid` / `Stale` / `Unavailable` sensor confidence handling.
   * In-memory ring-buffer telemetry and wired **About & Diagnostics** panel.

3. **`003-permissions-and-resource-panel.md`** *(blocked by `001`, `002`)*

   * Independent CPU, RAM, and per-GPU permission gates and budgets (Windows Job Objects where appropriate).
   * Honest enforcement labels (`hard-enforced`, `backend-enforced`, `best-effort`, `unsupported`) and no-silent-reenable rule.
   * Wired **Resource Control** panel.

4. **`004-catalog-and-models-slice.md`** *(blocked by `001`, `003`)*

   * Versioned JSON model manifest, hard Offline Mode lock, explicit download consent, and mandatory SHA-256 verification.
   * Memory preflight estimator (`weights + KV cache + compute buffers + overhead`) refusing infeasible configs with reason.
   * Wired **Model Library** panel.

5. **`005-worker-inference-and-chat-slice.md`** *(blocked by `001`, `004`)*

   * Non-admin isolated inference worker with `Candle` default trait seam (and `mistral.rs` abstraction for Phase 0 benchmarking).
   * Token streaming, cancellation, context-limit block + **New Chat / Trim**, crash-to-`Stopped` with manual **Reload Model**.
   * Wired **Chat Workspace** panel.

6. **`006-adaptive-controller-and-monitoring.md`** *(blocked by `002`, `003`, `005`)*

   * Deterministic hysteretic controller separating persistent User Profile (`Performance`/`Balanced`/`Eco`) from Safety State (`Normal`/`Throttled`/`Stopped`/`Recovering`).
   * Thermal-degradation conservative cap, worker-acknowledged actions, and timestamped action log.
   * Wired **Dashboard** and **Monitoring** panels.

7. **`007-onboarding-packaging-and-audit.md`** *(blocked by `004`, `005`, `006`)*

   * Skippable first-run onboarding with `Unbenchmarked` badge.
   * Opt-in sanitized local diagnostic bundle export.
   * Failure-injection tests (worker crash, stale sensor, disabled GPU enforcement, model fit refusal, cancellation).
   * Two-axis self-review (spec compliance vs. code quality/security/scope) and final `docs/BUILD_REPORT.md`.

---

## 6. Copy-Paste Master Kickoff Prompt for GPT Codex

```text
Implement ALIR Version 1 end-to-end according to docs/ALIR_FINAL_V1_PLAN.md, SPEC.md, GLOSSARY.md, AGENTS.md, and the 7 tracer-bullet tickets under .scratch/issues/. Work autonomously in dependency order (001 -> 007) without asking for confirmation between routine steps.

Execution protocol:
1. Inspect the workspace and toolchains first (Rust, Cargo, Node/npm, Tauri CLI, MSVC/Windows SDK, any GPU SDKs). Record exact findings and blockers in docs/BUILD_REPORT.md.
2. Complete tickets 001 through 007 in order, checkpointing cleanly after each ticket.
3. Keep the frontend strictly behind the typed IPC contract (use in-process test doubles only inside tests, never as a shipped mock mode).
4. After each ticket, run build, typecheck, unit, and integration/failure-injection tests. Fix failures yourself.
5. Only pause and report if blocked by a hard external requirement (missing compiler/SDK, network/auth restriction for downloading crates/models, or hardware-only validation requiring a real Windows multi-GPU machine).
6. Finish with a two-axis self-review (spec compliance vs. code quality/security/scope) and update docs/BUILD_REPORT.md mapping every V1 acceptance criterion to exact files, tests run, pass/fail status, and honest hardware-validation limitations.
```