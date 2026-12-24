# Product direction

**H-next is a presence engine. Think of a FaceTime call with an LLM character.** The character speaks to you where you are, in real time. Live text can carry the whole exchange. Voice, synchronized captions, shared media and tools give the character more ways to be present in your world. A face is optional.

H began as a personal companion app. User-defined prompts and instructions are central. The same stage and tools can support very different experiences. That flexibility comes from giving the user control over the setup. We don't need to design for every genre.

## The conversation is the call

Show **one pair at a time** on the stage. The assistant reply takes the space, with a truncated preview of the user message it answers. Scroll through pairs. Swipe between alternatives at the same depth. A jump to a historical message keeps later pairs available for scrolling.

A meditation with a particular coach is one experience. The character, scenario and tools together shape that call. Starting another conversation with the same character gives it a separate history. Let the user bring something across explicitly. Switching conversations alone tells the character nothing about the other call.

- **Speak directly.** In ordinary conversation, use words someone would actually say. Leave out emotes, stage directions and narration. A guided visualization can be exactly what the listener asked for. Keep this a default the user can change through prompts.
- **Ground the interaction in real life.** A character can have a fantastical origin or lead a fictional excursion within the call. Preserve those possibilities where practical. When there's a real tradeoff, prioritize the quality of the live exchange.
- **Keep context configurable.** Preserve prompt variables, tool results and state reported by individual features. A prompt can include `{{video.status}}` or `{{binaural.status}}`. Users should be able to expose playback, caption visibility and voice mute state through their prompts. Broader window and app awareness remains open.
- **Respect uncertainty.** Time away establishes elapsed time. The user can tell us what happened. Distinguish a requested action from a confirmed result, and never repeat physical actions just because someone revisits a message.

## Switching models mid-conversation

**Preserve H’s existing behavior.** Switching models or providers during a call is routine. The same character continues on the active branch with its conversation history. Switch from a local model to a hosted one and back, and the local model picks up with the turns exchanged while the hosted model was active.

Switching models should feel like continuing the same exchange. Once the user configures instructions for a particular model, they should be able to switch in one step without risking sending local-only instructions to a hosted service.

For any generated reply, including each swipe, the user should be able to see which provider and model answered and inspect the exact preset revision used. Later edits must leave that record intact.

## Protect the flow

**Could someone finish a guided meditation with their eyes closed?** Preserve the tight alignment of voice, captions and actions. If a tone starts early or a pause forces the listener to open a drawer, the interruption matters even when every tool eventually succeeds. Minimize mid-call setup and recovery. Keep stop controls within reach.

The character speaks at a natural pace even with voice playback off. Captions carry the timing, and actions wait for the words that introduce them. Pause freezes the whole experience mid-sentence, including media, tones and pending actions. Resume picks up where you left off. Pausing a single source, such as the video, leaves the rest of the call running.

Caption timing is a core quality requirement. Keep the highlighted words aligned with the voice over a whole session, even after pauses or changes in speed. Preserve the expressive typography, transitions and effects of H's WebGL stage, glass controls and chat input, and the audio player and playlist experience. Give setup and editing room when needed, then let the call fill the screen.

Keep the built-in identity independent of any character. The Electron prototype carries the observatory across presets. Treat its artwork, palette and branding as demo-specific. Character themes remain an option. Presentation choices must never enable plugins or grant permissions.

This direction evolves through use. See [architecture](architecture.md) for the technical contracts and [roadmap](roadmap.md) for planned work and experiments.
