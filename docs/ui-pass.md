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

On an empty stage, keep the composer, its model selector and the title menu available. Leave the center free of setup instructions and duplicate actions. Follow [the media player principle](product.md#trust-familiar-controls) throughout. Hovering a familiar control should simply highlight it. Delay the few tooltips that explain unfamiliar icons or consequences.

Follow H’s [chrome visibility](../../H/src/renderer/src/hooks/useChromeVisibility.ts) and [message window](../../H/src/renderer/src/components/messages/MessageWindow.tsx) for the feel of revealing controls near the edges and letting them hide again. Keep controls available while someone is typing, using the keyboard or dragging a seek bar. Make Pause and Stop easy to reach without opening settings.

| Area | What appears on reveal |
| --- | --- |
| Top | Actions for the displayed assistant reply, including hide, delete, info and speech playback. The [TTS button](../../H/src/renderer/src/components/messages/TopChrome.tsx) expands into playback controls while playing and collapses again on stop or completion. |
| Top edge | A thin TTS progress and seek bar. Keep it visually tied to speech so there’s no confusion with music. |
| Bottom | The [glass composer](../../H/src/renderer/src/components/messages/MessageInput.tsx), Send, Continue and a truncated preview of the user message that prompted the displayed reply. The preview follows the selected pair even when the user is drafting something new. Leave room for tool replay. |
| Above the composer | [Video controls](../../H/src/renderer/src/components/media/VideoControls.tsx) when applicable. Let the row disappear when there’s no video. |
| Lower left and bottom edge | Keep the understated [audio controls](../../H/src/renderer/src/components/media/ListeningAudioControls.tsx) and [playlist](../../H/src/renderer/src/components/media/ListeningPlaylistOverlay.tsx) in the corner, with a tiny [progress and seek bar](../../H/src/renderer/src/components/media/AudioSeekBar.tsx) along the bottom. |
| Upper left | Brief [tool activity notifications](../../H/src/renderer/src/components/ToolActivityOSD.tsx). H’s version is provisional but a useful starting point. Borrow the playlist’s restrained appearance and motion, then let the notice disappear. |

H labels its playback buttons on hover. The native player leaves play, pause and seek unobstructed. The [desktop guide](../README.md#windows-desktop) covers extra gestures like holding a seek button to change tracks.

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

## First native pass

**25–26 December 2026 · 4B.** H reference `6a0dc7e`, source and tests only. H-next base `04b4538` plus the UI changes. Start a disposable conversation with `pwsh.exe -NoProfile -File tools/check-native.ps1 -Mode Scratch`. Use the offline scripts and synthetic text. See [desktop controls](../README.md#finding-your-way-around).

To capture synthetic screenshots from the native tests, run `H_NEXT_SAVE_TRACE=1 WSLENV="H_NEXT_SAVE_TRACE:$WSLENV" pwsh.exe -NoProfile -File tools/check-native.ps1` from WSL. Look under `target/ui-*.png`.

| Moment | What the isolated Windows checks cover |
| --- | --- |
| Enter and return | [Native pointer and keyboard walkthroughs](../crates/desktop/src/scratch/tests/ui.rs) start, rename and reopen a conversation from the title menu. They keep the draft and selected pair across changes to Voice, Prompts and Model. The right drawer leaves the live stage in view. Click the stage or × to close it. |
| Sit back and browse | At 820 × 560 and 1280 × 820 the composer, preview, side arrows and top controls recede. The reply stays in place. Scrolling and swiping select different pairs and alternatives. Search and quick controls keep input from changing the branch behind them. |
| Read and listen | [Bundled fonts](../crates/stage/fonts/README.md) follow H’s [Troika replies](../../H/src/renderer/src/webgl/MessageTextLayer.ts) and [caption fonts](../../H/src/renderer/src/webgl/fonts.ts). [Finished replies](../crates/desktop/src/scratch/deck.rs) use DynaPuff Regular, including search hits. [Live captions](../crates/stage/src/fonts.rs) use Game Bubble, then DynaPuff SemiBold for missing graphemes. Other scripts and emoji can use system fonts. The [timing check](../crates/stage/src/screen.rs) follows mixed faces through the same reveal mask. Caption materials and animation remain a separate pass. |
| Reply colors | The [Style drawer](../crates/desktop/src/scratch/style.rs) previews the current reply or a type sample in an empty conversation. H’s radial blend put most of the pink near the top of a long message. The [native blend](../crates/desktop/src/scratch/style/ink.rs) varies across lines and follows a short hue arc through periwinkle. The profile remembers the two reply colors, their balance and a separate background color. The background defaults to black and carries through live captions. Controls drawn directly over light colors adapt for contrast. Video keeps black bars. Caption ink, search highlights and prompts keep their own treatment. |
| Choose a model | The [provider picker](../crates/desktop/src/scratch/connections/view.rs) follows [H’s model drawer](../../H/src/renderer/src/components/drawers/LLMSettingsDrawer.tsx). The first-run walkthrough checks the selector beneath the composer after idle and compares the composer before and during hover. Pick a provider and model by name. Starting with a draft opens the picker on Send. The message waits for another Send after setup. Thinking appears where supported. Networking and manual IDs live in Advanced or Custom provider. [Tests](../crates/desktop/src/scratch/connections/tests.rs) save each built-in choice with disposable credentials, restore per-model settings and check the separate permission to use a hosted model. |
| Change prompts | Open [Prompts](../crates/desktop/src/scratch/prompts/view/stack.rs) directly from the stage. Change a preset, toggle or reorder a row, then edit it in the same drawer. Organize separates move selection from turning prompts on and off. A draft survives switching drawers and returning to the stage. |
| Listen and act | [Loopback ElevenLabs tests](../crates/desktop/src/scratch/tests/speech.rs) distinguish Stop voice and Stop turn on stage and in Prompts, keep pending actions behind speech and check that cached replay cannot repeat an action or its notice. [Player tests](../crates/desktop/src/scratch/media/tests.rs) exercise hover, scrolling, pinning, drag and drop, volume and independent seeking with silent fixtures. [Gesture tests](../crates/desktop/src/scratch/media/listening/tests.rs) cover taps, holds, confirmation and a change of song mid-gesture. |
| Adjust and resume | [Window tests](../crates/desktop/src/window.rs) cover input with combined monitor scaling and zoom, prompt selection, an injected paste, IME composition, Ctrl+K jumps and restoring the Voice scroll position. [Variables](../crates/desktop/src/scratch/prompts/view/variables.rs) puts source, current value and editable scope together. The broader variable system remains separate. |

The [stage layout](../crates/desktop/src/scratch/stage/layout.rs) places groups independently of the caption scene. Placement is automatic for now. Repositioning controls and a customizable replay strip can come later. Explicit tool replay stays in Plugins.

**Player.** The [listening controls](../crates/desktop/src/scratch/media/listening.rs) follow H’s [playlist](../../H/src/renderer/src/components/media/ListeningPlaylistOverlay.tsx) and [seek bar](../../H/src/renderer/src/components/media/AudioSeekBar.tsx). Hover reveals the next songs above the current title. Clicking the title pins the queue. Drag to reorder or remove a song. The Player drawer offers arrows as well. The clock covers the current song only, avoiding a background scan of every queued file. The speech line at the top is read-only because native speech has no seek command.

**Caption reference.** H’s [live caption layer](../../H/src/renderer/src/hooks/useCaptionLayer.ts) selects `candy`. For the dedicated caption pass, match the [rounded, beveled letters](../../H/src/renderer/src/webgl/atlas.ts) and [translucent material](../../H/src/renderer/src/webgl/materials.ts), including how the letters refract moving video. `hybrid` is the older matcap option. The [native shader](../crates/stage/src/screen.wgsl) currently shades a flat glyph mask.

**For hands-on review in 4C**, try the [five moments above](#how-to-judge-the-pass) on a real display. Judge whether controls reveal promptly and get out of the way, whether the two stop controls are unmistakable and whether a long guided session needs a settings detour. Check legibility on bright moving video, real trackpad behavior, keyboard composition and assistive technology. Physical sync, live services and the separate caption animation pass remain open.
