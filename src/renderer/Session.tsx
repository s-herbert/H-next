import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useRef,
  useState,
  type ReactNode,
} from 'react'
import type { Action, Event as AppEvent, Result, Snapshot } from '../shared/bridge'
import type { Kind } from '../shared/media'
import type { Message } from '../shared/chat'
import { Deck } from './audio/deck'
import { Narrator } from './audio/narrator'
import type { Cue } from './audio/cues'
import type { StageInput } from './scene/stage'

export type Pane =
  | 'chats'
  | 'history'
  | 'search'
  | 'quest'
  | 'settings'
  | 'display'
  | 'voice'
  | 'prompts'
  | 'media'
  | 'queue'
  | 'actions'
  | 'plugins'
type Move = StageInput['movement']
interface Live {
  id: string
  text: string
  thinking: string
  phase: 'generating' | 'listening' | 'tools'
}
export type Modal = {
  title: string
  body?: string
  input?: string
  hint?: string
  submit: string
  danger?: boolean
  run: (text: string) => Promise<unknown>
}
function useController(initial: Snapshot) {
  const [state, setState] = useState(initial)
  const [importing, setImporting] = useState<number>()
  const [playback, setPlayback] = useState(initial.playback)
  const [pane, setPane] = useState<Pane>()
  const [modal, ask] = useState<Modal>()
  const [move, setMove] = useState<Move>('newer')
  const [notice, setNotice] = useState('')
  const [live, setLive] = useState<Live>()
  const [pending, setPending] = useState(false)
  const [cue, setCue] = useState<Cue>()
  const [deck, setDeck] = useState<Kind>('audio')
  const [selected, select] = useState<Message>()
  const [draft, setDraft] = useState('')
  const [focus, setFocus] = useState(false)
  const [showPlayer, setShowPlayer] = useState(true)
  const [preview, setPreview] = useState<Snapshot['settings']['display']>()
  const [error, setError] = useState('')
  const notify = useCallback((text: string) => {
    setNotice(text)
  }, [])
  const decks = useMemo(
    () => ({ audio: new Deck('audio', notify), video: new Deck('video', notify) }),
    [notify],
  )
  const narrator = useMemo(() => new Narrator(setCue), [])
  const version = useRef(0)
  const accepted = useRef<(() => void) | undefined>(undefined)
  const refresh = useCallback(async () => {
    const stamp = ++version.current
    const fresh = await window.presence.read()
    if (stamp === version.current) {
      setState(fresh)
      setPlayback(fresh.playback)
    }
    return fresh
  }, [])
  useEffect(() => {
    if (!notice) return
    const timer = setTimeout(() => setNotice(''), 5000)
    return () => clearTimeout(timer)
  }, [notice])
  useEffect(() => {
    const update = (e: AppEvent) => {
      switch (e.kind) {
        case 'started':
          accepted.current?.()
          accepted.current = undefined
          setLive({ id: e.messageId, text: '', thinking: '', phase: 'generating' })
          break
        case 'phase':
          setLive((v) => (v?.id === e.messageId ? { ...v, phase: e.phase } : v))
          break
        case 'delta':
          setLive((v) => (v?.id === e.messageId ? { ...v, text: v.text + e.text } : v))
          break
        case 'thinking':
          setLive((v) => (v?.id === e.messageId ? { ...v, thinking: v.thinking + e.text } : v))
          break
        case 'error':
          setError(e.text)
          break
        case 'settled':
          setLive((v) => (v?.id === e.messageId ? undefined : v))
          break
        case 'speech':
          narrator.handle(e.request)
          break
        case 'playback':
          setPlayback(e.state)
          break
        case 'notice':
          notify(e.text)
          break
        case 'importing':
          setImporting(e.count)
          break
        case 'refresh':
          void refresh()
          break
        case 'playlist':
          decks.audio.load(e.media.audio)
          decks.video.load(e.media.video)
          if (e.start) {
            setDeck(e.start.kind)
            decks[e.start.kind].command({ action: 'select', id: e.start.id })
            setShowPlayer(true)
          }
          break
        case 'control':
          void decks[e.deck].run(e.command).then(
            (frame) => window.presence.reply({ id: e.id, frame }),
            (err) => window.presence.reply({ id: e.id, error: String(err) }),
          )
          break
      }
    }
    const off = window.presence.subscribe(update)
    void window.presence.media().then((s) => {
      decks.audio.load(s.audio, true)
      decks.video.load(s.video, true)
      if (s.video.progress.id) setDeck('video')
    })
    const dispose = () => {
      off()
      narrator.stop()
      decks.audio.dispose()
      decks.video.dispose()
    }
    window.addEventListener('beforeunload', dispose)
    return () => {
      dispose()
      window.removeEventListener('beforeunload', dispose)
    }
  }, [decks, narrator, notify, refresh])
  const act = useCallback(
    async (
      input: Action,
      movement: Move = 'newer',
      onStart?: () => void,
    ): Promise<Result | undefined> => {
      const generate = ['send', 'retry', 'rewrite', 'continue'].includes(input.type)
      const quick = [
        'cancel',
        'stop',
        'clearQueue',
        'skip',
        'speak',
        'reorder',
        'removeTrack',
        'pickMedia',
        'allowMic',
        'transcribe',
      ].includes(input.type)
      if (!quick) {
        setMove(movement)
        setError('')
      }
      if (generate) {
        accepted.current = onStart
        setPending(true)
        setPane(undefined)
      }
      let result: Result | undefined
      try {
        result = await window.presence.act(input)
        if (generate) {
          accepted.current?.()
          accepted.current = undefined
        }
        if (result.notice) setNotice(result.notice)
        if (
          [
            'create',
            'open',
            'import',
            'removeConversation',
            'startSidequest',
            'endSidequest',
          ].includes(input.type) &&
          !result.cancelled
        ) {
          setDraft('')
          setPane(undefined)
        }
      } catch (e) {
        const text = String(e instanceof Error ? e.message : e).replace(
          /^Error invoking remote method '[^']+': (Error: )?/,
          '',
        )
        setNotice(text)
        if (generate) setError(text)
      } finally {
        if (!quick) await refresh()
        if (generate) {
          accepted.current = undefined
          setLive(undefined)
          setPending(false)
        }
      }
      return result
    },
    [refresh],
  )
  const toggle = useCallback(
    (next: Pane) => setPane((current) => (current === next ? undefined : next)),
    [],
  )
  const pick = useCallback((message: Message) => {
    select(message)
    setPane('actions')
  }, [])
  const busy = importing !== undefined || pending || !!live || state.busy
  if (__VERIFY__)
    window.__hn = {
      ...window.__hn,
      plugins: state.plugins.installed.map(({ manifest, state, error, watch }) => ({
        id: manifest.id,
        state,
        error,
        watch,
      })),
      decks: () => ({ audio: decks.audio.inspect(), video: decks.video.inspect() }),
      active: state.active?.id,
      content: state.active?.content,
      live,
      cue,
      playback,
    }
  return {
    state,
    importing,
    preview,
    setPreview,
    act,
    refresh,
    pane,
    setPane,
    toggle,
    notice,
    notify,
    live,
    pending,
    busy,
    cue,
    playback,
    ask,
    modal,
    selected,
    pick,
    move,
    decks,
    deck,
    setDeck,
    draft,
    setDraft,
    focus,
    setFocus,
    showPlayer,
    setShowPlayer,
    error,
  }
}
export type Controller = ReturnType<typeof useController>
const Context = createContext<Controller | null>(null)
export const useApp = () => useContext(Context)!
export function Session({ initial, children }: { initial: Snapshot; children: ReactNode }) {
  const value = useController(initial)
  return <Context.Provider value={value}>{children}</Context.Provider>
}
