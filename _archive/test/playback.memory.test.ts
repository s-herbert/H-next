import { Lane, type SpeechBackend, pronounce } from '../src/main/playback/lane'
import { defaults } from '../src/shared/settings'
import { setup } from './services'
import { onDisk } from './disk'
const tick = () => new Promise<void>((resolve) => setImmediate(resolve))
const ready: SpeechBackend['prepare'] = async () => ({ kind: 'system', voice: '' })
const blocked: SpeechBackend['play'] = () => new Promise(() => {})
const calls = ['first', 'second'].map((id) => ({ id, name: 'echo', args: { label: id } }))

it('bounds prefetch to two clips and settles 100 queued batches without renderer acknowledgements', async () => {
  let prepared = 0
  const lane = new Lane({
    prepare: async () => {
      prepared++
      return { kind: 'audio', bytes: new Uint8Array(128 * 1024), mime: 'audio/wav' }
    },
    play: blocked,
  })
  const tasks = Array.from({ length: 100 }, (_, i) =>
    lane.say(String(i), 'line ' + i, defaults.speech),
  )
  await tick()
  expect(prepared).toBe(2)
  expect(lane.state.queue).toHaveLength(99)
  lane.stop()
  expect(await Promise.all(tasks)).toEqual(Array(100).fill('cancelled'))
  await tick()
  expect(lane.state).toMatchObject({ phase: 'idle', queue: [] })
  expect(prepared).toBe(2)
})
it('prefetch rejection is observed even when a blocked head is removed', async () => {
  const lane = new Lane({
    prepare: async (text) => {
      if (text === 'broken') throw Error('invalid speech')
      return { kind: 'system', voice: '' }
    },
    play: blocked,
  })
  const first = lane.say('1', 'first', defaults.speech)
  const second = lane.say('2', 'broken', defaults.speech)
  await tick()
  lane.remove(lane.state.current!.id)
  expect(await first).toBe('cancelled')
  expect(await second).toBe('speech-failed')
  expect(lane.state.error).toBe('invalid speech')
})
it('begins speaking before the last chunk, preserving pronunciation and order', async () => {
  const spoken: string[] = []
  const settings = {
    ...defaults.speech,
    replacements: [
      { from: 'Dr.', to: 'Doctor' },
      { from: 'cost', to: '$&' },
    ],
  }
  expect(pronounce('cost', settings)).toBe('$&')
  const lane = new Lane({
    prepare: ready,
    play: async (req) => {
      spoken.push(req.text)
    },
  })
  const batch = lane.batch('1', settings)
  batch.feed('Hello, **star**! T')
  await tick()
  expect(spoken).toEqual(['Hello, star!'])
  batch.feed('he sky is clear.')
  expect(await batch.finish()).toBe('complete')
  expect(spoken).toEqual(['Hello, star!', 'The sky is clear.'])
})
it.each(['remove', 'clear', 'speech-failed', 'stop'])(
  'releases deferred actions on %s',
  (operation) =>
    onDisk(async (disk) => {
      const s = setup(disk, {
        prepare: ready,
        play:
          operation === 'speech-failed'
            ? async () => {
                throw Error('failed')
              }
            : blocked,
      })
      s.settings.speech.auto = true
      const { turns, lane, actions, model, chat } = s
      const other =
        operation === 'clear' || operation === 'remove'
          ? lane.say('other', 'before', defaults.speech)
          : undefined
      model.scripts.push({ chunks: ['One. ', 'Two.'], toolCalls: calls })
      const turn = turns.run({ type: 'send', text: 'hello' })
      await tick()
      if (operation === 'remove') lane.remove(lane.state.queue[0].id)
      if (operation === 'clear') lane.clear()
      if (operation === 'stop') lane.stop()
      await turn
      if (other) {
        expect(lane.state.current?.messageId).toBe('other')
        lane.stop()
        expect(await other).toBe('cancelled')
      }
      expect(actions).toEqual([])
      expect(model.requests).toHaveLength(1)
      expect(chat.tree.children(chat.active!.id).map((m) => m.status)).toEqual([
        'skipped',
        'skipped',
      ])
      s.settings.speech.auto = false
      model.scripts.push({ chunks: ['Recovered'] })
      await turns.run({ type: 'send', text: 'next' })
      expect(chat.active?.content).toBe('Recovered')
      await s.close()
    }),
)
it('a reloaded owner cannot receive a stale action scheduled behind speech', () =>
  onDisk(async (disk) => {
    let ack!: () => void
    const s = setup(disk, {
      prepare: ready,
      play: () =>
        new Promise((resolve) => {
          ack = resolve
        }),
    })
    s.settings.speech.auto = true
    s.model.scripts.push({ chunks: ['Hello'], toolCalls: calls })
    const turn = s.turns.run({ type: 'send', text: 'hello' })
    await tick()
    s.dispose()
    s.tools.register({ ...s.echo })
    ack()
    await turn
    expect(s.actions).toEqual([])
    expect(s.chat.tree.children(s.active().id).map((r) => r.status)).toEqual(['skipped', 'skipped'])
    await s.close()
  }))

it.each(['clear', 'remove'])(
  'can %s later sentences without stopping the current one or firing its tools',
  async (operation) => {
    const spoken: string[] = [],
      acks: (() => void)[] = []
    const lane = new Lane({
      prepare: ready,
      play: ({ text }) =>
        new Promise((resolve) => {
          spoken.push(text)
          acks.push(resolve)
        }),
    })
    const batch = lane.batch('answer', defaults.speech)
    batch.feed('First. Second. Third. ')
    await tick()
    expect(lane.state.queue.map((c) => c.text)).toEqual(['Second.', 'Third.'])
    if (operation === 'clear') lane.clear()
    else lane.remove(lane.state.queue[0].id)
    expect(lane.state.current?.text).toEqual('First.')
    expect(lane.state.queue.map((c) => c.text)).toEqual(operation === 'clear' ? [] : ['Third.'])
    batch.feed('Last.')
    const result = batch.finish()
    acks.shift()!()
    await tick()
    while (acks.length) {
      acks.shift()!()
      await tick()
    }
    expect(await result).toBe('cancelled')
    expect(spoken).toEqual(operation === 'clear' ? ['First.'] : ['First.', 'Third.', 'Last.'])
    expect(lane.state.phase).toBe('idle')
  },
)
it('bounds queue snapshots during a burst and aborts a removed prefetch', async () => {
  const signals = new Map<string, AbortSignal>()
  const notifications: number[] = []
  const lane = new Lane(
    {
      prepare: async (text, settings, signal) => {
        signals.set(text, signal)
        return ready(text, settings, signal)
      },
      play: blocked,
    },
    (state) => notifications.push(state.queue.length),
  )
  const batch = lane.batch('burst', defaults.speech)
  batch.feed(Array.from({ length: 1500 }, (_, i) => i + '. ').join(''))
  const result = batch.finish()
  await tick()
  const removed = lane.state.queue[0]
  lane.remove(removed.id)
  await tick()
  expect(signals.get(removed.text)?.aborted).toBe(true)
  expect(lane.state.current?.text).toEqual('0.')
  expect(Math.max(...notifications)).toBeLessThanOrEqual(120)
  expect(notifications.length).toBeLessThan(12)
  lane.stop()
  await tick()
  expect(await result).toBe('cancelled')
  expect(lane.state.phase).toBe('idle')
})
