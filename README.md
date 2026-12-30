# ALIR — Adaptive Local AI Runtime

ALIR runs compatible GGUF and Safetensors text models locally in an isolated Windows worker. The desktop offers projects, hardware diagnostics, explicit resource permissions, a model library, streamed chat, monitoring, and a local benchmark.

## Desktop panels

The desktop workspace includes these panels.

| Panel | Purpose |
| --- | --- |
| Dashboard | View hardware usage, active model and safety state. |
| Chat Workspace | Stream local responses, cancel generation and track context. |
| Projects | Open local folders, read files, draft and review changes, and save artifacts. |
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

### Add your own model

Open **Model Library → Add local model** and choose a model file. Select the new entry, choose a context and device, then select **Load model**. ALIR remembers the original file location and verifies the weights each time it loads. If you move or replace the files, add the model again. **Remove from library** removes only the saved entry.

- **GGUF** supports compatible single-file Qwen2, dense Qwen3, Llama, Mistral, and Gemma 3 text models. Place the matching `tokenizer.json` beside a model that uses an unsupported embedded tokenizer, including SentencePiece checkpoints.
- **Safetensors** supports compatible F16, BF16, and F32 Qwen2, dense Qwen3, Llama, Mistral, Gemma, Gemma 2, and Gemma 3 text checkpoints. Keep `config.json` and `tokenizer.json` with the weights. Choose `model.safetensors.index.json` for a sharded checkpoint. Import checks device and memory fit before inference.

Multi-GPU layer placement is available through the built-in Qwen3 0.6B entry. Model variants that use unsupported operators, multimodal projectors, adapters, or other quantization schemes require separate loaders.

## Working in a project

Open **Projects → Open folder** to choose a local working directory. Open a file to preview it. Use **Attach excerpt to chat** for questions or to combine excerpts from several files. For a text file or a new file, use **Draft file with model**, review the result, then use **Use draft in editor** and save. ALIR checks whether an existing file changed on disk before an overwrite.

Save source, Markdown, CSV, JSON, or other plain text files, and create a basic Word document by choosing a `.docx` filename. **Save reply as…** exports a chat response with the Windows Save As dialog. PDF and Office previews expose extracted content. The app can show file metadata when it cannot interpret a binary format.

## Chats, attachments, and context

**Chat Workspace** saves each session in a separate file in the application's local `chats` directory. Start, reopen, rename, or delete a chat from the workspace. Model changes preserve those transcripts. The worker sends the latest message and as many recent complete turns as fit. Older turns stay visible in the chat, and the app reports when it leaves them out of a request.

Attach plain text, common source files, modern Office and OpenDocument files, ZIP archives, PDFs, or images with readable text. Windows OCR extracts image and PDF text locally. PDF extraction covers the first four pages. Binary formats without a text extractor contribute file metadata. Attachment excerpts share the context with the prompt and reply.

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

The script stages `ALIR-0.3.0.exe` and its optimized worker together in `../ALIR-App-0.3.0`. Version 0.3 uses the existing 0.2 chat and settings directory and upgrades the import list on its first change. ALIR can discover a catalog model in a sibling `Models` folder, with one subfolder named after each GGUF file. You can also set `ALIR_MODEL_FILE` for the 0.6B model or enter its path in the desktop.

The CPU build enumerates and displays all Windows adapters. The optional CUDA build can assign contiguous blocks of the 0.6B model to multiple explicitly permitted NVIDIA adapters. Weights and caches stay on their assigned device, and activations pass between stages. CUDA execution across physical adapters requires hardware verification. [Build report](docs/BUILD_REPORT.md)

Use [Build-Installer.ps1](scripts/Build-Installer.ps1) on an MSVC-equipped Windows build machine for the NSIS package with an offline WebView2 installer. The [V1 plan](docs/ALIR_FINAL_V1_PLAN.md) contains the release criteria. The [reference UI](ui/ALIR%20Interactive%20Desktop%20GUI.html) remains a design artifact.
