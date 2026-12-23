# Electron prototype handoff

**Historical record · 20 December 2026.** This is the first Phase 4 build. The [roadmap](../../docs/roadmap.md) supersedes its execution order. All builds, profiles and measurements below refer to Electron.

H-next is an independent desktop app. H remains usable in its original checkout. There is no shared profile, automatic migration or Git remote.

## First session

1. On this Apple Silicon build, open `dist/mac-arm64/H-next.app`. From a fresh checkout follow [Start](../README.md#start). The local build has no distribution signature.
2. Choose **Begin**. The sample story follows Mara at a seaside observatory. The default preview cycles through four authored replies. Use the provider name at the top to choose a model, set the endpoint and enter a key when required. Check the model ID against your account or local server.
3. Open **Prompts** to edit the scene, character, persona or blocks. Send a line, retry, switch alternatives and continue. Click the speaker to see the transcript. A sidequest can pause and resume before you decide which summary to bring back.
4. Drop a local track onto the stage. Open **Media player** for the playlist. Try **Scene and captions** and focus mode with a long spoken reply.
5. Under **Plugins**, review and install **Binaurals**, then enable it. Start with low volume and stereo headphones. Try **Play tones**, **Reload** and **Disable**. Reload and disable should both end playback. The [plugin guide](plugins.md) explains tool calls, context variables and replay.

## What landed

| Phase   | Result                                                                                                                                                                                                                                                                      |
| ------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| 0E in H | A restart preserves mixed-case tool arguments, an errored turn keeps partial text, and skipped or failed speech settles its deferred tools. All five bug reproductions now run in the normal integration suite. Previously rewritten keys cannot be reconstructed reliably. |
| 1       | Fresh Git history, isolated app identity and SQLite storage, reproducible service scenarios and Playwright with hidden, muted windows.                                                                                                                                      |
| 2       | Stable message IDs, indexed branches, incremental full-text search, scoped plugin data and SillyTavern JSONL import and export.                                                                                                                                             |
| 3       | Streaming model adapters, prompt presets and tool rules, speech and dictation, local audio and video, sidequests, WebGL rendering, captions and glass controls.                                                                                                             |
| 4       | A versioned SDK and local installer, activation, watching, reload, disable, uninstall and crash recovery. Binaurals is the only plugin included. It ships as an installable ZIP and starts off.                                                                             |

See [engineering decisions](decisions.md) for the storage, rendering, process and lifecycle choices. The backend has full Node access. Enable only trusted packages. Controls and settings are drawn by the host. The SDK can grow with the next plugin.

## Verification on Apple Silicon

- H passed `pnpm verify:full`, including 1,381 unit and 22 integration tests. Both apps independently checked all 11 shared scenarios. Their stored observations matched in both directions.
- H-next passed `pnpm verify:release` with 107 Jest tests across 22 suites and two SDK example tests. The 15 desktop workflows used 24 isolated launches. Two workflows ran again against Vite and five in the separate packaged verification app. Across all 38 launches the harness checked window visibility, focus and page errors. The production archive was inspected separately to confirm its entry points, lack of verification switches and exact plugin bytes.
- A temporary HTTP server exercised real keyless requests, cancellation, an incomplete stream and non-streaming retry after restart. The other model and speech adapters used synthetic responses. Tests decoded local media, checked caption timing and measured the default tones at about 130 Hz left and 137 Hz right before muting. They also tested custom settings, deferred playback, replay and cleanup after a backend crash.
- A 12,000-message fixture reopened in about 32 ms, with about 4 ms for branch traversal on this machine. Changing the branch pointer or saving plugin metadata each changed one SQLite row. A text edit changed 12 rows including index internals. A separate desktop run cancelled a 35,000-line import and verified rollback.
- After 100 switches between two stories and 200 cached speech plays, the probes found no retired trees or audio buffers reachable after forced collection. The video workflow drops a real file once and reopens it from the playlist. Three consecutive runs held steady at 759 DOM nodes and 225 listeners across 15 stops. A fresh Playwright file input itself added eight DOM nodes each time in a control test. The workflow checks the decoder and audio graph directly.

The [verification guide](verification.md) lists rerun commands. Open `artifacts/review/index.html` after a complete desktop suite for screenshots. The adjacent `measurements.json` identifies the matching trace folders under `artifacts/e2e/`. All evidence is local and ignored by Git.

A clean source export of commit `a412043` also passed the offline frozen install, service tests, production archive inspection and five packaged verification workflows. Its Binaurals ZIP matched the original byte for byte.

## Open at handoff

The first plugin milestone left the [core parity audit](../../docs/core-parity-audit.md), corrections and verification outstanding. See [architecture](../../docs/architecture.md) for the replacement design.

Read [Product direction](../../docs/product.md) before extending the interface. The observatory still affects every preset. Separating the demo from the app identity remains open. The [evaluation plan](../../docs/evaluations.md) proposes an independent experiment with `speak` as a native tool. No live model trials or playback protocol changes are part of this handoff.

## Boundaries and manual checks

- **Live services and devices.** No personal accounts, API credits, microphones or personal media were used. Check a real model and tool continuation, your preferred system or cloud voice, dictation permissions, audio balance and perceived sync on your device. Provider availability varies by account. Other operating systems have not been verified.
- **Conversation transfer.** Use **Conversations → Import JSONL / Export JSONL**. Round trips used synthetic files. Check a copy of one of your own exports in both applications before relying on it. The file carries the selected path, raw text, speakers, roles, order and compatible swipes. It can include hidden messages. The confirmation reports omissions. Inactive descendants, tool records, attachment bytes and plugin data do not travel with the chat.
- **Profile.** Local stories and the speech cache are unencrypted SQLite files. Provider credentials use Electron’s OS-backed encryption. Quit before backing up the whole profile. This build uses Node’s experimental SQLite API.
- **Scope.** Additional plugin extractions, registry distribution and release signing belong to later phases. There is no importer for H’s private database.
