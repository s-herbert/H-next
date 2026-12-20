import type { SpeechRequest } from '../../shared/playback'
import { captions, type Cue } from './cues'

export class Narrator {
  private active?: { id: string; finish: (error?: string, notify?: boolean) => void }
  constructor(private readonly update: (cue?: Cue) => void) {}
  stop() {
    this.active?.finish('Playback stopped', false)
  }
  handle(request: SpeechRequest | { stop: string }) {
    if ('stop' in request) {
      if (request.stop === this.active?.id) this.stop()
      return
    }
    this.stop()
    const { id, messageId, text, volume, rate } = request
    let audio: HTMLAudioElement | undefined,
      objectUrl: string | undefined,
      utterance: SpeechSynthesisUtterance | undefined
    let timer = 0,
      index = -1
    const finish = (error?: string, notify = true) => {
      if (this.active?.id !== id) return
      this.active = undefined
      window.clearInterval(timer)
      if (audio) {
        audio.onended = null
        audio.onerror = null
        audio.pause()
        audio.removeAttribute('src')
        audio.load()
      }
      if (objectUrl) URL.revokeObjectURL(objectUrl)
      if (utterance) {
        utterance.onend = null
        utterance.onerror = null
        utterance.onboundary = null
        utterance.onstart = null
        speechSynthesis.cancel()
      }
      this.update()
      if (notify) window.presence.ack(id, error)
    }
    this.active = { id, finish }
    let timeline = captions(text, Math.max(1, text.length / 14))
    const seek = (time: number, at?: number) => {
      if (this.active?.id !== id) return
      const next = timeline.seek(time, at)
      if (next === index) return
      index = next
      this.update(timeline.cue(index, id, messageId))
    }
    try {
      if (request.audio.kind === 'system') {
        const voice = request.audio.voice
        utterance = new SpeechSynthesisUtterance(text)
        utterance.voice =
          speechSynthesis.getVoices().find((v) => v.name === voice || v.voiceURI === voice) ?? null
        utterance.volume = volume
        utterance.rate = rate
        utterance.onend = () => finish()
        utterance.onerror = (e) => finish('Speech synthesis — ' + e.error)
        utterance.onboundary = (e) => {
          window.clearInterval(timer)
          seek(0, e.charIndex)
        }
        utterance.onstart = () => {
          const start = performance.now()
          seek(0)
          timer = window.setInterval(() => seek(((performance.now() - start) * rate) / 1000), 42)
        }
        speechSynthesis.speak(utterance)
      } else {
        const { bytes, mime, alignment } = request.audio
        objectUrl = URL.createObjectURL(new Blob([new Uint8Array(bytes)], { type: mime }))
        audio = new Audio(objectUrl)
        audio.volume = volume
        audio.playbackRate = rate
        audio.onended = () => finish()
        audio.onerror = () => finish('Speech audio could not be decoded')
        const player = audio
        void player
          .play()
          .then(() => {
            if (this.active?.id !== id) return
            timeline = captions(
              text,
              Number.isFinite(player.duration) ? player.duration : text.length / 14,
              alignment,
            )
            seek(player.currentTime)
            timer = window.setInterval(() => seek(player.currentTime), 33)
          })
          .catch(() => finish('Speech playback failed'))
      }
    } catch {
      finish('Speech playback unavailable')
    }
  }
}
