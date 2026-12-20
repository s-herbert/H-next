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
