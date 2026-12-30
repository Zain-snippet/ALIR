# ALIR V1 specification

The [V1 plan](docs/ALIR_FINAL_V1_PLAN.md) defines the product and release criteria. The [handoff](docs/ALIR_V1_HANDOFF.md) defines the seven implementation slices and carries the architecture decisions. Where the plan leaves the choice open, the handoff sets Candle as the default backend candidate pending Phase 0 validation.

The desktop shell uses Tauri 2, Svelte, and TypeScript. The Windows worker is a separate Rust executable. The desktop-to-worker boundary comes first and is tested directly before desktop commands are wired.

## Implementation order

1. Cargo workspace, desktop shell, and private framed IPC.
2. Hardware capability report, telemetry history, and diagnostics.
3. CPU, RAM, and independent GPU permissions and budgets.
4. Versioned model catalog, consent, offline mode, model integrity, and fit checks.
5. Worker inference, streaming chat, cancellation, context limits, and manual crash recovery.
6. Adaptive controller, dashboard, and monitoring.
7. Onboarding, benchmark, diagnostic export, installer, and release review.
