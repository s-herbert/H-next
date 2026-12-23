import { randomUUID } from 'node:crypto'
import type { Database } from '../database'
import {
  isTurn,
  type Call,
  type Conversation,
  type Draft,
  type MediaRef,
  type Message,
  type Sidequest,
  type SidequestPlan,
} from '../../shared/chat'
import { Repository, materialize } from './repository'
import { Tree } from './tree'

const blank = (
  title = 'New conversation',
  user = 'You',
  character = 'Companion',
): Conversation => ({
  id: randomUUID(),
  title,
  character,
  user,
  createdAt: Date.now(),
  updatedAt: Date.now(),
})
type Patch = Partial<
  Pick<Message, 'content' | 'hidden' | 'status' | 'thinking' | 'usage' | 'error'>
>
export class Conversations extends Repository {
  current!: Conversation
  tree!: Tree
  constructor(db: Database) {
    super(db)
    // A process killed mid-turn can only resume from its last committed prefix.
    db.run("UPDATE messages SET status='interrupted' WHERE status='streaming'")
    const id = db.read<string | null>('current', null) ?? this.list(1)[0]?.id
    if (id) this.open(id)
    else this.create()
  }
  get active() {
    return this.current.activeId ? this.tree.get(this.current.activeId) : undefined
  }
  get sidequest() {
    return this.quest(this.current.id)
  }
  open(id: string) {
    const info = this.info(id),
      tree = this.load(id)
    if (info.activeId) tree.get(info.activeId)
    this.db.write('current', id)
    this.current = info
    this.tree = tree
  }
  create(title?: string, user?: string, character?: string) {
    return this.import(blank(title?.trim() || undefined, user, character), [])
  }
  import(info: Conversation, messages: Message[]) {
    this.db.transaction(() => {
      this.insertConversation(info)
      for (const message of messages) this.insert(info.id, message)
      this.db.write('current', info.id)
    })
    this.current = info
    this.tree = new Tree(messages)
    return info
  }
  private update(next: Partial<Conversation>, write: () => void = () => {}) {
    const info = { ...this.current, ...next, updatedAt: Date.now() }
    this.db.transaction(() => {
      write()
      this.touch(info)
    })
    this.current = info
  }
  rename(title: string) {
    if (!title.trim()) throw Error('Choose a title')
    this.update({ title: title.trim() })
  }
  removeConversation(id: string) {
    const active = id === this.current.id
    if (!this.db.get('SELECT 1 FROM conversations WHERE id=?', id))
      throw Error('Conversation not found')
    this.db.transaction(() => {
      const side = this.quest(id)
      if (side?.checkpoint) this.db.run('DELETE FROM messages WHERE id=?', side.checkpoint)
      this.db.run('DELETE FROM conversations WHERE id=?', id)
      if (active) this.db.write('current', null)
    })
    if (active) {
      const first = this.list(1)[0]
      if (first) this.open(first.id)
      else this.create()
    } else this.open(this.current.id)
  }
  select(id: string) {
    const target = this.tree.get(id)
    if (target.type && target.parentMessageId) id = target.parentMessageId
    if (!isTurn(this.tree.get(id))) throw Error('Select a message in the conversation')
    if (this.current.activeId !== id) this.update({ activeId: id })
  }
  swipe(id: string, direction: -1 | 1) {
    const choices = this.tree.alternatives(id)
    const i = choices.findIndex((m) => m.id === id)
    if (i < 0) throw Error('No alternatives for that message')
    this.select(choices[(i + choices.length + direction) % choices.length].id)
  }
  private append(messages: Message[], activeId?: string) {
    const first = messages[0]
    const title =
      !this.tree.byId.size &&
      this.current.title === 'New conversation' &&
      first.role === 'user' &&
      first.content.trim()
        ? first.content.trim().replace(/\s+/g, ' ').slice(0, 64)
        : this.current.title
    this.update({ activeId: activeId ?? this.current.activeId, title }, () => {
      for (const message of messages) this.insert(this.current.id, message)
    })
    for (const m of messages) this.tree.add(m)
  }
  add(draft: Draft, parent: string | null = this.current.activeId ?? null) {
    if (parent && !isTurn(this.tree.get(parent))) throw Error('Invalid parent')
    const message = materialize({ ...draft, parentMessageId: parent ?? undefined })
    this.append([message], isTurn(message) ? message.id : undefined)
    return message
  }
  begin(
    content: string,
    user: string,
    character: string,
    image?: MediaRef,
    parent: string | null = this.current.activeId ?? null,
  ) {
    if (parent && !isTurn(this.tree.get(parent))) throw Error('Invalid parent')
    const question = materialize({
      parentMessageId: parent ?? undefined,
      role: 'user',
      content,
      speaker: user,
      image,
    })
    const reply = materialize({
      parentMessageId: question.id,
      role: 'assistant',
      content: '',
      speaker: character,
      status: 'streaming',
    })
    this.append([question, reply], reply.id)
    return reply
  }
  retry(id: string, character?: string) {
    const target = this.tree.get(id)
    if (target.role !== 'assistant' || !isTurn(target))
      throw Error('Choose an assistant message to retry')
    return this.add(
      { role: 'assistant', speaker: character ?? target.speaker, content: '', status: 'streaming' },
      target.parentMessageId ?? null,
    )
  }
  patch(id: string, changes: Patch, newCalls: Call[] = []) {
    const message = this.tree.get(id)
    const next = { ...message, ...changes }
    this.update({}, () => {
      this.db.run(
        `UPDATE messages SET content=?,hidden=?,status=?,thinking=?,usage=?,error=? WHERE id=?`,
        next.content,
        +next.hidden,
        next.status,
        next.thinking ?? null,
        next.usage ? JSON.stringify(next.usage) : null,
        next.error ?? null,
        id,
      )
      if (newCalls.length) this.addCalls(id, newCalls, message.toolCalls?.length ?? 0)
    })
    Object.assign(message, changes)
    if (newCalls.length) message.toolCalls = [...(message.toolCalls ?? []), ...newCalls]
    return message
  }
  result(id: string, call: Call, content: string, status: Message['status'], image?: MediaRef) {
    const parent = this.tree.get(id)
    if (!parent.toolCalls?.some((c) => c.id === call.id && c.name === call.name))
      throw Error('No matching tool request')
    return this.add(
      {
        role: 'tool',
        speaker: call.name,
        image,
        toolName: call.name,
        toolCallId: call.id,
        content,
        status,
      },
      id,
    )
  }
  delete(id: string) {
    const target = this.tree.get(id)
    if (!isTurn(target)) throw Error('Delete the parent message instead')
    const siblings = this.tree.alternatives(id)
    const i = siblings.indexOf(target)
    const replacement = siblings[i + 1] ?? siblings[i - 1]
    const parent = target.parentMessageId ? this.tree.get(target.parentMessageId) : undefined
    const pair =
      target.role === 'assistant' &&
      parent?.role === 'user' &&
      this.tree.children(parent.id).filter(isTurn).length === 1
        ? parent
        : undefined
    const grandparent = pair ? pair.parentMessageId : target.parentMessageId
    const removed = [target, ...(pair ? [pair] : [])]
    const activeId = removed.some((m) => m.id === this.current.activeId)
      ? (replacement?.id ?? grandparent)
      : this.current.activeId
    this.update({ activeId }, () => {
      for (const m of removed) {
        this.db.run(
          `DELETE FROM messages WHERE conversation_id=? AND parent_id=? AND (role='tool' OR kind IS NOT NULL)`,
          this.current.id,
          m.id,
        )
        this.db.run(
          'UPDATE messages SET parent_id=? WHERE conversation_id=? AND parent_id=?',
          grandparent ?? null,
          this.current.id,
          m.id,
        )
        this.db.run('DELETE FROM messages WHERE id=?', m.id)
      }
    })
    this.tree = this.load(this.current.id)
  }
  history(id: string | undefined = this.current.activeId, tools = false) {
    return this.tree.path(id, tools)
  }
  context(id: string | null) {
    const branches = [this.tree.path(id ?? undefined, true)]
    const seen = new Set([this.current.id])
    let side = this.sidequest
    while (side) {
      if (seen.has(side.origin)) throw Error('Sidequest loop')
      seen.add(side.origin)
      const { origin, anchor, checkpoint } = side
      const branch = this.load(origin)
        .path(anchor, true)
        .filter((m) => m.id !== checkpoint)
      branches.push(branch)
      side = this.quest(origin)
    }
    return branches.reverse().flat()
  }
  startSidequest(name: string, { phases, totalMsgs }: SidequestPlan = {}): Sidequest {
    if (!this.active || !name.trim())
      throw Error('Start from a message and give the sidequest a name')
    const info = blank(name.trim(), this.current.user, this.current.character)
    const link = {
      id: info.id,
      origin: this.current.id,
      anchor: this.active.id,
      name: info.title,
      phases,
      totalMsgs,
    }
    this.db.transaction(() => {
      this.insertConversation(info)
      this.db.run(
        'INSERT INTO story_prompts(conversation,selected,local) SELECT ?,selected,local FROM story_prompts WHERE conversation=?',
        info.id,
        link.origin,
      )
      this.db.run(
        'INSERT INTO sidequests(id,origin,anchor,name,phases,total_msgs) VALUES(?,?,?,?,?,?)',
        link.id,
        link.origin,
        link.anchor,
        link.name,
        phases ?? null,
        totalMsgs ?? null,
      )
      this.db.write('current', info.id)
    })
    this.current = info
    this.tree = new Tree()
    return link
  }
  endSidequest(summary: string) {
    const side = this.sidequest
    if (!side) throw Error('No active sidequest')
    if (!summary.trim()) throw Error('Enter a checkpoint summary')
    const origin = { ...this.info(side.origin), updatedAt: Date.now(), activeId: side.anchor }
    this.db.transaction(() => {
      if (side.checkpoint)
        this.db.run('UPDATE messages SET content=? WHERE id=?', summary, side.checkpoint)
      else {
        const note = materialize({
          parentMessageId: side.anchor,
          type: 'sidequest-checkpoint',
          sidequest: side.id,
          role: 'assistant',
          speaker: side.name,
          content: summary,
        })
        this.insert(side.origin, note)
        this.db.run('UPDATE sidequests SET checkpoint=? WHERE id=?', note.id, side.id)
      }
      this.touch(origin)
      this.db.write('current', origin.id)
    })
    this.open(origin.id)
  }
}
