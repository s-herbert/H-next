import { randomUUID, createHash } from 'node:crypto'
import { stat } from 'node:fs/promises'
import { basename, extname } from 'node:path'
import type { Database } from '../database'
import type { MediaRef } from '../../shared/chat'
import {
  initialProgress,
  progressSchema,
  type Progress,
  type Kind,
  type Track,
  type MediaState,
  type MediaEvent,
  type PlayerCommand,
  type PlayerReply,
} from '../../shared/media'
import { serve } from './range'
import { abortable } from '../generation/tools'

const formats: Record<string, string> = {
  '.mp3': 'audio/mpeg',
  '.wav': 'audio/wav',
  '.m4a': 'audio/mp4',
  '.ogg': 'audio/ogg',
  '.opus': 'audio/ogg',
  '.flac': 'audio/flac',
  '.aac': 'audio/aac',
  '.mp4': 'video/mp4',
  '.m4v': 'video/mp4',
  '.webm': 'video/webm',
  '.mov': 'video/quicktime',
  '.ogv': 'video/ogg',
  '.mkv': 'video/x-matroska',
}
export const extensions = Object.keys(formats).map((s) => s.slice(1))
type Source = Track & { path: string; mime: string }
const publicTrack = ({ id, name, kind }: Source) => ({ id, name, kind })

export class Media {
  private tracks: Source[]
  private progress: Record<Kind, Progress>
  private held = false
  private lastSaved = new Map<Kind, number>()
  private inflight = new Map<string, (reply: PlayerReply) => void>()
  constructor(
    private readonly db: Database,
    private readonly emit: (event: MediaEvent) => void,
  ) {
    this.tracks = db.read('playlist', [])
    const load = (kind: Kind) => {
      const state = progressSchema.safeParse(db.read('position.' + kind, null))
      return state.success ? { ...state.data, playing: false } : initialProgress(kind)
    }
    this.progress = { audio: load('audio'), video: load('video') }
  }
  state(): MediaState {
    const deck = (kind: Kind) => ({
      progress: this.progress[kind],
      tracks: this.tracks.filter((t) => t.kind === kind).map(publicTrack),
    })
    return { audio: deck('audio'), video: deck('video') }
  }
  private save(start?: Track) {
    if (!this.held) this.db.write('playlist', this.tracks)
    this.emit({ kind: 'playlist', media: this.state(), start })
  }
  async add(paths: string[]) {
    const added: Source[] = []
    for (const path of paths.slice(0, 500)) {
      const ext = extname(path).toLowerCase()
      const mime = formats[ext]
      if (!mime || !(await stat(path).catch(() => null))?.isFile()) continue
      const existing = this.tracks.find((t) => t.path === path)
      const track = existing ?? {
        path,
        id: randomUUID(),
        kind: mime.startsWith('audio') ? ('audio' as const) : ('video' as const),
        name: basename(path),
        mime,
      }
      if (!existing) this.tracks.push(track)
      added.push(track)
    }
    if (!added.length) throw Error('Choose a supported local audio or video file')
    this.save(publicTrack(added[0]))
    return added.length
  }
  reorder(id: string, before: string) {
    const source = this.tracks.find((t) => t.id === id)
    if (
      !source ||
      id === before ||
      !this.tracks.some((t) => t.id === before && t.kind === source.kind)
    )
      return
    this.tracks = this.tracks.filter((t) => t.id !== id)
    this.tracks.splice(
      this.tracks.findIndex((t) => t.id === before),
      0,
      source,
    )
    this.save()
  }
  remove(id: string) {
    const source = this.tracks.find((t) => t.id === id)
    if (!source) return
    this.tracks = this.tracks.filter((t) => t.id !== id)
    if (this.progress[source.kind].id === id) {
      this.record(
        { ...initialProgress(source.kind), settings: this.progress[source.kind].settings },
        true,
      )
    }
    this.save()
  }
  // Avoid blocking a synchronous connection on the import worker’s write lock.
  holdWrites(hold: boolean) {
    this.held = hold
    if (!hold)
      this.db.transaction(() => {
        this.db.write('playlist', this.tracks)
        for (const p of Object.values(this.progress)) this.record(p, true)
      })
  }
  record(p: Progress, force = false) {
    if (p.id && !this.tracks.some((t) => t.kind === p.kind && t.id === p.id)) return
    const last = this.progress[p.kind]
    this.progress[p.kind] = p
    if (this.held) return
    if (
      force ||
      last.id !== p.id ||
      last.playing !== p.playing ||
      Date.now() - (this.lastSaved.get(p.kind) ?? 0) > 4000
    ) {
      this.db.write('position.' + p.kind, p)
      this.lastSaved.set(p.kind, Date.now())
    }
  }
  context() {
    const variables: Record<string, string> = {}
    for (const state of Object.values(this.progress)) {
      const name = this.tracks.find((t) => t.id === state.id)?.name ?? ''
      variables[state.kind + '.title'] = name
      variables[state.kind + '.status'] = name
        ? `${state.playing ? 'playing' : 'paused'} | ${name} | ${state.time.toFixed(1)} / ${state.duration.toFixed(1)} s`
        : 'off'
      variables[state.kind + '.time'] = state.time.toFixed(1)
    }
    return variables
  }
  reply(reply: PlayerReply) {
    this.inflight.get(reply.id)?.(reply)
  }
  async control(deck: Kind, command: PlayerCommand, signal: AbortSignal) {
    const id = randomUUID()
    signal.throwIfAborted()
    try {
      const completion = new Promise<PlayerReply>((resolve) => this.inflight.set(id, resolve))
      this.emit({ kind: 'control', deck, id, command })
      const reply = await abortable(
        completion,
        AbortSignal.any([signal, AbortSignal.timeout(8000)]),
      )
      if (reply.error) throw Error(reply.error)
      return reply.frame
    } finally {
      this.inflight.delete(id)
    }
  }
  async route(request: Request) {
    const url = new URL(request.url)
    const id = url.pathname.slice(1)
    if (url.hostname !== 'local' || !['HEAD', 'GET'].includes(request.method))
      return new Response(null, { status: 403 })
    try {
      const source = this.tracks.find((t) => t.id === id)
      if (source) return await serve(source.path, source.mime, request)
      if (/^[a-f0-9]{64}$/.test(id)) {
        const image = this.db.get<{ bytes: Uint8Array; mime: string }>(
          'SELECT bytes,mime FROM images WHERE id=?',
          id,
        )
        if (image)
          return new Response(request.method === 'HEAD' ? null : new Uint8Array(image.bytes), {
            headers: {
              'content-type': image.mime,
              'X-Content-Type-Options': 'nosniff',
              'access-control-allow-origin': '*',
            },
          })
      }
    } catch {
      /* Hide full paths from the renderer. */
    }
    return new Response(null, { status: 404 })
  }
  image(bytes: Uint8Array, name: string): MediaRef {
    if (bytes.length > 8 * 1024 * 1024) throw Error('Choose an image up to 8 MiB')
    const data = Buffer.from(bytes)
    const mime =
      data[0] === 255 && data[1] === 216 && data[2] === 255
        ? 'image/jpeg'
        : data.toString('hex', 0, 8) === '89504e470d0a1a0a'
          ? 'image/png'
          : data.toString('ascii', 0, 4) === 'RIFF' && data.toString('ascii', 8, 12) === 'WEBP'
            ? 'image/webp'
            : ''
    if (!mime) throw Error('Choose a PNG, JPEG or WebP image')
    const id = createHash('sha256').update(data).digest('hex')
    this.db.run('INSERT OR IGNORE INTO images(id,mime,bytes) VALUES(?,?,?)', id, mime, data)
    return { id, mime, name: basename(name) }
  }
  discardUnused(id?: string) {
    // A cancelled turn can end after an image was staged and before its message was committed.
    const condition = id ? 'id=? AND ' : ''
    this.db.run(
      `DELETE FROM images WHERE ${condition}NOT EXISTS (
        SELECT 1 FROM messages WHERE image IS NOT NULL AND json_extract(image,'$.id')=images.id
      )`,
      ...(id ? [id] : []),
    )
  }
  encode(image: MediaRef) {
    const row = this.db.get<{ bytes: Uint8Array }>('SELECT bytes FROM images WHERE id=?', image.id)
    if (!row) throw Error('Attachment missing')
    return Buffer.from(row.bytes).toString('base64')
  }
  close() {
    this.detach()
  }
  detach() {
    for (const p of Object.values(this.progress)) this.record({ ...p, playing: false }, true)
    for (const [id, done] of this.inflight) done({ id, error: 'Media closed' })
    this.inflight.clear()
  }
}
