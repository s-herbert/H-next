import { createHash } from 'node:crypto'
import type { SpeechSettings, Credential } from '../../shared/settings'
import type { PreparedSpeech, SpeechRequest, TimedText } from '../../shared/playback'
import { array, object, str, num, requireOk, requestSignal } from '../providers/http'
import type { SpeechCache } from './cache'
import type { SpeechBackend } from './lane'

export function wav(samples: Uint8Array, rate = 24000) {
  const header = Buffer.alloc(44)
  header.write('RIFF')
  header.writeUInt32LE(36 + samples.length, 4)
  header.write('WAVEfmt ', 8)
  header.writeUInt32LE(16, 16)
  header.writeUInt16LE(1, 20)
  header.writeUInt16LE(1, 22)
  header.writeUInt32LE(rate, 24)
  header.writeUInt32LE(rate * 2, 28)
  header.writeUInt16LE(2, 32)
  header.writeUInt16LE(16, 34)
  header.write('data', 36)
  header.writeUInt32LE(samples.length, 40)
  return Buffer.concat([header, samples])
}
export function alignment(raw: unknown): TimedText[] | undefined {
  const {
    characters,
    character_start_times_seconds: start,
    character_end_times_seconds: end,
  } = object(raw)
  if (!Array.isArray(characters) || !Array.isArray(start) || !Array.isArray(end)) return
  const words: TimedText[] = []
  let word: TimedText | undefined
  for (let i = 0; i < characters.length; i++) {
    const c = str(characters[i])
    if (!c.trim()) {
      word = undefined
      continue
    }
    if (!word) {
      word = { text: '', start: num(start[i]), end: 0 }
      words.push(word)
    }
    word.text += c
    word.end = num(end[i])
  }
  return words.at(-1)?.end ? words : undefined
}
type Key = (id: Credential) => string
export class Voices {
  constructor(
    private readonly cache: SpeechCache,
    private readonly secret: Key,
    private readonly transport: typeof fetch = fetch,
  ) {}
  async prepare(text: string, s: SpeechSettings, signal: AbortSignal): Promise<PreparedSpeech> {
    if (s.engine === 'system') return { kind: 'system', voice: s.voice }
    const key = createHash('sha256')
      .update(JSON.stringify([s.engine, s.voice, s.model, text]))
      .digest('hex')
    const cached = this.cache.get(key)
    if (cached) return cached
    const sound =
      s.engine === 'elevenlabs'
        ? await this.eleven(text, s, signal)
        : await this.google(text, s, signal)
    signal.throwIfAborted()
    if (!sound.bytes.length) throw Error('No speech audio returned')
    this.cache.put(key, sound)
    return sound
  }
  private async eleven(text: string, s: SpeechSettings, signal: AbortSignal) {
    const key = this.secret('elevenlabs')
    if (!key || !s.voice.trim()) throw Error('Add an ElevenLabs key and voice ID in Settings')
    const response = await this.transport(
      'https://api.elevenlabs.io/v1/text-to-speech/' +
        encodeURIComponent(s.voice.trim()) +
        '/with-timestamps',
      {
        method: 'POST',
        signal: requestSignal(signal, 90000),
        redirect: 'error',
        headers: { 'xi-api-key': key, 'content-type': 'application/json' },
        body: JSON.stringify({ text, model_id: s.model || 'eleven_multilingual_v2' }),
      },
    )
    requireOk(response, 'ElevenLabs')
    const data = object(await response.json())
    return {
      kind: 'audio' as const,
      mime: 'audio/mpeg',
      bytes: Buffer.from(str(data.audio_base64), 'base64'),
      alignment: alignment(data.normalized_alignment ?? data.alignment),
    }
  }
  private async google(text: string, s: SpeechSettings, signal: AbortSignal) {
    const key = this.secret('gemini-voice')
    if (!key) throw Error('Add a Gemini voice key in Settings')
    const model = encodeURIComponent(s.model || 'gemini-2.5-pro-preview-tts')
    const response = await this.transport(
      'https://generativelanguage.googleapis.com/v1beta/models/' + model + ':generateContent',
      {
        method: 'POST',
        signal: requestSignal(signal, 90000),
        redirect: 'error',
        headers: { 'x-goog-api-key': key, 'content-type': 'application/json' },
        body: JSON.stringify({
          contents: [{ parts: [{ text }] }],
          generationConfig: {
            responseModalities: ['AUDIO'],
            speechConfig: {
              voiceConfig: { prebuiltVoiceConfig: { voiceName: s.voice || 'Leda' } },
            },
          },
        }),
      },
    )
    requireOk(response, 'Gemini voice')
    const data = object(await response.json())
    const audio = object(array(object(array(data.candidates)[0]?.content).parts)[0]?.inlineData)
    if (!audio.data) throw Error('No speech data returned')
    const rate = Number(str(audio.mimeType).match(/rate=(\d+)/)?.[1] ?? 24000)
    return {
      kind: 'audio' as const,
      mime: 'audio/wav',
      bytes: wav(Buffer.from(str(audio.data), 'base64'), rate),
    }
  }
  async transcribe(bytes: Uint8Array, s: SpeechSettings, signal: AbortSignal) {
    const key = this.secret('deepgram')
    if (!key) throw Error('Add a Deepgram key in Settings before dictation')
    if (!bytes.length || bytes.length > 12 * 1024 * 1024) throw Error('Record a shorter message')
    const params = new URLSearchParams({ model: s.sttModel, smart_format: 'true' })
    for (const word of s.vocabulary)
      params.append(s.sttModel.startsWith('nova-3') ? 'keyterm' : 'keywords', word)
    const response = await this.transport('https://api.deepgram.com/v1/listen?' + params, {
      method: 'POST',
      signal: requestSignal(signal, 60000),
      redirect: 'error',
      headers: { authorization: 'Token ' + key, 'content-type': 'audio/webm' },
      body: new Uint8Array(bytes),
    })
    requireOk(response, 'Deepgram')
    const result = object(object(await response.json()).results)
    const text = str(array(array(result.channels)[0]?.alternatives)[0]?.transcript)
    if (!text) throw Error('No speech recognized')
    return text
  }
}

/** A renderer only acknowledges its own current request. Stop and timeouts release the wait. */
export class BridgeSpeech implements SpeechBackend {
  private current?: { id: string; settle: (error?: string) => void }
  constructor(
    readonly prepare: SpeechBackend['prepare'],
    private readonly send: (audio: SpeechRequest | { stop: string }) => void,
    private readonly timeout = (request: SpeechRequest) =>
      Math.max(30000, (request.text.length * 340) / request.rate),
  ) {}
  play(request: SpeechRequest, signal: AbortSignal) {
    return new Promise<void>((resolve, reject) => {
      const settle = (error?: string) => {
        if (this.current?.id !== request.id) return
        this.current = undefined
        clearTimeout(timer)
        signal.removeEventListener('abort', abort)
        if (error) {
          reject(Error(error))
          this.send({ stop: request.id })
        } else resolve()
      }
      const abort = () => settle('Playback cancelled')
      const timer = setTimeout(
        () => settle('Playback acknowledgement timed out'),
        this.timeout(request),
      )
      this.current = { id: request.id, settle }
      if (signal.aborted) {
        abort()
        return
      }
      signal.addEventListener('abort', abort, { once: true })
      try {
        this.send(request)
      } catch {
        settle('Playback renderer unavailable')
      }
    })
  }
  ack(id: string, error?: string) {
    if (this.current?.id === id) this.current.settle(error)
  }
}
