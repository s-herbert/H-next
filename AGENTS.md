# H-next

Use pnpm and the Node version in `.nvmrc`. This repository builds independently. Its portable scenarios use synthetic data from H.

For testing, see [verification](docs/verification.md) and the [H-next verification skill](.agents/skills/h-next-verify/SKILL.md). Use the hidden harness for desktop checks. Development and ordinary packaged launches open a personal profile.

Core owns the conversation tree, playback queue, render stage and plugin lifecycle. Extend the SDK when a real plugin needs a capability. Keep plugin-specific controls, context and behavior in the package. See [engineering decisions](docs/decisions.md) and [plugins](docs/plugins.md).
