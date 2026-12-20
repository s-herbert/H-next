---
name: h-next-verify
description: Verify H-next chat, storage, playback, WebGL or plugin behavior with isolated service tests, hidden Electron workflows and Playwright evidence. Use for H-next regressions and exploratory testing.
---

# Verify H-next

Choose evidence that would distinguish the intended behavior from the regression. For example, reopen a branch and check the next model request. For audio, inspect the queue, cues or measured stereo channels. For reloads, check that a single new activation owns the resources and the old one no longer responds.

- Run pnpm from the H-next root using the Node version in `.nvmrc`. `pnpm verify` includes types, SDK examples, SQLite tests, parity and memory probes. Narrow Jest with `pnpm test -t 'sidequest'`.
- Use `pnpm test:e2e retry` or another [workflow](../../../docs/verification.md) for actual UI behavior. `pnpm test:dev plugins` checks Vite and `pnpm test:packaged plugins` checks the separate verification application.
- Use `scripts/session.mjs` with `pnpm build:e2e` for exploratory work. It owns temporary profiles, fixtures, screenshots, logs and traces. Keep Electron hidden, muted and unfocusable. Ordinary development and production launches use the person's real H-next profile.
- `window.__hn` exposes scene, playback, stream and plugin measurements in verification builds. `window.presence.diagnostics()` shows the current snapshot, requests and registrations. Wait for observable state before screenshots.
- Check `artifacts/e2e` and `artifacts/failures` for reproductions. Compare performance on comparable fixtures in `artifacts/perf`. Prefer a count of retained objects, writes or active subscriptions to a single RSS reading.

Report what passed, what remains untested and a seed or rerun command for a failure.
