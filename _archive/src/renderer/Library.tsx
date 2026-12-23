import { useEffect, useState } from 'react'
import {
  ArrowLeft,
  ArrowRight,
  BookOpen,
  Check,
  Copy,
  Download,
  Ellipsis,
  Eye,
  EyeOff,
  GitBranch,
  GitFork,
  History,
  MessageSquarePlus,
  Pencil,
  Search,
  Trash2,
  Upload,
  Volume2,
  X,
} from 'lucide-react'
import type { Summary, SearchHit, Stamp } from '../shared/chat'
import { displayName } from '../shared/chat'
import type { HistoryRow } from '../shared/bridge'
import { mediaUrl } from '../shared/media'
import { Icon, Sheet } from './components'
import { useApp } from './Session'
const date = (value: Stamp) => {
  const d = new Date(value)
  return Number.isNaN(d.valueOf())
    ? String(value)
    : d.toLocaleString(undefined, {
        month: 'short',
        day: 'numeric',
        hour: 'numeric',
        minute: '2-digit',
      })
}
function Paging({
  at,
  step,
  more,
  set,
}: {
  at: number
  step: number
  more: boolean
  set: (n: number) => void
}) {
  return at || more ? (
    <div className="between">
      <button className="subtle" disabled={!at} onClick={() => set(at - step)}>
        <ArrowLeft size={15} />
        Newer
      </button>
      <button className="subtle" disabled={!more} onClick={() => set(at + step)}>
        Older
        <ArrowRight size={15} />
      </button>
    </div>
  ) : null
}
export function Chats() {
  const { state, act, setPane, ask, notify, importing } = useApp()
  const [rows, set] = useState<Summary[]>([])
  const [at, go] = useState(0)
  useEffect(() => {
    let live = true
    void window.presence.list(at).then(
      (r) => {
        if (live) set(r)
      },
      (e) => notify(String(e)),
    )
    return () => {
      live = false
    }
  }, [at, state, notify])
  return (
    <Sheet title="Conversations" eyebrow="Your stories">
      <div className="row">
        <button className="primary grow" onClick={() => void act({ type: 'create' })}>
          <MessageSquarePlus size={17} />
          New chat
        </button>
        <button className="subtle grow" onClick={() => setPane('search')}>
          <Search size={17} />
          Search
        </button>
      </div>
      <div className="chat-list">
        {rows.map((row) => (
          <div
            className={'list-item ' + (row.id === state.conversation.id ? 'current' : '')}
            key={row.id}
          >
            <button className="details" onClick={() => void act({ type: 'open', id: row.id })}>
              <b>
                {row.isSidequest && <GitFork size={14} />}
                {row.title}
              </b>
              <span>{row.preview || 'Empty conversation'}</span>
              <time>
                {date(row.updatedAt)} · {row.count} messages
              </time>
            </button>
            <Icon
              icon={Trash2}
              size={15}
              label={'Delete ' + row.title}
              onClick={() =>
                ask({
                  title: 'Delete conversation?',
                  body:
                    '“' +
                    row.title +
                    '” and its messages will be removed. Linked sidequests will remain as independent conversations.',
                  danger: true,
                  submit: 'Delete',
                  run: () => act({ type: 'removeConversation', id: row.id }),
                })
              }
            />
          </div>
        ))}
      </div>
      <Paging at={at} set={go} step={50} more={rows.length === 50} />
      <div className="group">
        <h3>SillyTavern</h3>
        <p>
          Import a JSONL file as a new chat, or export the selected branch and compatible swipes.
        </p>
        <div className="row">
          {importing === undefined ? (
            <button className="subtle grow" onClick={() => void act({ type: 'import' })}>
              <Upload size={15} />
              Import JSONL
            </button>
          ) : (
            <button
              className="subtle grow"
              aria-label="Cancel import"
              onClick={() => void act({ type: 'cancel' })}
            >
              Cancel import · {importing.toLocaleString()}
            </button>
          )}
          <button
            className="subtle grow"
            disabled={importing !== undefined || !state.active}
            onClick={() => void act({ type: 'export' })}
          >
            <Download size={15} />
            Export JSONL
          </button>
        </div>
      </div>
    </Sheet>
  )
}
export function Find() {
  const { state, act, setPane, notify } = useApp()
  const [query, setQuery] = useState('')
  const [rows, set] = useState<SearchHit[]>([])
  useEffect(() => {
    let live = true
    const timer = setTimeout(
      () =>
        void window.presence.search(query).then(
          (r) => {
            if (live) set(r)
          },
          (e) => notify(String(e)),
        ),
      110,
    )
    return () => {
      live = false
      clearTimeout(timer)
    }
  }, [query, notify])
  async function open(hit: SearchHit) {
    if (
      hit.conversationId !== state.conversation.id &&
      !(await act({ type: 'open', id: hit.conversationId }))
    )
      return
    if (await act({ type: 'select', id: hit.messageId })) setPane(undefined)
  }
  return (
    <Sheet title="Search messages" eyebrow="All conversations">
      <input
        autoFocus
        type="search"
        placeholder="Find a word or phrase…"
        aria-label="Search messages"
        maxLength={512}
        value={query}
        onChange={(e) => setQuery(e.target.value)}
      />
      <p>
        {query
          ? rows.length + ' matches'
          : 'Search includes alternate replies and skips hidden messages.'}
      </p>
      <div>
        {rows.map((r) => (
          <button className="result" key={r.messageId} onClick={() => void open(r)}>
            <small>{r.speaker}</small>
            <span>{r.preview}</span>
            <time>{r.title}</time>
          </button>
        ))}
      </div>
      <button className="subtle" onClick={() => setPane('chats')}>
        <ArrowLeft size={15} />
        Conversations
      </button>
    </Sheet>
  )
}
export function Timeline() {
  const { state, act, setPane, pick, ask, notify } = useApp()
  const [rows, set] = useState<HistoryRow[]>([])
  const [at, go] = useState(0)
  useEffect(() => {
    let live = true
    void window.presence.history(at).then(
      (r) => {
        if (live) set(r)
      },
      (e) => notify(String(e)),
    )
    return () => {
      live = false
    }
  }, [at, state, notify])
  return (
    <Sheet title={state.conversation.title} eyebrow="History" wide>
      <div className="row wrap">
        <button
          className="subtle"
          onClick={() =>
            ask({
              title: 'Rename chat',
              input: state.conversation.title,
              submit: 'Rename',
              run: (text) => act({ type: 'rename', text }),
            })
          }
        >
          <Pencil size={14} />
          Rename
        </button>
        <button className="subtle" onClick={() => setPane('search')}>
          <Search size={15} />
          Search
        </button>
        <button
          className="subtle"
          disabled={!state.active && !state.sidequest}
          onClick={() => setPane('quest')}
        >
          <GitFork size={15} />
          Sidequest
        </button>
      </div>
      {!rows.length && <p>Messages will appear here as your story unfolds.</p>}
      <div className="timeline">
        {rows.map((m) => (
          <article
            className={(m.selected ? 'path ' : '') + (state.active?.id === m.id ? 'current' : '')}
            key={m.id}
          >
            <div className="between">
              <div className="row">
                <b>{displayName(m)}</b>
                {m.hidden && <EyeOff size={14} />}
                {m.alternatives > 1 && <span className="count">{m.alternatives} variants</span>}
              </div>
              <time>{date(m.stamp)}</time>
            </div>
            {m.image && <img src={mediaUrl(m.image.id)} alt={m.image.name} />}
            <p>{m.content || m.error || 'Empty message'}</p>
            <div className="between">
              <button
                className="link"
                onClick={async () => {
                  const result = m.sidequest
                    ? await act({ type: 'open', id: m.sidequest })
                    : await act({ type: 'select', id: m.id }, 'older')
                  if (result) setPane(undefined)
                }}
              >
                {m.sidequest
                  ? 'Open sidequest'
                  : state.active?.id === m.id
                    ? 'Current message'
                    : 'Go to message'}
                <ArrowRight size={14} />
              </button>
              {!m.type && (
                <Icon
                  size={17}
                  icon={Ellipsis}
                  label={'Actions for ' + displayName(m)}
                  onClick={() => pick(m)}
                />
              )}
            </div>
          </article>
        ))}
      </div>
      <Paging at={at} set={go} step={60} more={rows.length === 60} />
    </Sheet>
  )
}
export function Actions() {
  const { state, selected, act, setPane, ask, notify } = useApp()
  const m = selected ?? state.active
  if (!m) return null
  const edit = (rewrite = false) =>
    ask({
      title: rewrite ? 'Branch from this message' : 'Edit message',
      input: m.content,
      body: rewrite
        ? 'Keep the original path and generate a new reply.'
        : 'Update this message on all paths that share it.',
      submit: rewrite ? 'Branch and send' : 'Save edit',
      run: async (text) => {
        const r = await act({ type: rewrite ? 'rewrite' : 'edit', id: m.id, text })
        if (r) setPane(undefined)
      },
    })
  return (
    <Sheet title={displayName(m)} eyebrow={date(m.stamp)}>
      <div className="quote">{m.content || m.error || 'Empty message'}</div>
      {m.usage && (
        <p>
          {m.usage.input} input · {m.usage.output} output tokens
        </p>
      )}
      {m.thinking && (
        <details open={state.settings.display.showThoughts}>
          <summary>Model reasoning</summary>
          <p>{m.thinking}</p>
        </details>
      )}
      <div className="commands">
        <button onClick={() => edit()}>
          <Pencil />
          Edit message
        </button>
        {m.role === 'user' && (
          <button onClick={() => edit(true)}>
            <GitBranch />
            Edit as new branch
          </button>
        )}
        <button
          onClick={async () => {
            await navigator.clipboard.writeText(m.content)
            notify('Message copied')
          }}
        >
          <Copy />
          Copy text
        </button>
        <button onClick={() => void act({ type: 'speak', id: m.id })}>
          <Volume2 />
          Read aloud
        </button>
        <button
          onClick={async () => {
            if (await act({ type: 'hide', id: m.id })) setPane('history')
          }}
        >
          {m.hidden ? <Eye /> : <EyeOff />}
          {m.hidden ? 'Include in context' : 'Hide from context'}
        </button>
        <button onClick={() => setPane('history')}>
          <History />
          History
        </button>
        <button
          className="loss"
          onClick={() =>
            ask({
              title: 'Delete message?',
              body: 'A sole reply also removes its paired question. Later messages stay connected to the preceding branch.',
              submit: 'Delete',
              danger: true,
              run: async () => {
                const r = await act({ type: 'delete', id: m.id })
                if (r) setPane('history')
              },
            })
          }
        >
          <Trash2 />
          Delete message
        </button>
      </div>
    </Sheet>
  )
}
export function Quest() {
  const { state, act } = useApp()
  const [text, set] = useState('')
  const [wait, pending] = useState(false)
  const link = state.sidequest
  const [phases, setPhases] = useState('')
  const [messages, setMessages] = useState('')
  const valid = (text: string) => !text || (Number.isSafeInteger(+text) && +text > 0)
  const targets = link
    ? [
        link.phases && link.phases + ' phases',
        link.totalMsgs && 'about ' + link.totalMsgs + ' messages',
      ]
        .filter(Boolean)
        .join(' · ')
    : ''
  return (
    <Sheet title={link?.name ?? 'Start a sidequest'} eyebrow={link ? 'Sidequest' : 'New branch'}>
      <p>
        {link
          ? 'Bring a checkpoint back to your original conversation. This thread will stay available in Conversations.'
          : 'Take a detour from this moment with the same history. Only the summary you choose returns to the parent.'}
      </p>
      {link ? (
        <label className="field">
          Checkpoint summary
          <textarea
            value={text}
            rows={7}
            onChange={(e) => set(e.target.value)}
            placeholder="What should carry forward?"
          />
        </label>
      ) : (
        <label className="field">
          Sidequest name
          <input
            autoFocus
            value={text}
            maxLength={120}
            placeholder="Name this detour"
            onChange={(e) => set(e.target.value)}
          />
        </label>
      )}
      {targets && <p>{targets}</p>}
      {!link && (
        <details className="group">
          <summary>Optional plan</summary>
          <div className="row">
            <label className="field">
              Phases
              <input
                type="number"
                min="1"
                step="1"
                value={phases}
                onChange={(e) => setPhases(e.target.value)}
              />
            </label>
            <label className="field">
              Target messages
              <input
                type="number"
                min="1"
                step="1"
                value={messages}
                onChange={(e) => setMessages(e.target.value)}
              />
            </label>
          </div>
          <p>Use these as cues in your prompt. You decide when to return.</p>
        </details>
      )}
      {link && (
        <button
          className="subtle"
          disabled={wait || !state.active}
          onClick={async () => {
            pending(true)
            const r = await act({ type: 'summary' })
            if (r?.text) set(r.text)
            pending(false)
          }}
        >
          <BookOpen size={16} />
          {wait ? 'Drafting…' : 'Draft summary'}
        </button>
      )}
      <button
        className="primary"
        disabled={
          !text.trim() || (!link && (!state.active || !valid(phases) || !valid(messages))) || wait
        }
        onClick={() =>
          link
            ? void act({ type: 'endSidequest', text })
            : void act({
                type: 'startSidequest',
                text,
                plan: {
                  phases: phases ? +phases : undefined,
                  totalMsgs: messages ? +messages : undefined,
                },
              })
        }
      >
        <GitFork size={16} />
        {link ? 'Save and return' : 'Start sidequest'}
      </button>
      {link && (
        <button className="subtle" onClick={() => void act({ type: 'open', id: link.origin })}>
          <ArrowLeft size={15} />
          Return without summary
        </button>
      )}
    </Sheet>
  )
}
export function Queue() {
  const { playback: p, act, setPane } = useApp()
  return (
    <Sheet title="Speech queue" eyebrow={p.phase}>
      {p.error && <p className="error">{p.error}</p>}
      {!p.current && (
        <div className="empty">
          <Check />
          <p>Nothing is waiting to play.</p>
        </div>
      )}
      {p.current && (
        <>
          <div className="quote">{p.current.text}</div>
          <div className="row">
            <button className="subtle grow" onClick={() => void act({ type: 'stop' })}>
              Stop all
            </button>
            <button className="subtle grow" onClick={() => void act({ type: 'clearQueue' })}>
              Clear queue
            </button>
          </div>
        </>
      )}
      {p.waiting > p.queue.length && (
        <p>
          Showing the next {p.queue.length} of {p.waiting} queued sentences.
        </p>
      )}
      {p.queue.map((q) => (
        <div key={q.id} className="row">
          <p className="grow">{q.text}</p>
          <Icon
            label="Remove queued speech"
            icon={X}
            onClick={() => void act({ type: 'skip', id: q.id })}
          />
        </div>
      ))}
      <button className="subtle" onClick={() => setPane('voice')}>
        Voice settings
      </button>
    </Sheet>
  )
}
