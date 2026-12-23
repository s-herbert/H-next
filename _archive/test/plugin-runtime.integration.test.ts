import { mkdtempSync, mkdirSync, writeFileSync, rmSync, appendFileSync } from 'node:fs'
import { join } from 'node:path'
import { tmpdir } from 'node:os'
import type { Backend, Manifest, ToolDefinition } from '@h/plugin-sdk'
import { Database } from '../src/main/database'
import { Conversations } from '../src/main/chat/conversations'
import { ToolBox } from '../src/main/generation/tools'
import { Rpc } from '../src/shared/rpc'
import { Packages } from '../src/main/plugins/bundles'
import { serveBackend } from '../src/main/plugins/backend'
import { Plugins } from '../src/main/plugins/manager'
import type { HostFactory } from '../src/main/plugins/runtime'

const id = 'fixture'
const manifest: Manifest = {
  id,
  name: 'Test fixture',
  version: '1.1.1',
  apiVersion: '^1',
  capabilities: ['tools', 'storage', 'context', 'controls'],
  backend: 'backend.mjs',
  renderer: 'renderer.mjs',
  description: 'Test-only contract data',
  settings: [{ type: 'toggle', key: 'fine', label: 'Fine', default: false }],
}
const action: ToolDefinition = {
  name: 'remember',
  replayable: true,
  parameters: { type: 'object', properties: {} },
  description: 'Test',
  presentation: { icon: 'spark', label: 'Test', control: 'action' },
}
const backend: Backend = (api) => {
  let current = 'new'
  api.prompt.register('test.state', () => current)
  api.tools.register(action, async (args, run) => {
    await run.effect('observe', current)
    if (!run.manual) {
      await run.storage?.set('message', { args: { mixedCase: String(args.mixedCase) } })
      await run.storage?.set('conversation', { settings: api.settings })
    }
    current = 'called'
    return { success: true, text: current, status: { active: true, label: current } }
  })
}

async function setup(activate: Backend = backend, override: Partial<Manifest> = {}) {
  const root = mkdtempSync(join(tmpdir(), 'hn-plugin-'))
  const folder = join(root, 'source')
  mkdirSync(folder)
  writeFileSync(join(folder, 'manifest.json'), JSON.stringify({ ...manifest, ...override }))
  writeFileSync(join(folder, 'backend.mjs'), '// injected test backend')
  writeFileSync(join(folder, 'renderer.mjs'), '// stub')
  const db = new Database(join(root, 'store.sqlite'))
  const chat = new Conversations(db),
    tools = new ToolBox(),
    notices: string[] = []
  const packages = new Packages(root, join(root, 'none'))
  let hosts = 0,
    disposals = 0,
    mounts = 0,
    effects = 0
  const launch: HostFactory = (_id, handler) => {
    hosts++
    const peer: Rpc = new Rpc((m) => other.receive(structuredClone(m)), handler)
    const other = serveBackend(
      (w) => peer.receive(structuredClone(w)),
      async () => (api) => {
        api.onDispose(() => {
          disposals++
        })
        return activate(api)
      },
    )
    return {
      peer,
      async stop() {
        hosts--
        peer.close()
        other.close()
      },
    }
  }
  const renderer = new Rpc(
    (m) => plugins.receive(structuredClone(m)),
    (method) => {
      if (method === 'mount') mounts++
      if (method === 'unmount') mounts--
      if (method === 'effect') effects++
      return null
    },
  )
  const create = () =>
    new Plugins(
      packages,
      { launch, tools, chat, updated: () => {}, notice: (m) => notices.push(m) },
      (wire) => renderer.receive(structuredClone(wire)),
    )
  let plugins = create()
  const install = async () => {
    await plugins.preview(folder)
    const { hash } = plugins.view().available[0]
    await plugins.act({ type: 'install', hash })
  }
  await plugins.ready()
  await install()
  return {
    folder,
    packages,
    db,
    tools,
    chat,
    notices,
    install,
    get plugins() {
      return plugins
    },
    get counts() {
      return { hosts, mounts, effects, disposals }
    },
    async restart() {
      await plugins.close()
      plugins = create()
      await plugins.ready()
    },
    async close() {
      await plugins.close()
      renderer.close()
      db.close()
      rmSync(root, { recursive: true, force: true })
    },
  }
}
const enable = { type: 'enable', id } as const
const disable = { type: 'disable', id } as const
test('100 enable, disable cycles release every registration, request, disposal and renderer', async () => {
  const f = await setup()
  try {
    for (let i = 0; i < 100; i++) {
      await Promise.all([f.plugins.act(enable), f.plugins.act(enable)])
      expect(f.tools.entries()).toHaveLength(1)
      expect(await f.plugins.variables()).toEqual({ 'test.state': 'new' })
      await f.plugins.act({ type: 'control', id, name: 'remember' })
      expect(await f.plugins.variables()).toEqual({ 'test.state': 'called' })
      await f.plugins.act(disable)
      expect(f.plugins.diagnostics()).toEqual({ processes: 0, watchers: 0, pending: 0 })
      expect(f.tools.entries()).toHaveLength(0)
      expect(f.counts).toEqual({ hosts: 0, mounts: 0, effects: i + 1, disposals: i + 1 })
    }
  } finally {
    await f.close()
  }
})
test('permissions, retained data, purge and stale handlers across restart', async () => {
  const f = await setup()
  try {
    await f.plugins.act(enable)
    const before = f.tools.find(action.name)!
    await f.plugins.act({ type: 'settings', id, settings: { fine: true } })
    const msg = f.chat.add({ role: 'assistant', content: 'test' })
    const invoke = (handler = before) =>
      f.tools.run(
        { id: 'x', name: action.name, args: { mixedCase: 'ok' }, owner: id },
        handler,
        f.chat.current.id,
        msg.id,
        new AbortController().signal,
      )
    expect(await invoke()).toMatchObject({ skipped: 'unavailable' })
    expect((await invoke(f.tools.find(action.name))).success).toBe(true)
    const data = () => f.chat.pluginData(id, f.chat.current.id, msg.id)
    expect(data()).toEqual({ args: { mixedCase: 'ok' } })
    expect(f.chat.pluginData('other', f.chat.current.id, msg.id)).toBeUndefined()
    expect(f.chat.pluginData(id, f.chat.current.id)).toEqual({ settings: { fine: true } })
    await f.restart()
    expect(f.plugins.view().installed[0]).toMatchObject({
      state: 'running',
      settings: { fine: true },
    })
    await f.plugins.act({ type: 'uninstall', id, purge: false })
    expect(data()).toBeDefined()
    await f.install()
    expect(f.plugins.view().installed[0]).toMatchObject({
      state: 'inactive',
      settings: { fine: true },
    })
    await f.plugins.act({ type: 'uninstall', id, purge: true })
    expect(data()).toBeUndefined()
    expect(f.chat.pluginData(id, f.chat.current.id)).toBeUndefined()
    expect(f.db.read('plugin:' + id, null)).toBeNull()
  } finally {
    await f.close()
  }
})
test('failed activations unwind allocations and do not shadow builtins', async () => {
  let fail = true
  const f = await setup((api) => {
    api.tools.register({ ...action, name: fail ? 'video_controls' : 'remember' }, async () => ({
      success: true,
      text: 'ok',
    }))
  })
  try {
    await f.plugins.act(enable)
    expect(f.plugins.view().installed[0].state).toBe('failed')
    expect(f.tools.entries()).toHaveLength(0)
    expect(f.counts).toMatchObject({ disposals: 1, hosts: 0, mounts: 0 })
    fail = false
    await f.plugins.act({ type: 'reload', id })
    expect(f.tools.entries()).toHaveLength(1)
  } finally {
    await f.close()
  }
})
test('partial activation errors run registered cleanup even when the backend throws', async () => {
  const disposed = jest.fn()
  const f = await setup((api) => {
    api.onDispose(disposed)
    api.prompt.register('fixture.key', () => 'never')
    throw Error('Expected startup failure')
  })
  try {
    await f.plugins.act(enable)
    expect(disposed).toHaveBeenCalledTimes(1)
    expect(f.notices.join()).toContain('Expected startup failure')
    expect(await f.plugins.variables()).toEqual({})
    expect(f.counts.hosts).toBe(0)
  } finally {
    await f.close()
  }
})
test('incompatible installations are visible but execute no code', async () => {
  const f = await setup(backend, { apiVersion: '^99' })
  try {
    await f.plugins.act(enable)
    expect(f.plugins.view().installed[0].state).toBe('incompatible')
    expect(f.counts).toEqual({ hosts: 0, effects: 0, mounts: 0, disposals: 0 })
  } finally {
    await f.close()
  }
})
test('changed files require explicit reactivation, including on automatic startup', async () => {
  const f = await setup()
  try {
    await f.plugins.act(enable)
    appendFileSync(join(f.packages.path(id), 'renderer.mjs'), '\n// different')
    await f.restart()
    expect(f.plugins.view().installed[0].error).toMatch(/changed/)
    expect(f.counts.hosts).toBe(0)
    await f.plugins.act({ type: 'reload', id })
    await f.restart()
    expect(f.plugins.view().installed[0].state).toBe('running')
  } finally {
    await f.close()
  }
})
