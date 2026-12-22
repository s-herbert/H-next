# H-next

Think of H-next as a live call with an LLM character. Preserve user-defined prompts, conversation-scoped history and the timing of speech, captions and tools. Minimize the need to adjust settings during a call. Read [Product direction](docs/product.md) before making design or architecture decisions. Keep the app identity independent of any character. Mara and the observatory are demo content, even where the current build hardcodes them.

When working on a feature that exists in H, read the corresponding implementation and tests in `../H`. Preserve or improve the behavior people rely on. For each meaningful difference, document why H-next differs, what it gains or loses and how you verified the tradeoff. Reuse mature code where it works best. See the [Phase 4A core parity audit](docs/core-parity-audit.md).

Use pnpm and the Node version in `.nvmrc`. This repository builds independently. Its portable scenarios use synthetic data from H.

For testing, see [verification](docs/verification.md) and the [H-next verification skill](.agents/skills/h-next-verify/SKILL.md). Use the hidden harness for desktop checks. Development and ordinary packaged launches open a personal profile.

Core owns the conversation tree, playback queue, render stage and plugin lifecycle. Extend the SDK when a real plugin needs a capability. Keep plugin-specific controls, context and behavior in the package. See [engineering decisions](docs/decisions.md) and [plugins](docs/plugins.md).
