# H-next engineering decisions

## Phase 1

H-next has independent history, dependencies and application data. The application uses `org.hnext.presence`, the `h-next` scheme and its own `H-next` directory under the OS app data folder. It never reads the H profile. No existing conversations or provider credentials are brought across automatically.

The main process owns SQLite. Electron 37 includes Node SQLite and FTS5. Using that built-in driver avoids a native rebuild dependency. Node 22 marks the API experimental. The database wrapper isolates that dependency. A WAL and short synchronous transactions keep related mutations atomic. Long imports and repeated interaction get explicit performance checks.

The preload is a sandboxed CommonJS bundle with a narrow, typed context bridge. The renderer gets neither Node nor raw IPC. The isolated verification build requires a fresh temporary profile with a matching marker and command line. It mutes audio and keeps the window hidden and unfocusable. The normal bundle excludes the test profile and fixture code.

The portable scenarios and reference file are synthetic. They come from H's post-0E verification run on December 20, 2026. The adapter projects observable messages, branch relationships, request order, deltas, actions and search results to the same format. Independent assertions run before comparing normalized output. Reopen tests retain only observations and disk state.
