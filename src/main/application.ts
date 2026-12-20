import { app, dialog, ipcMain, safeStorage, type BrowserWindow } from 'electron'
import { writeFile } from 'node:fs/promises'
import { basename, join } from 'node:path'
import { z } from 'zod'
import { Conversations } from './chat/conversations'
import { importFile } from './chat/transfer'
import { exportJsonl } from './chat/sillyTavern'
import { Database } from './database'
import { Stories } from './chat/presets'
import { Preferences } from './settings'
import { Media, extensions } from './media/store'
import { builtins } from './media/tools'
import { SpeechCache } from './playback/cache'
import { BridgeSpeech, Voices } from './playback/voices'
import { Lane } from './playback/lane'
import { Turns } from './generation/turns'
import { ToolBox } from './generation/tools'
import { expand, prompt, questVariables, variables } from './generation/prompt'
import type { Model } from './generation/types'
import { Models } from './providers/model'
import type { Action, Event, HistoryRow, Result, Snapshot } from '../shared/bridge'
import { progressSchema } from '../shared/media'
import { presetOf, profileOf, settingsSchema } from '../shared/settings'
import { isTurn } from '../shared/chat'
import { ackSchema, actionSchema, offset, replySchema } from './actions'
import { Scripted } from './verification/scripted'
import { sound, fixturePath, type Fixture } from './verification/fixture'
import { identity } from './profile'

import { Plugins } from './plugins/manager'
import { pluginAction } from './plugins/manifest'
import { Packages } from './plugins/bundles'
import { launchHost } from './plugins/process'

export class Application {
  readonly plugins: Plugins
  readonly db: Database
  readonly chat: Conversations
  readonly settings: Preferences
  private stories: Stories
  readonly turns: Turns
  readonly media: Media
  private readonly visits: number
  private readonly tools = new ToolBox()
  private readonly lane: Lane
  private readonly cache: SpeechCache
  private readonly voices: Voices
  private readonly speech: BridgeSpeech
  private readonly model: Model
  private readonly fixture: Fixture = __VERIFY__ ? JSON.parse(process.env.HN_FIXTURE ?? '{}') : {}
  private readonly lifetime = new AbortController()
  private readonly routes: string[] = []
  private coreTools: (() => void)[] = []
  private micDeadline = 0
  private operation?: AbortController
  private ingest?: ReturnType<typeof importFile>
  private locked = false
  private closing = false
  private rendererEpoch = 0
  private emit = (event: Event) => {
    if (!this.win.isDestroyed() && !this.win.webContents.isDestroyed())
      this.win.webContents.send('hn:event', event)
  }
  constructor(
    private readonly win: BrowserWindow,
    private readonly profile: string,
  ) {
    this.db = new Database(join(profile, 'presence.sqlite'))
    this.visits = this.db.read('visits', 0) + 1
    this.db.write('visits', this.visits)
    this.chat = new Conversations(this.db)
    this.settings = new Preferences(
      this.db,
      __VERIFY__
        ? {
            isEncryptionAvailable: () => false,
            encryptString: () => {
              throw Error('Isolated verification')
            },
            decryptString: () => {
              throw Error('Isolated verification')
            },
          }
        : safeStorage,
    )
    this.stories = new Stories(this.chat, this.settings)
    this.media = new Media(this.db, this.emit)
    this.media.discardUnused()
    this.cache = new SpeechCache(join(profile, 'speech.sqlite'))
    this.voices = new Voices(this.cache, (id) => this.settings.secret(id))
    this.speech = new BridgeSpeech(
      __VERIFY__
        ? async (text) => sound(text, this.fixture.audioMs)
        : this.voices.prepare.bind(this.voices),
      (request) => this.emit({ kind: 'speech', request }),
    )
    this.lane = new Lane(this.speech, (state) => this.emit({ kind: 'playback', state }))
    this.model =
      __VERIFY__ && !this.fixture.demo
        ? new Scripted(this.fixture.replies ?? [])
        : new Models(
            (id) => this.settings.secret(id),
            (image) => this.media.encode(image),
            __VERIFY__
              ? async () => {
                  throw Error('Offline only')
                }
              : fetch,
          )
    this.registerTools()
    this.plugins = new Plugins(
      new Packages(
        profile,
        !app.isPackaged
          ? join(import.meta.dirname, '../../artifacts/plugins')
          : join(process.resourcesPath, 'plugins'),
      ),
      {
        chat: this.chat,
        tools: this.tools,
        launch: launchHost,
        updated: () => this.emit({ kind: 'refresh' }),
        notice: (text) => this.emit({ kind: 'notice', text }),
      },
      (wire) => {
        if (win.isDestroyed() || win.webContents.isDestroyed()) throw Error('Renderer closed')
        win.webContents.send('hn:module', wire)
      },
    )
    this.turns = new Turns({
      chat: this.chat,
      settings: () => this.stories.value,
      tools: this.tools,
      model: this.model,
      lane: this.lane,
      event: this.emit,
      variables: () => this.context(),
    })
    this.bind()
  }
  private registerTools() {
    for (const dispose of this.coreTools) dispose()
    this.coreTools = builtins(this.media, this.settings.value).map((t) => this.tools.register(t))
  }
  private async context() {
    return { ...(await this.plugins.variables()), ...this.media.context() }
  }
  get busy() {
    return this.locked || this.turns.busy || !!this.operation
  }
  micAllowed() {
    return !__VERIFY__ && this.micDeadline > Date.now()
  }
  private bind() {
    const valid = (event: Electron.IpcMainInvokeEvent | Electron.IpcMainEvent) =>
      !this.closing &&
      !this.win.isDestroyed() &&
      event.sender === this.win.webContents &&
      event.senderFrame === event.sender.mainFrame
    const handle = (route: string, fn: (input: unknown) => unknown) => {
      const name = 'hn:' + route
      this.routes.push(name)
      ipcMain.handle(name, (event, arg) => {
        if (!valid(event)) throw Error('Unknown sender')
        return fn(arg)
      })
    }

    handle('plugins-ready', async () => {
      if (this.rendererEpoch++ > 0) {
        // A replacement page can never acknowledge the previous page’s media.
        this.micDeadline = 0
        this.operation?.abort()
        this.lane.stop()
        this.media.detach()
        await this.turns.cancel()
        await this.ingest?.catch(() => {})
      }
      if (!this.closing) await this.plugins.ready()
    })
    handle('plugin', async (raw) => {
      const input = pluginAction.parse(raw)
      if (this.ingest && input.type !== 'control') await this.ingest.catch(() => {})
      if (this.closing) return
      if (input.type !== 'pick') return this.plugins.act(input)
      const path = __VERIFY__
        ? fixturePath(this.profile, this.fixture.plugin ?? 'plugin.zip')
        : (
            await dialog.showOpenDialog(
              this.win,
              input.format === 'zip'
                ? {
                    title: 'Choose plugin ZIP',
                    properties: ['openFile'],
                    filters: [{ name: 'Plugin', extensions: ['zip'] }],
                  }
                : { title: 'Choose a built plugin folder', properties: ['openDirectory'] },
            )
          ).filePaths[0]
      if (path) await this.plugins.preview(path)
    })
    ipcMain.on('hn:module-reply', (event, arg) => {
      // Accept final disposal acknowledgements while new actions are blocked.
      if (
        !this.win.isDestroyed() &&
        event.sender === this.win.webContents &&
        event.senderFrame === event.sender.mainFrame
      )
        this.plugins.receive(arg)
    })
    handle('read', () => this.read())
    handle('list', (value) => this.chat.list(50, offset.parse(value)))
    handle('history', (value) => this.history(offset.parse(value)))
    handle('preview', async (raw) => {
      const draft = raw ? settingsSchema.parse(raw) : this.stories.value
      const values = variables(draft, {
        ...(await this.context()),
        lastMessage: this.chat.active?.content ?? '',
        ...questVariables(this.chat.sidequest),
      })
      return prompt(draft, this.chat.context(this.chat.current.activeId ?? null), values).map(
        ({ role, content }) => ({ role, content }),
      )
    })
    handle('search', (q) => this.chat.search(z.string().max(512).parse(q)))
    handle('media', () => this.media.state())
    handle('drop', async (paths) => {
      const files = z.array(z.string().min(1)).max(500).parse(paths)
      if (__VERIFY__ && files.some((file) => fixturePath(this.profile, basename(file)) !== file))
        throw Error('Use isolated fixtures')
      await this.media.add(files)
    })
    handle('act', (arg) => {
      const parsed = actionSchema.safeParse(arg)
      if (!parsed.success)
        throw Error(
          'Check settings and input — ' +
            parsed.error.issues[0].path.join('.') +
            ' ' +
            parsed.error.issues[0].message,
        )
      return this.act(parsed.data)
    })
    ipcMain.on('hn:ack', (event, arg) => {
      if (!valid(event)) return
      const result = ackSchema.safeParse(arg)
      if (result.success) this.speech.ack(result.data.id, result.data.error)
    })
    ipcMain.on('hn:progress', (event, arg) => {
      if (!valid(event)) return
      const result = progressSchema.safeParse(arg)
      if (result.success) this.media.record(result.data)
    })
    ipcMain.on('hn:reply', (event, arg) => {
      if (!valid(event)) return
      const result = replySchema.safeParse(arg)
      if (result.success) this.media.reply(result.data)
    })
    if (__VERIFY__)
      handle('diagnostics', () => ({
        requests: this.model instanceof Scripted ? this.model.requests : [],
        offered: this.model instanceof Scripted ? this.model.offered : [],
        status: this.read(),
        plugins: this.plugins.diagnostics(),
        media: this.media.state(),
      }))
  }
  private read(): Snapshot {
    const { tree, active, current, sidequest } = this.chat
    const parent = active?.parentMessageId ? tree.get(active.parentMessageId) : undefined
    const previous =
      parent?.role === 'user' && parent.parentMessageId ? parent.parentMessageId : parent?.id
    const child = active ? tree.children(active.id).filter(isTurn).at(-1) : undefined
    const next =
      child?.role === 'user' ? (tree.children(child.id).filter(isTurn).at(-1) ?? child) : child
    return {
      name: identity.name,
      visits: this.visits,
      conversation: current,
      active,
      parent,
      previous,
      next: next?.id,
      alternatives: active ? tree.alternatives(active.id).map((m) => m.id) : [],
      outcomes: active ? tree.children(active.id).filter((m) => !isTurn(m)) : [],
      sidequest,
      count: tree.byId.size,
      settings: this.stories.value,
      secure: this.settings.secure,
      configured: this.settings.configured(),
      busy: this.busy,
      playback: this.lane.state,
      tools: this.tools.entries().map((t) => t.name),
      toolInfo: this.tools
        .entries()
        .map(({ owner, name, description }) => ({ owner, name, description })),
      plugins: this.plugins.view(),
    }
  }
  private history(start: number): HistoryRow[] {
    const selected = new Set(this.chat.history().map((m) => m.id))
    const all = [...this.chat.tree.byId.values()].filter((m) => m.role !== 'tool').reverse()
    return all.slice(start, start + 60).map((m) => ({
      ...m,
      selected: selected.has(m.id),
      alternatives: this.chat.tree.alternatives(m.id).length,
    }))
  }
  async act(input: Action): Promise<Result> {
    const chat = this.chat
    switch (input.type) {
      case 'cancel':
        this.operation?.abort()
        await this.turns.cancel()
        return {}
      case 'stop':
        this.lane.stop()
        return {}
      case 'clearQueue':
        this.lane.clear()
        return {}
      case 'skip':
        this.lane.remove(input.id)
        return {}
      case 'speak': {
        const m = chat.tree.get(input.id)
        void this.lane.say(m.id, m.content, this.settings.value.speech)
        return {}
      }
      case 'reorder':
        this.media.reorder(input.id, input.before)
        return {}
      case 'removeTrack':
        this.media.remove(input.id)
        return {}
      case 'pickMedia': {
        const paths = __VERIFY__
          ? (this.fixture.media ?? []).map((file) => fixturePath(this.profile, file))
          : (
              await dialog.showOpenDialog(this.win, {
                title: 'Play local media',
                properties: ['openFile', 'multiSelections'],
                filters: [{ name: 'Audio and video', extensions }],
              })
            ).filePaths
        if (paths.length) await this.media.add(paths)
        return {}
      }
      case 'allowMic':
        if (__VERIFY__ || !this.settings.configured().includes('deepgram'))
          throw Error('Set a Deepgram key under Voice to dictate')
        this.micDeadline = Date.now() + 15000
        return {}
      case 'transcribe': {
        if (__VERIFY__) throw Error('Offline only')
        this.micDeadline = 0
        return {
          text: await this.voices.transcribe(
            input.bytes,
            this.settings.value.speech,
            this.lifetime.signal,
          ),
        }
      }
    }
    if (this.busy) throw Error('Wait for the current action or cancel it first')
    const epoch = this.rendererEpoch
    this.locked = true
    try {
      switch (input.type) {
        case 'create': {
          this.lane.stop()
          const settings = this.stories.value
          const preset = presetOf(settings)
          chat.create(input.title, preset.user, preset.character)
          this.stories.bind(preset)
          if (preset.greeting.trim())
            chat.add({
              role: 'assistant',
              speaker: preset.character,
              content: expand(preset.greeting, variables(settings)),
            })
          break
        }
        case 'open':
          this.lane.stop()
          chat.open(input.id)
          break
        case 'removeConversation':
          this.lane.stop()
          chat.removeConversation(input.id)
          break
        case 'rename':
          chat.rename(input.text.slice(0, 250))
          break
        case 'select':
          this.lane.stop()
          chat.select(input.id)
          break
        case 'hide':
          chat.patch(input.id, { hidden: !chat.tree.get(input.id).hidden })
          break
        case 'delete':
          this.lane.stop()
          chat.delete(input.id)
          break
        case 'edit':
          chat.patch(input.id, { content: input.text })
          break
        case 'send': {
          const image = input.attachment
            ? this.media.image(input.attachment.bytes, input.attachment.name)
            : undefined
          try {
            await this.turns.run({ type: 'send', text: input.text, image })
          } finally {
            if (image) this.media.discardUnused(image.id)
          }
          break
        }
        case 'continue':
          await this.turns.run({ type: 'continue' })
          break
        case 'retry':
        case 'rewrite':
          this.lane.stop()
          await this.turns.run(
            !('text' in input)
              ? { type: 'retry', id: input.id }
              : { type: 'rewrite', id: input.id, text: input.text },
          )
          break
        case 'replay':
          return { notice: (await this.turns.replay(input.id, input.call)).text }
        case 'startSidequest':
          this.lane.stop()
          chat.startSidequest(input.text.slice(0, 120), input.plan)
          break
        case 'endSidequest':
          this.lane.stop()
          chat.endSidequest(input.text)
          break
        case 'summary':
          return { text: await this.summary() }
        case 'save':
          this.stories.save(input.settings, input.keys)
          this.registerTools()
          break
        case 'purgeVoice':
          this.cache.clear()
          return { notice: 'Speech cache cleared' }
        case 'import':
          return await this.importChat()
        case 'export':
          return await this.exportChat()
      }
      return {}
    } finally {
      this.locked = false
      if (epoch !== this.rendererEpoch && !this.closing) this.emit({ kind: 'refresh' })
    }
  }
  private async summary() {
    if (!this.chat.sidequest) throw Error('Open a sidequest first')
    this.operation = new AbortController()
    const profile = profileOf(this.settings.value)
    try {
      const story = this.chat
        .history()
        .filter((m) => !m.hidden)
        .slice(-profile.contextMessages)
        .map((m) => m.speaker + ' — ' + m.content)
        .join('\n')
      if (profile.protocol === 'demo') return story.slice(-600)
      let result = ''
      for await (const part of this.model.stream(
        {
          profile,
          tools: [],
          messages: [
            {
              role: 'system',
              content:
                'Summarize the sidequest briefly in past tense. Keep decisions and changes relevant to resuming the parent story.',
            },
            { role: 'user', content: story },
          ],
        },
        this.operation.signal,
      ))
        result += part.content ?? ''
      return result
    } finally {
      this.operation = undefined
    }
  }
  private async importChat(): Promise<Result> {
    const path = __VERIFY__
      ? fixturePath(this.profile, this.fixture.source ?? 'chat.jsonl')
      : (
          await dialog.showOpenDialog(this.win, {
            title: 'Import SillyTavern',
            properties: ['openFile'],
            filters: [{ name: 'SillyTavern chat', extensions: ['jsonl'] }],
          })
        ).filePaths[0]
    if (!path) return { cancelled: true }
    if (this.closing) return { cancelled: true }
    this.lane.stop()
    const op = (this.operation = new AbortController())
    this.media.holdWrites(true)
    const progress = (count?: number) => this.emit({ kind: 'importing', count })
    try {
      progress(0)
      this.ingest = importFile(this.profile, path, op.signal, progress)
      const summary = await this.ingest
      if (this.closing) return { cancelled: true }
      this.chat.open(summary.id)
      return {
        notice:
          `Imported ${summary.count} messages and ${summary.swipes} swipes.` +
          (summary.corrected
            ? ' Kept the visible version of ' + summary.corrected + ' edited messages.'
            : ''),
      }
    } catch (error) {
      if (op.signal.aborted) return { cancelled: true, notice: 'Import cancelled' }
      throw error
    } finally {
      this.ingest = undefined
      this.operation = undefined
      this.media.holdWrites(false)
      progress()
    }
  }
  private async exportChat(): Promise<Result> {
    const { text, report: r } = exportJsonl(this.chat)
    const notice = `${r.count} messages and ${r.swipes} swipes. ${r.omitted} off-branch messages omitted. ${r.hidden} hidden messages included. Images, tool and plugin data are omitted.`
    if (!__VERIFY__ && (r.hidden || r.omitted || r.tools)) {
      const { response } = await dialog.showMessageBox(this.win, {
        type: 'info',
        message: 'Export the selected story?',
        detail: notice,
        buttons: ['Export', 'Cancel'],
        cancelId: 1,
        defaultId: 1,
      })
      if (response !== 0) return { cancelled: true }
    }
    const path = __VERIFY__
      ? fixturePath(this.profile, this.fixture.destination ?? 'export.jsonl')
      : (
          await dialog.showSaveDialog(this.win, {
            title: 'Export SillyTavern',
            defaultPath:
              this.chat.current.title.replace(/[^\p{L}\p{N} _.-]/gu, '_').slice(0, 80) + '.jsonl',
            filters: [{ name: 'SillyTavern', extensions: ['jsonl'] }],
          })
        ).filePath
    if (!path) return { cancelled: true }
    await writeFile(path, text, { encoding: 'utf8', mode: 0o600 })
    return { notice: 'Exported ' + notice }
  }
  async close() {
    this.closing = true
    this.lifetime.abort()
    this.operation?.abort()
    this.lane.stop()
    await this.turns.cancel()
    await this.ingest?.catch(() => {})
    await this.plugins.close()
    this.media.close()
    this.cache.close()
    for (const name of this.routes) ipcMain.removeHandler(name)
    for (const name of ['hn:ack', 'hn:progress', 'hn:reply', 'hn:module-reply'])
      ipcMain.removeAllListeners(name)
    this.db.close()
  }
}
