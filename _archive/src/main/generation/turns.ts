import { actionKey, presetOf, profileOf, type Settings } from '../../shared/settings'
import type { Call, MediaRef, Message, Usage } from '../../shared/chat'
import type { Conversations } from '../chat/conversations'
import type { Lane } from '../playback/lane'
import {
  expand,
  historyMessages,
  prompt,
  questVariables,
  PrefixGuard,
  variables,
  type Variables,
} from './prompt'
import type { Continuation, GenerationEvent, Model, Outcome, Tool } from './types'
import { ToolBox, abortable, skipped } from './tools'

export type Intent =
  | { type: 'send'; text: string; image?: MediaRef }
  | { type: 'retry'; id: string }
  | { type: 'rewrite'; id: string; text: string }
  | { type: 'continue' }

export interface TurnServices {
  chat: Conversations
  settings: () => Settings
  model: Model
  lane: Lane
  tools: ToolBox
  variables?: () => Promise<Variables>
  event: (event: GenerationEvent) => void
}
const addUsage = (a: Usage | undefined, b: Usage): Usage => ({
  input: (a?.input ?? 0) + b.input,
  output: (a?.output ?? 0) + b.output,
  cached: (a?.cached ?? 0) + (b.cached ?? 0),
})
const errorText = (error: unknown) =>
  error instanceof Error ? error.message : 'Provider request failed'
const maxRounds = 6

export class Turns {
  private running?: { controller: AbortController; result: Promise<void> }
  constructor(private readonly services: TurnServices) {}
  get busy() {
    return !!this.running
  }
  async cancel() {
    const active = this.running
    active?.controller.abort()
    await active?.result.catch(() => {})
  }
  run(input: Intent) {
    if (this.running) throw Error('Finish or cancel the current reply first')
    const controller = new AbortController()
    const result = Promise.resolve()
      .then(() => this.generate(input, controller.signal))
      .finally(() => {
        this.running = undefined
      })
    this.running = { controller, result }
    return result
  }
  private begin(intent: Intent, config: Settings, vars: Variables) {
    const { chat } = this.services
    const preset = presetOf(config)
    if (intent.type === 'retry') return chat.retry(intent.id, preset.character)
    if (intent.type === 'continue')
      return chat.add({
        role: 'assistant',
        content: '',
        status: 'streaming',
        speaker: preset.character,
      })
    const previous = intent.type === 'rewrite' ? chat.tree.get(intent.id) : undefined
    if (previous && previous.role !== 'user') throw Error('Choose a user message to branch from')
    const image = intent.type === 'send' ? intent.image : previous?.image
    const content = expand(intent.text, vars)
    if (!content.trim() && !image) throw Error('Write a message or attach an image')
    return chat.begin(
      content,
      preset.user,
      preset.character,
      image,
      previous ? (previous.parentMessageId ?? null) : undefined,
    )
  }
  private async generate(intent: Intent, signal: AbortSignal) {
    const { chat, event, lane, tools, model } = this.services
    const settings = this.services.settings()
    const profile = profileOf(settings)
    const overrides = new Map(presetOf(settings).overrides?.map((rule) => [actionKey(rule), rule]))
    const initial = {
      lastMessage: chat.active?.content ?? '',
      ...questVariables(chat.sidequest),
    }
    const resolveVariables = async () =>
      variables(settings, {
        ...initial,
        ...(await abortable(this.services.variables?.() ?? Promise.resolve({}), signal)),
      })
    const vars = await resolveVariables()
    signal.throwIfAborted()
    const message = this.begin(intent, settings, vars)
    const messageId = message.id
    const conversationId = chat.current.id
    let content = '',
      thinking = '',
      usage: Usage | undefined
    let batch: ReturnType<Lane['batch']> | undefined
    let requested: Outcome['sidequest']
    const complete = () => ({ content, usage, thinking: thinking || undefined })
    try {
      event({ kind: 'started', messageId })
      const branch = chat.context(message.parentMessageId ?? null)
      const results: Message[] = []
      const continuations: Continuation[] = []
      const existingIds = new Set<string>()
      for (let round = 0; round < maxRounds; round++) {
        signal.throwIfAborted()
        event({ kind: 'phase', phase: 'generating', messageId })
        const context = round ? await resolveVariables() : vars
        const available = profile.tools
          ? tools.entries().filter((t) => overrides.get(actionKey(t))?.enabled !== false)
          : []
        const expected = new Map(available.map((t) => [t.name, t]))
        // The window limits earlier messages. Keep the request and its complete
        // tool transcript together, even for a continuation on an empty story.
        const messages = prompt(settings, branch, context)
        if (
          intent.type === 'continue' ||
          (intent.type === 'retry' &&
            branch.findLast((m) => !m.hidden && !m.type && m.role !== 'tool')?.role !== 'user')
        )
          messages.push({ role: 'user', content: 'Continue the scene from here.' })
        if (round) {
          const transcript = historyMessages([message, ...results], 1)
          if (continuations.length && transcript[0]) transcript[0].continuations = continuations
          messages.push(...transcript)
        }
        const request = {
          messages,
          profile,
          tools: available.map((t) => ({
            name: t.name,
            description: overrides.get(actionKey(t))?.description?.trim() || t.description,
            parameters: t.parameters,
          })),
        }
        const guard = new PrefixGuard(settings.rejectionPrefixes)
        const start = content.length
        const calls: Call[] = []
        const priorUsage = usage
        let checkpoint = Date.now()
        batch = settings.speech.auto ? lane.batch(messageId, settings.speech, signal) : undefined
        const accept = (delta: string) => {
          if (!delta || signal.aborted) return
          const withJoiner = round && content && content.length === start ? '\n\n' + delta : delta
          content += withJoiner
          if (content.length > 2_000_000) throw Error('Reply exceeded the size limit')
          event({ kind: 'delta', messageId, text: withJoiner })
          batch?.feed(withJoiner)
          if (Date.now() - checkpoint >= 700) {
            chat.patch(messageId, complete())
            checkpoint = Date.now()
          }
        }
        for await (const part of model.stream(request, signal)) {
          signal.throwIfAborted()
          if (part.continuation) continuations[round] = part.continuation
          if (part.usage) usage = addUsage(priorUsage, part.usage)
          if (part.thinking) {
            thinking += part.thinking
            event({ kind: 'thinking', messageId, text: part.thinking })
          }
          if (part.content) accept(guard.accept(part.content))
          if (part.calls)
            for (const raw of part.calls) {
              if (calls.length >= 32) throw Error('Too many actions in one response')
              if (!raw.id || existingIds.has(raw.id))
                throw Error('Duplicate or missing tool call ID')
              existingIds.add(raw.id)
              const handler = expected.get(raw.name)
              calls.push({
                ...raw,
                owner: handler?.owner,
                replayable: !!handler?.replayable,
                round,
              })
            }
        }
        signal.throwIfAborted()
        accept(guard.accept('', true))
        if (content.length === start && !calls.length)
          throw Error('The provider returned an empty response')
        for (const call of calls) call.offset = content.length
        chat.patch(messageId, complete(), calls)
        const audio = batch?.finish()
        if (!calls.length) break
        const outcomes = await this.perform(calls, expected, message, conversationId, signal, audio)
        for (let i = 0; i < calls.length; i++) {
          const outcome = outcomes[i]
          const result = chat.result(
            messageId,
            calls[i],
            outcome.text,
            outcome.skipped ? 'skipped' : outcome.success ? 'complete' : 'failed',
            outcome.image,
          )
          results.push(result)
          if (outcome.sidequest && outcome.success) requested = outcome.sidequest
        }
        signal.throwIfAborted()
        const failed = outcomes.some((r) => !r.success && !r.skipped)
        const continueTurn =
          failed ||
          outcomes.some((r) => r.image) ||
          (!content.slice(start).trim() && !outcomes.some((r) => r.skipped))
        if (!continueTurn) break
        if (round + 1 === maxRounds) throw Error('Tool continuation limit reached')
      }
      chat.patch(messageId, { ...complete(), status: 'complete' })
    } catch (error) {
      batch?.terminate('cancelled')
      chat.patch(messageId, {
        ...complete(),
        status: signal.aborted ? 'cancelled' : 'failed',
        error: signal.aborted ? undefined : errorText(error),
      })
      if (!signal.aborted) {
        event({ kind: 'error', text: errorText(error) })
        if (!requested) throw error
      }
    } finally {
      event({ kind: 'settled', messageId })
    }
    // A model-only follow-up may fail after the action has already succeeded.
    // Keep the launching reply on the parent and honor the accepted detour.
    if (requested && !signal.aborted) chat.startSidequest(requested.name, requested)
  }
  private async perform(
    calls: Call[],
    expected: Map<string, Tool>,
    message: Message,
    chatId: string,
    signal: AbortSignal,
    audio?: Promise<'complete' | 'cancelled' | 'speech-failed'>,
  ) {
    const { tools, event } = this.services
    const outcomes: Outcome[] = []
    const execute = (c: Call) => tools.run(c, expected.get(c.name), chatId, message.id, signal)
    for (const [i, call] of calls.entries()) {
      if (expected.get(call.name)?.immediate) outcomes[i] = await execute(call)
    }
    if (audio) event({ kind: 'phase', messageId: message.id, phase: 'listening' })
    const status = await audio
    event({ kind: 'phase', messageId: message.id, phase: 'tools' })
    for (const [i, call] of calls.entries()) {
      if (!outcomes[i])
        outcomes[i] = status && status !== 'complete' ? skipped(status) : await execute(call)
    }
    return outcomes
  }
  async replay(messageId: string, callId: string) {
    const { tools, chat } = this.services
    const call = chat.tree.get(messageId).toolCalls?.find((c) => c.id === callId)
    if (!call) throw Error('Action not found')
    const result = await tools.run(
      call,
      tools.find(call.name),
      chat.current.id,
      messageId,
      new AbortController().signal,
      true,
    )
    if (!result.success) throw Error(result.text)
    return result
  }
}
