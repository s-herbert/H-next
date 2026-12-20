// This file is shared with future adapters. Keep H service types, IPC names,
// generated IDs, database details and fixture setup on the adapter side.
type Call = { id: string; name: string; args: Record<string, unknown> }
type Reply = { chunks: string[]; toolCalls?: Call[]; error?: string; abortAfterFirst?: boolean }
type Message = { id: string; parentMessageId?: string; content: string }

export interface ScenarioApp {
  send(text: string, ...chunks: string[]): Promise<void>
  scripted(text: string, ...replies: Reply[]): Promise<void>
  retry(...chunks: string[]): Promise<void>
  restart(): Promise<void>
  previous(): Promise<void>
  active(): Message
  alternatives(id: string): string[]
  history(): string[]
  request(): string[][]
  requests(): {
    role: string
    content: string
    toolResult?: { toolUseId: string; toolName?: string }
  }[][]
  deltas(): string[]
  errors(): string[]
  edit(id: string, text: string): Promise<void>
  toggleHidden(id: string): Promise<void>
  delete(id: string): Promise<void>
  search(query: string): Promise<string[]>
  prompt(template: string, variables: Record<string, string>): Promise<void>
  enableSpeech(): Promise<void>
  replay(call: Call): Promise<void>
  actions(): string[]
  startSidequest(name: string): Promise<string>
  endSidequest(id: string, summary: string): Promise<void>
}

const echo = { id: 'test-call', name: 'echo', args: { label: 'Echo result' } }

type Scenario = (app: ScenarioApp) => Promise<void>

export const scenarios: Record<string, Scenario> = {
  'retry, reopen, swipe and continue': async (app) => {
    await app.send('Hello', 'Reply ', 'A')
    const first = app.active()
    expect(first.content).toBe('Reply A')
    await app.retry('Reply ', 'B')
    const second = app.active()
    expect(second.id).not.toBe(first.id)
    expect(first.parentMessageId).toBeTruthy()
    expect(second.parentMessageId).toBe(first.parentMessageId)
    expect(second.content).toBe('Reply B')
    await app.restart()
    expect(app.active()).toMatchObject({
      id: second.id,
      content: 'Reply B',
      parentMessageId: first.parentMessageId,
    })
    expect(app.alternatives(second.id)).toEqual(['Reply A', 'Reply B'])
    await app.previous()
    expect(app.active().id).toBe(first.id)
    await app.send('Continue', 'Next')
    expect(app.request()).toEqual([
      ['user', 'Hello'],
      ['assistant', 'Reply A'],
      ['user', 'Continue'],
    ])
    expect(app.alternatives(first.id)).toEqual(['Reply A', 'Reply B'])
    expect(app.history()).toEqual(['Hello', 'Reply A', 'Continue', 'Next'])
  },

  'search after edits, hide, reopen and delete': async (app) => {
    await app.send('Question', 'Violet')
    const { id } = app.active()
    await app.edit(id, 'Indigo')
    expect(await app.search('violet')).toEqual([])
    expect(await app.search('indigo')).toEqual([id])
    await app.toggleHidden(id)
    await app.restart()
    expect(await app.search('indigo')).toEqual([])
    await app.toggleHidden(id)
    expect(await app.search('indigo')).toEqual([id])
    await app.delete(id)
    expect(await app.search('indigo')).toEqual([])
    expect(await app.search('Question')).toEqual([])
    await app.restart()
    expect(await app.search('indigo')).toEqual([])
  },

  'search both alternatives after branch change and restart': async (app) => {
    await app.send('Question', 'Violet')
    const first = app.active()
    await app.retry('Indigo')
    const second = app.active()
    await app.previous()
    await app.restart()
    expect(app.active().id).toBe(first.id)
    expect(await app.search('violet')).toEqual([first.id])
    expect(await app.search('indigo')).toEqual([second.id])
  },

  'prompt ordering, interpolation and hidden history': async (app) => {
    await app.prompt('Start {{fixture}}', { fixture: 'orbit' })
    await app.send('Hello {{fixture}}', 'Secret')
    await app.toggleHidden(app.active().id)
    await app.send('Next', 'Done')
    expect(app.request()).toEqual([
      ['system', 'Start orbit'],
      ['user', 'Hello orbit'],
      ['user', 'Next'],
    ])
  },

  'stream ordering and cancellation preserve only the accepted prefix': async (app) => {
    await app.scripted('Abort this', { chunks: ['Hello', 'late'], abortAfterFirst: true })
    expect(app.deltas()).toEqual(['Hello'])
    await app.restart()
    expect(app.active().content).toBe('Hello')
    await app.send('Again', 'One', 'Two')
    expect(app.deltas()).toEqual(['One', 'Two'])
    expect(app.active().content).toBe('OneTwo')
  },

  'provider failure after a partial reply survives restart and retry': async (app) => {
    await expect(
      app.scripted('test', { chunks: ['par', 'tial'], error: 'outage' }),
    ).rejects.toThrow('outage')
    expect(app.active().content).toBe('partial')
    await app.restart()
    expect(app.active().content).toBe('partial')
    await app.retry('Recovered')
    expect(app.alternatives(app.active().id)).toEqual(['partial', 'Recovered'])
  },

  'provider error and retry': async (app) => {
    await expect(app.scripted('Hello', { chunks: [], error: 'Simulated outage' })).rejects.toThrow(
      'Simulated outage',
    )
    expect(app.errors()).toEqual(['Simulated outage'])
    await app.retry('Recovered')
    expect(app.active().content).toBe('Recovered')
  },

  'speech precedes deferred tool execution and replay needs no regeneration': async (app) => {
    await app.enableSpeech()
    await app.scripted('Say something', { chunks: ['Speaking'], toolCalls: [echo] })
    expect(app.actions()).toEqual(['speech', 'execute'])
    await app.replay(echo)
    expect(app.actions()).toEqual(['speech', 'execute', 'replay'])
    expect(app.requests()).toHaveLength(1)
  },

  'tool-only reply continues with the persisted result in context': async (app) => {
    await app.scripted('Call echo', { chunks: [], toolCalls: [echo] }, { chunks: ['Finished'] })
    expect(app.actions()).toEqual(['execute'])
    expect(app.requests().at(-1)?.at(-1)).toMatchObject({
      role: 'user',
      content: 'Echo result',
      toolResult: { toolUseId: echo.id, toolName: echo.name },
    })
    await app.restart()
    expect(app.active().content).toBe('Finished')
  },

  'successive tool replies deliver each result once and in order': async (app) => {
    const next = { ...echo, id: 'second-call', args: { label: 'Second result' } }
    await app.scripted(
      'Call twice',
      { chunks: [], toolCalls: [echo] },
      { chunks: [], toolCalls: [next] },
      { chunks: ['Both done'] },
    )
    expect(app.actions()).toEqual(['execute', 'execute'])
    expect(app.active().content).toBe('Both done')
    const results = app
      .requests()
      .at(-1)
      ?.filter((m) => m.toolResult)
    expect(results?.map((m) => [m.toolResult?.toolUseId, m.content])).toEqual([
      [echo.id, 'Echo result'],
      [next.id, 'Second result'],
    ])
  },

  'sidequest inherits history and places its checkpoint on return': async (app) => {
    await app.send('Parent', 'Main')
    const parent = app.active()
    const id = await app.startSidequest('Trip')
    await app.send('Child', 'Private answer')
    expect(app.request()).toContainEqual(['assistant', 'Main'])
    await app.endSidequest(id, 'Trip summary')
    expect(app.active().id).toBe(parent.id)
    await app.send('Back', 'Home')
    expect(app.history()).toEqual(['Parent', 'Main', 'Trip summary', 'Back', 'Home'])
    expect(app.request().flat().join(' ')).not.toContain('Private answer')
  },
}
