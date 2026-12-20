import type { AudioSession, Dispose, Effect, Renderer, Value } from '@h/plugin-sdk'
import type { Mount } from '../shared/plugins'
import { Rpc } from '../shared/rpc'

function probe({ context, output }: AudioSession) {
  const splitter = context.createChannelSplitter(2)
  output.connect(splitter)
  const channels = [0, 1].map((i) => {
    const a = context.createAnalyser()
    a.fftSize = 16384
    splitter.connect(a, i, 0)
    return a
  })
  return () =>
    channels.map((a) => {
      const wave = new Float32Array(a.fftSize)
      a.getFloatTimeDomainData(wave)
      let peak = 0
      const crossings: number[] = []
      for (let i = 1; i < wave.length; i++) {
        if (wave[i - 1] < 0 && wave[i] >= 0) crossings.push(i)
        peak = Math.max(peak, Math.abs(wave[i]))
      }
      const hz =
        crossings.length > 1
          ? ((crossings.length - 1) * context.sampleRate) / (crossings.at(-1)! - crossings[0])
          : 0
      return { peak, hz }
    })
}
class ModuleInstance {
  private disposers: Dispose[] = []
  private handler?: Effect
  private closed = false
  private audio?: AudioSession
  private read?: ReturnType<typeof probe>
  private async open() {
    if (this.closed) throw Error('Plugin inactive')
    if (this.audio) return this.audio
    const context = new AudioContext()
    const output = context.createGain()
    output.gain.value = 0
    output.connect(context.destination)
    const session: AudioSession = {
      context,
      output,
      release: async () => {
        if (this.audio === session) {
          this.audio = undefined
          this.read = undefined
          output.disconnect()
          await context.close()
        }
      },
    }
    this.audio = session
    if (__VERIFY__) this.read = probe(session)
    try {
      await context.resume()
      if (this.closed) throw Error('Plugin inactive')
      return session
    } catch (e) {
      await session.release()
      throw e
    }
  }
  inspect() {
    return { audio: this.audio?.context.state, channels: this.read?.() }
  }
  async mount({ url, audio, settings }: Mount, signal: AbortSignal) {
    if (!/^hn-module:\/\/active\/[a-f0-9]{64}\/renderer\.mjs$/.test(url))
      throw Error('Unknown plugin module')
    const { activate } = (await import(/* @vite-ignore */ url)) as { activate: Renderer }
    const check = () => {
      signal.throwIfAborted()
      if (this.closed) throw Error('Plugin inactive')
    }
    check()
    await activate({
      settings: Object.freeze(settings),
      audio: audio ? { open: () => this.open() } : undefined,
      onEffect: (fn) => {
        check()
        if (this.handler) throw Error('Already registered an effect handler')
        this.handler = fn
      },
      onDispose: (fn) => {
        check()
        this.disposers.push(fn)
      },
    })
    check()
  }
  effect(topic: string, data: Value, signal: AbortSignal) {
    if (this.closed || !this.handler) throw Error('Plugin renderer inactive')
    signal.throwIfAborted()
    return this.handler(topic, data, signal)
  }
  async close() {
    if (this.closed) return
    this.closed = true
    this.handler = undefined
    let timer: ReturnType<typeof setTimeout> | undefined
    const cleanup = Promise.allSettled(
      this.disposers
        .splice(0)
        .reverse()
        .map((fn) => Promise.resolve().then(fn)),
    )
    const result = await Promise.race([
      cleanup,
      new Promise<null>((resolve) => {
        timer = setTimeout(() => resolve(null), 800)
      }),
    ])
    clearTimeout(timer)
    await this.audio?.release()
    if (!result) throw Error('Renderer disposal timed out')
    const failed = result.find((x) => x.status === 'rejected')
    if (failed) throw failed.reason
  }
}

export function connectPlugins() {
  const instances = new Map<string, ModuleInstance>()
  const bridge = window.presence
  const peer = new Rpc(
    (message) => bridge.pluginReply(message),
    async (method, raw, signal) => {
      const { token } = raw as { token: string }
      if (method === 'mount') {
        if (instances.has(token)) throw Error('Duplicate plugin activation')
        const plugin = new ModuleInstance()
        instances.set(token, plugin)
        try {
          await plugin.mount(raw as Mount, signal)
        } catch (e) {
          instances.delete(token)
          await plugin.close().catch(() => {})
          throw e
        }
      } else if (method === 'unmount') {
        const plugin = instances.get(token)
        instances.delete(token)
        await plugin?.close()
      } else if (method === 'effect') {
        const { topic, data } = raw as { topic: string; data: Value }
        const plugin = instances.get(token)
        if (!plugin) throw Error('Unknown plugin activation')
        return plugin.effect(topic, data, signal)
      } else throw Error('Unknown plugin operation')
    },
  )
  const off = bridge.onPlugin(peer.receive)
  if (__VERIFY__)
    window.__hn = {
      ...window.__hn,
      extensions: () => [...instances].map(([token, p]) => ({ token, ...p.inspect() })),
    }
  window.addEventListener(
    'beforeunload',
    () => {
      off()
      peer.close()
      for (const instance of instances.values()) void instance.close().catch(() => {})
      instances.clear()
    },
    { once: true },
  )
  return bridge.pluginsReady()
}
