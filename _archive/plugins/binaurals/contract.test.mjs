import { test } from 'node:test'
import assert from 'node:assert/strict'
import { exercise } from '@h/plugin-sdk/testing'
import { activate } from '../../artifacts/plugins/binaurals/backend.mjs'
import { activate as mount } from '../../artifacts/plugins/binaurals/renderer.mjs'
import manifest from './manifest.json' with { type: 'json' }

test('all presets, custom offsets and exact levels survive serialization', async () => {
  await exercise(activate, manifest, async ({ tools, values, effects, documents, call }) => {
    assert.equal(tools.size, 2)
    assert.equal((await values())['binaural.status'], 'off')
    for (const [preset, hz] of Object.entries({
      delta: 2,
      theta: 7,
      deep_theta: 5,
      alpha: 10,
      focus: 14,
    })) {
      assert((await call('play_binaural', { preset, baseFreq: 100 })).success)
      assert.deepEqual(effects.at(-1), {
        topic: 'play',
        data: { left: 100, right: 100 + hz, gain: 0.42 / 32 },
      })
    }
    const doc = documents.get('message')
    assert(doc.lastAction.includes('14.0 Hz'))
    await call('play_binaural', { baseFreq: 250, beatFreq: 0.5, volume: 'full' }, { replay: true })
    assert.deepEqual(effects.at(-1).data, { left: 250, right: 250.5, gain: 0.75 / 32 })
    assert.equal(documents.get('message'), doc)
    assert.match((await values())['binaural.status'], /250\.5 Hz/)
    await call('stop_binaural')
    assert.equal((await values())['binaural.status'], 'off')
  })
})
test('settings, optional storage and invalid model arguments', async () => {
  await exercise(
    activate,
    manifest,
    async ({ values, effects, call }) => {
      for (const args of [
        { baseFreq: 0 },
        { beatFreq: 41 },
        { beatFreq: '8' },
        { preset: 'constructor' },
        { volume: 'loud' },
        { baseFreq: null },
      ])
        assert.equal((await call('play_binaural', args)).success, false)
      assert.deepEqual(effects, [])
      await assert.rejects(
        call(
          'play_binaural',
          {},
          {
            effect: async () => {
              throw Error('Audio unavailable')
            },
          },
        ),
        /Audio unavailable/,
      )
      assert.equal((await values())['binaural.status'], 'off')
      await call('play_binaural', {}, { storage: undefined })
      assert.deepEqual(effects[0].data, { left: 180, right: 190.5, gain: 0.55 / 32 })
    },
    { baseFreq: 180, preset: 'custom', beatFreq: 10.5, volume: 'med' },
  )
  assert.throws(() => mount({}), /Stereo audio is unavailable/)
})
