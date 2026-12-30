# ALIR — Adaptive Local AI Runtime

ALIR is a planned Windows desktop runtime for running AI models locally with hardware-aware resource controls.

## Demo overview

The V1 design centers on a desktop workspace with six panels:

| Panel | Purpose |
| --- | --- |
| Dashboard | View hardware usage, active model and safety state. |
| Chat Workspace | Stream local responses, cancel generation and track context. |
| Model Library | Check model compatibility and manage verified local models. |
| Resource Control | Set independent CPU, RAM and per-GPU permissions and budgets. |
| Monitoring | Inspect device telemetry and adaptive controller activity. |
| About & Diagnostics | Review hardware capabilities and export sanitized diagnostics with consent. |

## Example walkthrough

1. Scan the PC and review hardware capabilities.
2. Choose resource permissions and a compatible local model.
3. Load the model and start a chat.
4. Monitor usage and adjust budgets as needed.

## V1 architecture

The design targets Windows 10/11 x64, using Tauri 2, Svelte, TypeScript and Rust. An isolated inference worker communicates with the desktop shell through private Windows named pipes. Generation is intended to work offline after model assets are obtained with explicit consent and verified by SHA-256.

## Project status

This repository currently introduces the demo concept. The desktop application and installation instructions are not yet included. Hardware support, inference backends and enforcement capabilities require validation.
