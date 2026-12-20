import { useRef, useState } from 'react'
import {
  ArrowDown,
  ArrowUp,
  BookOpenText,
  Copy,
  Download,
  Eye,
  Plus,
  Trash2,
  Upload,
} from 'lucide-react'
import {
  actionKey,
  type Override,
  type ToolInfo,
  localStory,
  presetOf,
  presetSchema,
  type Preset,
  type PromptBlock,
} from '../shared/settings'
import { Field, Toggle } from './Fields'
import { Icon, Sheet } from './components'
import { useApp } from './Session'

const blank = (name: string): Preset => ({
  id: crypto.randomUUID(),
  name,
  user: 'You',
  character: 'Companion',
  description: '',
  persona: '',
  scenario: '',
  greeting: '',
  variables: {},
  blocks: [
    {
      id: 'main',
      title: 'Character',
      role: 'system',
      kind: 'text',
      enabled: true,
      content:
        'Write as {{char}} in a scene with {{user}}.\n{{description}}\n{{persona}}\n{{scenario}}',
      keywords: [],
    },
    {
      id: 'history',
      title: 'Conversation',
      role: 'user',
      kind: 'history',
      enabled: true,
      content: '',
      keywords: [],
    },
  ],
})
function download(preset: Preset) {
  const url = URL.createObjectURL(
    new Blob([JSON.stringify(preset, null, 2)], { type: 'application/json' }),
  )
  const link = document.createElement('a')
  link.href = url
  link.download = preset.name.replace(/[^\p{L}\p{N} -]/gu, '_') + '.json'
  link.click()
  setTimeout(() => URL.revokeObjectURL(url), 5000)
}
function Variable({
  name,
  value,
  update,
  remove,
}: {
  name: string
  value: string
  update: (key: string, v: string) => void
  remove: () => void
}) {
  const [key, rename] = useState(name)
  return (
    <div className="row">
      <input
        placeholder="Variable name"
        aria-label="Variable name"
        value={key}
        onChange={(e) => rename(e.target.value)}
        onBlur={() => {
          if (key && key !== name) update(key, value)
          else rename(name)
        }}
      />
      <input
        aria-label={'Value of ' + name}
        placeholder="Value"
        value={value}
        onChange={(e) => update(name, e.target.value)}
      />
      <Icon icon={Trash2} label="Remove variable" onClick={remove} />
    </div>
  )
}
function ActionRules({ preset, update }: { preset: Preset; update: (p: Partial<Preset>) => void }) {
  const { state } = useApp()
  const tools = new Map(state.toolInfo.map((t) => [actionKey(t), t]))
  const rules = new Map(preset.overrides?.map((r) => [actionKey(r), r]))
  const keys = new Set([...tools.keys(), ...rules.keys()])
  const modify = (key: string, rule?: Override) => {
    const overrides = (preset.overrides ?? []).filter((r) => actionKey(r) !== key)
    if (rule && (!rule.enabled || rule.description)) overrides.push(rule)
    update({ overrides })
  }
  return (
    <>
      <p>
        Choose which actions the model can request with this preset. Your provider must also allow
        tools. Manual controls stay available.
      </p>
      {!keys.size && <p>No tools are enabled in the app.</p>}
      {[...keys].map((key) => {
        const tool: ToolInfo | undefined = tools.get(key)
        const saved = rules.get(key)
        const rule = saved ?? { name: tool!.name, owner: tool!.owner, enabled: true }
        return (
          <div className="group" key={key}>
            <Toggle
              label={rule.name}
              detail={rule.owner + (tool ? '' : ' · Unavailable')}
              on={rule.enabled}
              disabled={!tool}
              change={(enabled) => modify(key, { ...rule, enabled })}
            />
            {tool && (
              <Field
                label="Model instructions"
                detail="Leave empty to use the original tool description."
              >
                <textarea
                  rows={3}
                  aria-label={'Instructions for ' + rule.name}
                  placeholder={tool.description}
                  value={rule.description ?? ''}
                  maxLength={3000}
                  onChange={(e) => modify(key, { ...rule, description: e.target.value })}
                />
              </Field>
            )}
            {saved && (
              <button className="link" onClick={() => modify(key)}>
                Reset {rule.name}
              </button>
            )}
          </div>
        )
      })}
    </>
  )
}
export function Prompts() {
  const { state, setPane, act, notify, ask } = useApp()
  const [value, set] = useState(state.settings)
  const [preview, show] = useState<{ role: string; content: string }[]>()
  const [section, choose] = useState('Persona')
  const input = useRef<HTMLInputElement>(null)
  const current = presetOf(value)
  const update = (patch: Partial<Preset>) =>
    set({
      ...value,
      presets: value.presets.map((p) => (p.id === current.id ? { ...p, ...patch } : p)),
    })
  const add = (preset: Preset) => {
    set({ ...value, presets: [...value.presets, preset], presetId: preset.id })
    choose('Persona')
  }
  const remove = () => {
    const presets = value.presets.filter((p) => p.id !== current.id)
    set({ ...value, presets, presetId: presets[0].id })
  }
  const change = (i: number, patch: Partial<PromptBlock>) =>
    update({ blocks: current.blocks.map((b, j) => (j === i ? { ...b, ...patch } : b)) })
  const move = (i: number, j: number) => {
    const blocks = current.blocks.slice()
    blocks.splice(j, 0, ...blocks.splice(i, 1))
    update({ blocks })
  }
  const load = async (file?: File) => {
    if (!file) return
    try {
      if (file.size > 3_000_000) throw Error()
      const parsed = presetSchema.parse(JSON.parse(await file.text()))
      add({ ...parsed, id: crypto.randomUUID() })
    } catch {
      notify('Choose a valid H-next preset JSON file.')
    }
  }
  const prepare = () => ({
    ...value,
    presets: value.presets.map((p) => ({
      ...p,
      blocks: p.blocks.map((b) => ({
        ...b,
        keywords: b.keywords.map((s) => s.trim()).filter(Boolean),
      })),
    })),
  })
  const inspect = async () => {
    try {
      show(await window.presence.preview(prepare()))
    } catch {
      notify('Check the prompt names, variables and enabled history block.')
    }
  }
  const save = async () => {
    if (await act({ type: 'save', settings: prepare() })) setPane(undefined)
  }
  if (preview)
    return (
      <Sheet title="Prompt preview" eyebrow="Current branch" close={() => show(undefined)} wide>
        {preview.map((m, i) => (
          <div className="preview" key={i}>
            <small>{m.role}</small>
            <p>{m.content}</p>
          </div>
        ))}
        {!preview.length && <p>No visible messages or active blocks yet.</p>}
        <button className="subtle" onClick={() => show(undefined)}>
          Back to prompts
        </button>
      </Sheet>
    )
  return (
    <Sheet title="Prompts" eyebrow="Story editor" wide>
      <div className="row">
        <select
          aria-label="Active preset"
          value={current.id}
          onChange={(e) => set({ ...value, presetId: e.target.value })}
        >
          {value.presets.map((p) => (
            <option key={p.id} value={p.id}>
              {p.name}
              {p.id === localStory ? ' · This chat' : ''}
            </option>
          ))}
        </select>
        <Icon label="New preset" icon={Plus} onClick={() => add(blank('New story'))} />
        <Icon
          label="Duplicate preset"
          icon={Copy}
          onClick={() =>
            add({
              ...structuredClone(current),
              id: crypto.randomUUID(),
              name: current.name + ' copy',
            })
          }
        />
        <Icon
          label="Remove preset"
          icon={Trash2}
          disabled={
            current.id !== localStory &&
            value.presets.filter((p) => p.id !== localStory).length === 1
          }
          onClick={() =>
            ask({
              title: 'Remove preset?',
              body: current.name,
              submit: 'Remove',
              danger: true,
              run: async () => remove(),
            })
          }
        />
      </div>
      <div className="segments">
        {['Persona', 'Blocks', 'Variables', 'Tools'].map((name) => (
          <button key={name} aria-pressed={section === name} onClick={() => choose(name)}>
            {name}
          </button>
        ))}
      </div>
      {section === 'Persona' ? (
        <>
          <p>
            {current.id === localStory
              ? 'This preset belongs to this conversation. Duplicate it to share it with other chats.'
              : 'This chat remembers the selected preset. Editing a shared preset updates every chat that uses it.'}
          </p>
          <Field label="Preset title">
            <input
              aria-label="Preset title"
              value={current.name}
              onChange={(e) => update({ name: e.target.value })}
            />
          </Field>
          <div className="row">
            <Field label="Character">
              <input
                value={current.character}
                onChange={(e) => update({ character: e.target.value })}
              />
            </Field>
            <Field label="Your name">
              <input value={current.user} onChange={(e) => update({ user: e.target.value })} />
            </Field>
          </div>
          {(['description', 'persona', 'scenario', 'greeting'] as const).map((k) => (
            <Field
              key={k}
              label={
                {
                  description: 'Character description',
                  persona: 'Your persona',
                  scenario: 'Scene',
                  greeting: 'First message in new chats',
                }[k]
              }
            >
              <textarea
                rows={3}
                value={current[k]}
                onChange={(e) => update({ [k]: e.target.value })}
              />
            </Field>
          ))}
          <input
            ref={input}
            type="file"
            accept=".json"
            hidden
            onChange={(e) => {
              void load(e.target.files?.[0])
              e.target.value = ''
            }}
          />
          <div className="row">
            <button className="subtle grow" onClick={() => input.current?.click()}>
              <Upload size={15} />
              Import preset
            </button>
            <button className="subtle grow" onClick={() => download(presetOf(prepare()))}>
              <Download size={15} />
              Export preset
            </button>
          </div>
        </>
      ) : section === 'Blocks' ? (
        <>
          <p>
            Blocks run from top to bottom. Move instructions below Conversation to place them after
            the selected history.
          </p>
          {current.blocks.map((b, i) => (
            <div key={b.id} className="group">
              <div className="row">
                {b.kind === 'history' ? (
                  <h3 className="grow row">
                    <BookOpenText size={17} />
                    Conversation
                  </h3>
                ) : (
                  <input
                    aria-label="Block name"
                    value={b.title}
                    onChange={(e) => change(i, { title: e.target.value })}
                  />
                )}
                <Icon
                  disabled={!i}
                  icon={ArrowUp}
                  size={15}
                  label="Move up"
                  onClick={() => move(i, i - 1)}
                />
                <Icon
                  disabled={i === current.blocks.length - 1}
                  icon={ArrowDown}
                  size={15}
                  label="Move down"
                  onClick={() => move(i, i + 1)}
                />
                {b.kind === 'text' && (
                  <Icon
                    icon={Trash2}
                    size={15}
                    label="Remove block"
                    onClick={() => update({ blocks: current.blocks.filter((v) => v.id !== b.id) })}
                  />
                )}
              </div>
              {b.kind !== 'history' && (
                <>
                  <div className="row">
                    <select
                      aria-label="Block role"
                      value={b.role}
                      onChange={(e) => change(i, { role: e.target.value as PromptBlock['role'] })}
                    >
                      <option value="system">System</option>
                      <option value="user">User</option>
                      <option value="assistant">Assistant</option>
                    </select>
                    <Toggle
                      label="Enabled"
                      on={b.enabled}
                      change={(enabled) => change(i, { enabled })}
                    />
                  </div>
                  <textarea
                    aria-label={b.title + ' instructions'}
                    rows={4}
                    value={b.content}
                    onChange={(e) => change(i, { content: e.target.value })}
                  />
                  <input
                    aria-label="Trigger keywords"
                    placeholder="Optional keywords, separated by commas"
                    value={b.keywords.join(',')}
                    onChange={(e) => change(i, { keywords: e.target.value.split(',') })}
                  />
                </>
              )}
            </div>
          ))}
          <button
            className="subtle"
            onClick={() =>
              update({
                blocks: [
                  ...current.blocks,
                  {
                    id: crypto.randomUUID(),
                    title: 'Direction',
                    kind: 'text',
                    role: 'system',
                    content: '',
                    enabled: true,
                    keywords: [],
                  },
                ],
              })
            }
          >
            <Plus size={15} />
            Add block
          </button>
        </>
      ) : section === 'Tools' ? (
        <ActionRules preset={current} update={update} />
      ) : (
        <>
          <p>Use double braces in prompt blocks or a new message. Unknown names remain visible.</p>
          <code className="tokens">
            {
              '{{char}} {{user}} {{description}} {{persona}} {{scenario}} {{date}} {{time}} {{lastMessage}} {{sidequest}} {{sq.name}} {{sq.phases}} {{sq.totalMsgs}} {{video.status}} {{audio.status}}'
            }
            {state.plugins.installed.flatMap((p) => p.variables.map((key) => ' {{' + key + '}}'))}
          </code>
          {Object.entries(current.variables).map(([name, v]) => (
            <Variable
              key={name}
              name={name}
              value={v}
              update={(key, text) => {
                if (
                  !/^[\w.-]+$/.test(key) ||
                  (key !== name && Object.hasOwn(current.variables, key))
                ) {
                  notify('Choose a unique variable name')
                  return
                }
                const next = { ...current.variables }
                delete next[name]
                update({ variables: { ...next, [key]: text } })
              }}
              remove={() => {
                const next = { ...current.variables }
                delete next[name]
                update({ variables: next })
              }}
            />
          ))}
          <button
            className="subtle"
            onClick={() => {
              let n = 1
              while (Object.hasOwn(current.variables, 'variable' + n)) n++
              update({ variables: { ...current.variables, ['variable' + n]: '' } })
            }}
          >
            <Plus size={14} />
            Add variable
          </button>
        </>
      )}
      <footer className="save-bar">
        <button className="subtle" onClick={() => void inspect()}>
          <Eye size={16} />
          Preview
        </button>
        <button className="primary grow" onClick={() => void save()}>
          Save prompts
        </button>
      </footer>
    </Sheet>
  )
}
