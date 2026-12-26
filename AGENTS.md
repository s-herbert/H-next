# H-next

**Exclude `_archive/` from all agent work unless the user explicitly asks to inspect or change the archive.** Do not read, search, index, build, test or load its contents into context. Use `../H` for behavioral evidence.

Start here before making product, architecture or sequencing decisions. Each topic has one authoritative home.

1. [Product](docs/product.md) describes live conversations and [which parts of H to preserve or redesign](docs/product.md#what-to-keep-from-h).
2. [Architecture](docs/architecture.md) defines the native Rust target, required behavior, proposals and open decisions.
3. [Roadmap](docs/roadmap.md) tracks current status, order of work and deferred ideas.

Build H-next from scratch in Rust. Use `../H` as the behavioral reference. The H-next Electron prototype is retired. Its implementation, test runs and SDK are historical. Native development and verification require no prototype installation, comparison or maintenance.

Use **conversation** in the UI. Keep one reply in focus. Time speech, captions and actions together so the exchange feels live. Avoid phone or video call conventions. Use the original H as the design reference. The Rust UI is provisional. Preserve user-defined prompts and conversation-scoped history across model changes. Keep the app identity independent of the character. Mara and the observatory are demo content.

Follow [behavioral discovery](docs/behavioral-discovery.md) for the autonomous run. Continue from 4A discovery directly into 4B implementation without waiting for user review. For existing features, read the corresponding implementation and tests in `../H`. Preserve or improve the behavior people rely on. Log unresolved defining choices, leave both paths open and continue independent work. Use [Core verification](docs/core-verification.md) to check the integrated app against H-next’s requirements. Record intentional differences from H and their impact. Reuse mature logic and synthetic scenarios where they fit. H remains independently usable under a major feature freeze.

Grow the SDK only for real plugins. Record assumptions that materially constrain future choices, their consequences and the cost of changing them in the architecture. Keep speculative ideas on the roadmap.

From WSL use `git.exe` and `cargo.exe` for the Windows checkout. See [Windows development](README.md#windows-development) for the isolated dependency check.

Follow the [native verification plan](docs/architecture.md#verification-architecture). Use isolated synthetic profiles and hidden, muted, unfocusable desktop checks. Ordinary launches open a personal profile.
