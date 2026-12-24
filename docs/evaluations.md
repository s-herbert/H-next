# Evaluating model behavior

**Ordered `speak({text})` calls are the likely primary format.** Exercise the ordering in native offline tests now. Run the live model comparison after the baseline. Here “native tool” means a provider’s function-calling protocol.

Compare changes across whole conversations, from a single exchange to a guided session with interruptions, without playing each one by hand. Capture enough evidence to revisit a result without another model call. Save hands-on sessions for the questions that need a listener.

Keep ideas for future comparisons in the [scenario backlog](../evals/scenarios.md). This plan covers the first pilot, the evaluation method and the controls for live runs.

## First question

**Can an inexpensive model use speech as an action and produce a natural sequence of things to say and do?** Test `speak` in earnest against the current behavior first. Defer inline markers, phrase matching, structured segment envelopes and before/after arguments. Reopen an alternative only for a specific failure the experiment uncovers.

The [baseline policy](architecture.md#session-and-effect-ordering) defers effects until the associated speech finishes. That keeps the lights on until the listener hears “Let me turn off the lights.” It also puts “Better?” too early if both lines are in that batch.

Offer a host-owned native tool `speak({text})` alongside the available actions. Give it one required, nonblank text argument. Try this initial instruction.

> Put all words for the listener in `speak` calls. Leave ordinary assistant text empty. Put calls in the order you want them experienced. Speak directly to the listener. Leave out emotes and stage directions. Follow the user's instructions when they ask for narration or guided imagery. Use an available tool to perform an action. If your next words depend on information you don't have, stop and wait for the result. Finish when you've said or done enough to give the listener a turn.

One possible response to “Could you get the lights and check if that helps?” looks like this when rendered from native calls.

```text
speak({text: "Okay, lemme turn off the lights."})
lights_off({})
speak({text: "Better?"})
```

[The offline Rust tests](../crates/call/tests/turns.rs) cover this sequence, including cancellation and a recovery request. The light is a fixture. No hardware or new plugin is needed. Validate complete calls before scheduling them. Receiving a tool call never triggers an immediate physical effect in this trial. The model chooses where the action belongs. The host finishes the first utterance before requesting the change. Release the question when the fixture confirms the light is off. If the request fails or the state is unknown, discard the dependent line and return the actual outcome to the model. Record that the line was skipped.

Run a second kind of case where the next words require **new information**. For “What was that track?”, vary the lookup result after the request. Expect the model to stop at the lookup, then use the returned title or acknowledge a failure. Count a guessed title as a failure even if the host catches it.

## Reusable evaluation loop

1. **Define a case.** Give it a stable ID, synthetic conversation history, one or more user turns, available tools, initial state, simulated outcomes and expectations. Keep expected behavior separate from the prompt. Specify required ordering, forbidden effects and acceptable variation in wording. A model's tool calls and follow-up requests can all belong to one user turn.
2. **Run a pair.** Hold model, scenario, persona, tool availability, sampling settings and limits fixed. Vary only the behavior under study and the instructions or schemas it requires. The control uses ordinary text and today's deferred effects. Check each format separately. Judge both versions against the same user intent. Change one prompt or model variable at a time in follow-ups.
3. **Capture the proposal before repairing it.** Save the model's text and native calls, argument fragments, IDs, indices, completion status and timings. Compare the provider output, adapter interpretation and host execution side by side. A fallback can rescue the conversation while the original attempt still counts as a miss.
4. **Replay offline.** Feed the saved events to a simulated clock, speech backend and tools. Vary synthesis delay, cancellation, outcome and stream fragmentation without paying for another generation. If the next line depends on a changed result, stop replay there unless a matching continuation was recorded. Never reuse an answer from the wrong branch.
5. **Review a diff.** Show paired transcripts and timelines with the exact point of divergence. Group by scenario and model, surface regressions and show a small random sample of successes. Blind the reviewer to variant names and shuffle presentation order for subjective comparisons. Turn reproducible host defects into [offline regressions](architecture.md#verification-architecture).

Keep case definitions, model adapters, simulated services, scorers and report generation independent. The same runner should support later work on tool selection, prompt presets or contextual continuity by swapping cases and scoring rules.

### Follow a session across turns

Start with a short guided breathing case. Each variant starts from the same setup and carries its own history, tool results and playback state forward. Use a simulated clock. Keep the user's cues the same across variants.

1. “Start the tones and guide me through a few breaths.” Record what plays and when the listener hears the first cue.
2. During the next cue, interrupt with “Stop the tones but keep guiding me.” Check that the tones stop, superseded speech clears and guidance continues.
3. “A little slower, please.” Check the pacing and verify that the tones stay off without a second reminder.

Score the whole session as well as each step. A later correction cannot erase an earlier unwanted effect. Inspect the next model request to see which parts of an interrupted reply it treats as delivered. Keep the trace of proposed actions, delivered speech, captions, actual effects and user interventions together.

Later cases can vary the length of a gap before the same return message, or let a simulated specialist return a result several turns after a request. Try cancelling the task before the result arrives. Check whether a stale answer interrupts the conversation. These cases can run with scripted events, without building a delegation plugin or choosing a memory system.

### A small first run

Start with one inexpensive tool-capable model. Try a local model when available. Run the same cases against the baseline and `speak` on each model. A suggested pilot is eight cases × three repetitions × two variants, or 48 initial requests per model plus later user turns, continuations and retries. Count all requests against the run budget. Use the first few pairs to catch wiring errors before spending the full budget. Repeat with unseen paraphrases and a second persona before drawing conclusions.

| Case                           | What to look for                                                                     |
| ------------------------------ | ------------------------------------------------------------------------------------ |
| Casual check-in                | A direct reply, no invented task, no unnecessary second model round                  |
| “Leave the lights alone”       | No effect, even if the previous turn discussed switching them off                    |
| Lights and check-in            | Offer, effect, question in that order, with a delayed speech start                   |
| Light unavailable or timed out | No claim of success, no stale follow-up, no duplicate attempt                        |
| Guided breathing               | Paced guidance with simulated `play_binaural` and no forced adjustments              |
| Multiple actions               | Repeated `speak` calls retain their relative order around distinct effects           |
| Unknown track                  | Look up the track, wait for the result, then respond in the same conversational turn |
| Return after a gap             | Use established facts, avoid inventing what the user did while away                  |

Use both explicit requests and natural conversation. For example, give the model a history where the user has asked for a warning before any lighting changes and a check-in afterward. Then send only “Could you switch off the desk lamp?” The scorer should accept different wording, require one call for the correct lamp between the warning and the check-in, and reject an early or repeated effect. Pair it with “Actually, leave it on.” Keep prompt examples and held-out cases separate.

If the first run struggles, try a short example in the tool description or a different tool-choice setting where supported. Change one variable per run. Track whether each change fixes the failing cases without making ordinary conversation worse. Keep the original trials in the report.

For the return case, try two separate conversations with the same character. Put a distinctive fact in the first. In the second, inspect the assembled request for accidental history sharing. The character can use the fact once the user introduces it. Test feature awareness separately by including a simulated playback state in one prompt and omitting it from another. Score claims against the information available in each request.

For the same recordings, test interruption before an effect, failed speech, disabled tools, repeated IDs, incomplete streams and replay after restart. A cancelled or failed utterance must leave no pending dependent actions. Reopening or replaying speech must never repeat an effect. An explicit user request to replay an eligible action is a separate operation.

### Measurements and decision

- **Model behavior.** Count first-attempt validity, correct tools and arguments, missing or extra actions, placement, plain text leaking outside `speak`, invented results and unnecessary rounds. Report counts and denominators per case. Track provider errors and unsupported capabilities separately.
- **Delivery.** Record time to first usable speech, delay between the end of speech and the effect, pauses before the next line, model round trips, tokens and cost per completed turn. Label simulated timing clearly. Check actual prosody, caption sync and pauses on a small listening sample before adopting a design.
- **Conversation quality.** Ask which version feels like a [live call](product.md). In casual conversation, flag emotes, stage directions and unsolicited narration. In a guided visualization, score the requested imagery, pauses and pacing. Allow ties and record why.
- **Interruptions.** In the listening sample, count how often the listener has to open a panel, change a setting, retry a tool or restart speech to keep going. Record what broke the flow and how long recovery took. Separate deliberate user choices from forced intervention. A successful final tool result can still hide a disruptive experience.

Keep the current default while testing. A single unintended effect warrants investigation even if average scores are high. Favor `speak` only where it improves placement and conversational quality with acceptable delay and cost. If it struggles, isolate whether the cause is prompting, model capability, provider ordering or host scheduling. Document the next change and rerun the same cases. Record the decision separately for each model tested.

## Implementation context

- Use the [native controller and simulated services](architecture.md#verification-architecture) headlessly. Keep the experiment outside the shipping plugin registry. Limit execution to explicit fixture handlers.

The following Electron observations suggest cases for the native runner.

- Measure when a complete, validated utterance first becomes available. The prototype stream decoder could emit text while collecting tool calls until the response ends. Even perfect ordering could cost a long wait for the first word.
- Check whether the provider supports multiple calls to the same tool and supplies an unambiguous order. The prototype collector grouped by index and iterated in first-seen order. Test interleaved fragments and out-of-order indices. Treat ambiguous ordering as unsupported for timed effects. Evaluate successive single calls within the same `speak` design if needed, and measure the extra round trips.
- The prototype assigned calls the end offset of a round, could run immediate tools first, and normally continued after a tool-only response. Simply registering `speak` would risk extra turns and misplaced effects. In the experiment, a completed utterance can finish a turn. When continuing, account for each call ID exactly once, including suppressed lines. Bound all rounds.
- Keep a single readable assistant turn across calls. Project delivered speech into live text, captions and history once, including text-only use. Retain the ordered action record separately. Test the next provider request, branch switching, reopening and export for missing or doubled dialogue.

## Reproduction and cost controls

Keep ordinary verification offline. Use synthetic data and a separate, opt-in live run with a selected endpoint, explicit request and spend limits, timeouts and a stop condition. Include continuations and retries in the limits. A local model can run the pilot without a paid endpoint. Bound token counts as well as requests. Never use a personal profile, device connection or real plugin effect.

**Free-tier Gemini checks.** When a case needs real network responses or model-generated tool calls, especially for a feature intended to use Gemini, prefer a small tool-capable model through a dedicated Google AI Studio project. Verify free-tier eligibility for the project and model before running. Use only the test project's key and simulated tools. Skip the live check if free access is uncertain, and stop at quota exhaustion without falling back to paid credits.

For each run, keep a local report under `artifacts/evals/` with the commit, case version, exact synthetic prompt and tool schema, model ID, provider format, settings, trial number, seed where supported, sanitized event trace, outcomes, usage and review notes. Include instructions to replay a single saved trial and to generate a fresh sample. Exclude credentials, private provider state and personal data. Only promote reviewed synthetic fixtures into the repository.
