import type { Call } from '../../shared/chat'
import type { Request, Model, PromptMessage } from '../generation/types'

export type Script = {
  chunks: string[]
  toolCalls?: Call[]
  error?: string
  abortAfterFirst?: boolean
  delayMs?: number
}
export class Scripted implements Model {
  requests: PromptMessage[][] = []
  offered: Request['tools'][] = []
  constructor(
    readonly scripts: Script[] = [],
    private readonly abort = () => {},
  ) {}
  async *stream(request: Request, signal: AbortSignal) {
    this.requests.push(structuredClone(request.messages))
    this.offered.push(structuredClone(request.tools))
    const script = this.scripts.shift()
    if (!script) throw Error('Unexpected model request')
    for (const content of script.chunks) {
      signal.throwIfAborted()
      if (script.delayMs) await new Promise((r) => setTimeout(r, script.delayMs))
      yield { content }
      if (script.abortAfterFirst) {
        this.abort()
        return
      }
    }
    if (script.error) throw Error(script.error)
    if (script.toolCalls) yield { calls: script.toolCalls }
  }
}
