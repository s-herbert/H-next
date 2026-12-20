import { useEffect, useRef, useState } from 'react'
import { ArrowUp, LoaderCircle, Mic, Paperclip, Square, X } from 'lucide-react'
import { useApp } from './Session'
import { Icon } from './components'

export function Composer() {
  const { state, act, draft, setDraft, notify, busy, live } = useApp()
  const element = useRef<HTMLTextAreaElement>(null)
  const picker = useRef<HTMLInputElement>(null)
  const [image, setImage] = useState<File>()
  const [recording, setRecording] = useState(false)
  const [transcribing, setTranscribing] = useState(false)
  const recorder = useRef<MediaRecorder | undefined>(undefined)
  const sending = useRef(false)
  useEffect(() => {
    const textarea = element.current!
    textarea.style.height = '0px'
    textarea.style.height = Math.min(148, textarea.scrollHeight) + 'px'
  }, [draft])
  useEffect(() => {
    setImage(undefined)
    return () => {
      const r = recorder.current
      if (r) {
        r.onstop = null
        r.stream.getTracks().forEach((t) => t.stop())
        recorder.current = undefined
      }
    }
  }, [state.conversation.id])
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
  const mic = async () => {
    if (recording) {
      recorder.current?.stop()
      return
    }
    if (!(await act({ type: 'allowMic' }))) return
    let stream: MediaStream | undefined
    try {
      stream = await navigator.mediaDevices.getUserMedia({ audio: true })
      const r = (recorder.current = new MediaRecorder(stream, {
        mimeType: 'audio/webm;codecs=opus',
      }))
      const chunks: Blob[] = []
      r.ondataavailable = (e) => {
        if (e.data.size) chunks.push(e.data)
      }
      const timer = setTimeout(() => {
        if (r.state === 'recording') r.stop()
      }, 120000)
      r.onstop = async () => {
        clearTimeout(timer)
        r.stream.getTracks().forEach((t) => t.stop())
        setRecording(false)
        recorder.current = undefined
        setTranscribing(true)
        try {
          const bytes = new Uint8Array(await new Blob(chunks).arrayBuffer())
          const result = await act({ type: 'transcribe', bytes })
          if (result?.text) setDraft((previous) => (previous ? previous + ' ' : '') + result.text)
        } finally {
          setTranscribing(false)
          element.current?.focus()
        }
      }
      r.start()
      setRecording(true)
    } catch {
      stream?.getTracks().forEach((t) => t.stop())
      notify('Microphone unavailable. Check device permission.')
    }
  }
  const send = async () => {
    if (busy || sending.current || recording || (!draft.trim() && !image)) return
    sending.current = true
    try {
      const attachment = image
        ? { name: image.name, bytes: new Uint8Array(await image.arrayBuffer()) }
        : undefined
      const text = draft
      setDraft('')
      setImage(undefined)
      await act({ type: 'send', text, attachment })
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
          {live?.phase === 'listening'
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
          onClick={() => void mic()}
        />
        {busy ? (
          <Icon
            label="Stop generating"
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
