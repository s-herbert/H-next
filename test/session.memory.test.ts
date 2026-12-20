import { mkdirSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { performance } from 'node:perf_hooks'
import { onDisk } from './disk'
import { setup } from './services'
import { materialize } from '../src/main/chat/repository'
import { Lane } from '../src/main/playback/lane'
import { SpeechCache } from '../src/main/playback/cache'
import { Voices } from '../src/main/playback/voices'
import { defaults } from '../src/shared/settings'

const afterTick = () => new Promise((resolve) => setImmediate(resolve))
const samples: Record<string, unknown> = {}
const profile = async (retired: WeakRef<object>[]) => {
  await afterTick()
  globalThis.gc?.()
  const { rss, heapUsed, arrayBuffers } = process.memoryUsage()
  const reachable = globalThis.gc ? retired.filter((ref) => ref.deref()).length : null
  return { operations: retired.length, reachable, heapUsed, arrayBuffers, rss }
}
const stats = (ms: number[]) => {
  const sorted = [...ms].sort((a, b) => a - b)
  return {
    medianMs: sorted[Math.floor(sorted.length / 2)],
    p95Ms: sorted[Math.floor(sorted.length * 0.95)],
  }
}
afterAll(() => {
  mkdirSync('artifacts/perf', { recursive: true })
  const details = {
    node: process.version,
    platform: process.platform,
    arch: process.arch,
    forcedGC: !!globalThis.gc,
    ...samples,
  }
  writeFileSync('artifacts/perf/churn.json', JSON.stringify(details, null, 2) + '\n')
})

it('switches stories and sends 100 times without retaining past trees or mixing branch context', () =>
  onDisk(async (disk) => {
    const s = setup(disk)
    const { chat } = s
    const size = 1250
    const ids = ['river', 'sky']
    for (const id of ids) {
      const rows = Array.from({ length: size }, (_, i) =>
        materialize({
          id: id + i,
          parentMessageId: i ? id + (i - 1) : undefined,
          role: i % 2 ? 'assistant' : 'user',
          content: id + ' • ' + i,
        }),
      )
      chat.import({ ...chat.current, id, activeId: rows.at(-1)!.id }, rows)
    }
    const retired: WeakRef<object>[] = []
    const memory = []
    const open: number[] = [],
      send: number[] = []
    for (let i = 0; i < 100; i++) {
      const id = ids[i % 2]
      retired.push(new WeakRef(chat.tree))
      const begin = performance.now()
      chat.open(id)
      const opened = performance.now()
      open.push(opened - begin)
      expect(chat.tree.byId.size).toBe(size + 2 * Math.floor(i / 2))
      s.model.scripts.push({ chunks: [id + ' reply ' + i] })
      await s.turns.run({ type: 'send', text: id + ' request ' + i })
      send.push(performance.now() - opened)
      const prompt = s.model.requests.pop()!
      expect(prompt).toHaveLength(120)
      expect(prompt.every((m) => m.content.startsWith(id))).toBe(true)
      s.events.length = s.model.offered.length = 0
      if ((i + 1) % 25 === 0) memory.push(await profile(retired))
    }
    samples.conversations = {
      initialMessagesEach: size,
      open: stats(open),
      send: stats(send),
      memory,
    }
    expect(chat.search('request 99').map((row) => row.conversationId)).toEqual(['sky'])
    expect(disk.restart().history()).toHaveLength(size + 100)
    if (globalThis.gc) expect(memory.at(-1)!.reachable).toBeLessThanOrEqual(1)
  }))

it.each([true, false])(
  'replays 100 cached clips and releases audio buffers with streaming %s',
  (stream) =>
    onDisk(async (disk) => {
      const cache = new SpeechCache(join(disk.dir, 'speech.sqlite'))
      const audioBytes = 128 * 1024
      const settings = {
        ...defaults.speech,
        engine: 'elevenlabs' as const,
        voice: 'fixture',
        stream,
      }
      let requests = 0
      const voices = new Voices(
        cache,
        () => 'fixture',
        async () => {
          requests++
          return Response.json({ audio_base64: Buffer.alloc(audioBytes, 1).toString('base64') })
        },
      )
      const retired: WeakRef<object>[] = []
      const lane = new Lane({
        prepare: voices.prepare.bind(voices),
        play: async ({ audio }) => {
          if (audio.kind !== 'audio' || audio.bytes.length !== audioBytes)
            throw Error('Wrong cached clip')
          retired.push(new WeakRef(audio.bytes))
        },
      })
      try {
        await voices.prepare('One note.', settings, new AbortController().signal)
        expect(requests).toBe(1)
        const memory = [],
          elapsed = []
        for (let i = 0; i < 100; i++) {
          const before = performance.now()
          expect(await lane.say('m' + i, 'One note.', settings)).toBe('complete')
          elapsed.push(performance.now() - before)
          if ((i + 1) % 25 === 0) memory.push(await profile(retired))
        }
        samples[stream ? 'streamed' : 'whole'] = {
          audioBytes,
          requests,
          cacheHits: retired.length,
          ...stats(elapsed),
          memory,
        }
        expect(requests).toBe(1)
        expect(retired).toHaveLength(100)
        expect(lane.state).toMatchObject({ phase: 'idle', waiting: 0, queue: [] })
        if (globalThis.gc) expect(memory.at(-1)!.reachable).toBeLessThanOrEqual(1)
      } finally {
        lane.stop()
        cache.close()
      }
    }),
)
