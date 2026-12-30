# ALIR V1 contributor instructions

Read [SPEC.md](SPEC.md) and [the V1 plan](docs/ALIR_FINAL_V1_PLAN.md) before changing application behavior.

- Target Windows 10 and 11 x64. Inference runs locally without external servers, cloud inference, API keys, Ollama, or llama.cpp.
- Use private, current-user Windows named pipes and validate frames, schemas, size, and request IDs.
- Keep inference in an isolated worker that runs without administrative privileges. Require a manual reload after failure.
- Respect independent CPU, RAM, and per-adapter permissions and limits. Automatic control cannot grant access.
- Report unavailable and stale sensors explicitly. Keep dedicated and shared GPU memory separate.
- Report the actual enforcement level of each limit. Record build failures and unverified behavior in docs/BUILD_REPORT.md.
- Keep test doubles inside tests. The reference HTML in ui/ is a design prototype and stays outside the desktop bundle.
