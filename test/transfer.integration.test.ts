import { join } from 'node:path'
import { ingest } from '../src/main/chat/fileImport'
import { onDisk } from './disk'
import { exportJsonl, parseJsonl } from '../src/main/chat/sillyTavern'
import { writeFileSync } from 'node:fs'

it('streams JSONL across chunk and UTF-8 boundaries and commits on a separate connection', () =>
  onDisk(({ chat, file, dir }) => {
    const path = join(dir, 'Midnight.jsonl')
    const prefix = '\ufeff{"name":"Mira","mes":"'
    const head = 'm'.repeat(65535 - Buffer.byteLength(prefix))
    const text =
      prefix +
      head +
      '🌌"}\r\n' +
      JSON.stringify({ is_user: true, mes: 'Yes', name: 'Val' }) +
      '\n' +
      JSON.stringify({ name: 'Mira', mes: 'B', swipe_id: 1, swipes: ['A', 'B'] })
    writeFileSync(path, text)
    const previous = chat.current.id
    const row = ingest(file, path, () => {})
    expect(row).toMatchObject({ count: 3, swipes: 1 })
    expect(chat.current.id).toEqual(previous)
    chat.open(row.id)
    expect(chat.current).toMatchObject({ title: 'Midnight', user: 'Val', character: 'Mira' })
    expect(chat.history().map((m) => m.content)).toEqual([head + '🌌', 'Yes', 'B'])
    expect(parseJsonl(exportJsonl(chat).text).messages.map((m) => m.content)).toEqual([
      head + '🌌',
      'Yes',
      'A',
      'B',
    ])
  }))
it('an error after 1000 inserts rolls back chat, rows and search results', () =>
  onDisk(({ dir, file, chat }) => {
    const path = join(dir, 'broken.jsonl')
    writeFileSync(path, '{"mes":"disappear"}\n'.repeat(1000) + 'bad row')
    const progress: number[] = []
    expect(() =>
      ingest(file, path, (n) => {
        progress.push(n)
        expect(chat.list()).toHaveLength(1)
        expect(chat.search('disappear')).toHaveLength(0)
      }),
    ).toThrow(/line 1001/)
    expect(progress).toEqual([1000])
    expect(chat.list()).toHaveLength(1)
    expect(chat.search('disappear')).toHaveLength(0)
    writeFileSync(path, Buffer.from([0xf0, 0x28, 0x8c, 0xbc]))
    expect(() => ingest(file, path, () => {})).toThrow()
    expect(chat.list()).toHaveLength(1)
  }))
