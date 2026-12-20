import type { Call, MediaRef, SidequestPlan, Usage } from '../../shared/chat'
import type { Profile } from '../../shared/settings'

// Provider-only, bounded to the lifetime of a single generation.
export type Continuation = { protocol: 'responses'; items: Record<string, unknown>[] }
export interface PromptMessage {
  continuations?: Continuation[]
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
  continuation?: Continuation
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
  sidequest?: SidequestPlan & { name: string }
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
export type { GenerationEvent } from '../../shared/bridge'
