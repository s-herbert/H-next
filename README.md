# H-next

H-next is a presence engine for LLM roleplay grounded in everyday life. A character can speak directly to you through live captions and voice, control local media and use tools you enable.

**H-next is moving to native Rust.** This checkout contains the working Electron prototype. Native environment setup and the parity audit are pending. Electron development is paused.

| Start here                           | What it answers                                                                                    |
| ------------------------------------ | -------------------------------------------------------------------------------------------------- |
| [Product](docs/product.md)           | What should a live call feel like?                                                                 |
| [Architecture](docs/architecture.md) | How will Rust, the media engine, desktop and plugins work together? What is decided or still open? |
| [Roadmap](docs/roadmap.md)           | What comes next, what has evidence and what can wait?                                              |

The [core parity audit](docs/core-parity-audit.md) describes how to compare the mature H app with this prototype and verify its replacement. The [evaluation plan](docs/evaluations.md) covers later model experiments.

## Electron prototype

All commands, profile details and feature descriptions below apply to the Electron build. Ordinary launches use a personal profile. For automated checks use the [isolated harness](docs/verification.md).

### Start

Use the Node version in `.nvmrc` (22.17.0) and pnpm 12.4.1. Node SQLite is experimental in this version. Run these commands from the repository root.

```sh
nvm use
pnpm install --frozen-lockfile
pnpm dev
```

With a matching Node version already active, skip `nvm use`. For a local desktop build, run `pnpm package`. The unpacked app goes under `dist/`. On Apple Silicon, open `dist/mac-arm64/H-next.app`. No distribution signing identity is included.

In the bundled demo, **Begin** opens a conversation with Mara at the observatory. **Offline preview** cycles through four authored lines so you can try the stage, voices and playlists without an account. For live chat, select a provider in the top bar, choose a model you have access to, configure its key if needed and save. A local Ollama or other Chat Completions server on loopback can run without a key. Local server software and model weights are separate.

### Using the prototype

- **Prompts** controls character, user, scene, opening, variables, ordered instructions and tools. Preview the assembled request before saving. A shared preset can be reused across stories. Duplicate one to edit a separate copy.
- **Retry** keeps the previous answer. Use left and right to switch alternatives. Up and down move between pages, then through history. Use the speaker name to see the transcript and branch from an earlier message. **Enter focus** hides the controls.
- **Sidequest** opens a separate conversation with the selected branch as context. Return without a summary to pause. Reopen the thread from Conversations to continue. **Save and return** places a reviewed checkpoint at the original message. A later save updates that checkpoint.
- **Settings → Voice** offers system speech, ElevenLabs, Gemini voice, pronunciation replacements and Deepgram dictation. **Scene and captions** controls type, motion, background and spoken text. **Media player** accepts local audio and video files, including files dropped onto the stage. Playlist entries reference the original files.
- **Conversations → Import JSONL / Export JSONL** moves a story to or from SillyTavern. Import creates a separate story. Export writes the selected path in order and preserves same-speaker swipes. Hidden messages are included when present on that path or in its exported swipes. Review the counts before sharing a file. Tool records, attachment files and plugin data stay local.
- **Plugins → Install Binaurals → Enable Binaurals** adds the included stereo tone generator. Try **Play tones** at low volume. The [plugin guide](docs/plugins.md) covers controls, prompts, replay, installation and the SDK.

### Profile and trust

H-next has a separate profile and never reads H's database, keys or installed modules. On macOS its profile is `~/Library/Application Support/H-next`. Quit the app before backing up the entire profile. The chat database and speech cache are ordinary local SQLite files. Provider keys use the OS key service. Credentials may need to be entered again on a different machine.

Selected network providers receive the corresponding prompt, images, speech text or recorded voice. Frame sharing starts off. Local plugins run trusted code with access to the app and computer. Review their source before enabling them.

### Development

- `pnpm verify` runs types, plugin examples and the service suite.
- `pnpm test:e2e retry` exercises a hidden Electron relaunch with Playwright.
- `pnpm verify:release` includes the desktop, unpacked production build, development server and isolated packaged workflows.

See the [verification guide](docs/verification.md), [prototype engineering decisions](docs/decisions.md) and [historical handoff](docs/handoff.md).
