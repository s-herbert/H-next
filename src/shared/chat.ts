export type Role = 'user' | 'assistant' | 'system' | 'tool'
export type Status = 'complete' | 'streaming' | 'cancelled' | 'failed' | 'skipped' | 'interrupted'
export type Stamp = string | number
export type Usage = { input: number; output: number; cached?: number }
export interface Call {
  id: string
  name: string
  args: Record<string, unknown>
  replayable?: boolean
  owner?: string
  /** Character offset of the tool request in the assistant response, and request round. */
  offset?: number
  round?: number
  signature?: string
}
export interface MediaRef {
  id: string
  name: string
  mime: string
}
export interface Message {
  id: string
  parentMessageId?: string
  role: Role
  content: string
  speaker: string
  stamp: Stamp
  status: Status
  hidden: boolean
  type?: 'sidequest-checkpoint'
  sidequest?: string
  toolCallId?: string
  toolName?: string
  toolCalls?: Call[]
  error?: string
  thinking?: string
  usage?: Usage
  image?: MediaRef
}
export type Draft = Partial<Message> & Pick<Message, 'role' | 'content'>
export interface Conversation {
  id: string
  title: string
  createdAt: Stamp
  updatedAt: number
  activeId?: string
  user: string
  character: string
}
export interface Summary extends Conversation {
  count: number
  preview: string
  isSidequest: boolean
}
export interface SearchHit {
  messageId: string
  conversationId: string
  title: string
  preview: string
  speaker: string
}
export type SidequestPlan = { phases?: number; totalMsgs?: number }
export interface Sidequest extends SidequestPlan {
  id: string
  origin: string
  anchor: string
  name: string
  checkpoint?: string
}
export const isTurn = (m: Message) => m.role !== 'tool' && !m.type
export const displayName = (m: Pick<Message, 'role' | 'speaker'>) =>
  m.speaker || (m.role === 'assistant' ? 'Companion' : m.role === 'user' ? 'You' : 'System')
