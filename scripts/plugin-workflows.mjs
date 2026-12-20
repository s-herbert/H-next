import assert from 'node:assert/strict'
import { zipSync, unzipSync } from 'fflate'
import { appendFileSync, writeFileSync, copyFileSync, readFileSync, mkdirSync } from 'node:fs'
import { join } from 'node:path'

const state = (page) => page.evaluate(() => window.presence.diagnostics())
const modules = (page) => page.evaluate(() => window.__hn.extensions())
const expectChannels = (page, left, right) =>
  page.waitForFunction(
    ([l, r]) => {
      const [m] = window.__hn.extensions()
      const [a, b] = m?.channels ?? []
      return (
        m?.audio === 'running' &&
        a?.peak > 0.003 &&
        b?.peak > 0.003 &&
        Math.abs(a.hz - l) < 0.2 &&
        Math.abs(b.hz - r) < 0.2
      )
    },
    [left, right],
  )
const running = (page) =>
  page.waitForFunction(() => {
    const current = window.__hn?.plugins[0]
    if (current?.state === 'failed') throw Error(current.error)
    return current?.state === 'running' && window.__hn.extensions().length === 1
  })
export function pluginChecks({ ready, send, expectMessage, button, shot }) {
  const click = (page, name) => button(page, name).click()
  const close = (page) => click(page, 'Close panel')
  const install = async (page) => {
    await click(page, 'Install Binaurals')
    await button(page, 'Enable Binaurals').waitFor()
    assert.equal((await state(page)).plugins.processes, 0)
    assert.deepEqual(await modules(page), [])
    await click(page, 'Enable Binaurals')
    await running(page)
    assert.equal((await state(page)).status.tools.filter((n) => n === 'play_binaural').length, 1)
  }
  const silent = async (page) => {
    const s = await state(page)
    assert.deepEqual(s.plugins, { processes: 0, pending: 0, watchers: 0 })
    assert(!s.status.tools.includes('play_binaural'))
    assert.deepEqual(await modules(page), [])
  }
  const changed = async (page, previous) => {
    await page.waitForFunction(
      (prev) => window.__hn.extensions().some((x) => x.token !== prev),
      previous,
    )
    await running(page)
    assert.equal((await modules(page))[0].audio, undefined)
  }
  return {
    async localPlugins({ launch, profile }) {
      const files = unzipSync(readFileSync('artifacts/plugins/binaurals.zip'))
      const manifest = JSON.parse(Buffer.from(files['manifest.json']).toString())
      const local = (name, apiVersion) => ({
        ...files,
        'manifest.json': Buffer.from(JSON.stringify({ ...manifest, name, apiVersion })),
      })
      const path = join(profile, 'folder')
      mkdirSync(path)
      for (const [name, contents] of Object.entries(local('Local tones', '^9')))
        writeFileSync(join(path, name), contents)
      await launch('folder', { plugin: 'folder' }, async (page) => {
        await ready(page)
        await click(page, 'Plugins')
        await click(page, 'Choose folder')
        await page.getByText('Needs update', { exact: true }).waitFor()
        assert(await button(page, 'Install Local tones').isDisabled())
        const fixed = local('Local tones', '^1')
        writeFileSync(join(path, 'manifest.json'), fixed['manifest.json'])
        await click(page, 'Choose folder')
        await click(page, 'Install Local tones')
        await click(page, 'Enable Local tones')
        await running(page)
        await click(page, 'Play tones')
        await expectChannels(page, 130, 137)
        await page.getByText('Manage installation').click()
        await click(page, 'Uninstall Local tones')
        await click(page, 'Remove plugin')
        await button(page, 'Install Binaurals').waitFor()
        await silent(page)
      })
      const bad = local('Local tones', '^1')
      bad['renderer.mjs'] = Buffer.from(
        "export async function activate(api){await api.audio.open();throw Error('Broken renderer fixture')}",
      )
      writeFileSync(join(profile, 'bad.zip'), zipSync(bad))
      await launch(
        'zip',
        { plugin: 'bad.zip', replies: [{ chunks: ['Still here.'] }] },
        async (page) => {
          await ready(page)
          await click(page, 'Plugins')
          await click(page, 'Choose ZIP')
          await click(page, 'Install Local tones')
          await click(page, 'Enable Local tones')
          await page.getByRole('alert').filter({ hasText: 'Broken renderer fixture' }).waitFor()
          await silent(page)
          await close(page)
          await send(page, 'Core still available')
          await expectMessage(page, 'Still here.')
        },
      )
    },
    async recovery({ launch, profile }) {
      await launch('crash', {}, async (page, app, path) => {
        await ready(page)
        await click(page, 'Plugins')
        await install(page)
        const crash = () =>
          app.evaluate(({ app }, profile) => {
            if (app.getPath('userData') !== profile || process.env.HN_PROFILE !== profile)
              throw Error('Expected a disposable test profile')
            const list = app
              .getAppMetrics()
              .filter((m) => m.type === 'Utility' && m.name === 'H-next plugin · binaurals')
            if (list.length !== 1)
              throw Error(
                'Expected one test utility process, saw ' +
                  JSON.stringify(app.getAppMetrics().map((m) => [m.type, m.name])),
              )
            process.kill(list[0].pid, 'SIGKILL')
            return list[0].pid
          }, profile)
        await click(page, 'Play tones')
        await expectChannels(page, 130, 137)
        const token = (await modules(page))[0].token
        const first = await crash()
        await changed(page, token)
        assert.equal(
          (await state(page)).status.tools.filter((n) => n === 'play_binaural').length,
          1,
        )
        await click(page, 'Play tones')
        await expectChannels(page, 130, 137)
        const second = await crash()
        assert.notEqual(first, second)
        await page
          .getByText(/stopped twice/)
          .first()
          .waitFor()
        await silent(page)
        await shot(page, path('stopped.png'))
        await click(page, 'Reload Binaurals')
        await button(page, 'Disable Binaurals').waitFor()
        await running(page)
        await click(page, 'Disable Binaurals')
        await page.getByText('Disabled', { exact: true }).waitFor()
        await silent(page)
      })
    },
    async plugins({ launch, profile }) {
      const text = 'Listen to the two notes.'
      const action = {
        id: 'tone-call',
        name: 'play_binaural',
        args: { baseFreq: 183, beatFreq: 6.5, volume: 'med' },
      }
      await launch(
        'install',
        { audioMs: 1750, replies: [{ chunks: [text], toolCalls: [action] }] },
        async (page, app, path) => {
          await ready(page)
          await click(page, 'Plugins')
          await shot(page, path('offer.png'))
          await install(page)
          await click(page, 'Play tones')
          await expectChannels(page, 130, 137)
          writeFileSync(path('stereo.json'), JSON.stringify(await modules(page)))
          await shot(page, path('tones.png'))
          await click(page, 'Stop tones')
          await page.waitForFunction(() => !window.__hn.extensions()[0].audio)
          await page.getByText('Plugin settings', { exact: true }).click()
          await page.getByLabel('Tone pair', { exact: true }).selectOption('alpha')
          const first = (await modules(page))[0].token
          await click(page, 'Save plugin settings')
          await changed(page, first)
          await click(page, 'Play tones')
          await expectChannels(page, 130, 140)
          const second = (await modules(page))[0].token
          await click(page, 'Reload Binaurals')
          await changed(page, second)
          await close(page)
          await click(page, 'Settings')
          await page.getByLabel('Active provider').selectOption('openai')
          await click(page, 'Voice')
          await page.getByLabel('Read replies aloud').check({ force: true })
          await click(page, 'Save settings')
          await page.getByRole('dialog').waitFor({ state: 'hidden' })
          await click(page, 'Prompts')
          await click(page, 'Blocks')
          await page.getByLabel('Character instructions').fill('Stereo {{binaural.status}}')
          await click(page, 'Tools')
          await page.getByLabel('stop_binaural', { exact: true }).uncheck({ force: true })
          await page.getByLabel('Instructions for play_binaural').fill('Play only on request.')
          await click(page, 'Save prompts')
          await page.getByRole('dialog').waitFor({ state: 'hidden' })
          await send(page, 'Play the signal')
          await page.waitForFunction(
            () => !!window.__hn.cue && window.__hn.live?.phase === 'listening',
          )
          assert.equal(
            (await modules(page))[0].audio,
            undefined,
            'Tool played before speech finished',
          )
          await expectMessage(page, text)
          await expectChannels(page, 183, 189.5)
          const s = await state(page)
          assert.equal(s.status.outcomes[0].status, 'complete')
          assert.deepEqual(s.status.active.toolCalls[0].args, action.args)
          assert(!s.offered[0].some((t) => t.name === 'stop_binaural'))
          assert.equal(
            s.offered[0].find((t) => t.name === 'play_binaural').description,
            'Play only on request.',
          )
          assert(s.requests[0].some((m) => m.content === 'Stereo off'))
          const preview = await page.evaluate(() => window.presence.preview())
          assert.match(preview[0].content, /Stereo playing .*183\.0 Hz .*189\.5 Hz/)
          await shot(page, path('replay.png'))
          await click(page, 'Stop Binaurals')
          await page.waitForFunction(() => !window.__hn.extensions()[0].audio)
          await click(page, 'Replay play_binaural')
          await expectChannels(page, 183, 189.5)
          await click(page, 'Plugins')
          await click(page, 'Disable Binaurals')
          await page.getByText('Disabled', { exact: true }).waitFor()
          await silent(page)
          await close(page)
          assert(await button(page, 'Replay play_binaural').isDisabled())
          await click(page, 'Prompts')
          await click(page, 'Tools')
          const missing = page.getByLabel('stop_binaural', { exact: true })
          assert(await missing.isDisabled())
          assert(!(await missing.isChecked()))
          await close(page)
          assert.equal(
            (await page.evaluate(() => window.presence.preview()))[0].content,
            'Stereo {{binaural.status}}',
          )
          await click(page, 'Plugins')
          await click(page, 'Enable Binaurals')
          await running(page)
        },
      )
      await launch('reconnect', {}, async (page, app, path) => {
        await ready(page)
        await running(page)
        assert.equal((await state(page)).status.plugins.installed[0].settings.preset, 'alpha')
        await click(page, 'Replay play_binaural')
        await expectChannels(page, 183, 189.5)
        await page.reload()
        await ready(page)
        await running(page)
        assert.equal((await modules(page))[0].audio, undefined)
        await click(page, 'Plugins')
        await click(page, 'Play tones')
        await expectChannels(page, 130, 140)
        await page.getByText('Manage installation').click()
        const old = (await modules(page))[0].token
        await page.getByLabel('Watch installed files').click({ force: true })
        await page.waitForFunction(() => window.__hn.plugins[0].watch)
        appendFileSync(join(profile, 'plugins/binaurals/backend.mjs'), '\n// integration reload\n')
        await changed(page, old)
        await shot(page, path('management.png'))
        await page.getByLabel('Delete plugin data on removal').check({ force: true })
        await click(page, 'Uninstall Binaurals')
        await click(page, 'Remove plugin')
        await button(page, 'Install Binaurals').waitFor()
        await silent(page)
        assert.equal((await state(page)).status.plugins.installed.length, 0)
      })
      copyFileSync('artifacts/plugins/binaurals.zip', join(profile, 'plugin.zip'))
      await launch('local', { plugin: 'plugin.zip' }, async (page) => {
        await ready(page)
        await click(page, 'Plugins')
        await click(page, 'Choose ZIP')
        await install(page)
        assert.equal((await state(page)).status.plugins.installed[0].settings.preset, 'theta')
        await close(page)
        await click(page, 'Prompts')
        await click(page, 'Tools')
        const restored = page.getByLabel('stop_binaural', { exact: true })
        assert(await restored.isEnabled())
        assert(!(await restored.isChecked()))
        assert.equal(
          await page.getByLabel('Instructions for play_binaural').inputValue(),
          'Play only on request.',
        )
      })
    },
  }
}
