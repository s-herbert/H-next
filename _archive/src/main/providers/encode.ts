import type { MediaRef } from '../../shared/chat'
import type { PromptMessage, Request } from '../generation/types'
import { endpoint } from '../settings'
import { responsesBody } from './responses'

export type ResolveImage = (image: MediaRef) => string
export function splitRounds(messages: PromptMessage[]) {
  // The stored response is a single text, even across several tool continuations.
  const result: PromptMessage[] = []
  for (let i = 0; i < messages.length; i++) {
    const message = messages[i]
    if (!message.toolCalls?.length) {
      result.push(message)
      continue
    }
    const outputs = new Map<string, PromptMessage>()
    while (messages[i + 1]?.toolResult) {
      const next = messages[++i]
      outputs.set(next.toolResult!.toolUseId, next)
    }
    const rounds = new Map<number, typeof message.toolCalls>()
    for (const call of message.toolCalls) {
      const round = call.round ?? 0
      const group = rounds.get(round) ?? []
      group.push(call)
      rounds.set(round, group)
    }
    let from = 0
    for (const calls of rounds.values()) {
      const until = Math.min(message.content.length, calls.at(-1)!.offset ?? message.content.length)
      result.push({
        role: 'assistant',
        content: message.content.slice(from, until),
        toolCalls: calls,
        continuations: message.continuations,
      })
      for (const call of calls) {
        const output = outputs.get(call.id)
        if (output) result.push(output)
      }
      from = until
    }
    const rest = message.content.slice(from).replace(/^\n\n/, '')
    if (rest) result.push({ role: 'assistant', content: rest })
  }
  return result
}
function openAI(messages: PromptMessage[], image: ResolveImage) {
  const rows: unknown[] = []
  const frames: MediaRef[] = []
  const visual = (ref: MediaRef) => ({
    type: 'image_url',
    image_url: { url: 'data:' + ref.mime + ';base64,' + image(ref) },
  })
  const attachFrames = () => {
    if (!frames.length) return
    // A user image may follow a batch only after all requested tool IDs are answered.
    rows.push({
      role: 'user',
      content: [{ type: 'text', text: 'Current frame' }, ...frames.map(visual)],
    })
    frames.length = 0
  }
  for (const m of messages) {
    if (m.toolResult) {
      rows.push({ role: 'tool', tool_call_id: m.toolResult.toolUseId, content: m.content })
      if (m.image) frames.push(m.image)
      continue
    }
    attachFrames()
    const content = m.image ? [{ type: 'text', text: m.content }, visual(m.image)] : m.content
    rows.push({
      role: m.role,
      content,
      tool_calls: m.toolCalls?.map((call) => ({
        id: call.id,
        type: 'function',
        function: { name: call.name, arguments: JSON.stringify(call.args) },
      })),
    })
  }
  attachFrames()
  return rows
}
function anthropic(messages: PromptMessage[], image: ResolveImage) {
  const out: { role: string; content: unknown[] }[] = []
  for (const m of messages) {
    if (m.role === 'system') continue
    const parts: unknown[] = []
    if (m.image)
      parts.push({
        type: 'image',
        source: { type: 'base64', media_type: m.image.mime, data: image(m.image) },
      })
    if (m.content) parts.push({ type: 'text', text: m.content })
    for (const c of m.toolCalls ?? [])
      parts.push({ type: 'tool_use', id: c.id, name: c.name, input: c.args })
    const content = m.toolResult
      ? [
          {
            type: 'tool_result',
            tool_use_id: m.toolResult.toolUseId,
            content: parts,
            is_error: !!m.toolResult.failed,
          },
        ]
      : parts
    const last = out.at(-1)
    if (last?.role === m.role) last.content.push(...content)
    else if (content.length) out.push({ role: m.role, content })
  }
  return out
}
function gemini(messages: PromptMessage[], image: ResolveImage) {
  const out: { role: string; parts: unknown[] }[] = []
  for (const m of messages) {
    if (m.role === 'system') continue
    const parts: unknown[] = []
    if (m.toolResult)
      parts.push({
        functionResponse: {
          name: m.toolResult.toolName,
          response: m.toolResult.failed ? { error: m.content } : { output: m.content },
        },
      })
    else if (m.content) parts.push({ text: m.content })
    if (m.image) parts.push({ inlineData: { mimeType: m.image.mime, data: image(m.image) } })
    for (const c of m.toolCalls ?? [])
      parts.push({ functionCall: { name: c.name, args: c.args }, thoughtSignature: c.signature })
    const role = m.role === 'assistant' ? 'model' : 'user'
    const last = out.at(-1)
    if (last?.role === role) last.parts.push(...parts)
    else if (parts.length) out.push({ role, parts })
  }
  return out
}
export function encode(request: Request, key: string, image: ResolveImage) {
  const { profile: p, tools } = request
  const base = endpoint(p.baseUrl)
  const messages = splitRounds(request.messages)
  const system = messages
    .filter((m) => m.role === 'system')
    .map((m) => m.content)
    .join('\n\n')
  const headers: Record<string, string> = { 'content-type': 'application/json' }
  if (p.protocol === 'anthropic') {
    headers['x-api-key'] = key
    headers['anthropic-version'] = '2023-06-01'
    const body = {
      model: p.model,
      stream: p.streaming,
      max_tokens: p.maxTokens,
      temperature: Math.min(1, p.temperature),
      system: system || undefined,
      messages: anthropic(messages, image),
      tools: tools.length
        ? tools.map((t) => ({
            name: t.name,
            description: t.description,
            input_schema: t.parameters,
          }))
        : undefined,
    }
    return { url: base + '/messages', headers, body }
  }
  if (p.protocol === 'gemini') {
    headers['x-goog-api-key'] = key
    const url =
      base +
      '/models/' +
      encodeURIComponent(p.model.replace(/^models\//, '')) +
      (p.streaming ? ':streamGenerateContent?alt=sse' : ':generateContent')
    const body = {
      systemInstruction: system ? { parts: [{ text: system }] } : undefined,
      contents: gemini(messages, image),
      generationConfig: { maxOutputTokens: p.maxTokens, temperature: p.temperature, topP: p.topP },
      tools: tools.length
        ? [
            {
              functionDeclarations: tools.map((t) => ({
                name: t.name,
                description: t.description,
                parametersJsonSchema: t.parameters,
              })),
            },
          ]
        : undefined,
      safetySettings:
        p.safety === 'provider'
          ? undefined
          : ['HARASSMENT', 'HATE_SPEECH', 'SEXUALLY_EXPLICIT', 'DANGEROUS_CONTENT'].map(
              (category) => ({ category: 'HARM_CATEGORY_' + category, threshold: p.safety }),
            ),
    }
    return { url, headers, body }
  }
  if (key) headers.authorization = 'Bearer ' + key
  if (p.protocol === 'responses')
    return { url: base + '/responses', headers, body: responsesBody(request, messages, image) }
  const official = new URL(base).hostname === 'api.openai.com'
  const reasoning = official && /^(?:o\d|gpt-5)/.test(p.model)
  const body = {
    model: p.model,
    stream: p.streaming,
    messages: openAI(messages, image),
    stream_options: official && p.streaming ? { include_usage: true } : undefined,
    [official ? 'max_completion_tokens' : 'max_tokens']: p.maxTokens,
    ...(!reasoning ? { temperature: p.temperature, top_p: p.topP } : {}),
    tools: tools.length ? tools.map((t) => ({ type: 'function', function: t })) : undefined,
  }
  return { url: base + '/chat/completions', headers, body }
}
