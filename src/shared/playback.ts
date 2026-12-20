export type TimedText = { text: string; start: number; end: number }
export type PreparedSpeech =
  | { kind: 'system'; voice: string }
  | { kind: 'audio'; bytes: Uint8Array; mime: string; alignment?: TimedText[] }
export interface Clip {
  id: string
  messageId: string
  text: string
  start: number
}
export type SpeechRequest = Clip & { audio: PreparedSpeech; rate: number; volume: number }
export interface PlaybackView {
  current?: Clip
  queue: Clip[]
  waiting: number
  phase: 'idle' | 'preparing' | 'playing'
  error?: string
}
