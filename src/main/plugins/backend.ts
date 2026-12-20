import type {
  Backend,
  Dispose,
  Execute,
  Getter,
  Manifest,
  Settings,
  ToolDefinition,
  Value,
} from '@h/plugin-sdk'
import { Rpc, type Wire } from '../../shared/rpc'

export type Boot = { code: string; manifest: Manifest; settings: Settings }
export type Invocation = {
  id: string
  name: string
  args: Record<string, unknown>
  manual: boolean
  replay: boolean
}

/** Lives in one utility process. Callbacks and plugin instances stay here. */
export function serveBackend(
  send: (message: Wire) => void,
  load: (url: string) => Promise<Backend>,
) {
  const tools = new Map<string, { tool: ToolDefinition; execute: Execute }>()
  const getters = new Map<string, Getter>()
  const disposers: Dispose[] = []
  let hasStorage = false,
    ready = false,
    ended = false,
    started = false
  let work: Promise<unknown> = Promise.resolve()
  const peer: Rpc = new Rpc(send, async (method, value, signal) => {
    if (method === 'dispose') {
      if (ended) return
      ready = false
      ended = true
      tools.clear()
      getters.clear()
      const results = await Promise.allSettled(
        disposers
          .splice(0)
          .reverse()
          .map((fn) => Promise.resolve().then(fn)),
      )
      const error = results.find((x) => x.status === 'rejected')
      if (error) throw error.reason
      return
    }
    if (method === 'activate') {
      if (ended || started) throw Error('Activation already started')
      started = true
      const { code, manifest, settings } = value as Boot
      const activate = await load(code)
      signal.throwIfAborted()
      if (typeof activate !== 'function') throw Error('Missing backend activate()')
      hasStorage = manifest.capabilities.includes('storage')
      const registering = () => {
        if (ended || ready || signal.aborted) throw Error('Register during activation')
      }
      await activate({
        settings: Object.freeze(settings),
        tools: {
          register(tool, execute) {
            registering()
            if (!manifest.capabilities.includes('tools'))
              throw Error('Declare tools in the manifest')
            if (tools.has(tool.name) || typeof execute !== 'function')
              throw Error('Duplicate or invalid tool')
            tools.set(tool.name, { tool: structuredClone(tool), execute })
          },
        },
        prompt: {
          register(key, read) {
            registering()
            if (!manifest.capabilities.includes('context'))
              throw Error('Declare context in the manifest')
            if (getters.has(key) || typeof read !== 'function')
              throw Error('Duplicate or invalid variable')
            getters.set(key, read)
          },
        },
        onDispose(fn) {
          registering()
          disposers.push(fn)
        },
      })
      registering()
      ready = true
      return { tools: [...tools.values()].map((x) => x.tool), variables: [...getters.keys()] }
    }
    if (!ready) throw Error('Plugin inactive')
    if (method === 'variables') {
      const entries = await Promise.all(
        Array.from(getters, async ([key, get]) => [key, await get()]),
      )
      return Object.fromEntries(entries)
    }
    if (method === 'tool') {
      const { name, args, id, manual, replay } = value as Invocation
      const entry = tools.get(name)
      if (!entry) throw Error('Unknown tool')
      const run = async () => {
        signal.throwIfAborted()
        if (!ready) throw Error('Plugin inactive')
        const ask = async (method: string, data: object) =>
          peer.call(method, { id, ...data }, signal) as Promise<Value>
        return entry.execute(args, {
          signal,
          replay,
          manual,
          effect: (topic, data) => ask('effect', { topic, data }),
          storage: hasStorage
            ? {
                get: (scope) => ask('read', { scope }),
                set: async (scope, data) => {
                  await ask('write', { scope, data })
                },
              }
            : undefined,
        })
      }
      // A stop, replay or retune must observe the preceding effect's acknowledgement.
      work = work.then(run, run)
      return work
    }
    throw Error('Unknown request')
  })
  return peer
}
