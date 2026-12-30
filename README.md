# ALIR — Adaptive Local AI Runtime

ALIR runs cataloged Qwen3 GGUF models locally in an isolated Windows worker. The desktop offers hardware diagnostics, explicit resource permissions, a model library, streamed chat, monitoring, and a local benchmark.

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

1. Open **Resource Control**, enable CPU inference and model memory, then apply. The defaults allow one inference thread and up to 2,560 MiB of worker commit, with 384 MiB reserved for the system.
2. Open **Model Library**, confirm the path to `Qwen3-0.6B-Q4_K_M.gguf`, and select **Load model**. ALIR checks the file’s SHA-256 and available RAM before inference. The default context is 768 tokens.
3. Open **Chat Workspace** to send a prompt, or **Monitoring** to run a local benchmark.
4. Use **Stop** during generation. If the worker stops unexpectedly, return to the model library and reload it manually.

Offline mode starts enabled. The worker reads its tokenizer from the verified GGUF. The model file stays outside the repository and the installer.

## Chats, attachments, and context

**Chat Workspace** saves each session in a separate file in the application's local `chats` directory. Start, reopen, rename, or delete a chat from the workspace. Model changes preserve those transcripts. The worker sends the latest message and as many recent complete turns as fit. Older turns stay visible in the chat, and the app reports when it leaves them out of a request.

Attach plain text and source files or images with readable text. Windows OCR extracts image text locally. The Qwen3 models accept text, so image pixels and unsupported binary formats do not enter the model. The attachment text shares the context with the prompt and reply.

Choose the context in Model Library, up to 4,096 tokens in this build. A reply can use the available context after the prompt. Higher context settings need more memory. The 0.6B model is the measured baseline. The larger 1.7B option requires its matching verified file and more RAM. ALIR loads one model at a time.

## V1 architecture

The design targets Windows 10/11 x64, using Tauri 2, Svelte, TypeScript and Rust. An isolated inference worker communicates with the desktop shell through private Windows named pipes. Generation is intended to work offline after model assets are obtained with explicit consent and verified by SHA-256.

## Development build

Build from the repository root with Node.js, WebView2, and the stable x64 MSVC Rust toolchain. Run the worker integration tests from an unelevated terminal.

```powershell
npm ci
npm run check
.\scripts\Deploy-Local.ps1 -Build
```

The script stages `ALIR-0.2.0.exe` and its optimized worker together in `../ALIR-App-0.2.0`. Version 0.2 uses its own settings and chat storage. ALIR can discover a model in a sibling `Models` folder, with one subfolder named after each GGUF file. You can also set `ALIR_MODEL_FILE` for the 0.6B model or enter a model path in the desktop.

The CPU build enumerates and displays all Windows adapters. The optional CUDA build can assign contiguous blocks of the 0.6B model to multiple explicitly permitted NVIDIA adapters. Weights and caches stay on their assigned device, and activations pass between stages. CUDA execution across physical adapters requires hardware verification. [Build report](docs/BUILD_REPORT.md)

Use [Build-Installer.ps1](scripts/Build-Installer.ps1) on an MSVC-equipped Windows build machine for the NSIS package with an offline WebView2 installer. The [V1 plan](docs/ALIR_FINAL_V1_PLAN.md) contains the release criteria. The [reference UI](ui/ALIR%20Interactive%20Desktop%20GUI.html) remains a design artifact.
