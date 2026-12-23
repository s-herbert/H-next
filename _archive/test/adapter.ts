import type { ScenarioApp } from './scenarios'

type Call = { id: string; name: string; args: Record<string, unknown> }
type Observation = {
  id: string
  parentMessageId?: string
  role: string
  content: string
  hidden?: boolean
  type?: string
  toolCalls?: Call[]
  toolCallId?: string
  toolName?: string
}
export type Driver = ScenarioApp & {
  observe(): { messages: Observation[]; active?: string }
  requests(): {
    role: string
    content: string
    toolCalls?: Call[]
    toolResult?: { toolUseId: string; toolName?: string }
  }[][]
}

export function aliases() {
  const names = new Map<string, string>()
  return (id?: string) => {
    if (!id) return null
    if (!names.has(id)) names.set(id, 'm' + (names.size + 1))
    return names.get(id)!
  }
}

export function adapt(driver: Driver) {
  const alias = aliases()
  const transcript: unknown[] = []
  const project = (calls?: Call[]) => calls?.map(({ id, name, args }) => ({ id, name, args }))
  const snapshot = (step: string) => {
    const state = driver.observe()
    const messages = state.messages.map((m) => ({
      id: alias(m.id),
      parent: alias(m.parentMessageId),
      role: m.role,
      content: m.content,
      hidden: !!m.hidden,
      type: m.type,
      toolCallId: m.toolCallId,
      toolName: m.toolName,
      calls: project(m.toolCalls),
    }))
    const requests = driver.requests().map((request) =>
      request.map((m) => ({
        role: m.role,
        content: m.content,
        toolCalls: project('toolCalls' in m ? (m.toolCalls as Call[]) : undefined),
        toolResult: m.toolResult,
      })),
    )
    transcript.push(
      structuredClone({
        step,
        messages,
        active: alias(state.active),
        requests,
        deltas: driver.deltas(),
        errors: driver.errors(),
        actions: driver.actions(),
      }),
    )
  }
  const app: ScenarioApp = {
    ...driver,
    async restart() {
      snapshot('before restart')
      await driver.restart()
      snapshot('reopened')
    },
    async search(query) {
      const results = await driver.search(query)
      transcript.push({ query, results: results.map(alias) })
      return results
    },
    async startSidequest(name) {
      snapshot('parent')
      return driver.startSidequest(name)
    },
    async endSidequest(id, summary) {
      snapshot('sidequest')
      return driver.endSidequest(id, summary)
    },
  }
  return {
    app,
    finish() {
      snapshot('finished')
      return JSON.parse(JSON.stringify(transcript)) as unknown[]
    },
  }
}
