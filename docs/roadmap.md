# H-next roadmap

**22 December 2026 · Next step — plan and set up the macOS Rust environment.** The native direction is settled. Environment setup, the formal parity audit and the Rust implementation are still ahead. Start fresh in Rust. The H-next Electron prototype is retired. H remains usable under its major feature freeze.

[Product](product.md) owns the experience. [Architecture](architecture.md) owns technical decisions and unresolved design questions. This page owns sequencing, scope and the backlog. It supersedes the execution plans in H's plugin proposals and the Electron handoff. The two repositories build independently. Links into H provide background when the checkouts are siblings.

## Where we are

| Work                    | Evidence and limits                                                                                                                                                                                                                                                 |
| ----------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| H, Phase 0A–0E          | The [reference harness and fixes](../../H/docs/phase0.md) cover persistence, tool argument casing, partial replies, playback settlement and other regressions. Keep H as the behavioral reference.                                                                  |
| H-next, Phases 1–3      | The Electron prototype explored profile isolation, normalized storage, search, JSONL, generation, playback, sidequests and UI. These results are historical.                                                                                                        |
| First Phase 4 milestone | The prototype SDK and Binaurals shipped locally. The recorded verification includes 11 matched scenarios and 38 hidden Electron launches. This establishes neither whole-app parity nor native readiness.                                                           |
| Native direction        | The [architecture](architecture.md) replaces the fresh Electron skeleton, React integration, Web Audio plugin API and browser-based shipping plan. Native measurements and implementation evidence are pending.                                                     |

## Execution order

**Phase 4 remains open.** Use 4A to study the original H and 4B to build and verify the Rust app. The following is a proposed working sequence within those goals. Reprioritize the native work from the audit.

| Step                                           | Outcome                                                                                                                                                                                                                        | Evidence to move forward                                                                                                                                                                                 |
| ---------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Environment                                    | Document the macOS Rust toolchain and confirm dependency compatibility with an isolated smoke check. Leave application code for 4B.                                                                                            | A fresh checkout can run the check without personal data or the Electron prototype.                                                                                                                      |
| 4A · [Core parity audit](core-parity-audit.md) | Study H's workflows, implementation and tests. Identify behavior to preserve, bugs to correct and decisions still needed for Rust.                                                                                             | Prioritized, reproducible behaviors with proposed native outcomes, tradeoffs, unresolved decisions and missing evidence.                                                                                 |
| 4B · First native call                         | Start with a headless controller and fake output, then an offline macOS call with timed captions, mist, seekable local video, a stereo fixture, Stop and a replayable trace.                                                   | Run the [offline scenario](architecture.md#offline-call-scenario). Verify speech, cue and effect order through interruption, starvation, seek and restart. No external device or packaged plugin needed. |
| 4B · Core workflows                            | Bring across audited flows one at a time. Cover conversation storage, branches and sidequests, search, interchange, prompts, provider switching, streaming, tools, playback and the desktop. Exercise the prompt editor early. | Repeat the same behavior checks on native builds. Include setup-to-call continuity, failure recovery, a guided session and real listening checks. Demonstrate a complete call with plugins off.          |
| 4B · First native plugin                       | Build Binaurals against the smallest useful native SDK and local installer. Exercise both manual and model-driven actions.                                                                                                     | Install, explicitly enable, retune, stop, reload, disable, recover, uninstall and reinstall. Check stereo output, missing-plugin behavior, retained settings and cleanup.                                |
| Phase 4 exit                                   | Account for each core area and verify accepted differences.                                                                                                                                                                    | Resolve blocking gaps. Record remaining exceptions and outstanding device checks. Require evidence of timing in use before claiming parity.                                                              |
| After baseline                                 | Study turn flow and run the [first evaluations](#model-evaluations-and-turn-flow).                                                                                                                                             | Decide changes using evidence from whole sessions.                                                                                                                                                       |
| 5 · Further extraction                         | Revisit [plugin candidates](#plugin-extraction) after the trials.                                                                                                                                                              | Each new capability has a working consumer, lifecycle tests and relevant H comparisons.                                                                                                                  |
| 6 · Distribution                               | Prepare a clean public build, upgrade path, SDK compatibility and optional distribution channels.                                                                                                                              | Check offline launch, signed helpers, packaging, licenses, updates, uninstall and profile recovery on each supported platform. Review personal assets, defaults, secrets and development fixtures.       |

**Before relying on personal data**, prioritize tested backup and restore (#13). Resolve character/preset data implications before testers accumulate history. First-class OpenRouter (#19) and core prompt features (#20–21) are priorities with no fixed milestone yet. Separate their new behavior from the existing H behaviors in 4A.

### Model evaluations and turn flow

Study Codex CLI's approach to tool loops, interruption, steering, queuing and compaction. Build an offline replayable harness for whole experiences. Try provider-native `speak({text})` calls in earnest against deferred effects on inexpensive models. Leave production behavior unchanged during the experiment. Markers, structured envelopes and extra timing arguments can wait for a specific failure. [Evaluations](evaluations.md) owns scenarios, controls, live opt-in and how to judge results.

### Plugin extraction

Binaurals stays first. Tentative next candidates are **Terminal** to test streaming and reconnects, then **Streams** to test generic transport with site-specific resolution. Terminal is user-operated. Character delegation (#15) is separate. Follow with haptics, awareness and its optional classifier, media library, translation and dialogue balloons, FaceFX or screen access as use warrants. Preserve optional library integration and existing catalog IDs where relevant to replay. Identify remaining core needs in each audit record.

See [feature boundaries](architecture.md#boundaries-by-feature). Local installation precedes remote catalogs. Revisit registry hosting, trusted sources and separation of third-party content after several packages work reliably. Workspace tools remain unassigned.

### Later or conditional

- **Living Space** is an optional, separately developed Unreal plugin. Keep the [bridge and room trial](architecture.md#the-optional-living-space) for later. No Unreal dependencies, dedicated hooks or room prototype in the first call.
- Start on macOS. Windows and Linux qualification, hardware texture import and broader distribution trials come later. Revisit GStreamer only if transport complexity warrants it. Investigate performance when a problem appears. Keep synchronization, bounded resource use and interruption correctness in ordinary verification.
- Consider explicit import from H's private database separately from #14. A shared live database or silent profile migration is outside the plan. Optional character themes must leave the app identity independent of the character.

## Feature backlog

Numbers preserve the original discussion order. Core commitments are identified above. Other items are ideas, including some that may disappear. Use them to spot costly assumptions or design a specific experiment. Avoid creating services, schemas or SDK hooks just to reserve space.

### A. Conversation structure

- **#1 Group calls.** Several characters could participate in one live
  conversation. Can we tell who spoke independently of the active preset?
- **#6 [Optional host and rooms](../../H/docs/palace-portals-and-sidequests.md).** A
  user-defined host could chat and lead you to other characters. Keep direct
  entry possible. A room could resume its own history and have sidequests.
  What, if anything, goes back to the host?
- **#7 [Sidequest replay](../../H/docs/todos/sidequest_gaps.md#parked-replay).** Replay a
  meditation from a message or timestamp. Reproduce the timing of speech,
  media, tones and manual adjustments without repeating physical actions.
  Separately, try a short [entry briefing](../../H/docs/todos/sidequest_gaps.md#parked-briefing-instead-of-inherited-history)
  in place of the full parent history.

### B. Agent execution

- **#2 Turn flow.** Study Codex CLI's tool loops, interruptions, steering and
  queued input. What happens if the user changes course between two
  [spoken lines](#model-evaluations-and-turn-flow)?
- **#10 [Session orchestration](../../H/docs/todos/sidequest_gaps.md#parked-structured-session-progress).**
  Could a smaller model track phases and pacing or guide the speaking
  character through a meditation? Compare with today's single-model approach.
- **#15 External delegation (optional plugin).** A character could ask a
  specialist via an isolated CLI to research something, keep talking and
  receive the answer later. Explore cancellation and late results with a
  simulated agent first. Access and subscriptions depend on the service.

### C. Context and memory

- **#3 Automatic compaction.** Condense older turns as context fills. Check
  what the current exchange still needs, including unfinished actions.
- **#4 Character notes and prompt layers.** The [older proposal](../../H/docs/internal-prompt-system.md)
  lets a character activate user-written prompts. A separate idea is letting
  the character write its own notes. Visibility and lifetime are open.
- **#5 Long-term memory.** What should a character remember, and across which
  conversations? Consider simple Markdown notes and optional vector search.
  Keep sharing across conversations explicit.
- **#8 [Tool inventory](../../H/docs/todos/tool-inventory-system.md).** Keep frequent tools
  available and discover others on demand. Weigh saved context against delays.
- **#9 [Unified variables](../../H/docs/todos/unified-variables.md).** Bring app, tool and
  user-defined values into one interface. Keep automatic updates optional
  and distinguish observations from guesses about the user.
- **#11 [Temporal awareness](../../H/docs/todos/temporal-awareness.md).** After a gap, use
  elapsed time and the user's return cue to pick up naturally. Leave unseen
  events open.

### D. Infrastructure

- **#12 [Token and cost estimates](../../H/docs/todos/token-estimation-system.md).** Estimate
  cost before sending and compare with actual provider usage.
- **#13 Automatic backups and recovery.** Test restoring conversations and
  presets after losing the SQLite database. The existing [snapshot proposal](../../H/docs/todos/backup-service.md)
  covers recovery from accidental edits.

### E. Interoperability

- **#14 [SillyTavern interchange](architecture.md#sillytavern-interchange).**
  The Electron prototype supports chat JSONL import and export. Carry both into Rust. Prioritize import
  fidelity if real files reveal gaps. Further mappings can wait.
- **#19 First-class [OpenRouter support](../../H/docs/todos/done/new-llm-providers.md#1-openrouter).**
  Make it easy to find and use models across providers. Review how model
  discovery, tool and vision support, routing and fallbacks affect privacy,
  cost estimates (#12) and repeatable evaluations. The approach is open.

### F. Shared media

- **#16 [Vision](../../H/docs/todos/vision-support.md#three-independent-timelines) (optional plugin).**
  Watch a video together and let the character comment or respond to questions.
  Coordinate three independent timelines. The player determines which scene
  is on screen, consumed speech samples drive captions, and conversation
  events determine whether a comment still belongs in the exchange.

### G. Optional online features

These are independent stretch goals. Keep the desktop app usable without
an H account or either service.

- **#17 Peer-to-peer (P2P) group calls.** Extend multi-character calls (#1)
  so friends can join each other's sessions. Each participant brings their
  own API key (BYOK), keeps it local and pays for their character's turns.
  Keep the relay lightweight and open source, with no central storage.
  Decide what history a joining friend can see and what each participant
  can send to their model provider.
- **#18 Community marketplace.** A separately hosted, optional site with
  its own sign-in for sharing characters, prompt presets, themes, plugins
  and potentially stage effects or shaders. Keep private calls independent
  of the site. Sharing a preset or theme grants no permission to run code.

### H. Core prompts and presets

- **#20 Prompt and preset versioning.** Compare and restore prior revisions. Inspect the original instructions on each swipe after subsequent edits and restart.
- **#21 Model-specific presets.** Select the appropriate instructions when switching models during the same call. Recovering model attribution and preserving branch history are parity work. Automatic matching is new. See [the technical contract](architecture.md#prompts-and-context).

### Research task for #21

- [ ] **Locate the earlier conversation about characters and presets.** Its title and location are unknown. When revisiting character identity, look for that discussion and summarize any useful tradeoffs in [architecture](architecture.md#prompts-and-context). The open question is whether to mark certain prompt blocks as character prompts or give characters their own records and editors.
