import { useState } from 'react'
import {
  AudioLines,
  Check,
  Ellipsis,
  FileArchive,
  FolderOpen,
  PackagePlus,
  Play,
  Power,
  RefreshCw,
  ShieldAlert,
  Sparkles,
  Square,
  Trash2,
} from 'lucide-react'
import type { Manifest, Settings } from '@h/plugin-sdk'
import type { Call, Message } from '../shared/chat'
import type { Offer, PluginAction, PluginCard } from '../shared/plugins'
import { Sheet, Icon } from './components'
import { Field, Slider, Toggle } from './Fields'
import { useApp } from './Session'

const glyphs = { wave: AudioLines, play: Play, stop: Square, spark: Sparkles }
const states = {
  inactive: 'Disabled',
  starting: 'Starting…',
  running: 'Enabled',
  stopping: 'Stopping…',
  failed: 'Stopped',
  incompatible: 'Needs update',
}
function useCommands() {
  const { notify, refresh } = useApp()
  const [pending, set] = useState(false)
  async function run(action: PluginAction) {
    set(true)
    try {
      await window.presence.plugin(action)
      await refresh()
    } catch (e) {
      notify(
        (e instanceof Error ? e.message : String(e)).replace(
          /^Error invoking remote method '[^']+': (Error: )?/,
          '',
        ),
      )
    } finally {
      set(false)
    }
  }
  return { run, pending }
}
function About({ offer }: { offer: Offer }) {
  const m = offer.manifest
  return (
    <>
      <div className="between">
        <h3>
          {m.name}
          <em>{m.version}</em>
        </h3>
        <span className="plugin-state">
          {!offer.compatible ? 'Needs update' : offer.bundled ? 'Included' : 'Local package'}
        </span>
      </div>
      <p>{m.description}</p>
      <div className="capabilities">
        {m.capabilities.map((c) => (
          <span key={c}>{c}</span>
        ))}
        <span title={'SHA-256 ' + offer.hash}>API {m.apiVersion}</span>
      </div>
    </>
  )
}
function Options({
  manifest,
  values,
  disabled,
  save,
}: {
  manifest: Manifest
  values: Settings
  disabled: boolean
  save: (s: Settings) => void
}) {
  const [draft, set] = useState(values)
  const dirty = Object.keys(values).some((k) => values[k] !== draft[k])
  return (
    <details className="expander">
      <summary>Plugin settings</summary>
      <div className="option-list">
        {manifest.settings?.map((f) => {
          const change = (value: string | boolean | number) => set({ ...draft, [f.key]: value })
          if (f.type === 'toggle')
            return <Toggle key={f.key} label={f.label} on={!!draft[f.key]} change={change} />
          if (f.type === 'range')
            return (
              <Slider
                key={f.key}
                label={f.label}
                value={Number(draft[f.key])}
                min={f.min}
                max={f.max}
                step={f.step}
                change={change}
                output={String(draft[f.key]) + ' ' + (f.unit ?? '')}
              />
            )
          return (
            <Field key={f.key} label={f.label}>
              <select
                aria-label={f.label}
                value={String(draft[f.key])}
                onChange={(e) => change(e.target.value)}
              >
                {f.options.map((o) => (
                  <option key={o.id} value={o.id}>
                    {o.label}
                  </option>
                ))}
              </select>
            </Field>
          )
        })}
        <p>Saving restarts this plugin and stops any active effects.</p>
        <button className="subtle" disabled={disabled || !dirty} onClick={() => save(draft)}>
          Save plugin settings
        </button>
      </div>
    </details>
  )
}
function Installed({ card }: { card: PluginCard }) {
  const { run, pending } = useCommands()
  const { ask } = useApp()
  const [purge, setPurge] = useState(false)
  const { id, name } = card.manifest
  const enabled = card.state === 'running'
  const locked = pending || card.state === 'starting' || card.state === 'stopping'
  const controls = card.tools.filter((t) => t.presentation.control)
  return (
    <article className="group plugin-card" aria-label={name}>
      <div className="between">
        <h3>
          {name}
          <em>{card.manifest.version}</em>
        </h3>
        <span className={'plugin-state ' + card.state}>{states[card.state]}</span>
      </div>
      <p>{card.manifest.description}</p>
      {card.error && (
        <p className="loss" role="alert">
          {card.error}
        </p>
      )}
      {enabled && controls.length > 0 && (
        <div className={'plugin-controls ' + (card.status?.active ? 'active' : '')}>
          <div className="row wrap">
            {controls.map(({ name, presentation: p }) => {
              const Glyph = glyphs[p.icon]
              return (
                <button
                  key={name}
                  disabled={locked || (p.control === 'stop' && card.status?.active === false)}
                  onClick={() => void run({ type: 'control', id, name })}
                  className={p.control === 'start' ? 'primary' : 'subtle'}
                >
                  <Glyph size={15} />
                  {p.label}
                </button>
              )
            })}
          </div>
          {card.status && <p role="status">{card.status.label}</p>}
        </div>
      )}
      {card.variables.length > 0 && (
        <div className="plugin-vars">
          <span>In prompts</span>
          {card.variables.map((key) => (
            <code key={key}>{'{{' + key + '}}'}</code>
          ))}
        </div>
      )}
      {card.compatible && !!card.manifest.settings?.length && (
        <Options
          key={card.hash + JSON.stringify(card.settings)}
          manifest={card.manifest}
          values={card.settings}
          disabled={locked}
          save={(settings) => void run({ type: 'settings', id, settings })}
        />
      )}
      <div className="between">
        <button
          className={enabled ? 'subtle' : 'primary'}
          disabled={!card.compatible || locked}
          onClick={() => void run({ type: enabled ? 'disable' : 'enable', id })}
        >
          <Power size={15} />
          {card.state === 'stopping'
            ? 'Stopping '
            : card.state === 'starting'
              ? 'Starting '
              : enabled
                ? 'Disable '
                : 'Enable '}
          {name}
        </button>
        {(enabled || card.state === 'failed') && (
          <button
            disabled={locked}
            className="subtle"
            aria-label={'Reload ' + name}
            onClick={() => void run({ type: 'reload', id })}
          >
            <RefreshCw size={14} />
            Reload
          </button>
        )}
      </div>
      <details className="expander">
        <summary>Manage installation</summary>
        <div className="option-list">
          <div className="capabilities">
            {card.manifest.capabilities.map((c) => (
              <span key={c}>{c}</span>
            ))}
          </div>
          <p>
            API {card.manifest.apiVersion} · <code>H-next/plugins/{id}</code>
          </p>
          <Toggle
            label="Watch installed files"
            detail="Trust and reload local changes automatically until disabled or the app closes."
            on={card.watch}
            disabled={locked || (!enabled && !card.watch)}
            change={(watch) => void run({ type: 'watch', id, watch })}
          />
          <Toggle
            label="Delete plugin data on removal"
            detail="Erase preferences and plugin data in all conversations. Keep message text and action history."
            on={purge}
            change={setPurge}
          />
          <button
            className="subtle loss"
            disabled={locked}
            onClick={() =>
              ask({
                title: 'Remove ' + name + '?',
                body: purge
                  ? 'Delete this plugin and all its saved settings and metadata.'
                  : 'Remove this plugin and retain its settings and data for a future install.',
                danger: true,
                submit: 'Remove plugin',
                run: () => run({ type: 'uninstall', id, purge }),
              })
            }
          >
            <Trash2 size={15} />
            Uninstall {name}
          </button>
        </div>
      </details>
    </article>
  )
}
export function PluginPanel() {
  const { state } = useApp()
  const { run, pending } = useCommands()
  const { installed, available, problems } = state.plugins
  return (
    <Sheet title="Plugins" eyebrow="Your setup" wide>
      {installed.map((card) => (
        <Installed key={card.manifest.id} card={card} />
      ))}
      <div className="group note">
        <h3 className="row">
          <ShieldAlert size={16} />
          Only enable code you trust
        </h3>
        <p>
          Plugin backends have full Node access to files and the network. Renderer code runs inside
          this app. The listed features don’t restrict this access. Installation leaves code
          disabled.
        </p>
      </div>
      {problems.map((p) => (
        <p key={p} className="loss">
          {p}
        </p>
      ))}
      {available.map((offer) => (
        <article className="group plugin-card" key={offer.hash}>
          <About offer={offer} />
          <button
            className="primary"
            disabled={pending || !offer.compatible}
            onClick={() => void run({ type: 'install', hash: offer.hash })}
          >
            <PackagePlus size={17} />
            Install {offer.manifest.name}
          </button>
        </article>
      ))}
      <div className="row wrap">
        <button
          className="subtle grow"
          disabled={pending}
          onClick={() => void run({ type: 'pick', format: 'folder' })}
        >
          <FolderOpen size={16} />
          Choose folder
        </button>
        <button
          className="subtle grow"
          disabled={pending}
          onClick={() => void run({ type: 'pick', format: 'zip' })}
        >
          <FileArchive size={16} />
          Choose ZIP
        </button>
      </div>
    </Sheet>
  )
}

function Chip({ message, call }: { message: Message; call: Call }) {
  const { state, act, busy } = useApp()
  const result = state.outcomes.find((o) => o.toolCallId === call.id)
  const plugin = state.plugins.installed.find(
    (p) => p.manifest.id === call.owner && p.state === 'running',
  )
  const tool = plugin?.tools.find((t) => t.name === call.name)
  const available = call.owner === 'core' ? state.tools.includes(call.name) : !!tool
  const enabled = call.replayable && available && (tool?.replayable ?? true) && !busy
  const Glyph = tool ? glyphs[tool.presentation.icon] : call.replayable ? Play : Check
  const title = available ? result?.content : 'Unavailable · ' + (call.owner ?? 'Unknown plugin')
  return (
    <button
      disabled={!enabled}
      title={title}
      aria-label={'Replay ' + call.name}
      data-active={tool?.presentation.control === 'start' && plugin?.status?.active}
      onClick={(e) => {
        e.currentTarget.closest<HTMLElement>('[popover]')?.hidePopover()
        void act({ type: 'replay', id: message.id, call: call.id })
      }}
    >
      <Glyph size={13} />
      {tool?.presentation.label ?? call.name}
    </button>
  )
}
export function Replays({ message }: { message: Message }) {
  const calls = message.toolCalls ?? []
  if (!calls.length) return null
  const groups = new Map<string, Call[]>()
  for (const call of calls) {
    const key = call.owner ?? 'Unavailable'
    const bucket = groups.get(key) ?? []
    bucket.push(call)
    groups.set(key, bucket)
  }
  const chips = [...groups.values()].flat()
  return (
    <div className="replays">
      {chips.slice(0, 2).map((call) => (
        <Chip key={call.id} message={message} call={call} />
      ))}
      {chips.length > 2 && (
        <>
          <button popoverTarget="more-tools" aria-label="More actions">
            <Ellipsis size={15} />
            {chips.length - 2}
          </button>
          <div className="glass replay-list" popover="auto" id="more-tools">
            {[...groups].map(([owner, actions]) => (
              <div key={owner}>
                <small>{owner}</small>
                {actions.map((call) => (
                  <Chip key={call.id} message={message} call={call} />
                ))}
              </div>
            ))}
          </div>
        </>
      )}
    </div>
  )
}
export function ActiveEffect() {
  const { state } = useApp()
  const { run, pending } = useCommands()
  const plugin = state.plugins.installed.find(
    (p) => p.status?.active && p.tools.some((t) => t.presentation.control === 'stop'),
  )
  if (!plugin) return null
  const stop = plugin.tools.find((t) => t.presentation.control === 'stop')!
  return (
    <Icon
      icon={Square}
      size={14}
      active
      label={'Stop ' + plugin.manifest.name}
      disabled={pending}
      onClick={() => void run({ type: 'control', id: plugin.manifest.id, name: stop.name })}
    />
  )
}
