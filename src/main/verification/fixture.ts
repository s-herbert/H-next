import { join, basename } from 'node:path'
import type { Script } from './scripted'
import { wav } from '../playback/voices'
import type { PreparedSpeech } from '../../shared/playback'
export type Fixture = {
  replies?: Script[]
  audioMs?: number
  media?: string[]
  source?: string
  destination?: string
  plugin?: string
  demo?: boolean
  loopbackPort?: number
}

// Verification never contacts a configured provider. Only a temporary
// fixture can receive a keyless POST at this one loopback path.
export function verificationTransport(port?: number): typeof fetch {
  return async (input, init) => {
    if (
      typeof port !== 'number' ||
      !Number.isInteger(port) ||
      port < 1024 ||
      port > 65535 ||
      input !== `http://127.0.0.1:${port}/v1/chat/completions` ||
      init?.method !== 'POST' ||
      new Headers(init.headers).has('authorization')
    )
      throw Error('Offline only')
    return fetch(input, { ...init, redirect: 'error' })
  }
}

export function fixturePath(profile: string, leaf: string) {
  if (!leaf || basename(leaf) !== leaf || leaf === '.' || leaf === '..')
    throw Error('Invalid fixture path')
  return join(profile, leaf)
}
export function sound(text: string, ms = 600): PreparedSpeech {
  const samples = Buffer.alloc(Math.floor(24 * ms) * 2)
  for (let i = 0; i < samples.length / 2; i++)
    samples.writeInt16LE(Math.round(200 * Math.sin(i * 0.12)), i * 2)
  const words = text.split(/\s+/)
  return {
    kind: 'audio',
    bytes: wav(samples),
    mime: 'audio/wav',
    alignment: words.map((word, i) => ({
      text: word,
      start: (ms * i) / words.length / 1000,
      end: (ms * (i + 1)) / words.length / 1000,
    })),
  }
}
