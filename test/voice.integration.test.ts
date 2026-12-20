import { SpeechCache } from '../src/main/playback/cache'
import { Voices, BridgeSpeech, wav } from '../src/main/playback/voices'
import { defaults, type SpeechSettings } from '../src/shared/settings'
import { onDisk } from './disk'
import { join } from 'node:path'
const signal = new AbortController().signal
const settings: SpeechSettings = { ...defaults.speech, engine: 'elevenlabs', voice: 'test' }

it('reopens cached speech and normalized word timing without a second synthesis', () =>
  onDisk(async (d) => {
    const path = join(d.dir, 'voice.sqlite')
    const cache = new SpeechCache(path)
    const transport = jest.fn(async () =>
      Response.json({
        audio_base64: 'YWJj',
        normalized_alignment: {
          characters: ['a', 'b', ' ', 'c'],
          character_start_times_seconds: [0, 0.1, 0.2, 0.3],
          character_end_times_seconds: [0.1, 0.2, 0.3, 0.4],
        },
      }),
    )
    const service = new Voices(cache, () => 'fixture', transport)
    const first = await service.prepare('ab c', settings, signal)
    expect(first).toMatchObject({
      kind: 'audio',
      alignment: [
        { text: 'ab', start: 0, end: 0.2 },
        { text: 'c', start: 0.3, end: 0.4 },
      ],
    })
    cache.close()
    const reopened = new SpeechCache(path)
    const next = new Voices(reopened, () => '', transport)
    const second = await next.prepare('ab c', settings, signal)
    expect(second).toMatchObject({ kind: 'audio', mime: 'audio/mpeg' })
    expect(second.kind === 'audio' && [...second.bytes]).toEqual([97, 98, 99])
    expect(transport).toHaveBeenCalledTimes(1)
    reopened.clear()
    await expect(next.prepare('ab c', settings, signal)).rejects.toThrow('ElevenLabs key')
    reopened.close()
  }))
it('limits retained bytes and purges old audio', () => {
  const cache = new SpeechCache(':memory:', 8)
  for (let i = 0; i < 5; i++)
    cache.put(String(i), { kind: 'audio', bytes: new Uint8Array(4), mime: 'audio/wav' })
  expect(cache.get('0')).toBeUndefined()
  expect(cache.get('2')).toBeUndefined()
  expect(cache.get('4')).toBeDefined()
  cache.close()
})
it('wraps PCM and requests timestamped dictation with user vocabulary', async () => {
  const sound = wav(new Uint8Array([1, 0, 2, 0]), 16000)
  expect(sound.readUInt32LE(24)).toBe(16000)
  expect(sound.readUInt32LE(40)).toBe(4)
  const cache = new SpeechCache(':memory:')
  const voice = new Voices(
    cache,
    () => 'fixture',
    async (url) => {
      if (String(url).includes('generateContent'))
        return Response.json({
          candidates: [
            {
              content: {
                parts: [{ inlineData: { mimeType: 'audio/L16;rate=24000', data: 'AAAAAA==' } }],
              },
            },
          ],
        })
      expect(new URL(String(url)).searchParams.getAll('keyterm')).toEqual(['Mara', 'Sky'])
      return Response.json({ results: { channels: [{ alternatives: [{ transcript: 'Hello' }] }] } })
    },
  )
  expect(await voice.prepare('abc', { ...settings, engine: 'gemini' }, signal)).toMatchObject({
    kind: 'audio',
    mime: 'audio/wav',
  })
  expect(
    await voice.transcribe(
      new Uint8Array([1]),
      { ...settings, vocabulary: ['Mara', 'Sky'] },
      signal,
    ),
  ).toBe('Hello')
  cache.close()
})
it('only settles a matching acknowledgement and times out a lost renderer', async () => {
  const send = jest.fn()
  const bridge = new BridgeSpeech(
    async () => ({ kind: 'system', voice: '' }),
    send,
    () => 15,
  )
  const req = {
    id: '1',
    messageId: 'm',
    start: 0,
    text: 'hello',
    volume: 1,
    rate: 1,
    audio: { kind: 'system' as const, voice: '' },
  }
  const wait = bridge.play(req, signal)
  bridge.ack('stale')
  await expect(wait).rejects.toThrow('timed out')
  expect(send).toHaveBeenLastCalledWith({ stop: '1' })
  const next = bridge.play({ ...req, id: '2' }, signal)
  bridge.ack('1', 'late')
  bridge.ack('2')
  await next
})
