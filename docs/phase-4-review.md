# Phase 4 code review

Findings from reviewing the Rust code at `3a6af9f` on 2026-12-24, checked against the [architecture](architecture.md), [roadmap](roadmap.md), [discovery](behavioral-discovery.md) and [Core verification](core-verification.md). Work those documents already track is left out, including hardware and live-service checks, UI waits on the call owner, and plugin work planned for Phase 5.

**Summary:** no architectural problems found. Two failure-handling gaps and missing audio fades are worth fixing before Phase 4 closes. The rest is small.

## Fix before closing Phase 4

### 1. Any engine error ends the live turn

When `engine.tick()` returns an error, the host calls `leave()` ([host.rs:1736](../crates/desktop/src/host.rs)). That stops the reply, silences the plugin signal and resets playback, whatever the error was. The progress checkpoint, which can run every 500 ms during a reply, passes its database errors up this way. One failed SQLite write can therefore end an otherwise healthy call.

The cleanup can also stop partway. `interrupt()` makes two database writes that can fail before it clears the live turn. The fault that triggered the cleanup may then interrupt it.

**Suggested change**

- Let a failed checkpoint warn and retry.
- On Stop or teardown, silence output and clear the live turn first, then save.
- Separate recoverable errors from fatal ones. Today `Error::Invalid(&'static str)` covers user mistakes, stale state and broken invariants alike, so the host cannot tell them apart.

**Check:** inject a database failure at each write during a live reply. Checkpoint failures should not end the call, and Stop should always work.

### 2. Losing the audio device drops the rest of the reply

The [architecture](architecture.md#from-a-word-to-a-displayed-frame) says to freeze on route loss, reopen, resume from a safe position and report the gap. The code marks the current line as failed ([host.rs:1565](../crates/desktop/src/host.rs)), which skips the later lines and actions that depend on it. Skipping uncertain actions is correct. Resuming the speech is what's missing.

The trigger is broad. Any output stream error except `RealtimeDenied`, or a single implausible clock reading, retires the device ([output.rs](../crates/desktop/src/output.rs), `Calibration::predict` and the stream error handler). Unplugging headphones mid-sentence is a likely real case.

The audit lists device recovery as unverified. The resume step isn't implemented, so a hardware check would find it missing. How route loss should affect timing is still an [open decision](architecture.md#open-decisions).

**Decision needed:** after reopening, resume from the last word heard or repeat the sentence?

**Check:** the simulated disconnect test currently expects the skip. Change it to expect recovery, and keep the skip for when reopening fails.

### 3. Pausing cuts the audio instead of fading it

The owner heard this in H, most noticeably with binaurals, and preferred it after H switched to ramps. H fades tones over 0.4 seconds on pause, resume and stop ([BinauralBeatsPlayer.ts](../../H/src/renderer/src/audio/BinauralBeatsPlayer.ts)) and uses a short declick ramp for speech ([audioTransitions.ts](../../H/src/renderer/src/audio/audioTransitions.ts)).

H-next keeps the ramps for starting, retuning and normally stopping tones. These paths still cut within one audio buffer ([output.rs](../crates/desktop/src/output.rs), `Callback::write`):

| Path | Tones | Speech |
| --- | --- | --- |
| Pause everything, or hold one source | Cuts, then resumes at full level | Cuts, then resumes at full level |
| Stop or interrupt | Normal stop fades. **Stop signal** and disabling the plugin cut | Cuts |

At the reviewed revision, the [B1 record](core-verification.md#delivery-and-the-stage) credited tone pause and fade. Pause cut the audio, so that row needed correcting.

**Suggested change**

- Fade tones over 0.4 seconds on pause and resume, as H does.
- Give speech and media a short declick ramp on pause, resume and stop.
- Keep **Stop signal** effectively immediate, with only a declick ramp. It is the emergency control. The [architecture](architecture.md#timing-or-transport-problems) target for urgent speech stops is 80 ms to silence, so a declick fits.
- Captions and actions must not advance on speech that is fading out for a pause.

**Check:** assert there is no large sample-to-sample jump across pause, resume and each stop path, then listen on real speakers.

## Quick fixes

- **The standard check fails.** `check-native.ps1` stops at `cargo fmt --check` because of one unformatted test statement in `scratch/prompts.rs`. Clippy and the tests don't run until it's fixed.
- **One test is intermittent.** `a_live_plugin_obeys_speech_stop_and_replay_rechecks_its_lease` failed in one of six full desktop test runs, with `Reply ended  Transport`. It passed 12 of 12 runs alone. The cause is unknown. It could be the test's local server or the app's response handling, so record the underlying transport error.
- **The mix has no headroom.** Sources are summed and hard-clamped to full scale in `output.rs`, so loud combinations will distort. The [architecture](architecture.md#one-real-time-output-independent-sources) asks for reserved headroom.

## Optional cleanup

- Shared time helpers live in the UI module, so `host.rs`, `output.rs` and `profile.rs` import from `crate::scratch`. Moving them out removes that dependency.
- `host.rs` compares the status text `"Testing the saved voice"` to decide behavior. Rewording that message would break it. Use a flag.

## What was run

| Check | Result |
| --- | --- |
| `cargo fmt --check` | Fails at one place |
| Clippy, all targets and features | Passes |
| Full test suite, including ignored tests | One failure, described above |
| Desktop library suite, five more runs | 130 of 130 passed each time |

Endurance tests used a 3-second setting, so the documented 30-minute results were not reproduced. Findings 1 to 3 come from reading the code. The skip in finding 2 is also asserted by an existing test.

**Not reviewed:** individual model adapters, speech stretching, voice effects and most settings panels. H's source was read only for the audio fades in finding 3.
