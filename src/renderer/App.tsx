import { useCallback, useEffect, useRef, useState, useSyncExternalStore } from 'react'
import {
  ArrowDown,
  ArrowUp,
  AudioLines,
  BookOpenText,
  Check,
  ChevronDown,
  ChevronLeft,
  ChevronRight,
  ChevronUp,
  Ellipsis,
  FolderOpen,
  GitFork,
  Headphones,
  History,
  Maximize2,
  Menu,
  Minimize2,
  Play,
  Plus,
  Puzzle,
  RefreshCw,
  Settings2,
  SlidersHorizontal,
  Square,
  Volume2,
  X,
} from 'lucide-react'
import { presetOf, profileOf } from '../shared/settings'
import { displayName } from '../shared/chat'
import { mediaUrl } from '../shared/media'
import { Scene } from './scene/Scene'
import { cueText } from './audio/cues'
import { useApp } from './Session'
import { Icon, Emblem, Confirm } from './components'
import { Composer } from './Composer'
import { Panels } from './Panels'
import { NowPlaying } from './Player'

function Navigation() {
  const { state, toggle, pane, busy, act, setFocus, focus, deck, decks, setPane } = useApp()
  const model = profileOf(state.settings)
  if (focus)
    return (
      <div className="leave-focus">
        <Icon label="Exit focus" icon={Minimize2} onClick={() => setFocus(false)} />
      </div>
    )
  return (
    <header className="toolbar">
      <div className="nav-start">
        <Icon
          icon={Menu}
          label="Conversations"
          active={pane === 'chats'}
          onClick={() => toggle('chats')}
        />
        <button
          type="button"
          aria-label="Conversation history"
          className="chat-title"
          onClick={() => toggle('history')}
        >
          <Emblem size={26} />
          <span>
            {state.sidequest && <GitFork size={14} />}
            {state.count || state.sidequest ? state.conversation.title : 'H-next'}
          </span>
          <ChevronDown size={14} />
        </button>
        <Icon
          icon={Plus}
          label="New conversation"
          onClick={() => void act({ type: 'create' })}
          disabled={busy}
        />
      </div>
      <div className="nav-end">
        <button
          className="profile"
          aria-label="Select provider"
          onClick={() => setPane('settings')}
        >
          <i />
          {model.name}
          <ChevronDown size={13} />
        </button>
        <span className="divider" />
        <Icon
          icon={BookOpenText}
          label="Prompts"
          active={pane === 'prompts'}
          onClick={() => toggle('prompts')}
        />
        <Icon
          icon={Headphones}
          label="Media player"
          active={pane === 'media' || decks[deck].snapshot().progress.playing}
          onClick={() => toggle('media')}
        />
        <Icon
          icon={SlidersHorizontal}
          label="Scene and captions"
          active={pane === 'display'}
          onClick={() => toggle('display')}
        />
        <Icon
          icon={Puzzle}
          label="Plugins"
          active={pane === 'plugins'}
          onClick={() => toggle('plugins')}
        />
        <Icon
          icon={Settings2}
          label="Settings"
          active={pane === 'settings'}
          onClick={() => toggle('settings')}
        />
        <Icon icon={Maximize2} label="Enter focus" onClick={() => setFocus(true)} />
      </div>
    </header>
  )
}
function Cover() {
  const { state, act, setPane, focus } = useApp()
  const preset = presetOf(state.settings)
  if (focus) return null
  const title = state.sidequest?.name ?? preset.name
  const description = state.sidequest
    ? 'This thread inherits the parent story. Return with a summary when you’re ready.'
    : preset.scenario
  return (
    <div className="cover">
      <button
        className="eyebrow"
        aria-label="Choose prompt preset"
        onClick={() => setPane('prompts')}
      >
        <span className="spark">✦</span>
        <b>{preset.character}</b>
        <span className="rule" />
        {state.sidequest ? 'Sidequest' : 'Story'}
        <ChevronDown size={13} />
      </button>
      <h1>{title}</h1>
      {description && <p>{description}</p>}
      <div className="cover-actions">
        <button className="begin" onClick={() => void act({ type: 'continue' })}>
          <Play size={15} fill="currentColor" />
          Begin
        </button>
        <button className="library-link" onClick={() => setPane('chats')}>
          <FolderOpen size={17} />
          Open chat
        </button>
      </div>
    </div>
  )
}
function Stage() {
  const {
    state,
    preview,
    live,
    cue,
    move,
    decks,
    busy,
    act,
    pick,
    error,
    focus,
    playback,
    setPane,
  } = useApp()
  const player = useSyncExternalStore(decks.video.subscribe, decks.video.snapshot)
  const video = decks.video.video()
  const [selectedPage, setSelectedPage] = useState(-1)
  const [paging, setPaging] = useState({ page: 0, count: 1 })
  const report = useCallback((page: number, count: number) => setPaging({ page, count }), [])
  const m = state.active
  const display = preview ?? state.settings.display
  const spoken = cueText(cue, display.captions)
  const cover = !m && !live && !busy && !video
  const id = live?.id ?? m?.id ?? ''
  useEffect(() => setSelectedPage(-1), [id])
  const prevId = state.previous,
    nextId = state.next
  const index = state.alternatives.indexOf(id)
  const count = state.alternatives.length
  const navigate = useCallback(
    (direction: 'up' | 'down' | 'left' | 'right') => {
      if (busy) return
      if (direction === 'up' && paging.page > 0) {
        setSelectedPage(paging.page - 1)
        return
      }
      if (direction === 'down' && paging.page < paging.count - 1) {
        setSelectedPage(paging.page + 1)
        return
      }
      const target =
        direction === 'up'
          ? prevId
          : direction === 'down'
            ? nextId
            : count > 1
              ? state.alternatives[(index + (direction === 'left' ? -1 : 1) + count) % count]
              : undefined
      if (target)
        void act(
          { type: 'select', id: target },
          direction === 'up' ? 'older' : direction === 'down' ? 'newer' : direction,
        )
    },
    [busy, paging, count, index, prevId, nextId, state.alternatives, act],
  )
  const last = useRef(0)
  const travel = useRef<{ x: number; y: number } | undefined>(undefined)
  useEffect(() => {
    const key = (e: KeyboardEvent) => {
      if (
        e.target instanceof HTMLInputElement ||
        e.target instanceof HTMLTextAreaElement ||
        e.target instanceof HTMLSelectElement ||
        e.altKey ||
        e.metaKey ||
        e.ctrlKey
      )
        return
      if (['ArrowLeft', 'ArrowRight', 'ArrowUp', 'ArrowDown'].includes(e.key)) {
        e.preventDefault()
        navigate(e.key.slice(5).toLowerCase() as 'up' | 'down' | 'left' | 'right')
      }
    }
    window.addEventListener('keydown', key)
    return () => window.removeEventListener('keydown', key)
  }, [navigate])
  const text = spoken?.text ?? live?.text ?? m?.content ?? ''
  const speaker = live ? presetOf(state.settings).character : m ? displayName(m) : ''
  const canSwipe = count > 1 && !busy && !focus
  const speaking = !!playback.current
  return (
    <>
      <Scene
        report={report}
        value={{
          key: spoken?.key ?? id,
          text,
          cover,
          display,
          page: spoken ? -1 : selectedPage,
          highlight: spoken?.highlight,
          movement: move,
          video,
          media: player.progress.settings,
        }}
      />
      <div
        className="gesture"
        aria-hidden
        onWheel={(e) => {
          const now = Date.now()
          if (now - last.current < 530 || Math.max(Math.abs(e.deltaY), Math.abs(e.deltaX)) < 12)
            return
          last.current = now
          navigate(
            Math.abs(e.deltaX) > Math.abs(e.deltaY)
              ? e.deltaX > 0
                ? 'right'
                : 'left'
              : e.deltaY > 0
                ? 'down'
                : 'up',
          )
        }}
        onPointerDown={(e) => {
          travel.current = { x: e.clientX, y: e.clientY }
        }}
        onPointerUp={(e) => {
          const t = travel.current
          travel.current = undefined
          if (!t) return
          const dx = e.clientX - t.x,
            dy = e.clientY - t.y
          if (Math.max(Math.abs(dx), Math.abs(dy)) < 54) return
          navigate(
            Math.abs(dx) > Math.abs(dy) ? (dx > 0 ? 'left' : 'right') : dy > 0 ? 'up' : 'down',
          )
        }}
      />
      {cover ? (
        <Cover />
      ) : (
        !focus && (
          <>
            {speaker && (
              <button className="speaker" title="Open history" onClick={() => setPane('history')}>
                <span />
                {speaker}
                <span />
              </button>
            )}
            {!busy && (m?.image || state.parent?.image) && (
              <button className="photo" title="View attachment" onClick={() => setPane('history')}>
                <img
                  src={mediaUrl((m?.image ?? state.parent?.image)!.id)}
                  alt="Message attachment"
                />
              </button>
            )}
            {canSwipe && (
              <>
                <Icon
                  className="prev-swipe float"
                  size={30}
                  icon={ChevronLeft}
                  label="Previous alternative"
                  onClick={() => navigate('left')}
                />
                <Icon
                  className="next-swipe float"
                  size={30}
                  icon={ChevronRight}
                  label="Next alternative"
                  onClick={() => navigate('right')}
                />
              </>
            )}
            {m && !busy && (
              <div className="vertical">
                <Icon
                  label="Older message"
                  icon={ChevronUp}
                  disabled={!prevId && paging.page === 0}
                  onClick={() => navigate('up')}
                />
                <Icon label="History" icon={History} onClick={() => setPane('history')} />
                <Icon
                  label="Newer message"
                  icon={ChevronDown}
                  disabled={!nextId && paging.page === paging.count - 1}
                  onClick={() => navigate('down')}
                />
              </div>
            )}
            {(error || (!live && m?.error)) && (
              <span className="turn-error">{error || m?.error}</span>
            )}
            {m && !busy && (
              <div className="understage">
                {paging.count > 1 && (
                  <div className="paging">
                    <Icon
                      label="Previous page"
                      size={15}
                      icon={ArrowUp}
                      disabled={!paging.page}
                      onClick={() => navigate('up')}
                    />
                    {paging.page + 1} / {paging.count}
                    <Icon
                      icon={ArrowDown}
                      size={15}
                      label="Next page"
                      disabled={paging.page === paging.count - 1}
                      onClick={() => navigate('down')}
                    />
                  </div>
                )}
                {m.toolCalls?.length && (
                  <div className="replays">
                    {m.toolCalls.map((call) => {
                      const result = state.outcomes.find((o) => o.toolCallId === call.id)
                      return (
                        <button
                          key={call.id}
                          disabled={!call.replayable || !state.tools.includes(call.name)}
                          title={result?.content}
                          aria-label={'Replay ' + call.name}
                          onClick={() => void act({ type: 'replay', id: m.id, call: call.id })}
                        >
                          {call.replayable ? <Play size={12} /> : <Check size={12} />}{' '}
                          {call.name.replaceAll('_', ' ')}
                        </button>
                      )
                    })}
                  </div>
                )}
                <div className="turn-controls">
                  {count > 1 && (
                    <span className="alt-count" aria-label="Alternative">
                      {index + 1} / {count}
                    </span>
                  )}
                  {m.hidden && <small>Hidden</small>}
                  <Icon
                    icon={speaking ? Square : Volume2}
                    label={speaking ? 'Stop playback' : 'Speak message'}
                    onClick={() =>
                      void act(speaking ? { type: 'stop' } : { type: 'speak', id: m.id })
                    }
                  />
                  {m.role === 'assistant' && (
                    <Icon
                      icon={RefreshCw}
                      label="Retry"
                      onClick={() => void act({ type: 'retry', id: m.id }, 'right')}
                    />
                  )}
                  <button className="next-line" onClick={() => void act({ type: 'continue' })}>
                    Continue
                    <ChevronRight size={15} />
                  </button>
                  <Icon
                    icon={GitFork}
                    label="Sidequest"
                    active={!!state.sidequest}
                    onClick={() => setPane('quest')}
                  />
                  <Icon icon={Ellipsis} label="Message actions" onClick={() => pick(m)} />
                </div>
              </div>
            )}
          </>
        )
      )}
    </>
  )
}
export function App() {
  const { state, pane, setPane, notice, notify, focus, setFocus, modal, playback, toggle, error } =
    useApp()
  const [drag, setDrag] = useState(false)
  useEffect(() => {
    function key(e: KeyboardEvent) {
      if (modal) return
      if (e.key === 'Escape') {
        if (pane) setPane(undefined)
        else setFocus((v) => !v)
      }
      if (e.metaKey || e.ctrlKey) {
        const k = e.key.toLowerCase()
        if (['k', 'f', ',', 'o'].includes(k)) {
          e.preventDefault()
          toggle(k === ',' ? 'settings' : k === 'o' ? 'chats' : 'search')
        }
      }
    }
    window.addEventListener('keydown', key)
    return () => window.removeEventListener('keydown', key)
  }, [modal, pane, setPane, setFocus, toggle])
  return (
    <main
      data-visits={state.visits}
      data-chat={state.conversation.id}
      data-active={state.active?.id ?? ''}
      onDragOver={(e) => {
        if (e.dataTransfer.types.includes('Files')) {
          e.preventDefault()
          setDrag(true)
        }
      }}
      onDragLeave={(e) => {
        if (e.relatedTarget === null) setDrag(false)
      }}
      onDrop={(e) => {
        if (!e.dataTransfer.files.length) return
        e.preventDefault()
        setDrag(false)
        void window.presence.drop([...e.dataTransfer.files]).catch((e) => notify(String(e)))
      }}
    >
      <Stage />
      <Navigation />
      {!focus && (
        <>
          {state.sidequest && (
            <button className="quest-pill" onClick={() => setPane('quest')}>
              <GitFork size={14} />
              {state.sidequest.name}
            </button>
          )}
          <Composer />
          <NowPlaying />
          {(playback.current || playback.error) && (
            <button className="speaking-pill" onClick={() => toggle('queue')}>
              <AudioLines size={16} />
              {playback.current
                ? 'Voice ' + (playback.queue.length ? '· ' + playback.queue.length : '')
                : 'Speech unavailable'}
            </button>
          )}
        </>
      )}
      {pane && (
        <>
          <div className="scrim" onClick={() => setPane(undefined)} />
          <Panels />
        </>
      )}
      <Confirm />
      {drag && <div className="drop">Drop audio or video to play</div>}
      {notice && (
        <div className={'toast glass ' + (error ? 'error' : '')} role="status">
          {notice}
          <Icon label="Dismiss notification" icon={X} onClick={() => notify('')} />
        </div>
      )}
    </main>
  )
}
