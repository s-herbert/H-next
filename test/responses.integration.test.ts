import { Models } from '../src/main/providers/model'
import { encode } from '../src/main/providers/encode'
import { decode } from '../src/main/providers/decode'
import { Turns } from '../src/main/generation/turns'
import { defaults } from '../src/shared/settings'
import { setup } from './services'
import { onDisk } from './disk'

function stream(...events: unknown[]) {
  const bytes = new TextEncoder().encode(
    events.map((item) => 'data: ' + JSON.stringify(item) + '\r\n\r\n').join(''),
  )
  return new Response(
    new ReadableStream({
      start(controller) {
        for (let i = 0; i < bytes.length; i += 7) controller.enqueue(bytes.slice(i, i + 7))
        controller.close()
      },
    }),
    { headers: { 'Content-Type': 'text/event-stream' } },
  )
}
const item = {
  type: 'function_call',
  id: 'fc_1',
  call_id: 'call_1',
  name: 'echo',
  arguments: '{"file_name":"exact","label":"done"}',
}
const thought = {
  type: 'reasoning',
  id: 'rs_1',
  summary: [{ type: 'summary_text', text: 'Looking up the signal' }],
  encrypted_content: 'synthetic opaque state',
}
const message = {
  type: 'message',
  role: 'assistant',
  content: [{ type: 'output_text', text: 'A signal. 🌒' }],
}
const usage = { input_tokens: 27, output_tokens: 12, input_tokens_details: { cached_tokens: 9 } }
const complete = (output: unknown[]) => ({
  type: 'response.completed',
  response: { status: 'completed', output, usage },
})

it.each(['openai-responses', 'meta'])(
  'keeps %s output items only for matching tool continuations and saves portable results',
  (id) =>
    onDisk(async (disk) => {
      const s = setup(disk)
      s.settings.profileId = id
      const profile = s.settings.profiles.find((p) => p.id === id)!
      const requests: Record<string, unknown>[] = []
      const transport: typeof fetch = async (url, init) => {
        expect(url).toBe(profile.baseUrl + '/responses')
        expect(init?.headers).toMatchObject({ authorization: 'Bearer fixture' })
        expect(init?.redirect).toBe('error')
        const body = JSON.parse(String(init?.body))
        requests.push(body)
        expect(body).toMatchObject({
          model: profile.model,
          store: false,
          stream: true,
          tools: [{ type: 'function', name: 'echo', strict: false }],
        })
        expect(body).not.toHaveProperty('temperature')
        if (requests.length === 1)
          return stream(
            { type: 'response.reasoning_summary_text.delta', delta: 'Looking up the signal' },
            { type: 'response.output_item.done', output_index: 0, item: thought },
            {
              type: 'response.output_item.added',
              output_index: 1,
              item: { ...item, arguments: '' },
            },
            {
              type: 'response.function_call_arguments.delta',
              output_index: 1,
              delta: item.arguments.slice(0, 8),
            },
            {
              type: 'response.function_call_arguments.delta',
              output_index: 1,
              delta: item.arguments.slice(8),
            },
            {
              type: 'response.function_call_arguments.done',
              output_index: 1,
              arguments: item.arguments,
            },
            { type: 'response.output_item.done', output_index: 1, item },
            complete([thought, item]),
          )
        return stream(
          { type: 'response.output_text.delta', delta: 'A signal. ' },
          { type: 'response.output_text.delta', delta: '🌒' },
          complete([message]),
        )
      }
      const model = new Models(
        () => 'fixture',
        () => '',
        transport,
      )
      const turns = new Turns({
        chat: s.chat,
        tools: s.tools,
        lane: s.lane,
        settings: () => s.settings,
        event: (e) => s.events.push(e),
        model,
      })
      await turns.run({ type: 'send', text: 'Go' })
      expect(s.actions).toEqual(['execute'])
      expect(requests[1].input).toEqual([
        { role: 'user', content: 'Go' },
        thought,
        item,
        { type: 'function_call_output', call_id: 'call_1', output: 'done' },
      ])
      expect(s.active()).toMatchObject({
        content: 'A signal. 🌒',
        thinking: 'Looking up the signal',
        usage: { input: 54, output: 24, cached: 18 },
        toolCalls: [{ id: 'call_1', args: { file_name: 'exact', label: 'done' } }],
      })
      expect(s.events.filter((e) => e.kind === 'thinking')).toHaveLength(1)
      await turns.run({ type: 'send', text: 'Again' })
      expect(JSON.stringify(requests[2])).not.toContain(thought.encrypted_content)
      expect(requests[2].input).toContainEqual({
        type: 'function_call_output',
        call_id: 'call_1',
        output: 'done',
      })
      const chat = disk.restart()
      expect(JSON.stringify(chat.history(undefined, true))).not.toContain(thought.encrypted_content)
      expect(chat.history().map((m) => m.content)).toEqual([
        'Go',
        'A signal. 🌒',
        'Again',
        'A signal. 🌒',
      ])
    }),
)

it('encodes stored tools and images for a non-reasoning Responses endpoint', async () => {
  const profile = {
    ...defaults.profiles.find((p) => p.id === 'openai-responses')!,
    model: 'plain',
    streaming: false,
  }
  const image = { id: 'i', name: 'note', mime: 'image/jpeg' }
  const result = encode(
    {
      profile,
      tools: [],
      messages: [
        { role: 'user', content: 'look', image },
        { role: 'assistant', content: '', toolCalls: [{ id: 'a', name: 'frame', args: {} }] },
        {
          role: 'user',
          content: 'frame',
          toolResult: { toolName: 'frame', toolUseId: 'a' },
          image,
        },
      ],
    },
    '',
    () => 'aW1n',
  )
  expect(result.body).toMatchObject({
    stream: false,
    temperature: profile.temperature,
    input: [
      {
        role: 'user',
        content: [
          { type: 'input_text', text: 'look' },
          { type: 'input_image', image_url: 'data:image/jpeg;base64,aW1n' },
        ],
      },
      { type: 'function_call', call_id: 'a', arguments: '{}' },
      {
        type: 'function_call_output',
        call_id: 'a',
        output: [
          { type: 'input_text', text: 'frame' },
          { type: 'input_image', detail: 'auto' },
        ],
      },
    ],
  })
  const pieces = []
  for await (const delta of decode(
    Response.json({ output: [message], status: 'completed', usage }),
    'responses',
  ))
    pieces.push(delta)
  expect(pieces).toEqual([
    { content: 'A signal. 🌒' },
    { usage: { input: 27, output: 12, cached: 9 } },
  ])
})
it.each(['response.failed', 'response.incomplete', 'disconnected'])(
  'preserves the accepted prefix without dispatching %s actions',
  (kind) =>
    onDisk(async (disk) => {
      const s = setup(disk)
      s.settings.profileId = 'openai-responses'
      const model = new Models(
        () => 'fixture',
        () => '',
        async () =>
          stream(
            { type: 'response.output_text.delta', delta: 'Keep me.' },
            { type: 'response.output_item.done', item, output_index: 0 },
            { type: kind, response: { output: [item], error: { message: 'upstream secret' } } },
          ),
      )
      const turns = new Turns({
        chat: s.chat,
        tools: s.tools,
        lane: s.lane,
        settings: () => s.settings,
        event: () => {},
        model,
      })
      await expect(turns.run({ type: 'send', text: 'go' })).rejects.toThrow(
        /incomplete|interrupted|before completion/i,
      )
      expect(s.actions).toEqual([])
      const chat = disk.restart()
      expect(chat.active).toMatchObject({ content: 'Keep me.', status: 'failed' })
      expect(chat.active?.error).not.toContain('upstream secret')
      expect(chat.active?.toolCalls).toBeUndefined()
    }),
)
