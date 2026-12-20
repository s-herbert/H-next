import { exportJsonl, importJsonl, parseJsonl } from '../src/main/chat/sillyTavern'
import { onDisk } from './disk'
const character = 'Mara'
const rows = [
  {
    user_name: 'Rae',
    character_name: character,
    create_date: '2024-08-04 @16h 03m 01s',
    chat_metadata: { ignored: 'private' },
  },
  {
    name: 'Narration',
    mes: ' Scene\none. ',
    is_system: true,
    is_user: false,
    send_date: '2024-08-04 @16h 03m 01s',
  },
  { name: 'Rae', mes: '\t{{char}}? 🌌\r\n"Hi" ', is_user: true, send_date: 1234 },
  {
    name: character,
    mes: 'B\n*leans in*',
    is_user: false,
    swipes: ['A', 'B\n*leans in*', 'C'],
    swipe_id: 1,
    swipe_info: [{ send_date: 'early' }, { send_date: 'now' }, { send_date: 'later' }],
    send_date: 'now',
  },
  { name: 'Sol', mes: '你好', is_user: false, send_date: 0 },
  { name: 'Rae', mes: '', is_user: true, send_date: 4321 },
]
const text = '\uFEFF' + rows.map((r) => JSON.stringify(r)).join('\r\n\r\n') + '\r\n'

it('round-trips JSONL speaker, order, roles, exact text, stamps and active swipes after reopen', () =>
  onDisk((d) => {
    expect(importJsonl(d.chat, text)).toEqual({ count: 5, swipes: 2, corrected: 0 })
    const chat = d.restart()
    const view = () =>
      chat.history().map(({ speaker, content, role, stamp }) => [speaker, content, role, stamp])
    const expected = rows
      .slice(1)
      .map((r) => [
        r.name,
        r.mes,
        r.is_system ? 'system' : r.is_user ? 'user' : 'assistant',
        r.send_date,
      ])
    expect(view()).toEqual(expected)
    const out = exportJsonl(chat)
    expect(out.report).toMatchObject({ count: 5, omitted: 0, swipes: 2 })
    expect(out.text).not.toContain('private')
    expect(out.text.trim().split('\n')).toHaveLength(6)
    const messages = parseJsonl(out.text).messages
    expect(messages.slice(2, 5).map((m) => [m.content, m.stamp])).toEqual([
      ['A', 'early'],
      ['B\n*leans in*', 'now'],
      ['C', 'later'],
    ])
    importJsonl(chat, out.text)
    expect(view()).toEqual(expected)
    expect(chat.search('你好')).toHaveLength(2)
  }))

it('keeps the selected branch, representable leaf alternatives and an exact omission count', () =>
  onDisk(({ chat }) => {
    const q = chat.add({ role: 'user', content: 'question' })
    const a = chat.add({ role: 'assistant', speaker: 'Mara', content: 'first' })
    chat.add({ role: 'user', content: 'omitted follow-up' })
    chat.add({ role: 'assistant', content: 'omitted reply' })
    chat.add({ role: 'assistant', speaker: 'Sol', content: 'different speaker' }, q.id)
    const b = chat.add({ role: 'assistant', speaker: 'Mara', content: 'second' }, q.id)
    chat.savePluginData('example', chat.current.id, { private: 'secret' }, a.id)
    chat.patch(a.id, { hidden: true })
    const out = exportJsonl(chat)
    expect(out.report).toEqual({ count: 2, swipes: 1, omitted: 3, hidden: 1, tools: 0 })
    expect(out.text).not.toMatch(/secret|omitted|different speaker/)
    const parsed = parseJsonl(out.text)
    expect(parsed.messages.find((m) => m.id === parsed.info.activeId)?.content).toBe(b.content)
  }))

it.each(['not JSON', '{"is_user":true}', '{"mes":"a","swipes":["a",3]}'])(
  'rejects a malformed later row atomically, %s',
  (bad) =>
    onDisk(({ chat }) => {
      const id = chat.current.id
      expect(() => importJsonl(chat, '{"mes":"hello"}\n' + bad)).toThrow('line 2')
      expect(chat.current.id).toBe(id)
      expect(chat.list()).toHaveLength(1)
    }),
)
it('accepts a headerless file and prefers edited visible text', () => {
  const parsed = parseJsonl('{"mes":"edit","swipes":["old","alt"],"swipe_id":0,"name":"Mara"}')
  expect(parsed.report.corrected).toBe(1)
  expect(parsed.messages.map((m) => m.content)).toEqual(['edit', 'alt'])
})

it.each([
  { chat_metadata: {}, user_name: 'unused', character_name: 'unused' },
  { chat_metadata: {} },
  { user_name: '', character_name: '' },
])('infers both participants once when a modern header has placeholders %o', (header) => {
  const rows = [
    header,
    { name: 'Narrator', mes: 'Along the river.', is_system: true, send_date: 4141 },
    { name: 'Mira', mes: 'Good morning.' },
    { name: 'You', is_user: true, mes: 'Hello!' },
    { name: 'Bert', mes: 'Hi.' },
    { name: 'Ali', is_user: true, mes: 'You too.' },
  ]
  const { info, messages } = parseJsonl(rows.map((r) => JSON.stringify(r)).join('\n'))
  expect(info).toMatchObject({ user: 'You', character: 'Mira', createdAt: 4141 })
  expect(messages.map((m) => m.speaker)).toEqual(['Narrator', 'Mira', 'You', 'Bert', 'Ali'])
})
