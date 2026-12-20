import { session } from './session.mjs'
import assert from 'node:assert/strict'
const workflows = {
  async startup({ launch }) {
    for (const visit of [1, 2]) {
      await launch('launch-' + visit, {}, async (page) => {
        await page.locator('main[data-visits="' + visit + '"]').waitFor()
        assert.equal(await page.title(), 'H-next')
        assert.equal(await page.evaluate(() => typeof window.require), 'undefined')
      })
    }
  },
}
const selection = process.argv.slice(2)
for (const name of selection.length ? selection : Object.keys(workflows)) {
  assert.ok(Object.hasOwn(workflows, name), 'Unknown workflow ' + name)
  await session(name, workflows[name])
}
