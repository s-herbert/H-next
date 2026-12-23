# Electron prototype plugin SDK v1

**Prototype reference only.** These installation steps, packages and code examples work with Electron. See [native plugin architecture](../../docs/architecture.md#plugin-architecture) for the replacement contract. No native SDK is available yet.

## Try Binaurals

Open **Plugins** (puzzle piece), review the included package, then select **Install Binaurals** and **Enable Binaurals**. Try **Play tones** at low volume with stereo headphones. The default is 130 Hz left and 137 Hz right. **Stop tones** fades to silence. While a pair is active there is also a small square stop button in the toolbar. The offline preview supports the manual controls. It generates no model tool calls.

Under **Plugin settings**, choose a preset or set a custom difference. Saving restarts the plugin. It remembers these settings and whether it was enabled. Silence on restart, crash recovery, reload and disable is intentional.

Add `{{binaural.status}}` to a block under **Prompts → Blocks** to expose playback state and elapsed time to the model. A tool-enabled model can use `play_binaural` or `stop_binaural`. It can request a preset (delta, deep_theta, theta, alpha or focus) or pass `baseFreq` in 80–250 Hz, `beatFreq` in 0.5–40 Hz and `volume` of low, med or full. Both actions wait for the associated speech batch to finish. Skipped or failed speech prevents that batch's deferred effects. A replay chip can trigger the saved arguments. No microphone, account or model is needed to play the tones manually.

Under **Prompts → Tools**, switch individual actions off for a story or edit their model instructions. Manual controls still work. The prompt preset remembers these rules while a plugin is absent. After a reinstall, its tools recover the rules with matching plugin and action names. **Reset** clears an override. These preset rules are separate from the plugin's own saved settings.

Under **Manage installation**, removing the plugin leaves its settings and namespaced data in place by default. The delete switch removes both across the profile. Conversation text, previous tool requests and tool results remain part of chat history. Unavailable actions appear disabled. Unresolved variables remain literal.

## Trust and distribution

Only enable code you trust. Backend code can use Node, access local files, run programs and connect to the network. Renderer code runs inside the app page. The listed capabilities determine the SDK services supplied. They do not sandbox either entry point. Each backend gets a separate Electron utility process. A process exit cannot invalidate another plugin's registrations.

Use a local ZIP or directory containing just the following flat UTF-8 files. A built-in offer uses this same installation path.

- `manifest.json` (up to 64 KiB)
- `backend.mjs` (required, one bundled module)
- `renderer.mjs` (optional, one bundled module)

The package and expanded contents each have a 4 MiB limit. Links, nested paths, undeclared files and duplicate ZIP members are rejected. The installer copies the reviewed bytes to `<profile>/plugins/<id>`. Activation is a separate user action. H-next compares the package hash on automatic startup. A changed package needs a new explicit activation. The hash detects changes, it does not authenticate an author.

There is no registry, remote installer or automatic update service. **Watch installed files** opts into reloading local edits to the installed copy for this session. Disable the plugin to stop watching. For manual replacement, uninstall with data retention, then install the new build. The supported manifest uses semver and an API range. Incompatible installed versions are labeled **Needs update** and skipped.

## Build and SDK

Run `pnpm plugin:build` from the repository root. The example lives at `plugins/binaurals` and produces `artifacts/plugins/binaurals.zip` and a sibling directory. `pnpm test:plugins` runs the plugin's contract examples and the host integration suite. `pnpm test:e2e plugins recovery` exercises the actual desktop.

`packages/plugin-sdk/index.d.ts` defines `@h/plugin-sdk` version 1.0.0. Type-only imports disappear at build time. Runtime services arrive as arguments to exported `activate(api)` functions. Each example entry is self-contained. The build checks source imports and the example has its own strict TypeScript project. Use the sample manifest, backend, renderer and `contract.test.mjs` as a template. The test helper `exercise` from `@h/plugin-sdk/testing` provides in-memory effects, storage and lifecycle assertions for trusted compiled backends.

- The manifest declares `id`, `name`, `description`, `version`, `apiVersion`, entry filenames, capabilities and optional range, select and toggle settings. Core draws the settings, controls and replay chips. The first SDK shares no UI framework. Breaking changes to SDK types or semantics require a new major version.
- Register tool definitions and handlers during activation with `api.tools.register`. Declare the `tools` capability. Definitions include a JSON object schema, label, icon, replay flag and optional manual action (requires `controls`). Manual actions receive empty arguments. Return a success flag and text for the next model request. An optional status drives the control panel and stop shortcut.
- `api.prompt.register` with `context` supplies namespaced variables. Only keys and their values cross the process boundary. Each program keeps its own callbacks. A failed getter cannot block generation indefinitely.
- `run.storage` with `storage` offers one JSON document per plugin and conversation or message. The host chooses the owner and IDs from the current invocation. Message storage is unavailable on manual actions. Keep each document under 1 MiB.
- `run.effect` awaits the callback registered through `api.onEffect` on the matching renderer. The optional `api.audio.open()` service requires `audio` and supplies a stereo Web Audio output. Call `release()` after use. Code should handle unavailable services cleanly.
- Use `api.onDispose` to release resources. Respond to cancellation, keep mutable state inside activation and avoid module-level effects. Identical renderer bytes reuse the browser module cache. A fresh activation receives a fresh token. The host revokes registrations, cancels calls, runs bounded cleanup and releases its audio even if a plugin fails. One automatic restart follows an unexpected process exit. A second failure requires explicit reactivation.

The core has no Binaurals-specific behavior. Additional plugin APIs, shared UI components, a terminal, streaming site support and a catalogue are later work.
