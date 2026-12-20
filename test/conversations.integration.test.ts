import { onDisk } from './disk'
import { materialize } from '../src/main/chat/repository'

it('uses durable sibling replies and continues from the selected branch', () =>
  onDisk((d) => {
    const first = d.chat.begin('Hello', 'You', 'Mara')
    d.chat.patch(first.id, { content: 'A', status: 'complete' })
    const second = d.chat.retry(first.id)
    d.chat.patch(second.id, { content: 'B', status: 'complete' })
    const chat = d.restart()
    expect(chat.active?.id).toBe(second.id)
    expect(chat.tree.alternatives(second.id).map((m) => m.content)).toEqual(['A', 'B'])
    chat.swipe(second.id, -1)
    const next = chat.begin('Continue', 'You', 'Mara')
    chat.patch(next.id, { content: 'Next', status: 'complete' })
    expect(
      d
        .restart()
        .history()
        .map((m) => m.content),
    ).toEqual(['Hello', 'A', 'Continue', 'Next'])
    expect(d.chat.tree.children(second.id)).toHaveLength(0)
  }))

it('edits, hides, deletes and reparents only the selected turn', () =>
  onDisk((d) => {
    const { chat } = d
    const first = chat.begin('Question', 'You', 'Mara')
    chat.patch(first.id, { content: 'Violet', status: 'complete' })
    const second = chat.retry(first.id)
    chat.patch(second.id, { content: 'Indigo', status: 'complete' })
    const next = chat.begin('Next question', 'You', 'Mara')
    chat.patch(next.id, { content: 'Follow up', status: 'complete' })
    chat.patch(second.id, { hidden: true })
    expect(chat.search('indigo')).toEqual([])
    chat.delete(second.id)
    expect(chat.history().map((m) => m.content)).toEqual(['Question', 'Next question', 'Follow up'])
    expect(chat.search('VIOLET')[0].messageId).toBe(first.id)
    chat.delete(next.id)
    expect(chat.active?.content).toBe('Question')
    expect(chat.search('Next')).toEqual([])
    chat.select(first.id)
    chat.delete(first.id)
    expect(d.restart().history()).toEqual([])
    expect(d.chat.search('question')).toEqual([])
  }))

it('stores opaque arguments and plugin state per owner and scope', () =>
  onDisk((d) => {
    const m = d.chat.begin('Q', 'You', 'Mara')
    const args = { file_name: 'one', fileName: 'two', nested: [{ my_key: 1 }] }
    const call = { id: 'call', name: 'echo', args, replayable: true, owner: 'plugin' }
    d.chat.patch(m.id, { content: 'A', status: 'complete' }, [call])
    d.chat.result(m.id, call, 'done', 'complete')
    const id = d.chat.current.id
    d.chat.savePluginData('plugin', id, args, m.id)
    d.chat.savePluginData('plugin', id, 'conversation')
    d.chat.savePluginData('other', id, 0, m.id)
    const chat = d.restart()
    expect(chat.active?.toolCalls?.[0]).toMatchObject(call)
    expect(chat.history(undefined, true).map((m) => m.content)).toEqual(['Q', 'A', 'done'])
    expect(chat.pluginData('plugin', id, m.id)).toEqual(args)
    expect(chat.pluginData('other', id, m.id)).toBe(0)
    expect(chat.pluginData('plugin', id)).toBe('conversation')
    expect(chat.pluginData('plugin', 'wrong-chat', m.id)).toBeUndefined()
    expect(() => chat.savePluginData('plugin', 'wrong-chat', args, m.id)).toThrow()
    chat.delete(m.id)
    expect(chat.pluginData('plugin', id, m.id)).toBeUndefined()
    expect(chat.pluginData('plugin', id)).toBe('conversation')
    expect(chat.db.all('SELECT * FROM tool_calls')).toEqual([])
    expect(chat.tree.byId.size).toBe(0)
    chat.removeConversation(id)
    expect(chat.pluginData('plugin', id)).toBeUndefined()
    expect(chat.db.all('PRAGMA foreign_key_check')).toEqual([])
  }))

it('rejects cross-chat parents and invalid active pointers without partial imports or index entries', () =>
  onDisk((d) => {
    const m = d.chat.add({ role: 'user', content: 'visible' })
    const id = d.chat.current.id
    const item = materialize({ role: 'assistant', content: 'forbidden', parentMessageId: m.id })
    const info = { ...d.chat.current, id: 'new' }
    expect(() => d.chat.import({ ...info, activeId: item.id }, [item])).toThrow(/FOREIGN KEY/)
    expect(() => d.chat.import(info, [])).toThrow(/FOREIGN KEY/)
    expect(d.chat.search('forbidden')).toEqual([])
    expect(d.chat.list().map((r) => r.id)).toEqual([id])
    expect(d.restart().current.id).toBe(id)
  }))
it('recovers an interrupted stream and never overwrites the accepted prefix', () =>
  onDisk((d) => {
    const message = d.chat.begin('before', 'You', 'Mara')
    d.chat.patch(message.id, { content: 'partial' })
    expect(d.restart().active).toMatchObject({
      id: message.id,
      content: 'partial',
      status: 'interrupted',
    })
    expect(d.chat.search('part').map((r) => r.messageId)).toEqual([message.id])
  }))

it('keeps nested sidequests linked to a branch and updates a checkpoint in place', () =>
  onDisk((d) => {
    const parent = d.chat.add({ role: 'assistant', content: 'Parent' })
    const trip = d.chat.startSidequest('Trip')
    d.chat.add({ role: 'assistant', content: 'Child' })
    d.chat.startSidequest('Detour')
    expect(
      d
        .restart()
        .context(null)
        .map((m) => m.content),
    ).toEqual(['Parent', 'Child'])
    d.chat.endSidequest('Nested')
    d.chat.endSidequest('Summary')
    expect(d.chat.active?.id).toBe(parent.id)
    expect(d.chat.history().map((m) => m.content)).toEqual(['Parent', 'Summary'])
    d.chat.open(trip.id)
    expect(d.chat.context(d.chat.current.activeId!).map((m) => m.content)).toEqual([
      'Parent',
      'Child',
      'Nested',
    ])
    d.chat.endSidequest('Revised')
    expect(d.chat.history().map((m) => m.content)).toEqual(['Parent', 'Revised'])
    d.chat.removeConversation(trip.id)
    expect(d.chat.history().map((m) => m.content)).toEqual(['Parent'])
    expect(d.chat.search('revised')).toHaveLength(0)
    expect(d.chat.db.all('PRAGMA foreign_key_check')).toEqual([])
  }))

it('searches literal phrases, punctuation and short fragments without executing query operators', () =>
  onDisk(({ chat }) => {
    const m = chat.add({ role: 'assistant', content: 'In the violet "sky" — 星空' })
    for (const phrase of ['vio', 'ole', 'violet "sky"', '"sky"', '星空', 'VI'])
      expect(chat.search(phrase)[0].messageId).toBe(m.id)
    for (const phrase of ['foo OR violet', '*', '" OR 1=1', '   '])
      expect(chat.search(phrase)).toEqual([])
    chat.patch(m.id, { content: 'Indigo' })
    expect(chat.search('violet')).toEqual([])
    expect(chat.search('indigo')).toHaveLength(1)
  }))
