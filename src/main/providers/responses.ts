import type { Delta, PromptMessage, Request } from '../generation/types'
import type { ResolveImage } from './encode'
import { array, events, num, object, str, type ObjectValue } from './http'
import { Collector, usage } from './collector'
import { reasoningProfile } from '../../shared/settings'

function inputs(messages: PromptMessage[], image: ResolveImage) {
  const input: ObjectValue[] = []
  for (const m of messages) {
    const content = m.image
      ? [
          ...(m.content ? [{ type: 'input_text', text: m.content }] : []),
          {
            type: 'input_image',
            image_url: 'data:' + m.image.mime + ';base64,' + image(m.image),
            detail: 'auto',
          },
        ]
      : m.content
    if (m.toolResult) {
      input.push({ type: 'function_call_output', call_id: m.toolResult.toolUseId, output: content })
      continue
    }
    // Only in-flight calls carry exact output items from this endpoint.
    // Across turns or provider changes use the portable transcript.
    const continuation = m.continuations?.[m.toolCalls?.[0]?.round ?? 0]
    if (continuation?.protocol === 'responses') {
      input.push(...continuation.items)
      continue
    }
    if (content) input.push({ role: m.role, content })
    for (const c of m.toolCalls ?? [])
      input.push({
        type: 'function_call',
        call_id: c.id,
        name: c.name,
        arguments: JSON.stringify(c.args),
      })
  }
  return input
}

export function responsesBody(
  { profile: p, tools }: Request,
  messages: PromptMessage[],
  image: ResolveImage,
) {
  return {
    input: inputs(messages, image),
    model: p.model,
    stream: p.streaming,
    store: false,
    max_output_tokens: p.maxTokens,
    ...(reasoningProfile(p)
      ? {
          reasoning: { effort: p.effort, summary: 'auto' },
          include: ['reasoning.encrypted_content'],
        }
      : { temperature: p.temperature, top_p: p.topP }),
    tools: tools.length ? tools.map((t) => ({ type: 'function', ...t, strict: false })) : undefined,
  }
}

// Some endpoints send deltas followed by full items. Others return just the
// completed response. Publish each visible piece once. Never execute a call
// from an incomplete response or use a response item ID as the call ID.
export async function* readResponses(response: Response): AsyncGenerator<Delta> {
  const partial = new Map<number, ObjectValue>()
  let textStreamed = false,
    summaryStreamed = false
  let finished: ObjectValue | undefined
  for await (const event of events(response)) {
    if (event === 'done') break
    const index = num(event.output_index)
    if (event.type === 'error' || event.type === 'response.failed' || event.error)
      throw Error('Provider interrupted the response')
    if (event.type === 'response.output_text.delta' || event.type === 'response.refusal.delta') {
      textStreamed = true
      yield { content: str(event.delta) }
    } else if (event.type === 'response.reasoning_summary_text.delta') {
      summaryStreamed = true
      yield { thinking: str(event.delta) }
    } else if (
      event.type === 'response.output_item.added' ||
      event.type === 'response.output_item.done'
    ) {
      if (partial.size >= 256 && !partial.has(index)) throw Error('Too many response items')
      partial.set(index, object(event.item))
    } else if (
      event.type === 'response.function_call_arguments.delta' ||
      event.type === 'response.function_call_arguments.done'
    ) {
      const item = partial.get(index)
      if (!item || item.type !== 'function_call') throw Error('Missing function call')
      item.arguments = event.type.endsWith('.done')
        ? str(event.arguments)
        : str(item.arguments) + str(event.delta)
      if (str(item.arguments).length > 1_000_000)
        throw Error('Tool arguments exceeded the size limit')
    } else if (event.type === 'response.completed' || event.type === 'response.incomplete') {
      finished = object(event.response)
      if (event.type === 'response.incomplete') finished.status = 'incomplete'
      break
    } else if (Array.isArray(event.output)) {
      finished = event
      break
    }
  }
  if (!finished) throw Error('Provider stream ended before completion')
  const complete = array(finished.output)
  const output = complete.length
    ? complete
    : [...partial].sort(([a], [b]) => a - b).map(([, item]) => item)
  if (output.length > 256) throw Error('Too many response items')
  const calls = new Collector()
  const items: ObjectValue[] = []
  for (const [i, item] of output.entries()) {
    switch (item.type) {
      case 'message':
        if (item.role !== 'assistant') break
        if (!textStreamed)
          for (const part of array(item.content)) {
            const text = str(part.text ?? part.refusal)
            if (text) yield { content: text }
          }
        items.push(item)
        break
      case 'reasoning':
        if (!summaryStreamed)
          for (const s of array(item.summary)) {
            if (str(s.text)) yield { thinking: str(s.text) }
          }
        if (str(item.encrypted_content)) items.push(item)
        break
      case 'function_call':
        if (!str(item.call_id) || item.status === 'incomplete')
          throw Error('Incomplete function call')
        calls.add(i, str(item.call_id), str(item.name), item.arguments)
        items.push(item)
        break
    }
  }
  if (finished.usage) yield { usage: usage(object(finished.usage), { input: 0, output: 0 }) }
  if (finished.status === 'incomplete') throw Error('Incomplete reply. Check the output limit.')
  if (finished.error || (finished.status && finished.status !== 'completed'))
    throw Error('Provider interrupted the response')
  const result = calls.finish()
  if (result.length) yield { calls: result, continuation: { protocol: 'responses', items } }
}
