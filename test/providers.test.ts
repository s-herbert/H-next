import { decode } from '../src/main/providers/decode'
import { encode, splitRounds } from '../src/main/providers/encode'
import { Models } from '../src/main/providers/model'
import { defaults, type Profile } from '../src/shared/settings'
import type { Delta, Request } from '../src/main/generation/types'

function stream(...data: unknown[]) {
  const raw = data
    .map((d) => 'data: ' + (typeof d === 'string' ? d : JSON.stringify(d)) + '\r\n\r\n')
    .join('')
  return new Response(
    new ReadableStream({
      start(controller) {
        const bytes = new TextEncoder().encode(': keep-alive\r\n' + raw)
        for (let i = 0; i < bytes.length; i += 3) controller.enqueue(bytes.slice(i, i + 3))
        controller.close()
      },
    }),
    { headers: { 'Content-Type': 'text/event-stream' } },
  )
}
const request = (protocol: Profile['protocol']): Request => ({
  profile: defaults.profiles.find((p) => p.protocol === protocol && p.id !== 'ollama')!,
  messages: [
    { role: 'system', content: 'Header' },
    { role: 'user', content: 'Question', image: { id: 'i', name: 'image', mime: 'image/png' } },
    {
      role: 'assistant',
      content: 'five.\n\nDone',
      toolCalls: [
        { id: 'a', name: 'echo', args: { file_name: 'x' }, offset: 0, round: 0 },
        { id: 'b', name: 'echo', args: { label: 'B' }, offset: 5, round: 1, signature: 'remember' },
      ],
    },
    { role: 'user', content: 'one', toolResult: { toolUseId: 'a', toolName: 'echo' } },
    { role: 'user', content: 'two', toolResult: { toolUseId: 'b', toolName: 'echo' } },
  ],
  tools: [{ name: 'echo', description: 'Repeat', parameters: { type: 'object' } }],
})
async function collect(output: AsyncIterable<Delta>) {
  const result = []
  for await (const part of output) result.push(part)
  return result
}

it('assembles split OpenAI arguments and UTF-8 with CRLF, retains usage and credential isolation', async () => {
  const response = stream(
    {
      choices: [
        {
          delta: {
            content: '🌒',
            tool_calls: [{ index: 0, id: 'c', function: { name: 'echo', arguments: '{"file_' } }],
          },
        },
      ],
    },
    {
      choices: [
        {
          delta: { tool_calls: [{ index: 0, function: { arguments: 'name":"a"}' } }] },
          finish_reason: 'tool_calls',
        },
      ],
    },
    { choices: [], usage: { prompt_tokens: 4, completion_tokens: 5 } },
    '[DONE]',
  )
  const transport: typeof fetch = async (url, init) => {
    expect(url).toBe('https://api.openai.com/v1/chat/completions')
    expect(init?.redirect).toBe('error')
    expect(init?.headers).toMatchObject({ authorization: 'Bearer synthetic' })
    expect(JSON.stringify(init?.body)).not.toContain('synthetic')
    return response
  }
  const model = new Models(
    () => 'synthetic',
    () => 'Zg==',
    transport,
  )
  expect(
    await collect(model.stream(request('openai'), new AbortController().signal)),
  ).toMatchObject([
    { content: '🌒' },
    { usage: { input: 4, output: 5 } },
    { calls: [{ id: 'c', name: 'echo', args: { file_name: 'a' } }] },
  ])
})

it('handles Anthropic partial JSON, thinking, usage across events and tool data', async () => {
  const response = stream(
    { type: 'message_start', message: { usage: { input_tokens: 9 } } },
    {
      type: 'content_block_delta',
      index: 0,
      delta: { type: 'thinking_delta', thinking: 'thought' },
    },
    { type: 'content_block_delta', index: 1, delta: { type: 'text_delta', text: 'reply' } },
    {
      type: 'content_block_start',
      index: 2,
      content_block: { type: 'tool_use', id: 'c', name: 'echo', input: {} },
    },
    {
      type: 'content_block_delta',
      index: 2,
      delta: { type: 'input_json_delta', partial_json: '{"raw_key":1}' },
    },
    { type: 'message_delta', usage: { output_tokens: 3 } },
    { type: 'message_stop' },
  )
  expect(await collect(decode(response, 'anthropic'))).toMatchObject([
    { usage: { input: 9 } },
    { thinking: 'thought' },
    { content: 'reply' },
    { usage: { input: 9, output: 3 } },
    { calls: [{ name: 'echo', args: { raw_key: 1 } }] },
  ])
})
it('handles Gemini thoughts, function signatures and non-streamed output', async () => {
  const response = Response.json({
    candidates: [
      {
        content: {
          parts: [
            { text: 'thought', thought: true },
            { text: 'body' },
            { functionCall: { name: 'echo', args: { file_name: 'x' } }, thoughtSignature: 'token' },
          ],
        },
        finishReason: 'STOP',
      },
    ],
  })
  expect(await collect(decode(response, 'gemini'))).toMatchObject([
    { thinking: 'thought' },
    { content: 'body' },
    { calls: [{ name: 'echo', args: { file_name: 'x' }, signature: 'token' }] },
  ])
})
it.each(['openai', 'gemini', 'anthropic'] as const)(
  'encodes roles, tool rounds, images and configuration for %s',
  (protocol) => {
    const r = request(protocol)
    expect(splitRounds(r.messages).map((m) => m.content)).toEqual([
      'Header',
      'Question',
      '',
      'one',
      'five.',
      'two',
      'Done',
    ])
    const { headers, body, url } = encode(r, 'synthetic-key', () => 'Zg==')
    expect(Object.values(headers).join(' ')).toContain('synthetic-key')
    const wire = JSON.stringify(body)
    expect(wire).toContain('Zg==')
    expect(wire).toContain('file_name')
    expect(wire + url).not.toContain('synthetic-key')
    if (protocol === 'gemini') {
      expect(wire).toContain('remember')
      expect(wire).not.toContain('safetySettings')
      r.profile = { ...r.profile, safety: 'BLOCK_ONLY_HIGH' }
      expect(JSON.stringify(encode(r, 'key', () => '').body)).toContain('BLOCK_ONLY_HIGH')
    }
  },
)
it('surfaces incomplete streams and malformed calls without losing an accepted prefix', async () => {
  const broken = decode(stream({ choices: [{ delta: { content: 'accepted' } }] }), 'openai')
  expect(await broken.next()).toMatchObject({ value: { content: 'accepted' } })
  await expect(broken.next()).rejects.toThrow('before completion')
  const bad = stream({
    choices: [
      {
        delta: { tool_calls: [{ function: { name: 'echo', arguments: '{' } }] },
        finish_reason: 'tool_calls',
      },
    ],
  })
  await expect(collect(decode(bad, 'openai'))).rejects.toThrow('Invalid tool')
})
it('never echoes an upstream error body or follows redirects with a key', async () => {
  const model = new Models(
    () => 'fixture',
    () => '',
    async () => new Response('credential and private chat', { status: 401 }),
  )
  await expect(
    collect(model.stream(request('openai'), new AbortController().signal)),
  ).rejects.toThrow('HTTP 401. Check access and API key.')
})

it('finishes all OpenAI tool results before attaching captured frames to the next user message', () => {
  const r = request('openai')
  const [first, second] = r.messages[2].toolCalls!
  second.round = first.round
  r.messages[3].image = { id: 'frame', name: 'frame.jpg', mime: 'image/jpeg' }
  const body = encode(r, '', (image) => image.id).body
  if (!('messages' in body)) throw Error('Expected OpenAI messages')
  const messages = body.messages as { role: string; content: unknown }[]
  expect(messages.map((m) => m.role)).toEqual([
    'system',
    'user',
    'assistant',
    'tool',
    'tool',
    'user',
    'assistant',
  ])
  expect(messages.slice(3, 5)).toEqual([
    { role: 'tool', tool_call_id: 'a', content: 'one' },
    { role: 'tool', tool_call_id: 'b', content: 'two' },
  ])
  expect(messages[5].content).toContainEqual({
    type: 'image_url',
    image_url: { url: 'data:image/jpeg;base64,frame' },
  })
})
