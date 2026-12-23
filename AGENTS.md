# H-next

Start here before making product, architecture or sequencing decisions. Each topic has one authoritative home.

1. [Product](docs/product.md) describes the live call and what to preserve.
2. [Architecture](docs/architecture.md) defines the native Rust target, required behavior, proposals and open decisions.
3. [Roadmap](docs/roadmap.md) tracks current status, order of work and deferred ideas.

The code in this checkout is the Electron prototype. Keep Electron development paused. Its [decisions](docs/decisions.md), [handoff](docs/handoff.md) and [SDK](docs/plugins.md) document that build. Do not infer native requirements from the prototype or treat its passing tests as native evidence.

Think of a live call with an LLM character. Preserve user-defined prompts, conversation-scoped history across model changes and the timing of speech, captions and tools. Minimize mid-call setup. Keep the app identity independent of the character. Mara and the observatory are demo content.

For existing features, read the corresponding implementation and tests in `../H`. Preserve or improve the behavior people rely on. Document meaningful differences, rationale, gains, losses and evidence in the [core parity audit](docs/core-parity-audit.md). Reuse mature logic and synthetic scenarios where they fit. H remains independently usable under a major feature freeze.

Grow the SDK only for real plugins. Record assumptions that materially constrain future choices, their consequences and the cost of changing them in the architecture. Keep speculative ideas on the roadmap.

For JavaScript and TypeScript use pnpm and the Node version in `.nvmrc`. The [verification guide](docs/verification.md) and [local skill](.agents/skills/h-next-verify/SKILL.md) cover the Electron prototype. Use isolated synthetic profiles and hidden, muted, unfocusable desktop checks. Ordinary launches open a personal profile. Keep native verification instructions separate as they become available.
