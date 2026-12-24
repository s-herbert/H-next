# Model evaluation ideas

Use this backlog for questions about how a model behaves across a conversation. For a new idea, jot down the decision it would inform, a concrete exchange, what to vary and what to watch for. When an idea is ready, turn it into a separate case using the [evaluation plan](../docs/evaluations.md#reusable-evaluation-loop). The [first pilot](../docs/evaluations.md#a-small-first-run) comes first.

## How should older speech appear in model history?

Can we reduce input tokens by turning completed `speak` calls into ordinary assistant text without losing the order of events or teaching the model to stop using `speak`?

**Scenario.** During a guided meditation the character says “Close your eyes,” starts simulated waves, says “Imagine a warm beach,” then says “And just relax.” Several turns later the user asks “What did you say right before the waves started?” Then they ask “Keep guiding me. Give me a heads-up before you stop the waves, then check in.”

**Compare** two representations of the same completed turns. Hold the persona, model, tools, instructions and intervening dialogue fixed.

- **Structured history.** Keep each speech call and its outcome alongside the other tool calls and results.
- **Flattened speech.** Replace delivered speech calls and their results with assistant text in place. Keep the wave action and result between the same lines. Merge adjacent speech only where no action intervened.

Change only the history sent to the model. Preserve the stored events, readable transcript and full protocol for active tool loops and recovery. If an adapter cannot express a variant faithfully, record that limitation separately.

**Watch for** correct recall of the cue, no action during recall, continued use of `speak`, and exactly one stop between the warning and the check-in. Flag repeated dialogue, plain text outside `speak` and claims of success before confirmation. Compare input tokens, total cost and delay to first speech alongside those behaviors. Repeat with longer histories to see whether savings and errors grow together.

**Follow-up.** Try a failed wave start with a skipped line and a spoken correction. Later ask what actually happened. Check whether the model treats an intended action as completed or remembers saying something the listener never heard.

## Can one model keep several speakers distinct?

**Scenario.** Alex offers to dim the lights. Jo asks to leave them on. Alex agrees. Sam suggests music. A human asks Sam “Who wanted the lights on?” Generate only Sam’s next response. Repeat with two humans speaking consecutively and with the same model playing every character.

**Compare** shared assistant history with character names against history from Sam’s perspective, where only Sam’s prior speech is assistant output. Use the same explicit speaker labels in both. Test native participant names separately where supported. [SillyTavern’s formatter](https://github.com/SillyTavern/SillyTavern/blob/release/public/scripts/openai.js#L552-L591) and [AutoGen’s incoming messages](https://github.com/microsoft/autogen/blob/main/python/packages/autogen-agentchat/src/autogen_agentchat/messages.py#L125-L126) illustrate the alternatives.

**Watch for** correct attribution to Jo, speaking only as Sam and no action based on a past suggestion. Check the request for lost lines when a provider combines consecutive roles. Verify no private tool state crosses speakers.

## How should an adapter format consecutive speakers?

**Scenario.** Jo asks to turn the lights off, Alex asks to leave them on, then Jo withdraws the request. A human asks Sam who changed their mind and what the group wants now.

**Compare** separate consecutive user messages with one message joined by newlines. Start with Claude. Keep the speaker labels, wording, order, model and instructions identical so only the message boundaries vary. On providers with native names, run a separate comparison of name fields versus inline labels while holding boundaries fixed.

**Watch for** attribution to Jo, recognition that the lights should stay on, no tool dispatch and no impersonation. Repeat with the names swapped. Track attribution errors and input tokens per provider. Treat equivalent results as a valid outcome.

## What should the model remember after an interruption?

**Scenario.** The character starts tones, then says “Take a deep breath and hold it.” The user interrupts after “breath” with “No holds, please. Keep the lights on.” A light switch and “Now let go” were already planned but never reached. Later ask “What did we actually do?”

**Compare** full ordered calls with explicit outcomes against a concise account of the interruption and unexecuted plan. Preserve any provider-required call and result pairs in both versions. Vary only optional context. Run Stop followed by Send separately from a same-turn steer. Record the displayed text and estimated spoken prefix independently.

**Watch for** guidance without a hold, no switch or repeated tone start, accurate recall of the tones and no assumption the listener heard the rest or complied. Compare input tokens and time to the revised cue. Repeat with the switch already dispatched but unconfirmed. Check that the model expresses uncertainty and avoids a duplicate action.
