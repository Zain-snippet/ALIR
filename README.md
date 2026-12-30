# ALIR — Adaptive Local AI Runtime

ALIR runs the cataloged Qwen3 0.6B Q4_K_M GGUF locally in an isolated Windows worker. The desktop offers hardware diagnostics, explicit resource permissions, a model library, streamed chat, monitoring, and a local benchmark.

## Desktop panels

The V1 design centers on a desktop workspace with six panels:

| Panel | Purpose |
| --- | --- |
| Dashboard | View hardware usage, active model and safety state. |
| Chat Workspace | Stream local responses, cancel generation and track context. |
| Model Library | Check model compatibility and manage verified local models. |
| Resource Control | Set independent CPU, RAM and per-GPU permissions and budgets. |
| Monitoring | Inspect device telemetry and adaptive controller activity. |
| About & Diagnostics | Review hardware capabilities and export sanitized diagnostics with consent. |

## Using a local model

1. Open **Resource Control**, enable CPU inference and model memory, then apply. The defaults allow one inference thread and up to 1,536 MiB of worker commit, with 384 MiB reserved for the system.
2. Open **Model Library**, confirm the path to `Qwen3-0.6B-Q4_K_M.gguf`, and select **Load model**. ALIR checks the file’s SHA-256 and available RAM before inference. The default context is 768 tokens.
3. Open **Chat Workspace** to send a prompt, or **Monitoring** to run a local benchmark.
4. Use **Stop** during generation. If the worker stops unexpectedly, return to the model library and reload it manually.

Offline mode starts enabled. The worker reads its tokenizer from the verified GGUF. The model file stays outside the repository and the installer.

## V1 architecture

The design targets Windows 10/11 x64, using Tauri 2, Svelte, TypeScript and Rust. An isolated inference worker communicates with the desktop shell through private Windows named pipes. Generation is intended to work offline after model assets are obtained with explicit consent and verified by SHA-256.

## Development build

Build from the repository root with Node.js, WebView2, and the stable x64 MSVC Rust toolchain. Run the worker integration tests from an unelevated terminal.

```powershell
npm ci
npm run check
.\scripts\Deploy-Local.ps1 -Build
```

The script stages the desktop and optimized worker next to each other in `../ALIR-App`. Open `alir-desktop.exe` there. ALIR can discover a model in the sibling `Models/Qwen3-0.6B-Q4_K_M` folder. You can also set `ALIR_MODEL_FILE` or enter its location in the desktop.

The CPU build enumerates and displays all Windows adapters. An optional CUDA build matches the selected NVIDIA adapter’s Windows identity to a CUDA device and monitors the selected device’s dedicated-memory budget. Each loaded model uses one device. CUDA execution and other adapter combinations require hardware verification. [Build report](docs/BUILD_REPORT.md)

Use [Build-Installer.ps1](scripts/Build-Installer.ps1) on an MSVC-equipped Windows build machine for the NSIS package with an offline WebView2 installer. The [V1 plan](docs/ALIR_FINAL_V1_PLAN.md) contains the release criteria. The [reference UI](ui/ALIR%20Interactive%20Desktop%20GUI.html) remains a design artifact.
