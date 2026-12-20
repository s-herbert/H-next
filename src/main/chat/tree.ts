import { isTurn, type Message } from '../../shared/chat'

/** One hot conversation. Structural updates happen only after SQLite commits. */
export class Tree {
  readonly byId = new Map<string, Message>()
  private readonly byParent = new Map<string | undefined, Message[]>()
  constructor(messages: Message[] = []) {
    for (const message of messages) this.add(message)
  }
  add(message: Message) {
    this.byId.set(message.id, message)
    const siblings = this.byParent.get(message.parentMessageId)
    if (siblings) siblings.push(message)
    else this.byParent.set(message.parentMessageId, [message])
  }
  get(id: string) {
    const message = this.byId.get(id)
    if (!message) throw Error('Message is not in this conversation')
    return message
  }
  children(id?: string): readonly Message[] {
    return this.byParent.get(id) ?? []
  }
  alternatives(id: string) {
    const message = this.get(id)
    return this.children(message.parentMessageId).filter(
      (m) => m.role === message.role && isTurn(m),
    )
  }
  path(id?: string, tools = false) {
    const chain: Message[] = []
    let cursor = id
    while (cursor) {
      if (chain.length >= this.byId.size) throw Error('Cycle in conversation branch')
      const message = this.get(cursor)
      chain.push(message)
      cursor = message.parentMessageId
    }
    const result: Message[] = []
    for (let i = chain.length - 1; i >= 0; i--) {
      const message = chain[i]
      result.push(message)
      for (const detail of this.children(message.id)) {
        if (detail.type || (tools && detail.role === 'tool')) result.push(detail)
      }
    }
    return result
  }
}
