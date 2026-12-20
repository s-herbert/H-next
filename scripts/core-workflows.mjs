import { readFileSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import assert from 'node:assert/strict'

function wave() {
  const rate = 24000,
    count = rate * 14
  const bytes = Buffer.alloc(44 + count * 2)
  bytes.write('RIFF')
  bytes.writeUInt32LE(bytes.length - 8, 4)
  bytes.write('WAVEfmt ', 8)
  bytes.writeUInt32LE(16, 16)
  bytes.writeUInt16LE(1, 20)
  bytes.writeUInt16LE(1, 22)
  bytes.writeUInt32LE(rate, 24)
  bytes.writeUInt32LE(rate * 2, 28)
  bytes.writeUInt16LE(2, 32)
  bytes.writeUInt16LE(16, 34)
  bytes.write('data', 36)
  bytes.writeUInt32LE(count * 2, 40)
  for (let i = 0; i < count; i++)
    bytes.writeInt16LE(
      Math.round(1300 * Math.sin(i * (0.04 + 0.002 * Math.sin(i / 12000)))),
      44 + i * 2,
    )
  return bytes
}
export function checks({ ready, send, expectMessage, shot, button }) {
  const click = (page, name) => button(page, name).click()
  const close = (page) => click(page, 'Close panel')
  const panel = (page, name) => page.getByRole('dialog', { name, exact: true })
  return {
    async paging({ launch }) {
      const long =
        'First page. ' + 'We followed the signal across the lake. '.repeat(19) + 'Last page.'
      const cjk = '薄明の空にひとつずつ星が灯ります。'.repeat(28) + '月が昇る。'
      await launch(
        'pages',
        {
          replies: [
            { chunks: long.match(/.{1,24}/gu), delayMs: 18 },
            { chunks: cjk.match(/.{1,12}/gu), delayMs: 20 },
          ],
        },
        async (page, app, path) => {
          await ready(page)
          await app.evaluate(({ BrowserWindow }) =>
            BrowserWindow.getAllWindows()[0].setSize(820, 560),
          )
          await page.waitForFunction(() => innerWidth === 820)
          const verifyPages = async (full, ending) => {
            await page.waitForFunction((t) => window.__hn.content === t && !window.__hn.live, full)
            await page.waitForFunction((end) => window.__hn.scene.visible.endsWith(end), ending)
            const { page: last, pages, frames } = await page.evaluate(() => window.__hn.scene)
            assert(pages > 2)
            assert.equal(last, pages - 1)
            await page.waitForFunction((f) => window.__hn.scene.frames > f + 20, frames)
            const id = (await page.evaluate(() => window.presence.read())).active.id
            await click(page, 'Previous page')
            await page.waitForFunction((p) => window.__hn.scene.page === p, last - 1)
            await click(page, 'Next page')
            await page.waitForFunction((p) => window.__hn.scene.page === p, last)
            assert.equal((await page.evaluate(() => window.presence.read())).active.id, id)
            assert.equal(await page.evaluate(() => window.__hn.scene.pages), pages)
          }
          await send(page, 'A long message')
          await verifyPages(long, 'Last page.')
          await click(page, 'Retry')
          await verifyPages(cjk, '月が昇る。')
          const frame = await page.evaluate(() => window.__hn.scene.frames)
          await page.waitForFunction((f) => window.__hn.scene.frames > f + 26, frame)
          await shot(page, path('compact.png'))
          await click(page, 'Previous alternative')
          await page.waitForFunction((end) => window.__hn.scene.visible.endsWith(end), 'Last page.')
        },
      )
    },
    async offline({ launch }) {
      await launch('offline', { demo: true }, async (page, app, path) => {
        await ready(page)
        await click(page, 'Begin')
        await expectMessage(
          page,
          '“Wait. Do you hear that?”\n\n*Mara turns the dial a fraction. Beneath the static, three notes repeat.*',
        )
        await click(page, 'Scene and captions')
        await page.getByLabel('Animate the scene', { exact: true }).uncheck({ force: true })
        await click(page, 'Save settings')
        await page.getByRole('dialog').waitFor({ state: 'hidden' })
        await send(page, 'Where?')
        await expectMessage(
          page,
          '*She traces a small arc across the glass.* “There, just above the water. It only lights up when we go quiet.”',
        )
        const scene = await page.evaluate(async () => {
          const next = () => new Promise((resolve) => requestAnimationFrame(resolve))
          await next()
          const before = window.__hn.scene.frames
          for (let i = 0; i < 14; i++) await next()
          return { before, ...window.__hn.scene }
        })
        assert.equal(scene.webgl, true)
        assert.equal(scene.layers, 2)
        assert.equal(scene.frames, scene.before, 'Still scenes must settle')
        await shot(page, path('still.png'))
      })
    },
    async reload({ launch }) {
      const partial = 'One moment, please.'
      await launch(
        'reload',
        {
          audioMs: 12000,
          replies: [
            {
              chunks: [partial],
              toolCalls: [{ id: 'quest-call', name: 'start_sidequest', args: { name: 'Detour' } }],
            },
            { chunks: ['Back again.'] },
          ],
        },
        async (page) => {
          await ready(page)
          await click(page, 'Settings')
          await page.getByLabel('Active provider').selectOption('openai')
          await click(page, 'Voice')
          await page.getByLabel('Read replies aloud').check({ force: true })
          await click(page, 'Save settings')
          await page.getByRole('dialog').waitFor({ state: 'hidden' })
          await send(page, 'Read slowly')
          await page.waitForFunction(
            () => window.__hn.live?.phase === 'listening' && !!window.__hn.cue,
          )
          await page.reload()
          await ready(page)
          const after = await page.evaluate(() => window.presence.read())
          assert.equal(after.busy, false, 'generation still busy after renderer restart')
          assert.equal(after.playback.phase, 'idle')
          assert.equal(after.active.content, partial)
          assert.equal(after.active.status, 'cancelled')
          assert.equal(after.outcomes[0].status, 'skipped')
          assert.equal(after.sidequest, undefined)
          await send(page, 'Recover')
          await page.waitForFunction(() => !!window.__hn.cue)
          await click(page, 'Stop playback')
          await expectMessage(page, 'Back again.')
        },
      )
    },
    async interrupted({ launch }) {
      const partial = 'The sky was beginning to'
      await launch(
        'rejection',
        { replies: [{ chunks: ['The sky ', 'was beginning to'], error: 'Signal lost' }] },
        async (page, app, path) => {
          await ready(page)
          const picker = page.locator('.composer input[type=file]')
          const composer = page.getByLabel('Message', { exact: true })
          await picker.setInputFiles({
            name: 'empty.png',
            mimeType: 'image/png',
            buffer: Buffer.from('invalid'),
          })
          await send(page, 'What can you see?')
          await page
            .getByText(/Choose a PNG, JPEG or WebP/)
            .first()
            .waitFor()
          assert.equal(await composer.inputValue(), 'What can you see?')
          assert.equal((await page.evaluate(() => window.presence.read())).count, 0)
          await click(page, 'Remove image')
          const data = await page.evaluate(() => {
            const canvas = document.createElement('canvas')
            canvas.width = canvas.height = 64
            const context = canvas.getContext('2d')
            context.fillStyle = '#8769ff'
            context.fillRect(0, 0, 64, 64)
            return canvas.toDataURL('image/png')
          })
          await picker.setInputFiles({
            name: 'sample.png',
            mimeType: 'image/png',
            buffer: Buffer.from(data.split(',')[1], 'base64'),
          })
          await click(page, 'Send')
          await expectMessage(page, partial)
          const status = await page.evaluate(() => window.presence.read())
          assert.equal(status.active.status, 'failed')
          assert.equal(status.active.error, 'Signal lost')
          assert.equal(status.parent.image.mime, 'image/png')
          assert.equal(await composer.inputValue(), '')
          await page.getByRole('img', { name: 'Message attachment' }).evaluate((i) => i.decode())
          await shot(page, path('partial.png'))
        },
      )
      await launch(
        'recover',
        {
          replies: [
            { chunks: ['A word', ' and another', ' and another'], delayMs: 450 },
            { chunks: ['The sky is clear.'] },
          ],
        },
        async (page) => {
          await ready(page)
          await expectMessage(page, partial)
          await click(page, 'Retry')
          await page.waitForFunction(() => window.__hn.live?.text === 'A word')
          await click(page, 'Stop generating')
          await page.waitForFunction(() => !window.__hn.live && window.__hn.content === 'A word')
          const cancelled = await page.evaluate(() => window.presence.read())
          assert.equal(cancelled.active.status, 'cancelled')
          await click(page, 'Retry')
          await expectMessage(page, 'The sky is clear.')
          await click(page, 'Previous alternative')
          await expectMessage(page, 'A word')
          await click(page, 'Previous alternative')
          await expectMessage(page, partial)
        },
      )
    },
    async story({ launch }) {
      await launch(
        'story',
        {
          replies: [
            { chunks: ['Parent reply'] },
            { chunks: ['Child reply'] },
            { chunks: ['Back home'] },
          ],
        },
        async (page, app, path) => {
          await ready(page)
          await click(page, 'Prompts')
          await page.getByLabel('Preset title').fill('The violet room')
          await page.getByLabel('Character', { exact: true }).fill('Mina')
          await click(page, 'Blocks')
          await page.getByLabel('Character instructions').fill('You are {{char}}.')
          await shot(page, path('prompts.png'))
          await page.getByLabel('Enabled', { exact: true }).first().uncheck({ force: true })
          await page.getByLabel('Enabled', { exact: true }).first().check({ force: true })
          await click(page, 'Preview')
          await page.getByText('You are Mina.', { exact: true }).waitFor()
          await click(page, 'Back to prompts')
          await click(page, 'Save prompts')
          await page.getByRole('heading', { name: 'The violet room' }).waitFor()
          await send(page, 'Hello {{char}}')
          await expectMessage(page, 'Parent reply')
          await click(page, 'Sidequest')
          await page.getByLabel('Sidequest name').fill('Detour')
          await page.getByText('Optional plan', { exact: true }).click()
          await page.getByLabel('Phases', { exact: true }).fill('2')
          await page.getByLabel('Target messages', { exact: true }).fill('6')
          await click(page, 'Start sidequest')
          await page.getByRole('heading', { name: 'Detour' }).waitFor()
          await click(page, 'Detour')
          await click(page, 'Return without summary')
          await expectMessage(page, 'Parent reply')
          await click(page, 'Conversations')
          await page.getByText('Detour', { exact: true }).click()
          await page.getByRole('heading', { name: 'Detour' }).waitFor()
          await send(
            page,
            'Take the long way through {{sq.name}}. {{sq.phases}} phases, {{sq.totalMsgs}} messages.',
          )
          await expectMessage(page, 'Child reply')
          await click(page, 'Sidequest')
          await page.getByLabel('Checkpoint summary').fill('A blue bell rang')
          await click(page, 'Save and return')
          await expectMessage(page, 'Parent reply')
          await send(page, 'Return')
          await expectMessage(page, 'Back home')
          const { requests } = await page.evaluate(() => window.presence.diagnostics())
          assert.equal(requests[0][0].content, 'You are Mina.')
          assert.equal(requests[0].at(-1).content, 'Hello Mina')
          assert.ok(requests[1].some((m) => m.content === 'Parent reply'))
          assert.equal(
            requests[1].at(-1).content,
            'Take the long way through Detour. 2 phases, 6 messages.',
          )
          assert.ok(requests[2].some((m) => m.content.includes('A blue bell rang')))
          assert.ok(!requests[2].some((m) => m.content === 'Child reply'))
          await click(page, 'History')
          await shot(page, path('history.png'))
          await close(page)
          await click(page, 'Message actions')
          await click(page, 'Edit message')
          await page.getByRole('textbox', { name: 'Edit message' }).fill('New ending')
          await click(page, 'Save edit')
          await expectMessage(page, 'New ending')
        },
      )
      await launch('reopen', {}, async (page) => {
        await ready(page)
        await expectMessage(page, 'New ending')
        await click(page, 'Conversations')
        await click(page, 'Search')
        await page.getByRole('searchbox').fill('Child reply')
        await page.getByText('Child reply', { exact: true }).click()
        await expectMessage(page, 'Child reply')
      })
    },

    async largeImport({ launch, profile }) {
      const source = 'stream.jsonl',
        path = join(profile, source)
      const text = '{"mes":"The observatory waits for a distant transmission.","name":"Star"}\n'
      writeFileSync(path, text.repeat(35000))
      await launch('cancel', { source }, async (page) => {
        await ready(page)
        await click(page, 'Conversations')
        const before = await page.evaluate(() => window.presence.read())
        await click(page, 'Import JSONL')
        await button(page, 'Cancel import').filter({ hasText: /[1-9]/ }).waitFor()
        const snapshot = await page.evaluate(() => window.presence.read())
        assert.equal(snapshot.busy, true, 'main process responded during import')
        assert.equal(snapshot.conversation.id, before.conversation.id)
        await click(page, 'Cancel import')
        await page.getByText('Import cancelled', { exact: true }).waitFor()
        const after = await page.evaluate(() => window.presence.list(0))
        assert.deepEqual(
          after.map((c) => c.id),
          [before.conversation.id],
        )
        assert.deepEqual(await page.evaluate(() => window.presence.search('transmission')), [])
        writeFileSync(path, text.repeat(11999) + '{"name":"Star","mes":"Last transmission."}')
        await click(page, 'Import JSONL')
        await expectMessage(page, 'Last transmission.')
        const chat = await page.evaluate(() => window.presence.read())
        assert.equal(chat.count, 12000)
        assert.equal(
          (await page.evaluate(() => window.presence.search('Last transmission.'))).length,
          1,
        )
      })
    },
    async interchange({ launch, profile }) {
      const source = 'Arrival.jsonl',
        destination = 'Transfer.jsonl'
      const messages = [
        { user_name: 'unused', character_name: 'unused', chat_metadata: {} },
        { name: 'Rae', is_user: true, mes: ' Hello\nthere  ', send_date: 20 },
        {
          name: 'Sol',
          is_user: false,
          mes: 'Second reply',
          send_date: 27,
          swipe_id: 1,
          swipes: ['First reply', 'Second reply'],
        },
      ]
      writeFileSync(join(profile, source), messages.map((row) => JSON.stringify(row)).join('\n'))
      await launch(
        'transfer',
        { source, destination, replies: [{ chunks: ['Reply from Sol'] }] },
        async (page) => {
          await ready(page)
          await click(page, 'Conversations')
          await click(page, 'Import JSONL')
          await expectMessage(page, 'Second reply')
          await click(page, 'Previous alternative')
          await expectMessage(page, 'First reply')
          await click(page, 'Conversations')
          await click(page, 'Export JSONL')
          await page.getByText(/Exported 2 messages/).waitFor()
          const out = readFileSync(join(profile, destination), 'utf8')
            .trim()
            .split('\n')
            .map((s) => JSON.parse(s))
          assert.equal(out[0].user_name, 'Rae')
          assert.equal(out[0].character_name, 'Sol')
          assert.equal(out[1].mes, messages[1].mes)
          assert.equal(out[1].send_date, 20)
          assert.equal(out[2].mes, 'First reply')
          assert.equal(out[2].swipe_id, 0)
          assert.deepEqual(out[2].swipes, messages[2].swipes)
          await close(page)
          await send(page, 'Hello {{char}}')
          await expectMessage(page, 'Reply from Sol')
          const { requests, status } = await page.evaluate(() => window.presence.diagnostics())
          assert.equal(status.active.speaker, 'Sol')
          assert.equal(status.parent.speaker, 'Rae')
          assert.match(requests[0][0].content, /as Sol with Rae/)
          assert(!JSON.stringify(requests).includes('observatory'))
          await click(page, 'Conversations')
          await page.getByText('New conversation', { exact: true }).first().click()
          await page.getByRole('heading', { name: 'The observatory' }).waitFor()
          await click(page, 'Conversations')
          await page.getByText('Arrival', { exact: true }).click()
          await expectMessage(page, 'Reply from Sol')
          await click(page, 'Prompts')
          assert.equal(await page.getByLabel('Character', { exact: true }).inputValue(), 'Sol')
        },
      )
    },
    async speech({ launch }) {
      const text = 'A distant chime moves through the trees'
      await launch(
        'speak',
        { audioMs: 2300, replies: [{ chunks: ['A distant chime ', 'moves through the trees'] }] },
        async (page, app, path) => {
          await ready(page)
          await click(page, 'Settings')
          await click(page, 'Voice')
          await page.getByLabel('Read replies aloud').check({ force: true })
          await shot(page, path('voice.png'))
          await click(page, 'Save settings')
          await panel(page, 'Settings').waitFor({ state: 'hidden' })
          await send(page, 'Listen')
          await page.waitForFunction(
            () => window.__hn.cue?.index >= 1 && window.__hn.scene.highlight >= 1,
          )
          await shot(page, path('speech.png'))
          await page.waitForFunction(
            () => window.__hn.playback.phase === 'idle' && !window.__hn.cue,
          )
          await expectMessage(page, text)
          await click(page, 'Speak message')
          await page.waitForFunction(() => !!window.__hn.cue)
          await click(page, 'Stop playback')
          await page.waitForFunction(
            () => window.__hn.playback.phase === 'idle' && !window.__hn.cue,
          )
        },
      )
    },
    async media({ launch, profile }) {
      const files = ['Distant shores.wav', 'Midnight.wav']
      for (const file of files) writeFileSync(join(profile, file), wave())
      await launch('media', { media: files }, async (page, app, path) => {
        await ready(page)
        await click(page, 'Media player')
        await click(page, 'Add files')
        await button(page, 'Pause').waitFor()
        await page.waitForFunction(() => {
          const a = window.__hn.decks().audio
          return a.output === 'running' && a.energy > 0 && a.time > 0.25
        })
        await shot(page, path('playlist.png'))
        await click(page, 'Next')
        await page.getByRole('heading', { name: 'Midnight.wav' }).waitFor()
        await click(page, 'Pause')
        await button(page, 'Play').waitFor()
        await click(page, 'Repeat off')
        await page.getByLabel('Playback speed').selectOption('1.25')
        await close(page)
        await click(page, 'Media player')
        await click(page, 'Close audio')
        await page.waitForFunction(() => {
          const a = window.__hn.decks().audio
          return a.output === 'suspended' && !a.buffered
        })
        await close(page)
        const clip = join(profile, 'Aurora.webm')
        await makeClip(page, clip)
        const client = await page.context().newCDPSession(page)
        const samples = []
        for (let i = 0; i < 5; i++) {
          const before = await page.evaluate(() => window.__hn.scene.videoFrames)
          // One real drop. Reopen the same track from the playlist after that.
          // Each fresh Playwright file input adds its own native DOM nodes.
          if (!i) await dropClip(page, clip)
          else await page.locator('.track button').filter({ hasText: 'Aurora.webm' }).click()
          await page.waitForFunction(
            (n) => window.__hn.scene.video && window.__hn.scene.videoFrames > n + 2,
            before,
          )
          if (!i) await click(page, 'Media player')
          await button(page, 'Close video').waitFor()
          if (!i) {
            await page.getByLabel('Video effect').selectOption('chroma')
            await shot(page, path('video.png'))
          }
          await click(page, 'Close video')
          await page.waitForFunction(() => !window.__hn.scene.video)
          // Compare the same two mounted deck views after each stop.
          await click(page, 'Audio')
          await click(page, 'Video')
          await page.waitForFunction(() => {
            const v = window.__hn.decks().video
            return v.output === 'suspended' && !v.buffered
          })
          const media = {
            ...(await readMedia(client)),
            audio: await page.evaluate(() => window.__hn.decks()),
          }
          assert.equal(media.videos.length, 1)
          const [video] = media.videos
          assert.ok(
            !video.playing &&
              !video.hasSource &&
              video.readyState === 0 &&
              video.networkState === 0,
          )
          samples.push(media)
        }
        writeFileSync(path('samples.json'), JSON.stringify(samples, null, 2))
        assert.ok(
          samples.at(-1).dom.jsEventListeners <= samples[0].dom.jsEventListeners,
          'Repeated playback retained listeners',
        )
        await close(page)
        await client.detach()
      })
      await launch('playlist', {}, async (page) => {
        await ready(page)
        const { audio, video } = await page.evaluate(() => window.presence.media())
        assert.deepEqual(
          audio.tracks.map((t) => t.name),
          files,
        )
        assert.equal(audio.progress.settings.rate, 1.25)
        assert.equal(audio.progress.settings.loop, 'all')
        assert.equal(video.tracks.length, 1)
        assert.equal(video.progress.playing, false)
      })
    },
  }
}
// A locally encoded moving pattern gives Chromium actual frames to decode,
// without an external binary, checked-in media or camera permissions.
async function makeClip(page, path) {
  const bytes = await page.evaluate(async () => {
    const canvas = document.createElement('canvas')
    canvas.width = 160
    canvas.height = 96
    const ctx = canvas.getContext('2d')
    const stream = canvas.captureStream(30)
    const recorder = new MediaRecorder(stream, { mimeType: 'video/webm;codecs=vp8' })
    const data = []
    recorder.ondataavailable = (e) => data.push(e.data)
    const stopped = new Promise((resolve, reject) => {
      recorder.onstop = resolve
      recorder.onerror = reject
    })
    try {
      recorder.start()
      for (let frame = 0; frame < 90; frame++) {
        await new Promise(requestAnimationFrame)
        ctx.fillStyle = frame % 2 ? '#2567bd' : '#07795b'
        ctx.fillRect(0, 0, 160, 96)
        ctx.fillStyle = 'white'
        ctx.fillRect(frame, 18, 48, 60)
      }
      recorder.stop()
      await stopped
      return Array.from(new Uint8Array(await new Blob(data).arrayBuffer()))
    } finally {
      for (const track of stream.getTracks()) track.stop()
    }
  })
  assert.ok(bytes.length > 0)
  writeFileSync(path, Buffer.from(bytes))
}

async function dropClip(page, path) {
  // Give the drop a real disk-backed File so Electron resolves the native path.
  const input = await page.evaluateHandle(() => document.createElement('input'))
  try {
    await input.evaluate((element) => (element.type = 'file'))
    await input.setInputFiles(path)
    await page
      .locator('canvas')
      .first()
      .evaluate((canvas, fileInput) => {
        const dataTransfer = new DataTransfer()
        dataTransfer.items.add(fileInput.files[0])
        canvas.dispatchEvent(
          new DragEvent('drop', { dataTransfer, bubbles: true, cancelable: true }),
        )
      }, input)
  } finally {
    await input.dispose()
  }
}

// The player uses a detached video element. A DOM node count alone would
// miss a decoder still playing or holding a source after the player closes.
async function readMedia(client) {
  await client.send('HeapProfiler.collectGarbage')
  const objectGroup = 'video-sample'
  try {
    const { result } = await client.send('Runtime.evaluate', {
      expression: 'HTMLVideoElement.prototype',
      objectGroup,
    })
    const { objects } = await client.send('Runtime.queryObjects', {
      prototypeObjectId: result.objectId,
      objectGroup,
    })
    const reading = await client.send('Runtime.callFunctionOn', {
      objectId: objects.objectId,
      returnByValue: true,
      functionDeclaration: `function () { return this.map(v => ({
        playing: !v.paused, hasSource: !!(v.src || v.srcObject),
        currentSrc:v.currentSrc, networkState:v.networkState, readyState:v.readyState, connected:v.isConnected,
      })) }`,
    })
    assert.ok(Array.isArray(reading.result.value))
    const dom = await client.send('Memory.getDOMCounters')
    return { videos: reading.result.value, dom }
  } finally {
    await client.send('Runtime.releaseObjectGroup', { objectGroup })
  }
}
