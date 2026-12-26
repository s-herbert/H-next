# First UI pass

Make H-next comfortable enough to start using every day. A good first pass lets someone set up a conversation, spend time in it and make an occasional adjustment without losing their place. Leave pixel matching, exhaustive parity and final visual polish for later.

Start with [Product direction](product.md). Use **H** in the sibling checkout as the design reference. The links below point to its source. The current Rust UI shows what works today. Feel free to change its layout, labels and hierarchy. Keep the native implementation and existing behavior, especially the [timing of speech, captions and actions](product.md#protect-the-flow).

## What to keep and what to rethink

| Preserve and build on | Open to redesign (FPO) |
| --- | --- |
| One message pair in focus | Title screen |
| Expressive WebGL text, captions, transitions and effects, carried into the native renderer | Drawers |
| Glassmorphic chat input and controls | Modals |
| Minimal audio player and playlist | Settings |
| Immersive presentation with controls that recede | Navigation and menus |

Use **conversation** throughout. The feeling of being live comes from timing and attention. Avoid phone controls, call screens and persistent chat feeds. Keep the app’s identity independent of any particular character or setting.

## Start with the resting screen

**When the user sits back, the only UI on the stage should be the current reply or its live captions.** Even the composer and user preview recede. Scroll through pairs and swipe between alternatives. When the captions finish, show the spoken passages together as one readable reply.

Follow H’s [chrome visibility](../../H/src/renderer/src/hooks/useChromeVisibility.ts) and [message window](../../H/src/renderer/src/components/messages/MessageWindow.tsx) for the feel of revealing controls near the edges and letting them hide again. Keep controls available while someone is typing, using the keyboard or dragging a seek bar. Make Pause and Stop easy to reach without opening settings.

| Area | What appears on reveal |
| --- | --- |
| Top | Actions for the displayed assistant reply, including hide, delete, info and speech playback. The [TTS button](../../H/src/renderer/src/components/messages/TopChrome.tsx) expands into playback controls while playing and collapses again on stop or completion. |
| Top edge | A thin TTS progress and seek bar. Keep it visually tied to speech so there’s no confusion with music. |
| Bottom | The [glass composer](../../H/src/renderer/src/components/messages/MessageInput.tsx), Send, Continue and a truncated preview of the user message that prompted the displayed reply. The preview follows the selected pair even when the user is drafting something new. Leave room for tool replay. |
| Above the composer | [Video controls](../../H/src/renderer/src/components/media/VideoControls.tsx) when applicable. Let the row disappear when there’s no video. |
| Lower left and bottom edge | Keep the understated [audio controls](../../H/src/renderer/src/components/media/ListeningAudioControls.tsx) and [playlist](../../H/src/renderer/src/components/media/ListeningPlaylistOverlay.tsx) in the corner, with a tiny [progress and seek bar](../../H/src/renderer/src/components/media/AudioSeekBar.tsx) along the bottom. |
| Upper left | Brief [tool activity notifications](../../H/src/renderer/src/components/ToolActivityOSD.tsx). H’s version is provisional but a useful starting point. Borrow the playlist’s restrained appearance and motion, then let the notice disappear. |

Use this layout for capabilities already available in the native app. Leave absent controls out. Building a media library, new playback capabilities or a plugin framework is outside this pass.

## Keep the current conversation in focus

Think of loading a save in a game. You choose one from a menu, and once it loads, you’re in that experience. The conversation list stays out of sight until you go looking for it.

Give the user one place to reach the app’s menus, view and rename the current conversation, load a previous conversation or start a new one. Leave the layout open. Once the user returns to the conversation, let navigation recede with the rest of the controls.

## Give settings the most design attention

H’s drawers were put together quickly. The broad organization is usable, but the presentation is the weakest part of H. Keep familiar groupings where they help. Give dense editing tasks room, make the current selection and scope clear, and make it easy to return to the exact reply the user was viewing. A frequent in-conversation action should rarely require a trip through settings.

**Variables deserve a separate design pass.** In H, defining a variable and managing its automatic updates could mean working across two different features, Variables and Awareness. Avoid carrying that split into the interface. Aim for one place to find a value, see where it comes from and understand what can update it. Keep the larger [unified variables work](roadmap.md) separate from this pass.

## Leave room for plugin replay

H’s [replay badges](../../H/src/renderer/src/components/atoms/ReplayBadge.tsx) are a reference for deliberate, user-triggered tool replay. Simply revisiting a reply or listening to its speech must never rerun its actions.

Reserve space in the lower controls without baking in a fixed list of tools. Imagine 50+ plugins with several replayable tools each. A small customizable hotbar or a rearrangeable horizontal strip could work. Leave that choice for later. There’s no need to build either now.

## How to judge the pass

Walk through these moments with an isolated synthetic conversation. Record any gaps that need a later hands-on check.

- Start a conversation, rename it and load a previous one. Can you find these actions together and then settle into the selected conversation with the list out of sight?
- Read a reply, then listen with captions. Let the controls recede. Can you follow the words without a panel or toolbar competing for attention?
- Reveal the composer, type a draft and browse older replies. Can you tell which user message prompted each reply and return to your draft?
- Start, pause, resume and stop speech. Can you find the right controls quickly, distinguish speech from media and see the expanded controls disappear when finished?
- Open settings from an older reply, make an adjustment and come back. Are you still looking at the same reply?

Follow the [native verification plan](architecture.md#verification-architecture) for automated checks. In the handoff, distinguish what was exercised from what still needs a person to judge for comfort.
