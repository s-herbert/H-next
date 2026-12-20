import { createServer } from 'node:http'
import { once } from 'node:events'
import assert from 'node:assert/strict'
import { writeFileSync } from 'node:fs'

// Keep a real HTTP exchange between the desktop and this synthetic provider.
// The first stream stays open until Stop aborts it in the app.
export function localProvider({ ready, send, expectMessage, button }) {
  return async ({ launch, dir }) => {
    const received = [],
      failures = []
    const waiting = 'Listening…'
    const finished = 'Café lights across the water.'
    const unfinished = 'Then I saw'
    const recovered = 'Then I saw the observatory.'
    const sse = (content) =>
      'data: ' + JSON.stringify({ choices: [{ delta: { content } }] }) + '\r\n\r\n'
    const closed = Promise.withResolvers()
    const server = createServer(async (req, res) => {
      try {
        assert.equal(req.method, 'POST')
        assert.equal(req.url, '/v1/chat/completions')
        assert.equal(req.headers.authorization, undefined)
        let body = ''
        req.setEncoding('utf8')
        for await (const part of req) body += part
        const parsed = JSON.parse(body)
        received.push(parsed)
        assert.equal(parsed.model, 'observatory-fixture')
        assert.ok(received.length <= 4)
        assert.equal(parsed.stream, received.length < 4)
        if (!parsed.stream) {
          res.writeHead(200, { 'Content-Type': 'application/json' })
          res.end(
            JSON.stringify({
              choices: [
                { message: { role: 'assistant', content: recovered }, finish_reason: 'stop' },
              ],
            }),
          )
          return
        }
        res.writeHead(200, { 'Content-Type': 'text/event-stream; charset=utf-8' })
        if (received.length === 1) {
          res.once('close', () => closed.resolve(res.writableFinished))
          res.write(sse(waiting))
        } else if (received.length === 2) {
          const event = Buffer.from(sse('Café '))
          const cut = event.indexOf('é') + 1
          res.write(event.subarray(0, cut))
          res.write(event.subarray(cut))
          res.end(sse('lights across the water.') + 'data: [DONE]\n\n')
        } else res.end(sse(unfinished))
      } catch (error) {
        failures.push(String(error))
        res.destroy()
      }
    })
    server.listen(0, '127.0.0.1')
    await once(server, 'listening')
    const port = server.address().port
    const url = 'http://127.0.0.1:' + port + '/v1'
    const fixture = { loopbackPort: port }
    const click = (page, name) => button(page, name).click()
    const base = (page) => page.getByLabel('Base URL', { exact: false })
    const model = (page) => page.getByLabel('Model ID', { exact: false })
    const save = async (page) => {
      await click(page, 'Save settings')
      await page.getByRole('dialog').waitFor({ state: 'detached' })
    }
    try {
      await launch('stream', fixture, async (page) => {
        await ready(page)
        await click(page, 'Select provider')
        await page.getByLabel('Active provider', { exact: true }).selectOption('custom')
        await base(page).fill(url)
        await model(page).fill('observatory-fixture')
        await save(page)
        await send(page, 'Where are we?')
        await page.waitForFunction((text) => window.__hn.live?.text === text, waiting)
        await click(page, 'Stop generating')
        await expectMessage(page, waiting)
        assert.equal((await page.evaluate(() => window.presence.read())).active.status, 'cancelled')
        const timedOut = AbortSignal.timeout(7000)
        assert.equal(
          await Promise.race([closed.promise, once(timedOut, 'abort')]),
          false,
          'Cancellation must close the open HTTP stream',
        )
        await click(page, 'Retry')
        await expectMessage(page, finished)
        assert.deepEqual(received[0], received[1])
        await send(page, 'And then?')
        await expectMessage(page, unfinished)
        const partial = (await page.evaluate(() => window.presence.read())).active
        assert.equal(partial.status, 'failed')
        assert.match(partial.error, /ended before completion/)
        assert.deepEqual(
          received[2].messages.filter((m) => m.role !== 'system').map((m) => m.content),
          ['Where are we?', finished, 'And then?'],
        )
      })
      await launch('resume', fixture, async (page) => {
        await ready(page)
        await expectMessage(page, unfinished)
        await click(page, 'Select provider')
        assert.equal(await base(page).inputValue(), url)
        assert.equal(await model(page).inputValue(), 'observatory-fixture')
        await page.getByLabel('Stream responses', { exact: true }).uncheck({ force: true })
        await save(page)
        await click(page, 'Retry')
        await expectMessage(page, recovered)
        assert.deepEqual(received[3].messages, received[2].messages)
        assert.equal((await page.evaluate(() => window.presence.read())).active.status, 'complete')
      })
      assert.deepEqual(failures, [])
    } finally {
      server.close()
      server.closeAllConnections()
      writeFileSync(dir + '/provider.json', JSON.stringify({ received, failures }, null, 2))
    }
  }
}
