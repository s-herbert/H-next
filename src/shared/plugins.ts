import type { Manifest, Settings, ToolDefinition, ToolResult } from '@h/plugin-sdk'
export type Offer = { manifest: Manifest; hash: string; compatible: boolean; bundled: boolean }
export interface PluginCard extends Offer {
  state: 'inactive' | 'starting' | 'running' | 'stopping' | 'failed' | 'incompatible'
  error?: string
  watch: boolean
  settings: Settings
  tools: Pick<ToolDefinition, 'name' | 'presentation' | 'replayable'>[]
  variables: string[]
  status?: ToolResult['status']
}
export type PluginsView = { available: Offer[]; installed: PluginCard[]; problems: string[] }
export type PluginAction =
  | { type: 'pick'; format: 'zip' | 'folder' }
  | { type: 'install'; hash: string }
  | { type: 'enable' | 'disable' | 'reload'; id: string }
  | { type: 'settings'; id: string; settings: Settings }
  | { type: 'watch'; id: string; watch: boolean }
  | { type: 'uninstall'; id: string; purge: boolean }
  | { type: 'control'; id: string; name: string }
export type Mount = { token: string; url: string; settings: Settings; audio: boolean }
