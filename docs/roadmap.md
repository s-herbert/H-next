# H-next roadmap

**Next in Phase 4C — [hands-on core verification](core-verification.md#remaining-evidence).** The [first desktop UI pass](ui-pass.md#first-native-pass) is ready for a comfort check. Use a temporary conversation first. Live services need separate approval.

[Initial discovery and live work queue](behavioral-discovery.md#working-records) track the Rust conversation engine, offline checks and Windows desktop. [Desktop integration](behavioral-discovery.md#native-evidence--24-december) covers the new persistent profile, local backup and recovery, prompt editor, voice and captions. [Second pass checks](behavioral-discovery.md#second-pass-checks) cover timed delivery, queue and steering, sidequests, prompt revisions and local HTTP and WebSocket requests. [Phase 4C — Core verification](core-verification.md) includes [checks for storage faults, output recovery and plugin lifecycle](behavioral-discovery.md#recovery-and-integration-checks--24-december). The offline suite and 30-minute 4K check pass. [Remaining evidence](core-verification.md#remaining-evidence) includes physical timing, a 4K render delay, live services and hands-on use. H stays under feature freeze.

[Product](product.md) describes the experience and [what to keep from H](product.md#what-to-keep-from-h). [Architecture](architecture.md) owns technical decisions and unresolved design questions. This page owns sequencing, scope and the backlog. It supersedes the execution plans in H's plugin proposals and the Electron handoff. The two repositories build independently. Links into H provide background when the checkouts are siblings.

## Where we are

| Work                    | Evidence and limits                                                                                                                                                                                                                                                 |
| ----------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| H, Phase 0A–0E          | The [reference harness and fixes](../../H/docs/phase0.md) cover persistence, tool argument casing, partial replies, playback settlement and other regressions. Keep H as the behavioral reference.                                                                  |
| H-next, Phases 1–3      | The Electron prototype explored profile isolation, normalized storage, search, JSONL, generation, playback, sidequests and UI. These results are historical.                                                                                                        |
| First Phase 4 milestone | The prototype SDK and Binaurals shipped locally. The recorded verification includes 11 matched scenarios and 38 hidden Electron launches. Those checks covered only the prototype.                                                           |
| Native direction        | The [architecture](architecture.md) replaces the fresh Electron skeleton, React integration, Web Audio plugin API and browser-based shipping plan. Offline Rust evidence is tracked in [discovery](behavioral-discovery.md#native-evidence--23-december). Device measurements remain open.                                                     |

## Execution order

**Phase 4 remains open.** Investigate decisions that shape the foundations first. In an autonomous run, proceed directly from 4A into 4B without waiting for a review. Log unresolved defining choices for the user and defer only the work they block. During 4B, investigate each workflow as it comes up, verify it and [log decisions and blockers](behavioral-discovery.md#during-implementation). In 4C, verify the integrated core against H-next’s requirements. Use H to identify workflows and explain intentional changes.

| Step                                           | Outcome                                                                                                                                                                                                                        | Evidence to move forward                                                                                                                                                                                 |
| ---------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Environment                                    | Run the [Windows native dependency check](../README.md#windows-development) from WSL with the Windows MSVC toolchain.                                                                                                          | Five checks passed on Windows x64 with Rust 1.100.1, including offscreen text on an RTX 4090 via Vulkan. Fixture decoding is covered in 4B. Physical playback remains untested.                                                   |
| 4A · [Behavioral Discovery & Requirements](behavioral-discovery.md) | Trace the H workflows that constrain the Rust foundations. Identify gaps in the existing plans and decisions that need user input.                                                                                             | Prioritized requirements, initial acceptance checks, open decisions and a sequence of independently actionable work.                                                                                     |
| 4B · First native conversation                 | Start with a headless controller and fake output, then an offline Windows conversation with timed captions, mist, seekable local video, a stereo fixture, Stop and a replayable trace.                                                 | Run the [offline scenario](architecture.md#offline-conversation-scenario). Verify speech, cue and effect order through interruption, starvation, seek and restart. No external device or packaged plugin needed. |
| 4B · Core workflows                            | Investigate and build one flow at a time. Cover conversation storage, branches and sidequests, search, interchange, prompts, provider switching, streaming, tools, playback and the desktop. Exercise the prompt editor early. | Repeat the same behavior checks on native builds. Include returning from setup to the conversation, failure recovery, a guided session and real listening checks. Demonstrate a complete conversation with plugins off.          |
| 4B · First native plugin                       | Build Binaurals against the smallest useful native SDK and local installer. Exercise both manual and model-driven actions.                                                                                                     | Install, explicitly enable, retune, stop, reload, disable, recover, uninstall and reinstall. Check stereo output, missing-plugin behavior, retained settings and cleanup.                                |
| 4B · [First desktop UI pass](ui-pass.md) | Keep the live reply visible beside the drawers. Switch models by name, edit prompts in place and reveal the listening queue on demand. | The [offline walkthrough](ui-pass.md#first-native-pass) covers the main interactions. Check comfort in a real session in 4C. |
| 4C · [Real-world core verification](core-verification.md) | With explicit approval for live services, configure a model provider and ElevenLabs, install and enable Binaurals, then have several real conversations. | Check speech, caption timing and actions together on the actual device. Record friction, failures and [remaining evidence](core-verification.md#remaining-evidence). |
| 4C · Fix and retest | Address issues exposed by real use and integrated checks. | Repeat affected conversations, add regression coverage where practical and rerun affected checks. Document unresolved gaps and intentional differences from H. |
| Phase 4 exit                                   | Account for each core area and verify its intended behavior.                                                                                                                                                                    | Resolve blocking gaps. Record remaining exceptions and outstanding device checks. Require evidence of timing in use before closing Phase 4.                                                              |
| After baseline · [Evaluation harness](#model-evaluations-and-turn-flow) | Build the harness and run multi-turn scenarios covering `speak()`, tool sequencing and interruptions. | Use whole-session results to guide turn flow changes before further plugin extraction. |
| 5 · Further extraction                         | Revisit [plugin candidates](#plugin-extraction) after the trials.                                                                                                                                                              | Each new capability has a working consumer, lifecycle tests and relevant H comparisons.                                                                                                                  |
| 6 · Distribution                               | Prepare a clean public build, upgrade path, SDK compatibility and optional distribution channels.                                                                                                                              | Check offline launch, signed helpers, packaging, licenses, updates, uninstall and profile recovery on each supported platform. Review personal assets, defaults, secrets and development fixtures.       |

**Before relying on personal data**, prioritize tested backup and restore (#13). Resolve character/preset data implications before testers accumulate history. The [OpenRouter baseline](behavioral-discovery.md#integrated-checks--24-december) (#19) and core prompt features (#20–21) are new work. Compare their behavior with the product decisions.

### Mobile companion

Mobile is a first-class priority, especially for younger users. Keep the [host and client responsibilities](architecture.md#mobile-companion) in mind during 4B. The Windows desktop comes first. Mobile has no fixed milestone yet.

Once the desktop is ready, try continuing the same conversation from a phone. Start with conversation selection, chat, voice, synchronized captions and essential controls such as Stop and mute. Test interruption and reconnect without repeating a tool action. Expand core feature coverage as practical. Leave detailed setup on the host.

Once Linux is stable, explore running the host locally in a Linux environment on Android. Check CPU compatibility, audio and device access on real hardware. A desktop Linux build alone does not establish [native Android compatibility](https://developer.android.com/ndk/guides/abis). This experiment is independent of the companion client.

### Model evaluations and turn flow

The [first Codex CLI review](behavioral-discovery.md#steering-and-interrupted-history) traces active input, interrupted output and background messages. Test steering during live speech, distinguish intermediate dialogue from asynchronous results and investigate how compaction affects context. For tool failures, the recovery request includes the original ordered calls, arguments and outcomes, including skipped steps. Review how much of that context to retain in later history. Account for both core and plugin tools. Evaluate the behavior in a live conversation before adopting CLI conventions.

Build an offline replayable harness for whole experiences. Design for provider-native `speak({text})` calls as the likely primary reply format during 4B. After the baseline, compare them against ordinary text with deferred effects on inexpensive models before changing defaults. Markers, structured envelopes and extra timing arguments can wait for a specific failure. [Evaluations](evaluations.md) covers the pilot, controls, live opt-in and how to judge results. Capture future comparisons in the [scenario backlog](../evals/scenarios.md).

### Plugin extraction

Binaurals exercises the external SDK. [Media](architecture.md#official-media-plugins) is the first official suite. Verify the local flow with real collections before extending it. Remaining H capabilities include multiple roots, moves and catalog import, folder digests, duration sorting, playlist selection by ID and remote sources. Resolve identity across moves before replaying saved catalog actions.

Tentative next candidates are **Terminal** to test streaming and reconnects, then **Streams** to test generic transport with site-specific resolution. Terminal is user-operated. Character delegation (#15) is separate. Follow with haptics, awareness and its optional classifier, translation and dialogue balloons, FaceFX or screen access as use warrants. Preserve optional library integration and existing catalog IDs where relevant to replay. Record remaining core needs during discovery.

See [feature boundaries](architecture.md#boundaries-by-feature). Local installation precedes remote catalogs. Revisit registry hosting, trusted sources and separation of third-party content after several packages work reliably. Workspace tools remain unassigned.

### Later or conditional

- **Living Space** is an optional, separately developed Unreal plugin. Keep the [bridge and room trial](architecture.md#the-optional-living-space) for later. No Unreal dependencies, dedicated hooks or room prototype in the baseline.
- Start on Windows x64. Cross-platform qualification, hardware texture import and broader distribution trials come later. Revisit GStreamer only if transport complexity warrants it. Investigate performance when a problem appears. Keep synchronization, bounded resource use and interruption correctness in ordinary verification.
- Consider explicit import from H's private database separately from #14. A shared live database or silent profile migration is outside the plan. Optional character themes must leave the app identity independent of the character.

## Feature backlog

Numbers preserve the original discussion order. Core commitments are identified above. Other items are ideas, including some that may disappear. Use them to spot costly assumptions or design a specific experiment. Avoid creating services, schemas or SDK hooks just to reserve space.

**[Living captions](living-captions.md)** is a separate visual study. Explore continuous mist that forms words in time with speech, then experiment with light.

### A. Conversation structure

- **#1 Group conversations.** Preserve [participant identity and arbitrary speaker order](architecture.md#participants-and-provider-roles) in 4B. Later, choose who replies next and test one model playing different characters on successive turns. Keep multi-user networking (#17) separate.
- **#6 [Optional host and rooms](../../H/docs/palace-portals-and-sidequests.md).** A
  user-defined host could chat and lead you to other characters. Keep direct
  entry possible. A room could resume its own history and have sidequests.
  What, if anything, goes back to the host?
- **#7 [Sidequest replay](../../H/docs/todos/sidequest_gaps.md#parked-replay).** Replay a
  meditation from a message or timestamp. Reproduce the timing of speech,
  media, tones and manual adjustments without repeating physical actions.
  [Entry summaries and live history](architecture.md#sidequest-context) belong to the core sidequest workflow in 4B, independently of replay.
- **#22 Replay a spoken passage (idea).** Click a line in a completed reply to hear just that `speak` passage again with its captions. One passage may span several TTS chunks. Keep the reply readable as one message and leave all actions untouched.

### B. Agent execution

- **#2 Turn flow.** Verify [immediate steering](architecture.md#input-during-a-turn) with queued input and
  background results. Later compare an immediate cut with a nearby word or pause
  boundary in a listening trial. Keep action cancellation immediate in both.
- **#10 [Session orchestration](../../H/docs/todos/sidequest_gaps.md#parked-structured-session-progress).**
  Could a smaller model track phases and pacing or guide the speaking
  character through a meditation? Compare with today's single-model approach.
- **#15 External delegation (optional plugin).** A character could ask a
  specialist via an isolated CLI to research something, keep talking and
  receive the answer later through the [background result flow](architecture.md#input-during-a-turn). Explore cancellation and late results with a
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
  The Rust baseline covers synthetic chat JSONL import and export. Prioritize import
  fidelity if real files reveal gaps. Character Card V2 translation is separate, later work.
- **#19 First-class [OpenRouter support](../../H/docs/todos/done/new-llm-providers.md#1-openrouter).**
  4B includes voluntary public model discovery, capabilities, listed rates, exact
  model selection and upstream routing. Verify live routing and reported usage
  under an authorized account before relying on cost estimates (#12) or evaluations.

### F. Shared media

- **#16 [Vision](../../H/docs/todos/vision-support.md#three-independent-timelines) (optional plugin).**
  Watch a video together and let the character comment or respond to questions.
  Coordinate three independent timelines. The player determines which scene
  is on screen, consumed speech samples drive captions, and conversation
  events determine whether a comment still belongs in the exchange.

### G. Optional online features

These are independent stretch goals. Keep the desktop app usable without
an H account or either service.

- **#17 Peer-to-peer (P2P) group conversations.** Extend multi-character conversations (#1)
  so friends can join each other's sessions. Each participant brings their
  own API key (BYOK), keeps it local and pays for their character's turns.
  Keep the relay lightweight and open source, with no central storage.
  Decide what history a joining friend can see and what each participant
  can send to their model provider.
- **#18 Community marketplace.** A separately hosted, optional site with
  its own sign-in for sharing characters, prompt presets, themes, plugins
  and potentially stage effects or shaders. Keep private conversations independent
  of the site. Sharing a preset or theme grants no permission to run code.

### H. Core prompts and presets

- **#20 Prompt and preset versioning.** Share prompts with independently pinned revisions. Offer individual or bulk updates and independent copies. Compare and restore prior revisions. Inspect the original instructions on each swipe after subsequent edits and restart.
- **#21 Model-specific prompt variants.** Select text within a Preset when switching models. Preserve model attribution and branch history across switches. H-next adds automatic prompt selection. See [Presets, Characters and prompt revisions](architecture.md#presets-characters-and-prompt-revisions).

### Research task for #21

- [ ] **Optional background.** Locate the earlier conversation about characters and presets if it resurfaces. Its title and location are unknown. The current review settled the prompt markers and sharing model. Check the older discussion for additional edge cases around swapping Characters without blocking implementation.
