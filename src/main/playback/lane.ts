import { randomUUID } from 'node:crypto'
import type { SpeechSettings } from '../../shared/settings'
import type { Clip, PlaybackView, PreparedSpeech, SpeechRequest } from '../../shared/playback'
import { abortable } from '../generation/tools'

export interface SpeechBackend {
  prepare: (text: string, settings: SpeechSettings, signal: AbortSignal) => Promise<PreparedSpeech>
  play: (request: SpeechRequest, signal: AbortSignal) => Promise<void>
}
type End = 'complete' | 'cancelled' | 'speech-failed'
interface Entry {
  clip: Clip
  group: Batch
  prepared?: Promise<{ audio: PreparedSpeech } | { error: unknown }>
}
export function pronounce(text: string, s: SpeechSettings) {
  let result = text.replace(/\*{1,3}|_{2,3}|\x60/g, '')
  for (const pair of s.replacements) result = result.replaceAll(pair.from, () => pair.to)
  return result.trim()
}
const view = (e: Entry) => e.clip
export class Lane {
  private items: Entry[] = []
  private busy = false
  private playing = false
  private lastError?: string
  private readonly groups = new Set<Batch>()
  constructor(
    private readonly backend: SpeechBackend,
    private readonly update: (state: PlaybackView) => void = () => {},
  ) {}
  get state(): PlaybackView {
    const [first, ...queued] = this.items
    return {
      current: first?.clip,
      queue: queued.map(view),
      phase: !first ? 'idle' : this.playing ? 'playing' : 'preparing',
      error: this.lastError,
    }
  }
  private notify() {
    this.update(this.state)
  }
  batch(messageId: string, settings: SpeechSettings, signal?: AbortSignal) {
    const batch = new Batch(this, messageId, settings)
    this.groups.add(batch)
    const cancel = () => batch.terminate('cancelled')
    signal?.addEventListener('abort', cancel, { once: true })
    void batch.done.then(() => {
      signal?.removeEventListener('abort', cancel)
      this.groups.delete(batch)
    })
    if (signal?.aborted) cancel()
    return batch
  }
  say(messageId: string, text: string, settings: SpeechSettings) {
    const b = this.batch(messageId, settings)
    b.feed(text)
    return b.finish()
  }
  enqueue(entry: Entry) {
    if (!this.items.length) this.lastError = undefined
    this.items.push(entry)
    this.prefetch()
    this.notify()
    void this.drain()
  }
  private prefetch() {
    // At most the item being played and one successor own prepared audio.
    for (const item of this.items.slice(0, 2)) {
      if (item.prepared) continue
      const { clip, group } = item
      const signal = group.signal
      item.prepared = Promise.resolve()
        .then(() => {
          signal.throwIfAborted()
          return this.backend.prepare(clip.text, group.settings, signal)
        })
        .then(
          (audio) => ({ audio }),
          (error) => ({ error }),
        )
    }
  }
  private async drain() {
    if (this.busy) return
    this.busy = true
    try {
      while (this.items.length) {
        const current = this.items[0]
        const { clip, group } = current
        this.playing = false
        this.prefetch()
        this.notify()
        try {
          const prepared = await abortable(current.prepared!, group.signal)
          group.signal.throwIfAborted()
          if ('error' in prepared) throw prepared.error
          this.playing = true
          this.notify()
          const { rate, volume } = group.settings
          await abortable(
            this.backend.play({ ...clip, audio: prepared.audio, rate, volume }, group.signal),
            group.signal,
          )
          if (this.items[0] === current) this.items.shift()
          group.completeClip()
        } catch (error) {
          if (!group.signal.aborted) {
            this.lastError = error instanceof Error ? error.message : String(error)
            group.terminate('speech-failed')
          }
        }
      }
    } finally {
      this.busy = false
      this.playing = false
      this.notify()
    }
  }
  discard(group: Batch) {
    if (this.items[0]?.group === group) this.playing = false
    this.items = this.items.filter((i) => i.group !== group)
    this.prefetch()
    this.notify()
  }
  remove(id: string) {
    this.items.find((item) => item.clip.id === id)?.group.terminate('cancelled')
  }
  clear() {
    for (const group of new Set(this.items.slice(1).map((e) => e.group)))
      if (group !== this.items[0]?.group) group.terminate('cancelled')
  }
  stop() {
    for (const batch of [...this.groups]) batch.terminate('cancelled')
  }
}

class Batch {
  private controller = new AbortController()
  readonly signal = this.controller.signal
  private resolve!: (status: End) => void
  readonly done = new Promise<End>((r) => {
    this.resolve = r
  })
  private buffer = ''
  private start = 0
  private pending = 0
  private sealed = false
  constructor(
    private readonly lane: Lane,
    readonly messageId: string,
    readonly settings: SpeechSettings,
  ) {}
  feed(chunk: string) {
    if (this.sealed) return
    this.buffer += chunk
    // Keep abbreviations and punctuation across chunk boundaries where possible.
    if (this.settings.stream) {
      let cut: number
      while ((cut = this.boundary()) > 0) this.emit(cut)
    } else while (this.buffer.length > 2200) this.emit(this.split(2000))
  }
  private split(max: number) {
    return Math.max(this.buffer.lastIndexOf(' ', max), Math.floor(max * 0.75)) || max
  }
  private boundary() {
    const match = /[.!?…][”’"')*]*\s+|\n+/u.exec(this.buffer)
    if (match && match.index < 500) return match.index + match[0].length
    return this.buffer.length > 500 ? this.split(460) : -1
  }
  private emit(length: number) {
    const raw = this.buffer.slice(0, length),
      start = this.start
    this.start += length
    this.buffer = this.buffer.slice(length)
    const text = pronounce(raw, this.settings)
    if (!text) return
    this.pending++
    this.lane.enqueue({
      clip: { id: randomUUID(), messageId: this.messageId, text, start },
      group: this,
    })
  }
  finish() {
    if (!this.sealed) {
      if (this.buffer.length) this.emit(this.buffer.length)
      this.sealed = true
      if (!this.pending) this.resolve('complete')
    }
    return this.done
  }
  completeClip() {
    if (--this.pending === 0 && this.sealed) this.resolve('complete')
  }
  terminate(status: End) {
    if (this.signal.aborted) return
    this.sealed = true
    this.buffer = ''
    this.controller.abort()
    this.lane.discard(this)
    this.resolve(status)
  }
}
