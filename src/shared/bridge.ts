import type { Conversation, Message, SearchHit, Sidequest, SidequestPlan, Summary } from './chat'
import type { Credential, Settings, CredentialChanges, ToolInfo } from './settings'
import type { MediaEvent, MediaState, Progress, PlayerReply } from './media'
import type { PlaybackView, SpeechRequest } from './playback'

import type { PluginAction, PluginsView } from './plugins'
import type { Wire } from './rpc'
export type GenerationEvent =
  | { kind: 'started'; messageId: string }
  | { kind: 'delta'; messageId: string; text: string }
  | { kind: 'thinking'; messageId: string; text: string }
  | { kind: 'phase'; messageId: string; phase: 'generating' | 'listening' | 'tools' }
  | { kind: 'error'; text: string }
  | { kind: 'settled'; messageId: string }
export type Attachment = { name: string; bytes: Uint8Array }
export interface Snapshot {
  name: string
  visits: number
  conversation: Conversation
  active?: Message
  parent?: Message
  previous?: string
  next?: string
  alternatives: string[]
  outcomes: Message[]
  sidequest?: Sidequest
  count: number
  settings: Settings
  configured: Credential[]
  secure: boolean
  busy: boolean
  playback: PlaybackView
  tools: string[]
  toolInfo: ToolInfo[]
  plugins: PluginsView
}
export interface HistoryRow extends Message {
  selected: boolean
  alternatives: number
}
export type Action =
  | { type: 'send'; text: string; attachment?: Attachment }
  | {
      type:
        | 'continue'
        | 'cancel'
        | 'stop'
        | 'clearQueue'
        | 'import'
        | 'export'
        | 'pickMedia'
        | 'purgeVoice'
        | 'allowMic'
        | 'summary'
    }
  | { type: 'create'; title?: string }
  | {
      type:
        | 'open'
        | 'removeConversation'
        | 'select'
        | 'hide'
        | 'delete'
        | 'retry'
        | 'speak'
        | 'skip'
        | 'removeTrack'
      id: string
    }
  | { type: 'rename' | 'endSidequest'; text: string }
  | { type: 'startSidequest'; text: string; plan?: SidequestPlan }
  | { type: 'rewrite' | 'edit'; id: string; text: string }
  | { type: 'replay'; id: string; call: string }
  | { type: 'save'; settings: Settings; keys?: CredentialChanges }
  | { type: 'transcribe'; bytes: Uint8Array }
  | { type: 'reorder'; id: string; before: string }
export interface Result {
  notice?: string
  text?: string
  cancelled?: boolean
}
export type Event =
  | GenerationEvent
  | MediaEvent
  | { kind: 'speech'; request: SpeechRequest | { stop: string } }
  | { kind: 'playback'; state: PlaybackView }
  | { kind: 'importing'; count?: number }
  | { kind: 'refresh' }
  | { kind: 'notice'; text: string }
export interface Bridge {
  read(): Promise<Snapshot>
  pluginsReady(): Promise<void>
  plugin(action: PluginAction): Promise<void>
  onPlugin(callback: (message: Wire) => void): () => void
  pluginReply(message: Wire): void
  act(action: Action): Promise<Result>
  search(query: string): Promise<SearchHit[]>
  list(offset: number): Promise<Summary[]>
  history(offset: number): Promise<HistoryRow[]>
  preview(settings?: Settings): Promise<{ role: string; content: string }[]>
  ack(id: string, error?: string): void
  media(): Promise<MediaState>
  progress(state: Progress): void
  reply(data: PlayerReply): void
  drop(files: File[]): Promise<void>
  subscribe(callback: (event: Event) => void): () => void
  diagnostics?(): Promise<unknown>
}
