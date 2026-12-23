import type { Database } from '../database'
import type {
  Call,
  Conversation,
  Draft,
  Message,
  SearchHit,
  Sidequest,
  Summary,
} from '../../shared/chat'
import { randomUUID } from 'node:crypto'
import { Tree } from './tree'

type Row = { [Key in keyof Required<Message>]: Message[Key] | null }
type CallRow = Call & { messageId: string; serialized: string }
type Info = Conversation & { active_id: string | null }

const summaryFields = `c.id,c.title,c.created_at createdAt,c.updated_at updatedAt,c.active_id,c.user,c.character`
function fromRow(r: Info): Conversation {
  const { active_id, ...info } = r
  return { ...info, activeId: active_id ?? undefined }
}
export function materialize(draft: Draft): Message {
  return {
    id: randomUUID(),
    stamp: Date.now(),
    hidden: false,
    status: 'complete',
    speaker: '',
    ...draft,
  }
}
export class Repository {
  constructor(readonly db: Database) {}
  info(id: string) {
    const row = this.db.get<Info>(
      'SELECT ' + summaryFields + ' FROM conversations c WHERE id=?',
      id,
    )
    if (!row) throw Error('Conversation not found')
    return fromRow(row)
  }
  list(limit = 100, offset = 0): Summary[] {
    const rows = this.db.all<Info & Summary>(
      `SELECT ${summaryFields},
    (SELECT count(*) FROM messages m WHERE m.conversation_id=c.id AND m.role<>'tool') count,
    coalesce(substr(active.content,1,120),'') preview,
    EXISTS(SELECT 1 FROM sidequests q WHERE q.id=c.id) isSidequest
    FROM conversations c LEFT JOIN messages active ON active.id=c.active_id
    ORDER BY c.updated_at DESC, c.rowid DESC LIMIT ? OFFSET ?`,
      limit,
      offset,
    )
    return rows.map((row) => ({
      ...fromRow(row),
      count: row.count,
      preview: row.preview,
      isSidequest: !!row.isSidequest,
    }))
  }
  insertConversation(c: Conversation) {
    this.db.run(
      `INSERT INTO conversations(id,title,created_at,updated_at,active_id,user,character)
    VALUES (?,?,?,?,?,?,?)`,
      c.id,
      c.title,
      c.createdAt,
      c.updatedAt,
      c.activeId ?? null,
      c.user,
      c.character,
    )
  }
  load(id: string) {
    const rows = this.db.all<Row>(
      `SELECT id,parent_id parentMessageId,role,content,speaker,stamp,status,
    hidden,kind type,sidequest,tool_call_id toolCallId,tool_name toolName,error,thinking,usage,image
    FROM messages WHERE conversation_id=? ORDER BY seq`,
      id,
    )
    const tree = new Tree()
    for (const r of rows) {
      tree.add({
        id: r.id!,
        parentMessageId: r.parentMessageId ?? undefined,
        role: r.role!,
        content: r.content!,
        speaker: r.speaker!,
        stamp: r.stamp!,
        status: r.status!,
        hidden: !!r.hidden,
        type: r.type ?? undefined,
        sidequest: r.sidequest ?? undefined,
        toolCallId: r.toolCallId ?? undefined,
        toolName: r.toolName ?? undefined,
        error: r.error ?? undefined,
        thinking: r.thinking ?? undefined,
        usage: r.usage ? JSON.parse(String(r.usage)) : undefined,
        image: r.image ? JSON.parse(String(r.image)) : undefined,
      })
    }
    const calls = this.db.all<CallRow>(
      `SELECT t.message_id messageId,t.call_id id,t.name,t.arguments serialized,
    t.replayable,t.owner,t.body_offset "offset",t.round,t.signature
    FROM messages m JOIN tool_calls t ON t.message_id=m.id
    WHERE m.conversation_id=? ORDER BY m.seq,t.ordinal`,
      id,
    )
    for (const row of calls) {
      const m = tree.get(row.messageId)
      const list = (m.toolCalls ??= [])
      list.push({
        id: row.id,
        name: row.name,
        args: JSON.parse(row.serialized),
        replayable: !!row.replayable,
        owner: row.owner ?? undefined,
        offset: row.offset ?? undefined,
        round: row.round ?? undefined,
        signature: row.signature ?? undefined,
      })
    }
    return tree
  }
  insert(chatId: string, m: Message) {
    this.db.run(
      `INSERT INTO messages(id,conversation_id,parent_id,role,content,speaker,stamp,status,hidden,
    kind,sidequest,tool_call_id,tool_name,error,thinking,usage,image)
    VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)`,
      m.id,
      chatId,
      m.parentMessageId ?? null,
      m.role,
      m.content,
      m.speaker,
      m.stamp,
      m.status,
      +m.hidden,
      m.type ?? null,
      m.sidequest ?? null,
      m.toolCallId ?? null,
      m.toolName ?? null,
      m.error ?? null,
      m.thinking ?? null,
      m.usage ? JSON.stringify(m.usage) : null,
      m.image ? JSON.stringify(m.image) : null,
    )
    if (m.toolCalls) this.addCalls(m.id, m.toolCalls, 0)
  }
  addCalls(messageId: string, calls: Call[], from: number) {
    for (const call of calls)
      this.db.run(
        `INSERT INTO tool_calls(message_id,ordinal,call_id,name,arguments,replayable,owner,body_offset,round,signature)
     VALUES(?,?,?,?,?,?,?,?,?,?)`,
        messageId,
        from++,
        call.id,
        call.name,
        JSON.stringify(call.args),
        +(call.replayable ?? false),
        call.owner ?? null,
        call.offset ?? null,
        call.round ?? null,
        call.signature ?? null,
      )
  }
  touch(info: Conversation) {
    this.db.run(
      'UPDATE conversations SET title=?,updated_at=?,active_id=? WHERE id=?',
      info.title,
      info.updatedAt,
      info.activeId ?? null,
      info.id,
    )
  }
  search(raw: string, limit = 80): SearchHit[] {
    const q = raw.trim()
    if (!q) return []
    if (q.length > 512 || q.includes('\x00')) throw Error('Use a shorter search phrase')
    const long = Array.from(q).length >= 3
    const query = long ? '"' + q.replaceAll('"', '""') + '"' : q
    const source = long ? 'search_index JOIN messages m ON m.seq=search_index.rowid' : 'messages m'
    const match = long ? 'search_index MATCH ?' : 'instr(lower(m.content),lower(?))>0'
    return this.db.all<SearchHit>(
      `SELECT m.id messageId,c.id conversationId,c.title,m.speaker,
      substr(m.content,max(1,instr(lower(m.content),lower(?))-50),165) preview
     FROM ${source} JOIN conversations c ON c.id=m.conversation_id
      WHERE ${match} AND m.hidden=0 AND m.role<>'tool' ORDER BY m.seq DESC LIMIT ?`,
      q,
      query,
      limit,
    )
  }
  quest(id: string) {
    const row = this.db.get<Sidequest>(
      'SELECT id,origin,anchor,name,checkpoint,phases,total_msgs AS totalMsgs FROM sidequests WHERE id=?',
      id,
    )
    return row
      ? {
          ...row,
          checkpoint: row.checkpoint ?? undefined,
          phases: row.phases ?? undefined,
          totalMsgs: row.totalMsgs ?? undefined,
        }
      : undefined
  }
  savePluginData(owner: string, chatId: string, data: unknown, messageId?: string) {
    const encoded = JSON.stringify(data)
    if (!encoded || Buffer.byteLength(encoded) > 1024 * 1024)
      throw Error('Plugin data must fit in 1 MiB')
    if (messageId) {
      const change = this.db.run(
        `INSERT INTO message_plugin_data(plugin_id,message_id,data)
       SELECT ?,id,? FROM messages WHERE id=? AND conversation_id=?
       ON CONFLICT(message_id,plugin_id) DO UPDATE SET data=excluded.data`,
        owner,
        encoded,
        messageId,
        chatId,
      )
      if (!change.changes) throw Error('Message not found')
    } else
      this.db.run(
        `INSERT INTO conversation_plugin_data(plugin_id,conversation_id,data)
     VALUES(?,?,?) ON CONFLICT(conversation_id,plugin_id) DO UPDATE SET data=excluded.data`,
        owner,
        chatId,
        encoded,
      )
  }
  pluginData(owner: string, chatId: string, messageId?: string): unknown {
    const row = messageId
      ? this.db.get<{ data: string }>(
          `SELECT data FROM message_plugin_data d JOIN messages m
      ON m.id=d.message_id WHERE plugin_id=? AND m.id=? AND m.conversation_id=?`,
          owner,
          messageId,
          chatId,
        )
      : this.db.get<{ data: string }>(
          'SELECT data FROM conversation_plugin_data WHERE plugin_id=? AND conversation_id=?',
          owner,
          chatId,
        )
    return row ? JSON.parse(row.data) : undefined
  }
}
