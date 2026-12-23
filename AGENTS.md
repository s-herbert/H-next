# H-next

**Exclude `_archive/` from all agent work unless the user explicitly asks to inspect or change the archive.** Do not read, search, index, build, test or load its contents into context. Use `../H` for behavioral evidence.

Start here before making product, architecture or sequencing decisions. Each topic has one authoritative home.

1. [Product](docs/product.md) describes the live call and what to preserve.
2. [Architecture](docs/architecture.md) defines the native Rust target, required behavior, proposals and open decisions.
3. [Roadmap](docs/roadmap.md) tracks current status, order of work and deferred ideas.

Build H-next from scratch in Rust. Use `../H` as the behavioral reference. The H-next Electron prototype is retired. Its implementation, test runs and SDK are historical. Native work and the H audit require no prototype installation, comparison or maintenance.

Think of a live call with an LLM character. Preserve user-defined prompts, conversation-scoped history across model changes and the timing of speech, captions and tools. Minimize mid-call setup. Keep the app identity independent of the character. Mara and the observatory are demo content.

For existing features, read the corresponding implementation and tests in `../H`. Preserve or improve the behavior people rely on. Document meaningful differences, rationale, gains, losses and evidence in the [core parity audit](docs/core-parity-audit.md). Reuse mature logic and synthetic scenarios where they fit. H remains independently usable under a major feature freeze.

Grow the SDK only for real plugins. Record assumptions that materially constrain future choices, their consequences and the cost of changing them in the architecture. Keep speculative ideas on the roadmap.

Follow the [native verification plan](docs/architecture.md#verification-architecture). Use isolated synthetic profiles and hidden, muted, unfocusable desktop checks. Ordinary launches open a personal profile.
