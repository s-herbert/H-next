import { onDisk } from './disk'
import { materialize } from '../src/main/chat/repository'
import { performance } from 'node:perf_hooks'
import { mkdirSync, writeFileSync } from 'node:fs'

it('iterates a deep history, changes one message and does no search work on branch or plugin writes', () =>
  onDisk((d) => {
    const n = 12000
    const rows = Array.from({ length: n }, (_, index) =>
      materialize({
        id: String(index + 1),
        parentMessageId: index ? String(index) : undefined,
        role: index % 2 ? 'assistant' : 'user',
        content: 'Message ' + (index + 1),
      }),
    )
    const begin = performance.now()
    d.chat.import({ ...d.chat.current, id: 'deep', activeId: String(n) }, rows)
    const loaded = performance.now()
    const chat = d.restart()
    const opened = performance.now()
    expect(chat.history()).toHaveLength(n)
    const walked = performance.now()
    const changes = () => chat.db.get<{ n: number }>('SELECT total_changes() AS n')!.n
    const n0 = changes()
    chat.select('1')
    const n1 = changes()
    chat.savePluginData('example', 'deep', { foo: 'bar' }, '2')
    const n2 = changes()
    chat.patch('7', { content: 'Just the seventh text' })
    const n3 = changes()
    expect(n1 - n0).toBe(1)
    expect(n2 - n1).toBe(1)
    expect(n3 - n2).toBeLessThan(40)
    expect(chat.search('seventh').map((hit) => hit.messageId)).toEqual(['7'])
    expect(chat.db.get('SELECT count(*) AS n FROM search_index')).toMatchObject({ n })
    expect(
      chat.db.get('SELECT count(*) AS n FROM search_index WHERE content=?', 'Message 7'),
    ).toMatchObject({ n: 0 })
    chat.db.run("INSERT INTO search_index(search_index) VALUES('integrity-check')")
    const metrics = {
      messages: n,
      importMs: loaded - begin,
      restartMs: opened - loaded,
      walkMs: walked - opened,
      sqliteChanges: { branch: n1 - n0, plugin: n2 - n1, editIncludingFtsInternals: n3 - n2 },
    }
    mkdirSync('artifacts/perf', { recursive: true })
    writeFileSync('artifacts/perf/last.json', JSON.stringify(metrics, null, 2))
    chat.removeConversation('deep')
    expect(chat.db.get('SELECT count(*) AS n FROM search_index')).toMatchObject({ n: 0 })
  }))
