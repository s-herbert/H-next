import type { Disk } from './disk'
import { Scripted } from '../src/main/verification/scripted'
import { defaults, type Settings } from '../src/shared/settings'
import { type GenerationEvent, type Tool } from '../src/main/generation/types'
import { ToolBox } from '../src/main/generation/tools'
import { Turns } from '../src/main/generation/turns'
import { Lane, type SpeechBackend } from '../src/main/playback/lane'
import type { Driver } from './adapter'

export function setup(disk: Disk, speech?: SpeechBackend) {
  const chat = disk.chat
  const settings = structuredClone(defaults) as Settings
  settings.profiles[0].tools = true
  settings.presets[0].blocks = settings.presets[0].blocks.filter((b) => b.kind === 'history')
  const events: GenerationEvent[] = []
  const actions: string[] = []
  const tools = new ToolBox()
  const echo: Tool = {
    name: 'echo',
    owner: 'fixture',
    description: 'Repeat a label',
    parameters: { type: 'object' },
    replayable: true,
    execute: async (args, context) => {
      actions.push(context.replay ? 'replay' : 'execute')
      return { success: true, text: String(args.label) }
    },
  }
  const dispose = tools.register(echo)
  const lane = new Lane(
    speech ?? {
      prepare: async () => ({ kind: 'system', voice: '' }),
      play: async () => {
        actions.push('speech')
      },
    },
  )
  const model: Scripted = new Scripted([], () => {
    void turns.cancel()
  })
  const turns = new Turns({
    chat,
    settings: () => settings,
    model,
    lane,
    tools,
    event: (e) => events.push(e),
  })
  const active = () => {
    if (!chat.active) throw Error('Expected an active message')
    return chat.active
  }
  const close = async () => {
    await turns.cancel()
    lane.stop()
    dispose()
  }
  return {
    chat,
    events,
    model,
    settings,
    actions,
    tools,
    echo,
    dispose,
    lane,
    turns,
    active,
    close,
  }
}
export function driver(disk: Disk): Driver {
  let s = setup(disk)
  return {
    async scripted(text, ...replies) {
      s.model.scripts.push(...replies)
      await s.turns.run({ type: 'send', text })
    },
    async send(text, ...chunks) {
      s.model.scripts.push({ chunks })
      await s.turns.run({ type: 'send', text })
    },
    async retry(...chunks) {
      s.model.scripts.push({ chunks })
      await s.turns.run({ type: 'retry', id: s.active().id })
    },
    async restart() {
      await s.close()
      disk.restart()
      s = setup(disk)
    },
    async previous() {
      s.chat.swipe(s.active().id, -1)
    },
    active: () => s.active(),
    alternatives: (id) => s.chat.tree.alternatives(id).map((m) => m.content),
    history: () => s.chat.history().map((m) => m.content),
    request: () => s.model.requests.at(-1)?.map((m) => [m.role, m.content]) ?? [],
    requests: () => s.model.requests,
    deltas: () => s.events.filter((e) => e.kind === 'delta').map((e) => e.text),
    errors: () => s.events.filter((e) => e.kind === 'error').map((e) => e.text),
    async edit(id, text) {
      s.chat.patch(id, { content: text })
    },
    async toggleHidden(id) {
      s.chat.patch(id, { hidden: !s.chat.tree.get(id).hidden })
    },
    async delete(id) {
      s.chat.delete(id)
    },
    async search(raw) {
      return s.chat.search(raw).map((h) => h.messageId)
    },
    async prompt(content, variables) {
      const preset = s.settings.presets[0]
      preset.variables = variables
      preset.blocks.unshift({
        title: 'Main',
        id: 'main',
        enabled: true,
        role: 'system',
        kind: 'text',
        keywords: [],
        content,
      })
    },
    async enableSpeech() {
      s.settings.speech.auto = true
    },
    async replay(call) {
      await s.turns.replay(s.active().id, call.id)
    },
    actions: () => s.actions,
    async startSidequest(name) {
      return s.chat.startSidequest(name).id
    },
    async endSidequest(id, summary) {
      expect(s.chat.current.id).toBe(id)
      s.chat.endSidequest(summary)
    },
    observe: () => ({ messages: [...s.chat.tree.byId.values()], active: s.chat.current.activeId }),
  }
}
