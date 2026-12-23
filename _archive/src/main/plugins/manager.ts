import { watch } from 'node:fs'
import { basename } from 'node:path'
import type { Settings } from '@h/plugin-sdk'
import { Rpc, reason, type Wire } from '../../shared/rpc'
import type { PluginAction, PluginCard, PluginsView } from '../../shared/plugins'
import { Packages, inspect, type Bundle } from './bundles'
import { preferences } from './manifest'
import { Activation, type Hooks } from './runtime'

type Saved = { enabled: boolean; settings: Settings; hash: string }
type Slot = { card: PluginCard; active?: Activation; recovered: boolean; unwatch?: () => void }
const key = (id: string) => 'plugin:' + id

export class Plugins {
  private slots = new Map<string, Slot>()
  private offers = new Map<string, Bundle>()
  private problems: string[] = []
  private queue: Promise<void> = Promise.resolve()
  private closing = false
  private renderer?: Rpc
  constructor(
    private packages: Packages,
    private hooks: Hooks,
    private post: (wire: Wire) => void,
  ) {
    for (const path of packages.offers()) {
      try {
        this.offer(path, true)
      } catch (e) {
        this.problems.push(basename(path) + ' — ' + reason(e))
      }
    }
    for (const id of packages.installed()) {
      try {
        this.discover(packages.load(id))
      } catch (e) {
        this.problems.push(id + ' — ' + reason(e))
      }
    }
  }
  private offer(path: string, bundled: boolean) {
    const pkg = inspect(path, bundled)
    const id = pkg.offer.manifest.id
    if (this.slots.has(id)) throw Error('This plugin is installed')
    if (!bundled)
      for (const [hash, previous] of this.offers)
        if (!previous.offer.bundled) this.offers.delete(hash)
    if (!this.offers.has(pkg.offer.hash)) this.offers.set(pkg.offer.hash, pkg)
  }
  private saved(id: string) {
    return this.hooks.chat.db.read<Saved>(key(id), { enabled: false, hash: '', settings: {} })
  }
  private save(slot: Slot, enabled: boolean) {
    const { manifest, hash, settings } = slot.card
    this.hooks.chat.db.write(key(manifest.id), { settings, enabled, hash } satisfies Saved)
  }
  private discover(pkg: Bundle) {
    const { manifest, compatible } = pkg.offer
    const { settings } = this.saved(manifest.id)
    const slot: Slot = {
      recovered: false,
      card: {
        ...pkg.offer,
        settings: preferences(manifest, settings),
        tools: [],
        variables: [],
        state: compatible ? 'inactive' : 'incompatible',
        watch: false,
      },
    }
    this.slots.set(manifest.id, slot)
    return slot
  }
  view(): PluginsView {
    return {
      installed: [...this.slots.values()].map((s) => s.card),
      available: [...this.offers.values()]
        .map((b) => b.offer)
        .filter((o) => !this.slots.has(o.manifest.id)),
      problems: this.problems,
    }
  }
  diagnostics() {
    const slots = [...this.slots.values()]
    return {
      processes: slots.filter((s) => !!s.active).length,
      watchers: slots.filter((s) => !!s.unwatch).length,
      pending:
        (this.renderer?.outstanding ?? 0) +
        slots.reduce((n, s) => n + (s.active?.outstanding ?? 0), 0),
    }
  }
  route(request: Request) {
    if (request.method === 'GET')
      for (const { active } of this.slots.values()) {
        const code = active?.module(request.url)
        if (code)
          return new Response(new Uint8Array(code), {
            headers: {
              'Content-Type': 'text/javascript; charset=utf-8',
              'Access-Control-Allow-Origin': '*',
              'Cache-Control': 'no-store',
              'X-Content-Type-Options': 'nosniff',
            },
          })
      }
    return new Response(null, { status: 404 })
  }
  async variables() {
    const active = [...this.slots.values()].filter((s) => s.card.state === 'running' && s.active)
    const all = await Promise.all(active.map((s) => s.active!.variables()))
    return Object.assign({}, ...all) as Record<string, string>
  }
  receive(wire: unknown) {
    this.renderer?.receive(wire)
  }
  private serial(fn: () => Promise<void>) {
    const result = this.queue.then(async () => {
      if (this.closing) throw Error('Shutting down')
      try {
        await fn()
      } finally {
        if (!this.closing) this.hooks.updated()
      }
    })
    this.queue = result.catch(() => {})
    return result
  }
  ready() {
    this.renderer?.close()
    const renderer = new Rpc(this.post)
    this.renderer = renderer
    return this.serial(async () => {
      await Promise.all([...this.slots.values()].map((slot) => this.stop(slot)))
      for (const [id, slot] of this.slots) {
        if (this.renderer !== renderer || this.closing) break
        const saved = this.saved(id)
        if (!saved.enabled || !slot.card.compatible) continue
        slot.recovered = false
        await this.start(slot, saved.hash)
      }
    })
  }
  preview(path: string) {
    return this.serial(async () => this.offer(path, false))
  }
  async act(input: Exclude<PluginAction, { type: 'pick' }>) {
    if (input.type === 'control') {
      const slot = this.slots.get(input.id)
      if (this.closing || !slot?.active || slot.card.state !== 'running')
        throw Error('Plugin unavailable')
      return slot.active.control(input.name)
    }
    return this.serial(async () => {
      if (input.type === 'install') {
        const pkg = this.offers.get(input.hash)
        if (!pkg) throw Error('Select a package again')
        this.packages.install(pkg)
        this.save(this.discover(pkg), false)
        if (!pkg.offer.bundled) this.offers.delete(input.hash)
        return
      }
      const slot = this.slots.get(input.id)
      if (!slot) throw Error('Plugin unavailable')
      switch (input.type) {
        case 'uninstall':
        case 'disable': {
          this.save(slot, false)
          this.unwatch(slot)
          await this.stop(slot)
          if (input.type !== 'uninstall') return
          this.packages.remove(input.id)
          this.slots.delete(input.id)
          const { db } = this.hooks.chat
          if (input.purge)
            db.transaction(() => {
              db.run('DELETE FROM preferences WHERE key=?', key(input.id))
              db.run('DELETE FROM message_plugin_data WHERE plugin_id=?', input.id)
              db.run('DELETE FROM conversation_plugin_data WHERE plugin_id=?', input.id)
            })
          return
        }
        case 'settings': {
          slot.card.settings = preferences(slot.card.manifest, input.settings, true)
          const running = !!slot.active
          this.save(slot, running)
          if (running) await this.start(slot, slot.card.hash)
          return
        }
        case 'watch':
          this.unwatch(slot)
          if (input.watch) this.watch(slot)
          return
        case 'enable':
        case 'reload':
          if (input.type === 'enable' && slot.active) return
          slot.recovered = false
          await this.start(slot, input.type === 'enable' ? slot.card.hash : undefined)
          return
      }
    })
  }

  private async stop(slot: Slot) {
    const { active, card } = slot
    if (active) {
      card.state = 'stopping'
      slot.active = undefined
      const cleanup = active.stop()
      if (!this.closing) this.hooks.updated()
      await cleanup
    }
    card.state = card.compatible ? 'inactive' : 'incompatible'
    card.error = undefined
  }
  private async start(slot: Slot, expected?: string) {
    await this.stop(slot)
    if (this.closing) return
    const { card } = slot,
      id = card.manifest.id
    try {
      const pkg = this.packages.load(id)
      Object.assign(card, pkg.offer)
      card.settings = preferences(card.manifest, card.settings)
      if (!card.compatible) throw Error('Needs update')
      if (expected !== undefined && expected !== card.hash)
        throw Error('Files changed. Review the package and reload it to trust the new version.')
      if (!this.renderer) throw Error('Open the app window first')
      card.state = 'starting'
      this.hooks.updated()
      const taken = new Set([...this.slots.values()].flatMap((s) => s.card.variables))
      const active: Activation = new Activation(this.hooks, card, this.renderer, pkg, (error) =>
        this.lost(slot, active, error),
      )
      slot.active = active
      await active.start(taken)
      if (slot.active !== active || this.closing) return
      card.state = 'running'
      this.save(slot, true)
    } catch (error) {
      await this.stop(slot)
      if (this.closing) return
      card.state = card.compatible ? 'failed' : 'incompatible'
      card.error = reason(error).slice(0, 450)
      this.save(slot, false)
      this.hooks.notice(card.manifest.name + ' — ' + card.error)
    }
  }
  private lost(slot: Slot, active: Activation, error: string) {
    if (slot.active !== active || this.closing) return
    const { card } = slot
    card.state = 'failed'
    card.error = error
    this.hooks.updated()
    void this.serial(async () => {
      if (slot.active !== active) return
      await this.stop(slot)
      if (slot.recovered) {
        this.unwatch(slot)
        card.state = 'failed'
        card.error = 'The plugin stopped twice. Reload it to try again.'
        this.save(slot, false)
        this.hooks.notice(card.manifest.name + ' — ' + card.error)
      } else {
        slot.recovered = true
        await this.start(slot, card.hash)
        if (slot.card.state === 'running')
          this.hooks.notice(card.manifest.name + ' restarted after a crash')
      }
    }).catch(() => {})
  }
  private unwatch(slot: Slot) {
    slot.unwatch?.()
    slot.unwatch = undefined
    slot.card.watch = false
  }
  private watch(slot: Slot) {
    if (!slot.active) throw Error('Enable the plugin first')
    const id = slot.card.manifest.id
    let timer: ReturnType<typeof setTimeout> | undefined
    const watcher = watch(this.packages.path(id), (_event, name) => {
      if (name && !['manifest.json', 'backend.mjs', 'renderer.mjs'].includes(name)) return
      clearTimeout(timer)
      timer = setTimeout(() => {
        void this.serial(async () => {
          if (slot.unwatch === dispose) await this.start(slot)
        }).catch(() => {})
      }, 250)
    })
    const dispose = () => {
      clearTimeout(timer)
      watcher.close()
    }
    watcher.on('error', (e) => {
      if (slot.unwatch === dispose) this.unwatch(slot)
      if (!this.closing) {
        this.hooks.notice('Plugin watcher stopped — ' + reason(e))
        this.hooks.updated()
      }
    })
    slot.unwatch = dispose
    slot.card.watch = true
  }
  async close() {
    this.closing = true
    const initial = [...this.slots.values()].map((slot) => {
      this.unwatch(slot)
      return this.stop(slot)
    })
    await Promise.allSettled([...initial, this.queue])
    this.renderer?.close()
    this.renderer = undefined
  }
}
