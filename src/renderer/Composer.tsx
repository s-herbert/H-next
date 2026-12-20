import { Dictation, type DictationPhase } from './audio/dictation'
import { useEffect, useMemo, useLayoutEffect, useRef, useState } from 'react'
import { ArrowUp, LoaderCircle, Mic, Paperclip, Square, X } from 'lucide-react'
import { useApp } from './Session'
import { Icon } from './components'

export function Composer() {
  const { state, act, draft, setDraft, notify, busy, live, importing } = useApp()
  const element = useRef<HTMLTextAreaElement>(null)
  const picker = useRef<HTMLInputElement>(null)
  const [image, setImage] = useState<File>()
  const [dictation, setDictation] = useState<DictationPhase>('idle')
  const recording = dictation === 'recording',
    transcribing = dictation === 'transcribing' || dictation === 'requesting'
  const mic = useMemo(
    () =>
      new Dictation({
        allow: async () => !!(await act({ type: 'allowMic' })),
        open: () => navigator.mediaDevices.getUserMedia({ audio: true }),
        create: (stream) => new MediaRecorder(stream, { mimeType: 'audio/webm;codecs=opus' }),
        transcribe: async (bytes) => (await act({ type: 'transcribe', bytes }))?.text,
        received: (text) => {
          setDraft((previous) => (previous ? previous + ' ' + text : text))
          element.current?.focus()
        },
        update: setDictation,
        error: () => notify('Microphone unavailable. Check device permission.'),
      }),
    [act, notify, setDraft],
  )
  const session = useRef(0)
  const sending = useRef(false)
  useEffect(() => {
    const textarea = element.current!
    textarea.style.height = '0px'
    textarea.style.height = Math.min(148, textarea.scrollHeight) + 'px'
  }, [draft])
  useLayoutEffect(() => {
    setImage(undefined)
    return () => {
      session.current++
      mic.cancel()
    }
  }, [state.conversation.id, mic])
  const choose = (file?: File) => {
    if (!file) return
    if (
      !['image/png', 'image/jpeg', 'image/webp'].includes(file.type) ||
      file.size > 8 * 1024 * 1024
    ) {
      notify('Choose a PNG, JPEG or WebP image up to 8 MiB.')
      return
    }
    setImage(file)
  }
  const send = async () => {
    if (busy || sending.current || recording || (!draft.trim() && !image)) return
    sending.current = true
    const generation = session.current
    const text = draft
    try {
      const attachment = image
        ? { name: image.name, bytes: new Uint8Array(await image.arrayBuffer()) }
        : undefined
      if (generation !== session.current) return
      await act({ type: 'send', text, attachment }, 'newer', () => {
        if (generation !== session.current) return
        setDraft((value) => (value.startsWith(text) ? value.slice(text.length) : value))
        setImage((file) => (file === image ? undefined : file))
      })
    } catch {
      notify('Could not read this attachment. Choose it again.')
    } finally {
      sending.current = false
      element.current?.focus()
    }
  }
  return (
    <div className="composer-wrap">
      {image && (
        <div className="attached glass">
          <Paperclip size={14} />
          {image.name}
          <Icon label="Remove image" size={15} icon={X} onClick={() => setImage(undefined)} />
        </div>
      )}
      {busy && (
        <div className="status" role="status">
          <i />
          <i />
          <i />
          {importing !== undefined
            ? 'Importing ' + importing.toLocaleString()
            : live?.phase === 'listening'
              ? 'Waiting for speech'
              : live?.phase === 'tools'
                ? 'Running action'
                : 'Writing'}
        </div>
      )}
      <form
        className="composer glass"
        onSubmit={(e) => {
          e.preventDefault()
          void send()
        }}
      >
        <input
          type="file"
          hidden
          ref={picker}
          accept="image/png,image/jpeg,image/webp"
          onChange={(e) => {
            choose(e.target.files?.[0])
            e.target.value = ''
          }}
        />
        <Icon icon={Paperclip} label="Attach image" onClick={() => picker.current?.click()} />
        <textarea
          id="message"
          ref={element}
          rows={1}
          autoFocus
          value={draft}
          onChange={(e) => setDraft(e.target.value)}
          onPaste={(e) => {
            const file = e.clipboardData.files[0]
            if (file) {
              e.preventDefault()
              choose(file)
            }
          }}
          aria-label="Message"
          placeholder={
            recording ? 'Listening…' : busy ? 'Write your next message…' : 'Say something…'
          }
          onKeyDown={(e) => {
            if (e.key === 'Enter' && !e.shiftKey && !e.nativeEvent.isComposing) {
              e.preventDefault()
              void send()
            }
          }}
        />
        <Icon
          className={recording ? 'recording' : transcribing ? 'spin' : ''}
          disabled={transcribing}
          icon={recording ? Square : transcribing ? LoaderCircle : Mic}
          label={recording ? 'Stop dictation' : 'Dictate'}
          onClick={() => void mic.toggle()}
        />
        {busy ? (
          <Icon
            label={importing === undefined ? 'Stop generating' : 'Cancel transfer'}
            icon={Square}
            className="send"
            onClick={() => void act({ type: 'cancel' })}
          />
        ) : (
          <Icon
            label="Send"
            icon={ArrowUp}
            className="send"
            size={23}
            type="submit"
            disabled={recording || (!draft.trim() && !image)}
          />
        )}
      </form>
    </div>
  )
}
