import { pluginChecks } from './plugin-workflows.mjs'
import { checks } from './core-workflows.mjs'
import { localProvider } from './provider-workflow.mjs'
import { session } from './session.mjs'
import { writeReview } from './review.mjs'
import assert from 'node:assert/strict'

async function ready(page) {
  await page.getByLabel('Message', { exact: true }).waitFor()
  await page.evaluate(() => document.fonts.ready)
  await page.waitForFunction(() => window.__hn?.scene?.frames > 8)
}
async function send(page, text) {
  await page.getByLabel('Message', { exact: true }).fill(text)
  await page.getByRole('button', { name: 'Send', exact: true }).click()
}
async function expectMessage(page, text) {
  await page.waitForFunction((s) => window.__hn?.content === s && !window.__hn?.live, text)
  await page.waitForFunction(
    (s) => window.__hn.scene.visible.includes(s),
    text.replaceAll('*', '').replace(/\s+/g, ' '),
  )
}
const button = (page, name) => page.getByRole('button', { name, exact: true })
const shot = async (page, path) => {
  await page.evaluate(() =>
    Promise.all(
      document
        .getAnimations()
        .filter((a) => a.effect?.getTiming().iterations !== Infinity)
        .map((a) => a.finished.catch(() => {})),
    ),
  )
  const overflow = await page
    .locator('.sheet-body')
    .evaluateAll((nodes) =>
      nodes
        .filter((el) => el.scrollWidth > el.clientWidth + 2)
        .map((el) => [
          el.clientWidth,
          el.scrollWidth,
          [...el.querySelectorAll('*')]
            .filter(
              (child) => child.getBoundingClientRect().right > el.getBoundingClientRect().right + 2,
            )
            .map((child) => child.tagName + '.' + child.className),
        ]),
    )
  assert.deepEqual(overflow, [], 'Panel extends past its horizontal bounds')
  await page.screenshot({ path, scale: 'css' })
}
const workflows = {
  provider: localProvider({ ready, send, expectMessage, button }),
  ...pluginChecks({ ready, send, expectMessage, shot, button }),
  ...checks({ ready, send, expectMessage, shot, button }),
  async startup({ launch }) {
    for (const visit of [1, 2]) {
      await launch('launch-' + visit, {}, async (page, app, path) => {
        await page.locator('main[data-visits="' + visit + '"]').waitFor()
        assert.equal(await page.title(), 'H-next')
        assert.equal(await page.evaluate(() => typeof window.require), 'undefined')
        await ready(page)
        if (visit === 1) await shot(page, path('cover.png'))
        if (visit === 2) {
          await app.evaluate(({ BrowserWindow }) =>
            BrowserWindow.getAllWindows()[0].setSize(900, 620),
          )
          await page.waitForFunction(() => innerWidth === 900)
          await shot(page, path('compact.png'))
        }
      })
    }
  },
  async retry({ launch }) {
    const a =
      '“Wait. Do you hear that?”\n\n*Mara turns the dial a fraction. Beneath the static, three notes repeat.*'
    const b = 'The signal changes.'
    await launch(
      'first',
      { replies: [{ chunks: [a.slice(0, 12), a.slice(12)], delayMs: 24 }, { chunks: [b] }] },
      async (page, app, path) => {
        await ready(page)
        await send(page, 'Hello')
        await expectMessage(page, a)
        await page.waitForFunction(() => window.__hn.scene.frames > 40)
        await shot(page, path('reply.png'))
        await button(page, 'Retry').click()
        await expectMessage(page, b)
        await page.getByLabel('Alternative', { exact: true }).waitFor()
      },
    )
    await launch('resume', { replies: [{ chunks: ['Next'] }] }, async (page) => {
      await ready(page)
      await expectMessage(page, b)
      await button(page, 'Previous alternative').click()
      await expectMessage(page, a)
      await send(page, 'Continue')
      await expectMessage(page, 'Next')
      const result = await page.evaluate(() => window.presence.diagnostics())
      const history = result.requests.at(-1).filter((m) => m.role !== 'system')
      assert.deepEqual(
        history.map((m) => m.content),
        ['Hello', a, 'Continue'],
      )
      assert.equal(result.status.conversation.title, 'Hello')
    })
  },
}
const selection = process.argv.slice(2)
const evidence = {}
for (const name of selection.length ? selection : Object.keys(workflows)) {
  assert.ok(Object.hasOwn(workflows, name), 'Unknown workflow ' + name)
  evidence[name] = await session(name, workflows[name])
}
if (!selection.length) writeReview(evidence)
