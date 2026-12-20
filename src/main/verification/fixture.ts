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
