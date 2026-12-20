import { z } from 'zod'
import type { Scope, ToolDefinition } from '@h/plugin-sdk'
import { Rpc, reason } from '../../shared/rpc'
import type { Mount, PluginCard } from '../../shared/plugins'
import type { Conversations } from '../chat/conversations'
import type { ToolBox } from '../generation/tools'
import type { Tool } from '../generation/types'
import { registrations, resultSchema, variable } from './manifest'
import type { Bundle } from './bundles'
import type { Boot, Invocation } from './backend'

type Host = { peer: Rpc; stop(): Promise<void> }
export type HostFactory = (
  id: string,
  handler: NonNullable<ConstructorParameters<typeof Rpc>[1]>,
  lost: (error: string) => void,
) => Host
type Target = Parameters<Tool['execute']>[1]
type Context = Target & { manual: boolean }
const coreNames = new Set(['start_sidequest', 'video_controls', 'inspect_video_frame'])
const values = z.record(variable, z.string().max(16384))
const nested = z.object({
  id: z.uuid(),
  topic: z.string().min(1).max(80).optional(),
  scope: z.enum(['conversation', 'message']).optional(),
  data: z.unknown().optional(),
})

export type Hooks = {
  chat: Conversations
  tools: ToolBox
  launch: HostFactory
  updated: () => void
  notice: (text: string) => void
}
export class Activation {
  private live = true
  private revoke: (() => void)[] = []
  private requests = new Map<string, Context>()
  private abort = new AbortController()
  private host: Host
  private mounted = false
  private token = crypto.randomUUID()
  private cleanup?: Promise<void>
  readonly id: string
  readonly url: string
  constructor(
    private hooks: Hooks,
    private card: PluginCard,
    private renderer: Rpc,
    private bundle: Bundle,
    crash: (error: string) => void,
  ) {
    this.id = card.manifest.id
    this.url = 'hn-module://active/' + bundle.offer.hash + '/renderer.mjs'
    this.host = hooks.launch(this.id, this.nested, (error) => {
      if (!this.live) return
      this.withdraw()
      crash(error)
    })
  }
  module(url: string) {
    if (!this.live || !this.mounted || url !== this.url) return
    return this.bundle.files['renderer.mjs']
  }
  private nested = async (method: string, raw: unknown, signal: AbortSignal) => {
    const { id, scope, topic, data } = nested.parse(raw)
    const request = this.requests.get(id)
    if (!this.live || !request || request.signal.aborted) throw Error('Action expired')
    const capabilities = this.card.manifest.capabilities
    if (method === 'effect') {
      if (!this.mounted || !topic) throw Error('Plugin renderer unavailable')
      if (JSON.stringify(data)?.length > 65536) throw Error('Effect payload too large')
      return this.renderer.call(
        'effect',
        { token: this.token, topic, data },
        AbortSignal.any([request.signal, signal]),
      )
    }
    if (!capabilities.includes('storage') || !scope) throw Error('Storage unavailable')
    return this.storage(method, scope, request, data)
  }
  private storage(method: string, scope: Scope, target: Context, data: unknown) {
    if (scope === 'message' && target.manual) throw Error('No current tool message')
    const message = scope === 'message' ? target.messageId : undefined
    if (method === 'read')
      return this.hooks.chat.pluginData(this.id, target.conversationId, message) ?? null
    if (method === 'write') {
      this.hooks.chat.savePluginData(this.id, target.conversationId, data, message)
      return null
    }
    throw Error('Unknown storage operation')
  }
  async start(taken: Set<string>) {
    const { manifest, settings } = this.card
    const boot: Boot = {
      manifest,
      settings,
      code:
        'data:text/javascript;base64,' +
        Buffer.from(this.bundle.files[manifest.backend]).toString('base64'),
    }
    const { tools, variables } = registrations.parse(
      await this.host.peer.call('activate', boot, this.abort.signal),
    )
    if (
      new Set(variables).size !== variables.length ||
      variables.some((v) => taken.has(v) || /^(audio|video|sq)\./.test(v))
    )
      throw Error('Variable already registered')
    if (variables.length && !manifest.capabilities.includes('context'))
      throw Error('Missing context capability')
    for (const t of tools) {
      if (!manifest.capabilities.includes('tools')) throw Error('Missing tools capability')
      if (t.presentation.control && !manifest.capabilities.includes('controls'))
        throw Error('Missing controls capability')
      if (coreNames.has(t.name) || this.hooks.tools.find(t.name))
        throw Error('Tool already registered — ' + t.name)
    }
    if (manifest.renderer) {
      this.mounted = true
      const mount: Mount = {
        token: this.token,
        url: this.url,
        settings,
        audio: manifest.capabilities.includes('audio'),
      }
      await this.renderer.call('mount', mount, this.abort.signal)
    }
    this.abort.signal.throwIfAborted()
    for (const tool of tools) this.register(tool)
    this.card.tools = tools.map(({ name, presentation, replayable }) => ({
      name,
      presentation,
      replayable,
    }))
    this.card.variables = variables
  }
  private register(definition: ToolDefinition) {
    const { name } = definition
    this.revoke.push(
      this.hooks.tools.register({
        ...definition,
        owner: this.id,
        execute: (args, target) => this.run(name, args, { ...target, manual: false }),
      }),
    )
  }
  private async run(name: string, args: Record<string, unknown>, target: Context) {
    this.abort.signal.throwIfAborted()
    const signal = AbortSignal.any([this.abort.signal, target.signal])
    const invocation: Invocation = {
      id: crypto.randomUUID(),
      name,
      args,
      replay: target.replay,
      manual: target.manual,
    }
    this.requests.set(invocation.id, { ...target, signal })
    try {
      const result = resultSchema.parse(
        await this.host.peer.call('tool', invocation, signal, 30000),
      )
      signal.throwIfAborted()
      if (result.status) {
        this.card.status = result.status
        this.hooks.updated()
      }
      return { success: result.success, text: result.text }
    } finally {
      this.requests.delete(invocation.id)
    }
  }
  async control(name: string) {
    if (!this.card.tools.some((t) => t.name === name && t.presentation.control))
      throw Error('Unknown control')
    const result = await this.run(
      name,
      {},
      {
        manual: true,
        replay: false,
        conversationId: this.hooks.chat.current.id,
        messageId: '',
        signal: this.abort.signal,
      },
    )
    if (!result.success) throw Error(result.text)
  }
  async variables(): Promise<Record<string, string>> {
    if (!this.live || !this.card.variables.length) return {}
    try {
      const context = values.parse(
        await this.host.peer.call('variables', null, this.abort.signal, 800),
      )
      return this.live
        ? Object.fromEntries(
            this.card.variables.flatMap((key) =>
              Object.hasOwn(context, key) ? [[key, context[key]]] : [],
            ),
          )
        : {}
    } catch (e) {
      if (this.live) this.hooks.notice(this.card.manifest.name + ' — ' + reason(e))
      return {}
    }
  }
  get outstanding() {
    return this.requests.size + this.host.peer.outstanding
  }
  private withdraw() {
    this.live = false
    for (const undo of this.revoke.splice(0)) undo()
    this.card.tools = []
    this.card.variables = []
    this.card.status = undefined
    this.abort.abort()
    this.requests.clear()
  }
  stop() {
    if (this.cleanup) return this.cleanup
    this.withdraw()
    this.cleanup = (async () => {
      const operations = [this.host.peer.call('dispose', null, undefined, 1200)]
      if (this.mounted)
        operations.push(this.renderer.call('unmount', { token: this.token }, undefined, 1400))
      this.mounted = false
      const results = await Promise.allSettled(operations)
      await this.host.stop()
      for (const result of results)
        if (result.status === 'rejected' && reason(result.reason) !== 'Plugin connection closed')
          this.hooks.notice(this.card.manifest.name + ' cleanup — ' + reason(result.reason))
    })()
    return this.cleanup
  }
}
