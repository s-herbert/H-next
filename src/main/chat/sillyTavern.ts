import { randomUUID } from 'node:crypto'
import type { Conversation, Message, Role, Stamp } from '../../shared/chat'
import { isTurn } from '../../shared/chat'
import type { Conversations } from './conversations'
import { assignImport } from './presets'
import { materialize } from './repository'

type RecordValue = Record<string, unknown>
function record(data: unknown): data is RecordValue {
  return !!data && typeof data === 'object' && !Array.isArray(data)
}
function stamp(value: unknown, fallback: Stamp): Stamp {
  return typeof value === 'string' || (typeof value === 'number' && Number.isFinite(value))
    ? value
    : fallback
}
function value(data: unknown, fallback: string) {
  return typeof data === 'string' ? data : fallback
}
const stampOf = (info: unknown, base: Stamp) => (record(info) ? stamp(info.send_date, base) : base)

/** Ignore plugin metadata. Never apply prompt expansion or trim message text here. */
export function translate(
  lines: Iterable<string>,
  title: string,
  insert: (info: Conversation, message: Message) => void,
) {
  const now = Date.now()
  const info: Conversation = {
    id: randomUUID(),
    title,
    character: 'Companion',
    user: 'You',
    createdAt: now,
    updatedAt: now,
  }
  let user: string | undefined, character: string | undefined, date: Stamp | undefined
  const participant = (name: unknown) =>
    typeof name === 'string' && name.trim() && name !== 'unused' ? name : undefined
  let number = 0,
    total = 0
  let count = 0,
    header = false,
    corrected = 0
  for (const line of lines) {
    const i = number++
    if (!line.trim()) continue
    const problem = (reason: string) => new Error('SillyTavern line ' + (i + 1) + ' — ' + reason)
    let row: unknown
    try {
      row = JSON.parse(line)
    } catch {
      throw problem('invalid JSON')
    }
    if (!record(row)) throw problem('expected an object')
    if (
      !header &&
      !count &&
      !('mes' in row) &&
      ['chat_metadata', 'user_name', 'character_name', 'create_date'].some((key) =>
        Object.hasOwn(row, key),
      )
    ) {
      // Current SillyTavern exports can set both names to the literal "unused".
      user = participant(row.user_name)
      character = participant(row.character_name)
      if (row.create_date != null) date = stamp(row.create_date, now)
      header = true
      continue
    }
    if (typeof row.mes !== 'string') throw problem('missing message text')
    const role: Role =
      row.is_system === true ? 'system' : row.is_user === true ? 'user' : 'assistant'
    if (!count) info.createdAt = date ?? stamp(row.send_date, now)
    if (role === 'user') user ??= participant(row.name)
    if (role === 'assistant') character ??= participant(row.name)
    info.user = user ?? 'You'
    info.character = character ?? 'Companion'
    const speaker = value(
      row.name,
      role === 'system' ? 'System' : role === 'user' ? info.user : info.character,
    )
    const variants = Array.isArray(row.swipes) && row.swipes.length ? [...row.swipes] : [row.mes]
    const times = Array.isArray(row.swipe_info) ? row.swipe_info : []
    let selected =
      typeof row.swipe_id === 'number' && Number.isInteger(row.swipe_id) ? row.swipe_id : -1
    if (selected < 0 || selected >= variants.length)
      selected = Math.max(0, variants.indexOf(row.mes))
    // Some exports retain stale swipe text after the user edits the visible row.
    if (variants[selected] !== row.mes) {
      variants[selected] = row.mes
      corrected++
    }
    const parentMessageId = info.activeId
    const base = stamp(row.send_date, info.createdAt)
    for (const [ordinal, content] of variants.entries()) {
      if (typeof content !== 'string')
        throw problem('swipe ' + (ordinal + 1) + ' must contain text')
      const time = stampOf(times[ordinal], base)
      const m = materialize({
        role,
        speaker,
        content,
        parentMessageId,
        stamp: ordinal === selected ? stamp(row.send_date, time) : time,
      })
      insert(info, m)
      total++
      if (ordinal === selected) info.activeId = m.id
    }
    count++
  }
  if (!count) throw Error('No messages in this JSONL file')
  return { info, report: { count, swipes: total - count, corrected } }
}
export function parseJsonl(text: string, title = 'Imported chat') {
  const messages: Message[] = []
  const lines = text.replace(/^\uFEFF/, '').split(/\r?\n/)
  const result = translate(lines, title, (_, m) => messages.push(m))
  return { ...result, messages }
}

export function importJsonl(chat: Conversations, text: string, title?: string) {
  const { info, messages, report } = parseJsonl(text, title)
  chat.import(info, messages)
  assignImport(chat.db, info)
  return report
}

export function exportJsonl(chat: Conversations) {
  const { character, user, createdAt } = chat.current
  const lines = [
    JSON.stringify({
      user_name: user,
      character_name: character,
      create_date: createdAt,
      chat_metadata: {},
    }),
  ]
  const path = chat.history()
  if (!path.length) throw Error('There are no messages to export')
  const represented = new Set<string>()
  let swipes = 0,
    hidden = 0
  for (const message of path) {
    const system = message.role === 'system' || !!message.type
    const row: RecordValue = {
      name: message.speaker,
      is_user: message.role === 'user',
      is_system: system,
      send_date: message.stamp,
      mes: message.content,
    }
    // Each JSONL row has exactly one speaker. A different speaker cannot be a swipe.
    const siblings = isTurn(message)
      ? chat.tree.alternatives(message.id).filter((m) => m.speaker === message.speaker)
      : [message]
    if (siblings.length > 1) {
      row.swipes = siblings.map((m) => m.content)
      row.swipe_id = siblings.indexOf(message)
      row.swipe_info = siblings.map((m) => ({ send_date: m.stamp }))
      swipes += siblings.length - 1
    }
    for (const m of siblings) {
      represented.add(m.id)
      if (m.hidden) hidden++
    }
    lines.push(JSON.stringify(row))
  }
  let omitted = 0,
    tools = 0
  for (const m of chat.tree.byId.values()) {
    if (m.role === 'tool') tools++
    else if (!represented.has(m.id)) omitted++
  }
  return {
    text: lines.join('\n') + '\n',
    report: { count: path.length, swipes, omitted, hidden, tools },
  }
}
