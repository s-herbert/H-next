import { randomUUID } from 'node:crypto'
import type { Call, Usage } from '../../shared/chat'
import { num, object, type ObjectValue } from './http'

export class Collector {
  private calls = new Map<number, Call & { json: string }>()
  add(index: number, id: string, name: string, input: unknown, signature?: string) {
    if (!this.calls.has(index) && this.calls.size >= 32)
      throw Error('Too many actions in one response')
    const call = this.calls.get(index) ?? { id: '', name: '', args: {}, json: '', signature }
    if (id) call.id = id
    if (name) call.name += name
    if (typeof input === 'string') call.json += input
    else if (input) call.args = object(input)
    if (call.json.length > 1_000_000) throw Error('Tool arguments exceeded the size limit')
    this.calls.set(index, call)
  }
  finish(): Call[] {
    return [...this.calls.values()].map(({ json, ...call }) => {
      if (!call.name) throw Error('Missing tool name')
      if (json) {
        let args: unknown
        try {
          args = JSON.parse(json)
        } catch {
          throw Error('Invalid tool arguments for ' + call.name)
        }
        if (!args || typeof args !== 'object' || Array.isArray(args))
          throw Error('Expected named tool arguments')
        call.args = args as Record<string, unknown>
      }
      if (!call.id) call.id = 'call_' + randomUUID()
      return call
    })
  }
}
export function usage(data: ObjectValue, prior: Usage) {
  return {
    input: num(data.prompt_tokens ?? data.input_tokens ?? data.promptTokenCount ?? prior.input),
    output: num(
      data.completion_tokens ?? data.output_tokens ?? data.candidatesTokenCount ?? prior.output,
    ),
    cached: num(
      object(data.prompt_tokens_details ?? data.input_tokens_details).cached_tokens ??
        data.cache_read_input_tokens ??
        data.cachedContentTokenCount ??
        prior.cached,
    ),
  }
}
