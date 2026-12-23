# Verifying the Electron prototype

These commands exercise the Electron build and its reference fixtures. Native commands are pending. See [verification architecture](architecture.md#verification-architecture) for the target and [core parity audit](core-parity-audit.md) for the comparison plan.

Run from the repository root with the Node version in `.nvmrc` and pnpm. The service tests and desktop fixtures need no provider credentials. A first install or package may download dependencies. The development workflow uses a loopback Vite server.

These checks exercise known inputs. The [model evaluation plan](evaluations.md) covers a different question — how often a model produces useful words and actions on its own. The proposed runner starts with speech as a tool. Live evaluations stay separate from the commands below.

## Choose a check

| Command                             | Evidence                                                                                                                       |
| ----------------------------------- | ------------------------------------------------------------------------------------------------------------------------------ |
| `pnpm verify`                       | TypeScript, plugin example contracts and every Jest suite, including SQLite, provider fixtures, parity and memory              |
| `pnpm test -t 'one-message window'` | One regression through real turn services                                                                                      |
| `pnpm test:integration`             | On-disk services, provider continuations, voice, transfer and plugin tests                                                     |
| `pnpm test:parity`                  | Two independent executions of each shared scenario compared to a checked-in H baseline                                         |
| `pnpm test:perf`                    | Deep branch traversal, SQLite changes, index integrity and incremental text layout                                             |
| `pnpm test:memory`                  | Repeated chat switches, speech cache reuse, retained buffers, queue bounds and cancellation                                    |
| `pnpm test:plugins`                 | SDK examples, package validation, transport and host lifecycle                                                                 |
| `pnpm test:e2e`                     | All hidden desktop workflows below. Append names to run a subset                                                               |
| `pnpm verify:full`                  | `verify`, all desktop workflows, a production build and checks on the unpacked app                                             |
| `pnpm verify:release`               | The full run plus Vite startup and plugin checks, then packaged startup, preview, HTTP provider, interchange and plugin checks |
| `pnpm exec prettier --check .`      | Formatting                                                                                                                     |

## Desktop workflows

`pnpm test:e2e story interchange` builds the isolated target once and runs two workflows. `pnpm test:dev plugins` uses its main process with a loopback Vite renderer. `pnpm test:packaged plugins` builds and launches a separate verification app. To iterate on scripts alone, run `pnpm build:e2e` once and then `pnpm exec node scripts/electron.mjs retry`.

| Name           | What the workflow checks                                                                                                                       |
| -------------- | ---------------------------------------------------------------------------------------------------------------------------------------------- |
| `startup`      | Welcome scene, disposable profile relaunch, isolation, compact window                                                                          |
| `provider`     | Temporary loopback HTTP server, model settings, streamed Unicode, socket cancellation, truncated reply and retry after relaunch                |
| `offline`      | Authored preview, real streaming path, still-scene draw count                                                                                  |
| `retry`        | Retry, quit, relaunch, swipe to the first answer and inspect the next request                                                                  |
| `paging`       | Multi-page streamed replies, Japanese text, alternatives and navigation at the minimum window size                                             |
| `story`        | Persona, prompt preview, sidequest plan, pause, resume, checkpoint, edits and search                                                           |
| `interchange`  | Import placeholder headers, swipe, export, continue under the inferred names and switch stories                                                |
| `largeImport`  | Progress, cancel and roll back a 35,000-line file, then import 12,000 messages                                                                 |
| `interrupted`  | Draft preservation, attachments, partial errors, cancellation, reopen and retry                                                                |
| `speech`       | Timed audio, visible WebGL highlight and playback completion                                                                                   |
| `reload`       | Replace the renderer during deferred speech and recover the next turn                                                                          |
| `media`        | Local playlist, audio signal, five video play and close cycles and resource cleanup                                                            |
| `localPlugins` | Folder compatibility, ZIP installation, activation failure and continued core generation                                                       |
| `recovery`     | Crash the disposable Binaurals host, verify a single restart, then explicit recovery                                                           |
| `plugins`      | Review, enable, settings, stereo measurements, deferred calls, context, per-preset rules, replay, reload, watch, disable, remove and reinstall |

`scripts/session.mjs` creates a unique temporary profile, verifies its marker and location, and checks that every launched window stays hidden and unfocusable. Test audio is muted at output. The verification build uses synthetic speech, scripted providers or the offline preview. The provider workflow permits a keyless POST only to the temporary server’s exact Chat Completions route on the loopback interface. It blocks outbound renderer traffic and disables the key store and microphone. The production bundle excludes the verification switches. `scripts/check-release.mjs` inspects the production ASAR and shipped plugin bytes without opening the production profile.

`window.__hn` exposes read-only observations of text, the WebGL stage, cues, decks and plugin audio. `window.presence.diagnostics()` reports model requests, offered tools and host counts. Drive UI actions through Playwright, then inspect the visible outcome and underlying state. The [local skill](../.agents/skills/h-next-verify/SKILL.md) summarizes the entry points.

A complete `pnpm test:e2e` run generates `artifacts/review/index.html`. The gallery contains full-size screenshots, and `measurements.json` maps workflow names to the evidence directories and records stereo and video samples. Named reruns leave this gallery untouched.

## Reproduce a failure

A desktop run prints its evidence directory under `artifacts/e2e/`. The seed identifies the fixture. A fresh suffix separates runs. A failure prints a command such as `HN_SEED=retry-01 pnpm test:e2e retry`. Inspect the launch log, failure JSON, screenshot, trace and disposable database if available. A local trace viewer is available through `pnpm exec playwright show-trace <path-to-zip>`. Failed on-disk tests keep the synthetic database, WAL when present, assertion details and a targeted command under `artifacts/failures/`. These files are ignored by Git.

Performance reports live in `artifacts/perf/last.json`, `layout.json` and `churn.json`. The memory suite uses Node's exposed garbage collector to check retired objects. Compare like-sized fixtures on the same machine. The assertions target observable work and retention. Wall-clock times and process RSS are observations.

## Compare with H

The portable inputs are in `test/scenarios.ts`. `test/adapter.ts` assigns stable aliases while retaining parent relationships, selected messages, requests and events. `test/fixtures/reference.json` contains only synthetic results. H-next works without an H checkout.

For a live comparison, run `pnpm test:parity` in H. Then run `H_PARITY_REFERENCE=/absolute/path/to/h.json pnpm test:parity` here. To compare in the opposite direction, use H-next's printed `artifacts/parity/run-*/next.json` path as `H_PARITY_REFERENCE` in H. Inspect mismatches before changing an expectation. The comparison covers shared behavior. Provider codecs, package verification, SillyTavern and Binaurals have additional dedicated tests.
