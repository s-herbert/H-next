# Living captions

**Future visual study, separate from the general UI pass.** Start with living mist. Try light as a second medium. Both should work with the existing [speech timing](architecture.md#from-a-word-to-a-displayed-frame) and [wgpu stage](architecture.md#the-wgpu-stage). This brief leaves the rendering technique and eventual default open.

## What it should feel like

Leave the conversation open for a minute. Something is there even in silence. When the character speaks, the same material you've been watching gathers into readable words. You can follow a current through the end of one word and into the next. After the last syllable, it gradually settles back into the room.

The hardest shot is a quick succession of short words. In H you can sometimes pick out a separate cloud forming and bursting around each word. At speed the clouds pile up. Aim for one continuous movement through the entire phrase. Audio amplitude alone can't tell us where the next word will appear or when it should resolve.

## First study — living mist

| Moment | Motion to try |
| --- | --- |
| Idle | A few slow, uneven currents circulate across the stage. Leave space around the settled reply. |
| Generating | Existing currents tighten into subtle swirls. Try a long wait and check that the movement stays calm. |
| Speech approaching | Draw mist from all sides toward the caption area, centered on the user's chosen position. Let the movement begin before the letters are legible. |
| Speaking | Wisps condense into crisp strokes. Keep the reading surface steady while material moves around its edges. Let some outgoing strands feed the next shape and others drift past it. |
| Between words and phrases | Let rapid words borrow the same moving mass. Give a deliberate pause room to breathe. Avoid returning to idle at each TTS chunk or sentence boundary. |
| Finished | Let the last strokes loosen and drift outward. Keep the full reply readable as the currents settle. |

**Pointer interaction.** Imagine a gentle gust trailing the cursor by a fraction of a second. A small movement nudges nearby wisps. A broad sweep carries a little more air, then the wake curls and decays after the pointer stops. Cap the force. Keep formed letters anchored even during a fast sweep. Try the same shot with no pointer input.

The user's recording of Claude's snowfall is a reference for inertia and restraint. Ask for the clip if needed. The user also identified a local `min.js` in the repo root for possible later study. Neither is a runtime dependency.

### Where to start

Compare H's [radial gather](../../H/src/renderer/src/captions/centeredMist.ts), [shared surface](../../H/src/renderer/src/captions/livingMist.ts) and [flow between words](../../H/src/renderer/src/captions/flowingMist.ts) with the native [caption masks](../crates/stage/src/screen.rs) and [shader](../crates/stage/src/screen.wgsl). H already redirects some outgoing wisps. Look closely at where continuity breaks when several cues overlap.

One experiment is to keep a population of particles alive on the GPU across the entire conversation. Carry velocity through each transition. Use the distance to the shaped glyph outlines to pull nearby particles into strokes, then gently release them. Compare this with moving a continuous density field. In either case, keep a reliable glyph mask for legibility. Judge the result at normal playback speed before investing in simulation detail.

## Second study — light

For a character made of light, imagine broad, soft rays passing through the space at slightly different angles. As they bend toward each other, the brightest overlaps trace the strokes of a word. The rays keep moving slowly through the held letters. As the focus shifts, the old strokes soften and the same light resolves elsewhere. Avoid hard laser lines, flashes and bloom that fills the gaps inside letters.

Try a second take where the rays graze an invisible surface and reveal letters only at a shallow angle. Compare both against bright video as well as darkness. The user's mental picture is still taking shape.

Share the shaped text, placement, cue timing and playback controls across studies. Let each medium solve motion and formation differently. Wait for a second working study before deciding what deserves a common interface or how users might associate a look with a character.

## Timing comes first

- Use reliable upcoming cues within the active speech step to prepare motion. Keep future dialogue unreadable until its cue. With little warning, shorten the gather and prioritize legibility. Never delay audio, captions or actions for a transition.
- Follow presented speech or synthetic timing. Mute keeps the same motion. Stop TTS continues on synthetic timing. Freeze on global Pause and hold the current cue during starvation. Distinguish a real silence from a missing audio buffer.
- Discard stale targets on steer, seek or conversation change. Respect the distinct [Stop behaviors](architecture.md#stop-tts-and-stop-turn). An outgoing effect must never reveal withheld text.
- Keep reduced motion and static text usable. Continuous idle animation would change the stage's current settle-to-still policy. Measure idle power and frame time before adopting it. Compare a low-rate drift with settling to stillness, and suspend unnecessary work when hidden.

## How to evaluate it

Start with one repeatable offline shot. Use a fixed seed, a scripted cursor sweep, a long generation wait and the line “Wait … no, no, no, right there.” Follow the same wisp through the fast words, then watch the return to idle. Compare with today's renderer using identical cue times.

Build a small study viewer around the real stage if useful. Replay, scrub from a known state, tune parameters live and capture side-by-side clips. Include a timing overlay that can be turned off for judging the motion. Review clips at full speed with sound, then frame by frame around handoffs. Save the settings with each promising take so another agent can reproduce it.

Then try slow guided speech, missing lookahead, a mid-phrase pause, an interrupted reply, synthetic captions, a dragged caption plane and bright moving video. Check for early words, visible resets, accumulating haze and missed frames. Finish with a long quiet interval. Would you leave it running while reading?
