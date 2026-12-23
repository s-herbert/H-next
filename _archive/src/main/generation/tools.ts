import type { Call } from '../../shared/chat'
import type { Description, Tool, Outcome } from './types'

export function abortable<T>(work: Promise<T>, signal: AbortSignal): Promise<T> {
  if (signal.aborted) {
    void work.catch(() => {})
    return Promise.reject(signal.reason)
  }
  return new Promise((resolve, reject) => {
    const stop = () => reject(signal.reason)
    signal.addEventListener('abort', stop, { once: true })
    work.then(resolve, reject).finally(() => signal.removeEventListener('abort', stop))
  })
}
export type ToolSource = () => Tool[]
export const skipped = (reason: NonNullable<Outcome['skipped']>): Outcome => ({
  success: false,
  text: 'Skipped — ' + reason,
  skipped: reason,
})

export class ToolBox {
  private registered = new Map<string, Tool>()
  register(tool: Tool) {
    if (this.registered.has(tool.name)) throw Error('Tool name already registered — ' + tool.name)
    this.registered.set(tool.name, tool)
    return () => {
      if (this.registered.get(tool.name) === tool) this.registered.delete(tool.name)
    }
  }
  entries() {
    return Array.from(this.registered.values())
  }
  descriptions(): Description[] {
    return this.entries().map(({ name, description, parameters }) => ({
      name,
      description,
      parameters,
    }))
  }
  find(name: string) {
    return this.registered.get(name)
  }
  async run(
    call: Call,
    expected: Tool | undefined,
    conversationId: string,
    messageId: string,
    signal: AbortSignal,
    replay = false,
  ): Promise<Outcome> {
    if (signal.aborted) return skipped('cancelled')
    const tool = this.find(call.name)
    if (!tool || expected !== tool || tool.owner !== call.owner) return skipped('unavailable')
    if (replay && (!call.replayable || !tool.replayable))
      throw Error('This action cannot be replayed')
    const bounded = AbortSignal.any([signal, AbortSignal.timeout(45000)])
    try {
      return await abortable(
        tool.execute(structuredClone(call.args), {
          conversationId,
          messageId,
          signal: bounded,
          replay,
        }),
        bounded,
      )
    } catch (error) {
      if (signal.aborted) return skipped('cancelled')
      if (this.find(call.name) !== tool) return skipped('unavailable')
      return {
        success: false,
        text: error instanceof Error ? error.message : 'Tool execution failed',
      }
    }
  }
}
