# Phase 4A — Core parity audit

**Planned.** H is the mature reference. H-next is the candidate replacement. The [first Phase 4 build](handoff.md) matched H in 11 shared scenarios. That establishes parity for those scenarios alone.

The goal is to preserve or improve the experience of a live call. For every meaningful difference, explain what H does, why H-next differs, what we gain or lose and how we know. Reuse a mature subsystem intact when adapting its boundaries gives the best result.

## How to run the audit

1. Record both revisions and any relevant working tree changes. Read the implementations, regression tests and comments in both repositories. Look for edge cases that explain why H evolved the way it did.
2. Trace the same user action through both apps. Use synthetic data, controlled timing and [hidden verification](verification.md). Compare the outgoing request, visible and audible behavior, actual effects and state after restart where relevant.
3. Record each difference using the format below. Flag unknowns. Finish the comparison before choosing what to port, rewrite or keep.

| Area                      | What to compare                                                                                                                                                                                                                     |
| ------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Conversations and storage | Send, retry, edit, swipe, hide, reopen, search and interchange. Check branch isolation and sidequest inheritance, return and checkpoints.                                                                                           |
| Prompts and identity      | Trace speaker, preset, variables, triggers, tool overrides and preview for the same branch. Check what happens after a shared preset is deleted.                                                                                    |
| Models and generation     | Switch A → B → A across a retry and restart. Inspect history, model attribution per swipe, tool results, partial streams and provider-specific state.                                                                               |
| Tools and interruptions   | Compare completion, truncation, cancellation, delayed results and failure halfway through a batch. Check which actions actually ran and when their results became durable.                                                          |
| Speech and captions       | Compare H’s audio worklet and sample counter with H-next’s narrator. Check alignment data separately from playback position. Test system speech separately where sample counts are unavailable.                                     |
| Playback, media and WebGL | Follow a guided session through queued speech, Binaurals, a user interruption, video pause or seek and resumed playback. Check live text, transitions, caption highlighting and player controls. Count forced manual interventions. |

## Starting points to reproduce

These earlier observations guide the audit. Verify each against both implementations before classifying it.

- Retry with `{{lastMessage}}` enabled. Check whether the discarded reply or a hidden message reaches the next prompt.
- Delete a shared preset used by another conversation. Reopen that conversation and inspect the next speaker and instructions.
- Supply a valid tool call in a response that hits the output limit. Compare streaming and complete responses across adapters. Check partial text and whether an action fires.
- Send “Okay” while the first sentence is playing and “I will add the tones” is queued. Have the next turn request tones. Record the actual order of speech, captions and tone onset.
- Use the same speech recording and word timings in both apps. Measure caption offset at the beginning, middle and end, including after stalls. Report timing errors and perceptible drift separately. H-next currently polls audio playback position. The [product target](product.md#protect-the-flow) is sample-based timing.

## Audit record and exit

For each behavior, record both code locations, reproduction steps, observed difference, rationale, gains and losses, evidence and proposed disposition. Classify it as **preserved**, **improved**, **intentionally deferred to a plugin**, **regressed or omitted**, or **needs a decision**. For deferrals, identify the future plugin and any core behavior that still needs to work without it.

Keep new proposals separate. H already records a model label per reply. Recovering that behavior belongs in the audit. Inspecting historical preset revisions is a new core feature.

Phase 4A produces a prioritized gap list. Phase 4B corrects confirmed regressions and adds repeatable checks. Keep Phase 4 open until the core areas are accounted for, material tradeoffs are understood, blocking gaps are resolved and timing has been verified in use. Call out any listening checks still outstanding. Phase 5 is further plugin extraction.
