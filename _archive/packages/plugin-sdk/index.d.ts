/** SDK v1. Runtime services are supplied only to activate(), never imported. */
export type Value = string | number | boolean | null | Value[] | { [key: string]: Value }
export type Settings = Record<string, string | number | boolean>
export type Capability = 'audio' | 'tools' | 'context' | 'storage' | 'controls'
export type Field = { key: string; label: string } & (
  | { type: 'range'; min: number; max: number; step: number; default: number; unit?: string }
  | { type: 'select'; options: { id: string; label: string }[]; default: string }
  | { type: 'toggle'; default: boolean }
)
export interface Manifest {
  id: string
  name: string
  version: string
  apiVersion: string
  description: string
  capabilities: Capability[]
  backend: 'backend.mjs'
  renderer?: 'renderer.mjs'
  settings?: Field[]
}
export interface ToolDefinition {
  name: string
  description: string
  parameters: Record<string, unknown>
  replayable: boolean
  presentation: {
    label: string
    icon: 'wave' | 'play' | 'stop' | 'spark'
    control?: 'start' | 'stop' | 'action'
  }
}
export interface ToolResult {
  success: boolean
  text: string
  status?: { active: boolean; label: string }
}
export type Scope = 'conversation' | 'message'
export interface Execution {
  signal: AbortSignal
  replay: boolean
  manual: boolean
  /** Relays only to the renderer of this activation. */
  effect(topic: string, data: Value): Promise<Value>
  /** Requires storage. Manual actions have no message scope. */
  storage?: {
    get(scope: Scope): Promise<Value>
    set(scope: Scope, data: Value): Promise<void>
  }
}
export type Execute = (args: Record<string, unknown>, run: Execution) => Promise<ToolResult>
export type Getter = () => string | Promise<string>
export type Dispose = () => void | Promise<void>
interface Lifecycle {
  readonly settings: Readonly<Settings>
  onDispose(fn: Dispose): void
}
export interface BackendAPI extends Lifecycle {
  tools: { register(tool: ToolDefinition, execute: Execute): void }
  prompt: { register(key: string, read: Getter): void }
}
export interface AudioSession {
  context: AudioContext
  output: GainNode
  release(): Promise<void>
}
export type Effect = (topic: string, data: Value, signal: AbortSignal) => Value | Promise<Value>
export interface RendererAPI extends Lifecycle {
  /** Present only when 'audio' is declared. A single stereo output per activation. */
  audio?: { open(): Promise<AudioSession> }
  onEffect(fn: Effect): void
}
export type Backend = (api: BackendAPI) => void | Promise<void>
export type Renderer = (api: RendererAPI) => void | Promise<void>
