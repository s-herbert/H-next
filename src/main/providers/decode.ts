import { randomUUID } from 'node:crypto'
import type { Call, Usage } from '../../shared/chat'
import type { Profile } from '../../shared/settings'
import type { Delta } from '../generation/types'
import { array, events, num, object, str, type ObjectValue } from './http'

class Collector {
  private calls = new Map<number, Call & { json: string }>()
  add(index: number, id: string, name: string, input: unknown, signature?: string) {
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
function usage(data: ObjectValue, prior: Usage) {
  return {
    input: num(data.prompt_tokens ?? data.input_tokens ?? data.promptTokenCount ?? prior.input),
    output: num(
      data.completion_tokens ?? data.output_tokens ?? data.candidatesTokenCount ?? prior.output,
    ),
    cached: num(
      object(data.prompt_tokens_details).cached_tokens ??
        data.cache_read_input_tokens ??
        data.cachedContentTokenCount ??
        prior.cached,
    ),
  }
}
export async function* decode(
  response: Response,
  protocol: Profile['protocol'],
): AsyncGenerator<Delta> {
  const calls = new Collector()
  let ended = false
  let tokens: Usage = { input: 0, output: 0 }
  let index = 0
  for await (const e of events(response)) {
    if (e === 'done') {
      ended = true
      break
    }
    if (e.type === 'error' || e.error) throw Error('Provider interrupted the response')
    let data = e.usage
    if (protocol === 'anthropic') {
      if (e.type === 'message_start') data = object(e.message).usage
      if (e.type === 'content_block_start' || Array.isArray(e.content)) {
        const blocks = Array.isArray(e.content) ? array(e.content) : [object(e.content_block)]
        for (const [i, b] of blocks.entries()) {
          if (b.type === 'tool_use') calls.add(num(e.index ?? i), str(b.id), str(b.name), b.input)
          if (b.text) yield { content: str(b.text) }
          if (b.thinking) yield { thinking: str(b.thinking) }
        }
      } else if (e.type === 'content_block_delta') {
        const d = object(e.delta)
        if (d.type === 'input_json_delta') calls.add(num(e.index), '', '', d.partial_json)
        if (d.text) yield { content: str(d.text) }
        if (d.thinking) yield { thinking: str(d.thinking) }
      }
      if (e.type === 'message_stop') ended = true
    } else if (protocol === 'gemini') {
      data = e.usageMetadata
      if (object(e.promptFeedback).blockReason) throw Error('Provider declined this prompt')
      const candidate = array(e.candidates)[0] ?? {}
      for (const p of array(object(candidate.content).parts)) {
        if (p.text) yield p.thought ? { thinking: str(p.text) } : { content: str(p.text) }
        if (p.functionCall) {
          const c = object(p.functionCall)
          calls.add(index++, str(c.id), str(c.name), c.args, str(p.thoughtSignature) || undefined)
        }
      }
      if (candidate.finishReason) {
        if (!['STOP', 'MAX_TOKENS'].includes(str(candidate.finishReason)))
          throw Error('Gemini stopped the response — ' + str(candidate.finishReason))
        ended = true
      }
    } else {
      const choice = array(e.choices)[0] ?? {}
      const d = object(choice.delta ?? choice.message)
      if (d.content) yield { content: str(d.content) }
      if (d.reasoning_content || d.reasoning)
        yield { thinking: str(d.reasoning_content ?? d.reasoning) }
      for (const [i, t] of array(d.tool_calls).entries()) {
        const f = object(t.function)
        calls.add(num(t.index ?? i), str(t.id), str(f.name), f.arguments)
      }
      if (choice.finish_reason === 'content_filter') throw Error('Provider stopped the response')
      if (choice.finish_reason) ended = true
    }
    if (data) {
      tokens = usage(object(data), tokens)
      yield { usage: tokens }
    }
  }
  if (!ended) throw Error('Provider stream ended before completion')
  const result = calls.finish()
  if (result.length) yield { calls: result }
}
