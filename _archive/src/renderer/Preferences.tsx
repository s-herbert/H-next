import { useEffect, useState } from 'react'
import { ChevronsUpDown, KeyRound, Plus, Trash2, Volume2 } from 'lucide-react'
import {
  profile,
  profileOf,
  reasoningProfile,
  type Credential,
  type CredentialChanges,
  type Profile,
  type Settings,
  type SpeechSettings,
} from '../shared/settings'
import { Icon, Sheet } from './components'
import { Field, Slider, Toggle } from './Fields'
import { useApp } from './Session'

type Props = { value: Settings; set: (config: Settings) => void }
type Secrets = { keys: CredentialChanges; update: (id: Credential, key?: string) => void }
const lines = (s: string) =>
  s
    .split('\n')
    .map((x) => x.trim())
    .filter(Boolean)
function Secret({
  target,
  keys,
  update,
  current = true,
}: { target: Credential; current?: boolean } & Secrets) {
  const { state } = useApp()
  const known = current && state.configured.includes(target)
  const reset = keys[target] === '' && known
  return (
    <div className="credential">
      <Field
        label="API key"
        detail={
          !state.secure
            ? 'Secure storage unavailable in this session.'
            : reset
              ? 'Key will be removed when you save.'
              : known
                ? 'A key is saved on this device.'
                : 'Stored with the system key service.'
        }
      >
        <input
          type="password"
          disabled={!state.secure}
          autoComplete="off"
          aria-label={target + ' API key'}
          placeholder={known && !reset ? '••••••••••••' : 'Paste key'}
          value={keys[target] ?? ''}
          onChange={(e) => update(target, e.target.value || undefined)}
        />
      </Field>
      {known && (
        <Icon
          label={reset ? 'Keep saved key' : 'Remove saved key'}
          icon={reset ? KeyRound : Trash2}
          onClick={() => update(target, reset ? undefined : '')}
        />
      )}
    </div>
  )
}
function Providers({ value, set, keys, update }: Props & Secrets) {
  const { state, ask } = useApp()
  const p = profileOf(value),
    previous = state.settings.profiles.find((v) => v.id === p.id)
  const change = (patch: Partial<Profile>) =>
    set({
      ...value,
      profiles: value.profiles.map((item) => (item.id === p.id ? { ...item, ...patch } : item)),
    })
  const key: Credential = `profile.${p.id}`
  const same = previous?.protocol === p.protocol && previous?.baseUrl === p.baseUrl
  function add() {
    const newProfile = {
      ...(p.protocol === 'demo'
        ? profile('new', 'New provider', 'openai', 'http://127.0.0.1:1234/v1', 'local-model', false)
        : p),
      id: crypto.randomUUID(),
      name: 'New provider',
    }
    set({ ...value, profileId: newProfile.id, profiles: [...value.profiles, newProfile] })
  }
  return (
    <>
      <div className="row end">
        <Field label="Active provider">
          <select
            aria-label="Active provider"
            value={value.profileId}
            onChange={(e) => set({ ...value, profileId: e.target.value })}
          >
            {value.profiles.map((v) => (
              <option key={v.id} value={v.id}>
                {v.name}
              </option>
            ))}
          </select>
        </Field>
        <Icon label="Add provider" className="subtle" icon={Plus} onClick={add} />
      </div>
      {p.protocol === 'demo' ? (
        <div className="group note">
          <h3>Offline preview</h3>
          <p>
            Try four written lines from the observatory. Select a provider above to chat with a
            model.
          </p>
        </div>
      ) : (
        <>
          <div className="row">
            <Field label="Name">
              <input value={p.name} onChange={(e) => change({ name: e.target.value })} />
            </Field>
            <Field label="API format">
              <select
                value={p.protocol}
                onChange={(e) => {
                  update(key)
                  change({ protocol: e.target.value as Profile['protocol'], effort: undefined })
                }}
              >
                <option value="responses">Responses</option>
                <option value="openai">Chat Completions</option>
                <option value="anthropic">Anthropic</option>
                <option value="gemini">Gemini</option>
              </select>
            </Field>
          </div>
          <Field
            label="Base URL"
            detail={same ? undefined : 'Changing the endpoint clears its stored key.'}
          >
            <input
              type="url"
              spellCheck={false}
              value={p.baseUrl}
              onChange={(e) => {
                update(key)
                change({ baseUrl: e.target.value })
              }}
            />
          </Field>
          <Field label="Model ID" detail="Use an ID available to your account or local server.">
            <input value={p.model} onChange={(e) => change({ model: e.target.value })} />
          </Field>
          <Secret target={key} current={same} keys={keys} update={update} />
          <div className="group">
            <h3>Generation</h3>
            <Toggle
              label="Stream responses"
              on={p.streaming}
              change={(streaming) => change({ streaming })}
            />
            <Toggle
              label="Allow model tools"
              detail="Share enabled tool descriptions and run model requests."
              on={p.tools}
              change={(tools) => change({ tools })}
            />
            {p.protocol === 'responses' && (
              <Field
                label="Reasoning effort"
                detail="Use the provider default unless your model supports a specific level."
              >
                <select
                  aria-label="Reasoning effort"
                  value={p.effort ?? ''}
                  onChange={(e) =>
                    change({ effort: (e.target.value || undefined) as Profile['effort'] })
                  }
                >
                  <option value="">Provider default</option>
                  <option value="low">Low</option>
                  <option value="medium">Medium</option>
                  <option value="high">High</option>
                  <option value="xhigh">Extra high</option>
                </select>
              </Field>
            )}
            {!reasoningProfile(p) && (
              <>
                <Slider
                  label="Temperature"
                  value={p.temperature}
                  min={0}
                  max={p.protocol === 'anthropic' ? 1 : 2}
                  step={0.05}
                  change={(temperature) => change({ temperature })}
                />
                {p.protocol !== 'anthropic' && (
                  <Slider
                    label="Top P"
                    value={p.topP}
                    min={0}
                    max={1}
                    step={0.01}
                    change={(topP) => change({ topP })}
                  />
                )}
              </>
            )}
            <div className="row">
              <Field label="Max output tokens">
                <input
                  type="number"
                  min={32}
                  max={131072}
                  value={p.maxTokens}
                  onChange={(e) => change({ maxTokens: +e.target.value })}
                />
              </Field>
              <Field label="History messages">
                <input
                  type="number"
                  min={1}
                  max={100000}
                  value={p.contextMessages}
                  onChange={(e) => change({ contextMessages: +e.target.value })}
                />
              </Field>
            </div>
            {p.protocol === 'gemini' && (
              <Field label="Safety threshold">
                <select
                  value={p.safety}
                  onChange={(e) => change({ safety: e.target.value as Profile['safety'] })}
                >
                  <option value="provider">Provider default</option>
                  <option value="BLOCK_MEDIUM_AND_ABOVE">Medium and above</option>
                  <option value="BLOCK_ONLY_HIGH">High only</option>
                  <option value="BLOCK_NONE">Block none if supported</option>
                </select>
              </Field>
            )}
          </div>
          {value.profiles.length > 2 && (
            <button
              className="link loss"
              onClick={() =>
                ask({
                  title: 'Remove this provider?',
                  body: 'Saving removes its key and local configuration.',
                  danger: true,
                  submit: 'Remove',
                  run: async () => {
                    const profiles = value.profiles.filter((v) => v.id !== p.id)
                    update(key)
                    set({ ...value, profiles, profileId: profiles[0].id })
                  },
                })
              }
            >
              <Trash2 size={15} />
              Remove provider
            </button>
          )}
        </>
      )}
      <div className="group">
        <h3>Core actions</h3>
        <Toggle
          label="Sidequests"
          on={value.sidequestTools}
          change={(sidequestTools) => set({ ...value, sidequestTools })}
          detail="Let the model start a sidequest."
        />
        <Toggle
          label="Video controls"
          on={value.videoTools}
          change={(videoTools) => set({ ...value, videoTools })}
        />
        <Toggle
          label="Share video frames"
          on={value.shareFrames}
          change={(shareFrames) => set({ ...value, shareFrames })}
          detail="A model request can capture the current frame, store it with this chat and send it to the provider."
        />
      </div>
      <Field
        label="Blocked openings"
        detail="One prefix per line. Matching replies stop before any text is shown or spoken."
      >
        <textarea
          rows={3}
          value={value.rejectionPrefixes.join('\n')}
          onChange={(e) => set({ ...value, rejectionPrefixes: e.target.value.split('\n') })}
        />
      </Field>
    </>
  )
}
function Display({ value, set }: Props) {
  const { setPreview } = useApp()
  const d = value.display
  const change = (patch: Partial<typeof d>) => {
    const display = { ...d, ...patch }
    set({ ...value, display })
    setPreview(display)
  }
  useEffect(() => {
    setPreview(d)
    return () => setPreview(undefined)
  }, [setPreview, d])
  return (
    <>
      <h3>Landscape</h3>
      <div className="swatches">
        {(['aurora', 'dusk', 'tide', 'midnight'] as const).map((v) => (
          <button
            key={v}
            aria-pressed={d.scene === v}
            className={v}
            onClick={() => change({ scene: v })}
          >
            {v}
          </button>
        ))}
      </div>
      <div className="group">
        <h3>Lettering</h3>
        <div className="font-grid">
          {(['ink', 'serif', 'candy', 'sans'] as const).map((v) => (
            <button
              key={v}
              className={v}
              aria-pressed={d.font === v}
              onClick={() => change({ font: v })}
            >
              {{ ink: 'Ink', serif: 'Literary', candy: 'Candy', sans: 'Clear' }[v]}
            </button>
          ))}
        </div>
        <Slider
          label="Letter size"
          value={d.size}
          min={20}
          max={70}
          output={d.size + ' px'}
          change={(size) => change({ size })}
        />
        <Field label="Spoken captions">
          <select
            aria-label="Spoken captions"
            value={d.captions}
            onChange={(e) => change({ captions: e.target.value as typeof d.captions })}
          >
            <option value="lines">Follow a phrase</option>
            <option value="words">One word at a time</option>
            <option value="page">Keep the full message</option>
          </select>
        </Field>
      </div>
      <Toggle label="Animate the scene" on={d.motion} change={(motion) => change({ motion })} />
      {d.motion && (
        <Slider
          label="Text reveal speed"
          min={0.4}
          max={3}
          step={0.1}
          output={d.speed + '×'}
          value={d.speed}
          change={(speed) => change({ speed })}
        />
      )}
      <Slider
        label="Dim video"
        min={0}
        max={1}
        step={0.01}
        value={d.dim}
        output={Math.round(d.dim * 100) + '%'}
        change={(dim) => change({ dim })}
      />
      <Toggle
        label="Expand reasoning"
        on={d.showThoughts}
        detail="Show returned reasoning in message details."
        change={(showThoughts) => change({ showThoughts })}
      />
    </>
  )
}
function Voice({ value, set, keys, update }: Props & Secrets) {
  const { act } = useApp()
  const [voices, setVoices] = useState<SpeechSynthesisVoice[]>([])
  useEffect(() => {
    const read = () => setVoices(speechSynthesis.getVoices())
    read()
    speechSynthesis.addEventListener('voiceschanged', read)
    return () => speechSynthesis.removeEventListener('voiceschanged', read)
  }, [])
  const s = value.speech
  const change = (patch: Partial<SpeechSettings>) => set({ ...value, speech: { ...s, ...patch } })
  return (
    <>
      <div className="group">
        <Toggle
          label="Read replies aloud"
          detail="Finish speech before deferred actions."
          on={s.auto}
          change={(auto) => change({ auto })}
        />
        <Toggle
          label="Start at sentence boundaries"
          on={s.stream}
          change={(stream) => change({ stream })}
        />
        <Field label="Speech provider">
          <select
            aria-label="Speech provider"
            value={s.engine}
            onChange={(e) =>
              change({ engine: e.target.value as SpeechSettings['engine'], voice: '', model: '' })
            }
          >
            <option value="system">System voice</option>
            <option value="elevenlabs">ElevenLabs</option>
            <option value="gemini">Gemini</option>
          </select>
        </Field>
        {s.engine === 'system' ? (
          <Field label="System voice">
            <select value={s.voice} onChange={(e) => change({ voice: e.target.value })}>
              <option value="">Default voice</option>
              {voices.map((v, i) => (
                <option key={i} value={v.voiceURI}>
                  {v.name} · {v.lang}
                </option>
              ))}
            </select>
          </Field>
        ) : (
          <>
            <Field label={s.engine === 'elevenlabs' ? 'Voice ID' : 'Voice name'}>
              <input
                value={s.voice}
                onChange={(e) => change({ voice: e.target.value })}
                placeholder={s.engine === 'gemini' ? 'Leda' : ''}
              />
            </Field>
            <Field label="Speech model">
              <input
                value={s.model}
                onChange={(e) => change({ model: e.target.value })}
                placeholder={
                  s.engine === 'gemini' ? 'gemini-2.5-pro-preview-tts' : 'eleven_multilingual_v2'
                }
              />
            </Field>
            <Secret
              target={s.engine === 'gemini' ? 'gemini-voice' : 'elevenlabs'}
              keys={keys}
              update={update}
            />
          </>
        )}
        <Slider
          label="Voice volume"
          min={0}
          max={1}
          step={0.01}
          value={s.volume}
          output={Math.round(s.volume * 100) + '%'}
          change={(volume) => change({ volume })}
        />
        <Slider
          label="Speaking rate"
          min={0.5}
          max={2}
          step={0.05}
          value={s.rate}
          output={s.rate + '×'}
          change={(rate) => change({ rate })}
        />
      </div>
      <div className="group">
        <div className="between">
          <h3>Pronunciation</h3>
          <Icon
            label="Add replacement"
            icon={Plus}
            onClick={() => change({ replacements: [...s.replacements, { from: '', to: '' }] })}
          />
        </div>
        {s.replacements.map((r, i) => (
          <div className="row" key={i}>
            {(['from', 'to'] as const).map((k) => (
              <input
                aria-label={k}
                key={k}
                value={r[k]}
                placeholder={k === 'from' ? 'Written' : 'Spoken'}
                onChange={(e) =>
                  change({
                    replacements: s.replacements.map((t, j) =>
                      i === j ? { ...t, [k]: e.target.value } : t,
                    ),
                  })
                }
              />
            ))}
            <Icon
              label="Remove replacement"
              icon={Trash2}
              onClick={() => change({ replacements: s.replacements.filter((_, j) => i !== j) })}
            />
          </div>
        ))}
        <p>Literal replacements apply only to spoken text.</p>
      </div>
      <div className="group">
        <h3>Dictation</h3>
        <p>
          Start with the microphone button. Stopping sends your audio to Deepgram and inserts the
          transcript as an editable draft.
        </p>
        <Secret target="deepgram" keys={keys} update={update} />
        <Field label="Deepgram model">
          <input value={s.sttModel} onChange={(e) => change({ sttModel: e.target.value })} />
        </Field>
        <Field label="Vocabulary" detail="One term per line.">
          <textarea
            rows={3}
            value={s.vocabulary.join('\n')}
            onChange={(e) => change({ vocabulary: e.target.value.split('\n') })}
          />
        </Field>
      </div>
      <button className="subtle" onClick={() => void act({ type: 'purgeVoice' })}>
        <Trash2 size={15} />
        Clear cached speech
      </button>
    </>
  )
}
export function Preferences() {
  const { state, pane, setPane, act } = useApp()
  const [value, set] = useState(state.settings)
  const [keys, setKeys] = useState<CredentialChanges>({})
  const [tab, choose] = useState(pane ?? 'settings')
  const update = (id: Credential, key?: string) =>
    setKeys((old) => {
      const next = { ...old }
      if (key === undefined) delete next[id]
      else next[id] = key
      return next
    })
  const save = async () => {
    const settings = {
      ...value,
      rejectionPrefixes: lines(value.rejectionPrefixes.join('\n')),
      speech: {
        ...value.speech,
        replacements: value.speech.replacements.filter((p) => !!p.from),
        vocabulary: lines(value.speech.vocabulary.join('\n')),
      },
    }
    if (await act({ type: 'save', settings, keys })) setPane(undefined)
  }
  return (
    <Sheet title="Settings" eyebrow="Preferences">
      <div className="segments">
        {(['settings', 'voice', 'display'] as const).map((t) => (
          <button key={t} aria-pressed={tab === t} onClick={() => choose(t)}>
            {t === 'settings' ? (
              <ChevronsUpDown size={15} />
            ) : t === 'voice' ? (
              <Volume2 size={15} />
            ) : null}
            {{ settings: 'Model', voice: 'Voice', display: 'Scene' }[t]}
          </button>
        ))}
      </div>
      {tab === 'settings' ? (
        <Providers {...{ value, set, keys, update }} />
      ) : tab === 'voice' ? (
        <Voice {...{ value, set, keys, update }} />
      ) : (
        <Display {...{ value, set }} />
      )}
      <footer className="save-bar">
        <button className="subtle" onClick={() => setPane(undefined)}>
          Cancel
        </button>
        <button className="primary grow" onClick={() => void save()}>
          Save settings
        </button>
      </footer>
    </Sheet>
  )
}
