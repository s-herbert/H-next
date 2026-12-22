# Product direction

**H-next is a presence engine. Think of a FaceTime call with an LLM character.** The character speaks to you where you are, in real time. Live text can carry the whole exchange. Voice, synchronized captions, shared media and tools give the character more ways to be present in your world. A face is optional.

H began as a personal companion app. User-defined prompts and instructions are central. The same WebGL stage and tools can support very different experiences. That flexibility comes from giving the user control over the setup. We don't need to design for every genre.

## The conversation is the call

A meditation with a particular coach is one experience. The character, scenario and tools together shape that call. Starting another conversation with the same character gives it a separate history. Let the user bring something across explicitly. Switching conversations alone tells the character nothing about the other call.

- **Speak directly.** In ordinary conversation, use words someone would actually say. Leave out emotes, stage directions and narration. A guided visualization can be exactly what the listener asked for. Keep this a default the user can change through prompts.
- **Ground the interaction in real life.** A character can have a fantastical origin or lead a fictional excursion within the call. Preserve those possibilities where practical. When there's a real tradeoff, prioritize the quality of the live exchange.
- **Keep context configurable.** Preserve prompt variables, tool results and state reported by individual features. A prompt can include `{{video.status}}` or `{{binaural.status}}`. Users should be able to expose playback, caption visibility and voice mute state through their prompts. Broader window and app awareness remains open.
- **Respect uncertainty.** Time away establishes elapsed time. The user can tell us what happened. Distinguish a requested action from a confirmed result, and never repeat physical actions just because someone revisits a message.

## Switching models mid-conversation

**Preserve H’s existing behavior.** Switching models or providers during a call is routine. The same character continues on the active branch with its conversation history. Switch from a local model to a hosted one and back, and the local model picks up with the turns exchanged while the hosted model was active.

H-next currently selects the preset and model independently. Planned core features include version history for presets and prompts, plus automatic selection of the instructions configured for each model. Keep local-only prompt blocks on the device even if a preset is missing or the endpoint changes. Separating character identity from the rest of a preset remains an open question.

For any generated reply, including each swipe, the user should be able to see which provider and model answered and inspect the exact preset revision used. Later edits must leave that record intact.

## Protect the flow

**Could someone finish a guided meditation with their eyes closed?** Preserve the tight alignment of voice, captions and actions. If a tone starts early or a pause forces the listener to open a drawer, the interruption matters even when every tool eventually succeeds. Minimize mid-call setup and recovery. Keep stop controls within reach.

Caption timing is a core quality requirement. For synthesized audio, use consumed audio samples as the speech clock, as H does. Verify word alignment and drift over a whole session. Polling an audio element’s `currentTime` is insufficient for the target experience.

Keep the built-in identity independent of any character. The observatory still appears across presets in the current build. Character themes remain an option. Presentation choices must never enable plugins or grant permissions.

This direction evolves through use. The [speech experiment](evaluations.md) is one idea to test. See [engineering decisions](decisions.md) and [plugins](plugins.md) for current behavior.
