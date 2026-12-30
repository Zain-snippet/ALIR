# ALIR — Adaptive Local AI Runtime

ALIR is a Windows desktop runtime project for running AI models locally with hardware-aware resource controls. The current development checkpoint includes the Windows worker connection check, live hardware diagnostics, and local resource settings. Model inference and the installer are still pending.

## Planned V1 panels

The V1 design centers on a desktop workspace with six panels:

| Panel | Purpose |
| --- | --- |
| Dashboard | View hardware usage, active model and safety state. |
| Chat Workspace | Stream local responses, cancel generation and track context. |
| Model Library | Check model compatibility and manage verified local models. |
| Resource Control | Set independent CPU, RAM and per-GPU permissions and budgets. |
| Monitoring | Inspect device telemetry and adaptive controller activity. |
| About & Diagnostics | Review hardware capabilities and export sanitized diagnostics with consent. |

## Planned V1 walkthrough

1. Scan the PC and review hardware capabilities.
2. Choose resource permissions and a compatible local model.
3. Load the model and start a chat.
4. Monitor usage and adjust budgets as needed.

## V1 architecture

The design targets Windows 10/11 x64, using Tauri 2, Svelte, TypeScript and Rust. An isolated inference worker communicates with the desktop shell through private Windows named pipes. Generation is intended to work offline after model assets are obtained with explicit consent and verified by SHA-256.

## Development build

Build from the repository root with Node.js, WebView2, and the stable x64 MSVC Rust toolchain. Run the worker integration tests from an unelevated terminal.

```powershell
npm ci
npm run check
npm run build
cargo +stable-x86_64-pc-windows-msvc test --locked -p alir-runtime
cargo +stable-x86_64-pc-windows-msvc build --locked --workspace
.\target\debug\alir-desktop.exe
```

See the [build report](docs/BUILD_REPORT.md) for test results and remaining work, the [V1 plan](docs/ALIR_FINAL_V1_PLAN.md) for release criteria, and [the reference UI](ui/ALIR%20Interactive%20Desktop%20GUI.html) for the design prototype.
