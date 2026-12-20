# H-next engineering decisions

## Phase 1

H-next has independent history, dependencies and application data. The application uses `org.hnext.presence`, the `h-next` scheme and its own `H-next` directory under the OS app data folder. It never reads the H profile. No existing conversations or provider credentials are brought across automatically.

The main process owns SQLite. Electron 37 includes Node SQLite and FTS5. Using that built-in driver avoids a native rebuild dependency. Node 22 marks the API experimental. The database wrapper isolates that dependency. A WAL and short synchronous transactions keep related mutations atomic. Long imports and repeated interaction get explicit performance checks.

The preload is a sandboxed CommonJS bundle with a narrow, typed context bridge. The renderer gets neither Node nor raw IPC. The isolated verification build requires a fresh temporary profile with a matching marker and command line. It mutes audio and keeps the window hidden and unfocusable. The normal bundle excludes the test profile and fixture code.

The portable scenarios and reference file are synthetic. They come from H's post-0E verification run on December 20, 2026. The adapter projects observable messages, branch relationships, request order, deltas, actions and search results to the same format. Independent assertions run before comparing normalized output. Reopen tests retain only observations and disk state.

## Phase 2

Conversations own a selected message ID. Each message stores its parent, speaker, raw body and status. A same-conversation foreign key prevents cross-chat pointers. Per-message tool requests, tool results, sidequest links and namespaced plugin documents are separate rows. User/tool keys inside JSON stay literal. A single loaded conversation has two indexes in memory for iterative path and sibling lookup. Editing a user message as a new turn retains the old branch. Deleting the sole assistant response also deletes its paired question and reparents subsequent turns, as in H.

FTS5 trigram search includes inactive alternatives and excludes hidden and tool-result rows. Small fragments below three characters use a bounded result scan. SQLite triggers update text in the same transaction as each changed row. A pointer change and a plugin write each caused one SQLite change on the 12,000-message fixture. A body edit caused 12 including internal FTS updates. Timings in artifacts/perf/last.json are local observations. The assertions target work performed, avoiding fragile timing limits.

SillyTavern JSONL is a file boundary. Each selected message maps to a line in order. The translator preserves names, roles, raw strings, selected swipe, compatible alternatives and timestamps. A visible edited message wins over a stale selected swipe. Per-swipe metadata, trigger history, voice files, tools, images and plugin data have no portable equivalent here. A checkpoint becomes a system line. Export counts hidden content and entries lost to branches, including descendants of inactive alternatives. Import validates all rows before committing one new chat. The original file is never modified.

## Phase 3 services

One turn captures the selected branch and prompt settings once. Providers stream text and tool data to a common interface. A streamed reply checkpoints accepted text approximately every 700 ms and flushes on terminal outcomes. Crash recovery marks unfinished rows interrupted. Each tool request has an owner, a text offset and a round. Results are persisted alongside the response so a provider can reconstruct call order. A batch uses the handler objects present when the model was asked. If a plugin is gone or replaced before playback ends, its scheduled call is skipped. Replays use the currently registered owner and require a replayable tool.

A prompt preset contains identity, scene, variables, and ordered blocks. Keyword triggers inspect ten recent visible messages. Each preset has one history block. Unresolved variables stay literal so missing extensions are visible. The optional opening filter holds only the undecided prefix. Provider history includes completed tool pairs and branch-local sidequest checkpoints. The history window is measured in messages. Providers determine actual token usage.

Network profiles use configurable API bases and model IDs. OpenAI-compatible hosts share an adapter. Claude and Gemini use native wire formats. HTTP is limited to loopback. Provider keys are encrypted by Electron safeStorage, scoped to their profile, protocol and endpoint, and removed when an endpoint changes. The renderer receives only the configured key names. Voice services have dedicated key slots. The offline preview cycles through authored example lines. It makes no inference or network requests.

Speech uses one queue. Each batch settles even if the renderer disappears or never acknowledges. A deferred action follows the batch. Preparing one successor bounds the audio buffers held by the main process. A separate SQLite cache retains recent cloud audio up to 96 MiB or 400 clips. Voice replacements and transcription hints begin empty. Caching stores audio locally. Conversation content and cache data are local SQLite files without application-level encryption.

## Phase 3 desktop

The composition keeps a single stage behind the conversation, cover, captions and navigation. The GL renderer uses a procedural night scene, glyph atlases and transition effects. Four packaged font families keep an offline launch reproducible. Separate audio and video decks support local playlists. A randomly named media URL authorizes range reads of each imported path. Removing a track revokes the mapping. Frame sharing, voice input, speech and network inference require explicit choices.

The renderer receives snapshots and scoped events. The main process validates actions and the requesting frame. A request ID correlates a turn with its final refresh, preventing a late completion event from clearing a subsequent stream. Verification runs the real isolated app with synthetic providers and media. The six initial desktop workflows cover startup and persistence, branching, story editing, interchange, timed speech, and five video play/close cycles with source and playback inspection.

## Phase 4

With one enabled backend, a dedicated utility process costs the same process count as the proposed shared process. This design gives each reload a clean Node module graph and contains backend crashes. It scales process memory with enabled plugins. Measure that tradeoff with several real plugins before revisiting it. Inactive plugins have no running code. The first SDK uses host-rendered settings and controls, so no shared React runtime is required.

The backend imports the reviewed bytes in memory. Renderer modules are served only for active packages through a content-addressed scheme. A per-activation token scopes effects, subscriptions and audio. The message bridge handles deadlines and cancellation in both directions. Recovery releases the old registrations and attempts one restart, with no automatic replay. Normal shutdown waits for bounded cleanup. See [Plugins](plugins.md) for the SDK, full trust model and data retention.

The package test creates a separate hidden application under artifacts with the same ASAR layout and extra resources. Its fixtures, offline model and diagnostics are compiled out of the production target. The production target remains unsigned until a distribution identity is configured.
