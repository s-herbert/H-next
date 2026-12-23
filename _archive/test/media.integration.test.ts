import { Conversations } from '../src/main/chat/conversations'
import { writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { onDisk } from './disk'
import { Media } from '../src/main/media/store'
import { byteRange } from '../src/main/media/range'
import { initialProgress, mediaUrl, type MediaEvent } from '../src/shared/media'
import { builtins } from '../src/main/media/tools'
import { defaults } from '../src/shared/settings'

it('keeps local paths private, honors ranges and revokes removed media', () =>
  onDisk(async ({ db, dir }) => {
    const events: MediaEvent[] = []
    const media = new Media(db, (e) => events.push(e))
    const path = join(dir, 'short.wav')
    writeFileSync(path, Buffer.from('0123456789'))
    await media.add([path, path, join(dir, 'not-a-song.txt')])
    expect(JSON.stringify(events)).not.toContain(dir)
    expect(media.state().audio.tracks).toHaveLength(1)
    const id = media.state().audio.tracks[0].id
    const request = (range: string) =>
      media.route(new Request(mediaUrl(id), { headers: { range } }))
    const partial = await request('bytes=4-7')
    expect(partial.status).toBe(206)
    expect(partial.headers.get('content-range')).toBe('bytes 4-7/10')
    expect(await partial.text()).toBe('4567')
    expect(await (await request('bytes=-3')).text()).toBe('789')
    expect((await request('bytes=10-')).status).toBe(416)
    expect((await media.route(new Request('hn-media://elsewhere/' + id))).status).toBe(403)
    media.record({ ...initialProgress('audio'), id, time: 3, playing: true })
    expect(media.context()['audio.status']).toContain('short.wav')
    media.remove(id)
    expect((await request('bytes=0-1')).status).toBe(404)
    expect(media.context()['audio.status']).toBe('off')
    media.close()
  }))
it.each(['bytes=-', 'bytes=2-1', 'bytes=0-1,2-3', 'items=5-', 'bytes=-0'])(
  'rejects unsupported range %s',
  (raw) => {
    expect(byteRange(raw, 20)).toBeUndefined()
  },
)
it('exposes frame sharing only on opt-in, with a separately validated tool', () =>
  onDisk(async ({ db }) => {
    const media = new Media(db, () => {})
    expect(builtins(media, defaults).map((t) => t.name)).not.toContain('inspect_video_frame')
    const config = { ...defaults, shareFrames: true }
    expect(builtins(media, config).map((t) => t.name)).toContain('inspect_video_frame')
    const control = builtins(media, config).find((t) => t.name === 'video_controls')!
    await expect(
      control.execute(
        { action: 'frame' },
        {
          conversationId: 'c',
          messageId: 'm',
          signal: new AbortController().signal,
          replay: false,
        },
      ),
    ).rejects.toThrow('Unsupported')
    expect(() => media.image(new Uint8Array([1]), 'fake.jpg')).toThrow()
    media.close()
  }))

it('reclaims an attachment when its final message or conversation is removed', () =>
  onDisk(async ({ db }) => {
    const media = new Media(db, () => {})
    const chat = new Conversations(db)
    const bytes = new Uint8Array([255, 216, 255, 0])
    const image = media.image(bytes, 'first.jpg')
    const first = chat.add({ role: 'user', content: 'First', speaker: 'You', image })
    const original = chat.current.id
    const other = chat.create('Other')
    chat.add({
      role: 'user',
      content: 'Second',
      speaker: 'You',
      image: media.image(bytes, 'second.jpg'),
    })
    media.discardUnused(image.id)
    chat.open(original)
    chat.delete(first.id)
    expect(media.encode(image)).toBe(Buffer.from(bytes).toString('base64'))
    chat.removeConversation(other.id)
    expect(() => media.encode(image)).toThrow('Attachment missing')
    const again = chat.add({
      role: 'user',
      content: 'Third',
      speaker: 'You',
      image: media.image(bytes, 'third.jpg'),
    })
    chat.delete(again.id)
    expect(() => media.encode(image)).toThrow('Attachment missing')
    media.image(bytes, 'cancelled.jpg')
    media.discardUnused(image.id)
    expect(() => media.encode(image)).toThrow('Attachment missing')
    media.close()
  }))
