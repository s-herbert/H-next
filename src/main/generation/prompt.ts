import type { Message, Sidequest } from '../../shared/chat'
import { presetOf, profileOf, type Settings } from '../../shared/settings'
import type { PromptMessage } from './types'

export type Variables = Record<string, string>
export function questVariables(quest?: Sidequest): Variables {
  return quest
    ? {
        sidequest: quest.name,
        'sq.name': quest.name,
        'sq.phases': String(quest.phases ?? ''),
        'sq.totalMsgs': String(quest.totalMsgs ?? ''),
      }
    : { sidequest: '' }
}
export function variables(settings: Settings, extra: Variables = {}, now = new Date()): Variables {
  const p = presetOf(settings)
  return {
    ...p.variables,
    ...extra,
    user: p.user,
    char: p.character,
    character: p.character,
    persona: p.persona,
    description: p.description,
    scenario: p.scenario,
    time: now.toLocaleTimeString(),
    date: now.toLocaleDateString(),
  }
}
export function expand(input: string, values: Variables) {
  return input.replace(/\{\{\s*([\w.-]+)\s*\}\}/g, (token, key) =>
    Object.hasOwn(values, key) ? values[key] : token,
  )
}
export function historyMessages(history: Message[], limit: number) {
  const out: PromptMessage[] = []
  const visible = new Set<string>()
  let start = history.length
  for (let count = 0; start > 0 && count < limit; ) {
    const m = history[--start]
    if (!m.hidden && m.role !== 'tool' && !m.type) count++
  }
  // A provider must only see matching call/result pairs, including after interruption.
  const completed = new Map<string, Set<string>>()
  for (let i = start; i < history.length; i++) {
    const m = history[i]
    if (m.role === 'tool' && m.parentMessageId && m.toolCallId && !m.hidden) {
      const calls = completed.get(m.parentMessageId) ?? new Set<string>()
      calls.add(m.toolCallId)
      completed.set(m.parentMessageId, calls)
    }
  }
  for (let i = start; i < history.length; i++) {
    const m = history[i]
    if (m.hidden) continue
    if (m.type === 'sidequest-checkpoint') {
      out.push({
        role: 'system',
        content: `<sidequest-status>\n[Sidequest: ${m.speaker} Ended]\n${m.content}\n</sidequest-status>`,
      })
      continue
    }
    if (m.role === 'tool') {
      if (m.toolCallId && m.toolName && m.parentMessageId && visible.has(m.parentMessageId)) {
        out.push({
          role: 'user',
          content: m.content,
          toolResult: {
            toolUseId: m.toolCallId,
            toolName: m.toolName,
            ...(m.status !== 'complete' ? { failed: true } : {}),
          },
          ...(m.image ? { image: m.image } : {}),
        })
      }
      continue
    }
    const calls = m.toolCalls?.filter((call) => completed.get(m.id)?.has(call.id))
    if (!m.content && !calls?.length && !m.image) continue
    if (calls?.length) visible.add(m.id)
    out.push({
      role: m.role,
      content: m.content,
      ...(calls?.length ? { toolCalls: calls } : {}),
      ...(m.image ? { image: m.image } : {}),
    })
  }
  return out
}

export function prompt(settings: Settings, history: Message[], values: Variables) {
  const blocks = presetOf(settings).blocks
  const messages = historyMessages(history, profileOf(settings).contextMessages)
  if (!settings.shareFrames) for (const m of messages) if (m.toolResult) delete m.image
  const recent = messages
    .slice(-10)
    .map((m) => m.content)
    .join('\n')
    .toLowerCase()
  const out: PromptMessage[] = []
  for (const b of blocks) {
    if (!b.enabled) continue
    if (b.kind === 'history') {
      out.push(...messages)
      continue
    }
    if (b.keywords.length && !b.keywords.some((k) => recent.includes(k.toLowerCase()))) continue
    const content = expand(b.content, values)
    if (content.trim()) out.push({ role: b.role, content })
  }
  return out
}

/** At most one prefix is withheld. No rejected bytes reach SQLite, speech or UI. */
export class PrefixGuard {
  private pending = ''
  private rules: string[]
  constructor(prefixes: string[]) {
    this.rules = prefixes.map((p) => p.trim().toLocaleLowerCase()).filter(Boolean)
  }
  accept(text: string, final = false) {
    if (!this.rules.length) return text
    this.pending += text
    const test = this.pending.trimStart().toLocaleLowerCase()
    if (this.rules.some((p) => test.startsWith(p))) throw Error('Reply matched a blocked opening')
    if (!final && this.rules.some((p) => p.startsWith(test))) {
      if (this.pending.length > 8192) throw Error('Long empty reply')
      return ''
    }
    this.rules = []
    const accepted = this.pending
    this.pending = ''
    return accepted
  }
}
