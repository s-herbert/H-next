export type DictationPhase = 'idle' | 'requesting' | 'recording' | 'transcribing'
type Ports = {
  allow: () => Promise<boolean>
  open: () => Promise<MediaStream>
  create: (stream: MediaStream) => MediaRecorder
  transcribe: (bytes: Uint8Array) => Promise<string | undefined>
  received: (text: string) => void
  update: (state: DictationPhase) => void
  error: () => void
}

const stopTracks = (stream?: MediaStream) => stream?.getTracks().forEach((t) => t.stop())
/** One recording at a time per composer. A new conversation invalidates every outstanding callback. */
export class Dictation {
  private session?: { recorder?: MediaRecorder; timer?: ReturnType<typeof setTimeout> }
  constructor(private ports: Ports) {}
  cancel() {
    const session = this.session
    this.session = undefined
    if (!session) return
    clearTimeout(session.timer)
    const r = session.recorder
    if (r) {
      r.onstop = null
      r.ondataavailable = null
      r.onerror = null
      if (r.state === 'recording') r.stop()
      stopTracks(r.stream)
    }
    this.ports.update('idle')
  }
  async toggle() {
    if (this.session) {
      const r = this.session.recorder
      if (r?.state === 'recording') r.stop()
      return
    }
    const p = this.ports
    const session: NonNullable<Dictation['session']> = {}
    this.session = session
    p.update('requesting')
    let stream: MediaStream | undefined
    const failed = () => {
      if (this.session !== session) return
      if (!session.recorder) stopTracks(stream)
      this.cancel()
      p.error()
    }
    try {
      const allowed = await p.allow()
      if (this.session !== session) return
      if (!allowed) {
        this.cancel()
        return
      }
      stream = await p.open()
      if (this.session !== session) {
        stopTracks(stream)
        return
      }
      const r = (session.recorder = p.create(stream))
      const chunks: Blob[] = []
      r.ondataavailable = (e) => {
        if (e.data.size) chunks.push(e.data)
      }
      r.onerror = failed
      r.onstop = async () => {
        clearTimeout(session.timer)
        if (this.session !== session) return
        stopTracks(r.stream)
        session.recorder = undefined
        stream = undefined
        p.update('transcribing')
        try {
          const bytes = new Uint8Array(await new Blob(chunks).arrayBuffer())
          if (this.session !== session) return
          const text = await p.transcribe(bytes)
          if (this.session === session && text) p.received(text)
        } catch {
          failed()
        } finally {
          if (this.session === session) this.cancel()
        }
      }
      r.start()
      session.timer = setTimeout(() => {
        if (r.state === 'recording') r.stop()
      }, 120000)
      p.update('recording')
    } catch {
      failed()
    }
  }
}
