import type { Call, MediaRef, Usage } from '../../shared/chat'
import type { Profile } from '../../shared/settings'

export interface PromptMessage {
  role: 'user' | 'assistant' | 'system'
  content: string
  toolCalls?: Call[]
  toolResult?: { toolUseId: string; toolName: string; failed?: boolean }
  image?: MediaRef
}
export interface Description {
  name: string
  description: string
  parameters: Record<string, unknown>
}
export interface Request {
  messages: PromptMessage[]
  tools: Description[]
  profile: Profile
}
export interface Delta {
  content?: string
  thinking?: string
  calls?: Call[]
  usage?: Usage
}
export interface Model {
  stream(request: Request, signal: AbortSignal): AsyncIterable<Delta>
}
export interface Outcome {
  success: boolean
  text: string
  skipped?: 'cancelled' | 'speech-failed' | 'unavailable'
  image?: MediaRef
  sidequest?: string
}
export type Tool = Description & {
  owner: string
  replayable: boolean
  immediate?: boolean
  execute: (
    args: Record<string, unknown>,
    context: { signal: AbortSignal; replay: boolean; messageId: string; conversationId: string },
  ) => Promise<Outcome>
}
export type GenerationEvent =
  | { kind: 'started'; messageId: string }
  | { kind: 'delta'; messageId: string; text: string }
  | { kind: 'thinking'; messageId: string; text: string }
  | { kind: 'phase'; messageId: string; phase: 'generating' | 'listening' | 'tools' }
  | { kind: 'error'; text: string }
  | { kind: 'settled'; messageId: string }
