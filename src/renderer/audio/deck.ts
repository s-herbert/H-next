import {
  initialProgress,
  mediaUrl,
  type Kind,
  type MediaSettings,
  type Player,
  type PlayerCommand,
  type Progress,
  type Track,
} from '../../shared/media'
type State = Player & { error?: string }
export class Deck {
  private element: HTMLMediaElement
  private state: State
  private listeners = new Set<() => void>()
  private context?: AudioContext
  private source?: MediaElementAudioSourceNode
  private delay?: DelayNode
  private audible = false
  analyser?: AnalyserNode
  private current?: string
  private startAt = 0
  private disposed = false
  private previous: string[] = []
  constructor(
    readonly kind: Kind,
    private readonly warn: (text: string) => void,
  ) {
    this.state = { progress: initialProgress(kind), tracks: [] }
    const el = (this.element = document.createElement(kind))
    el.crossOrigin = 'anonymous'
    el.preload = 'metadata'
    if (el instanceof HTMLVideoElement) el.playsInline = true
    el.addEventListener('error', () => {
      if (!this.current) return
      const error = 'Unable to play this file. Check its location and format.'
      this.output(false)
      this.state = { ...this.state, error }
      this.warn(error)
      this.sync()
    })
    el.addEventListener('loadedmetadata', () => {
      if (this.startAt > 0 && Number.isFinite(el.duration) && this.startAt < el.duration)
        el.currentTime = this.startAt
      this.startAt = 0
      this.sync()
    })
    for (const event of [
      'playing',
      'pause',
      'timeupdate',
      'seeked',
      'durationchange',
      'volumechange',
      'ratechange',
    ])
      el.addEventListener(event, () => this.sync())
    el.addEventListener('pause', () => {
      if (el.paused) this.output(false)
    })
    el.addEventListener('playing', () => {
      if (!el.paused) this.output(true)
    })
    el.addEventListener('ended', () => {
      this.output(false)
      if (this.state.progress.settings.loop === 'one') {
        el.currentTime = 0
        this.command({ action: 'play' })
        return
      }
      void this.advance(1, true)?.catch((error: Error) => this.warn(error.message))
    })
  }
  private sync() {
    if (this.disposed) return
    const e = this.element
    const progress: Progress = {
      ...this.state.progress,
      id: this.current,
      time: this.current ? this.startAt || e.currentTime || 0 : 0,
      duration: this.current && Number.isFinite(e.duration) ? e.duration : 0,
      playing: !!this.current && !e.paused && !e.ended,
    }
    this.state = { ...this.state, progress }
    window.presence.progress(progress)
    this.notify()
  }
  private notify() {
    this.listeners.forEach((fn) => fn())
  }
  subscribe = (fn: () => void) => {
    this.listeners.add(fn)
    return () => {
      this.listeners.delete(fn)
    }
  }
  snapshot = () => this.state
  video() {
    return this.current && this.element instanceof HTMLVideoElement ? this.element : null
  }
  load(player: Player, initial = false) {
    this.state = { ...this.state, tracks: player.tracks }
    if (initial) {
      this.state = player
      this.apply()
      if (player.progress.id) this.select(player.progress.id, false, player.progress.time)
      else this.notify()
    } else if (this.current && !player.tracks.some((t) => t.id === this.current)) this.close()
    else this.notify()
  }
  // One source node per media element. Suspend the device while idle and
  // discard any samples still buffered for the previous track.
  private output(active: boolean) {
    const ctx = this.context
    if (!ctx || this.disposed || ctx.state === 'closed' || active === this.audible) return
    this.audible = active
    void (active ? ctx.resume() : ctx.suspend()).catch(() => {
      if (!this.disposed) this.warn('Audio output is unavailable.')
    })
  }
  private resetDelay() {
    this.source?.disconnect()
    this.delay?.disconnect()
    this.delay = undefined
  }
  private connect() {
    if (!this.context) {
      const ctx = (this.context = new AudioContext())
      this.source = ctx.createMediaElementSource(this.element)
      this.analyser = ctx.createAnalyser()
      this.analyser.fftSize = 256
      this.analyser.smoothingTimeConstant = 0.81
      this.analyser.connect(ctx.destination)
    }
    if (!this.delay) {
      this.delay = this.context.createDelay(2)
      this.delay.delayTime.value = this.state.progress.settings.delay
      this.source!.connect(this.delay).connect(this.analyser!)
    }
    this.output(true)
  }
  inspect() {
    const bins = new Uint8Array(128)
    this.analyser?.getByteFrequencyData(bins)
    return {
      output: this.context?.state,
      buffered: !!this.delay,
      energy: Math.max(...bins),
      playing: this.state.progress.playing,
      time: this.state.progress.time,
    }
  }
  private apply() {
    const s = this.state.progress.settings
    this.element.volume = s.volume
    this.element.muted = s.muted
    this.element.playbackRate = s.rate
    if (this.delay && this.context)
      this.delay.delayTime.setTargetAtTime(s.delay, this.context.currentTime, 0.045)
  }
  configure(value: Partial<MediaSettings>) {
    const p = this.state.progress
    this.state = { ...this.state, progress: { ...p, settings: { ...p.settings, ...value } } }
    this.apply()
    this.sync()
  }
  private async play() {
    if (!this.current) {
      const first = this.state.tracks[0]
      if (first) return this.select(first.id)
      throw Error('Choose a file first')
    }
    this.connect()
    const id = this.current
    try {
      await this.element.play()
    } catch (error) {
      if (id !== this.current || (error instanceof Error && error.name === 'AbortError')) return
      this.output(false)
      throw Error('Playback failed. Choose another file or press Play again.')
    }
    this.sync()
  }
  async select(id: string, play = true, at = 0, remember = true): Promise<void> {
    if (!this.state.tracks.some((t) => t.id === id))
      throw Error('This track is no longer available')
    if (remember && this.current && this.current !== id)
      this.previous = [...this.previous.slice(-49), this.current]
    this.resetDelay()
    this.current = id
    this.startAt = at
    this.state = { ...this.state, error: undefined }
    this.element.src = mediaUrl(id)
    this.element.load()
    this.apply()
    this.sync()
    if (play) await this.play()
  }
  private advance(dir: 1 | -1, ended = false) {
    const { tracks, progress } = this.state
    if (!tracks.length) return
    const i = tracks.findIndex((t) => t.id === this.current)
    const { loop, shuffle } = progress.settings
    if (ended && loop === 'off' && !shuffle && i === tracks.length - 1) {
      this.sync()
      return
    }
    let track: Track | undefined
    if (shuffle && dir === -1) {
      const last = this.previous.pop()
      track = tracks.find((t) => t.id === last)
    } else if (shuffle && tracks.length > 1)
      track = tracks[(i + 1 + Math.floor(Math.random() * (tracks.length - 1))) % tracks.length]
    track ??= tracks[(i + dir + tracks.length) % tracks.length]
    return this.select(track.id, true, 0, !(shuffle && dir === -1))
  }
  close() {
    this.output(false)
    this.resetDelay()
    this.current = undefined
    this.startAt = 0
    this.element.pause()
    this.element.removeAttribute('src')
    this.element.load()
    this.state = { ...this.state, error: undefined }
    this.sync()
  }
  private async capture() {
    const el = this.video()
    if (!el || el.readyState < 2) throw Error('No current frame')
    const canvas = document.createElement('canvas')
    const scale = Math.min(1, 1024 / Math.max(el.videoWidth, el.videoHeight))
    canvas.width = el.videoWidth * scale
    canvas.height = el.videoHeight * scale
    canvas.getContext('2d')!.drawImage(el, 0, 0, canvas.width, canvas.height)
    const blob = await new Promise<Blob | null>((r) => canvas.toBlob(r, 'image/jpeg', 0.82))
    if (!blob) throw Error('Frame unavailable')
    return new Uint8Array(await blob.arrayBuffer())
  }
  async run(command: PlayerCommand): Promise<Uint8Array | undefined> {
    switch (command.action) {
      case 'frame':
        return this.capture()
      case 'play':
        await this.play()
        break
      case 'pause':
        this.element.pause()
        break
      case 'toggle':
        if (this.element.paused) await this.play()
        else this.element.pause()
        break
      case 'seek':
        if (!this.current) throw Error('Choose a file first')
        this.startAt = 0
        this.element.currentTime = Math.min(command.value, this.element.duration || command.value)
        break
      case 'next':
        await this.advance(1)
        break
      case 'previous':
        await this.advance(-1)
        break
      case 'volume':
        this.configure({ volume: command.value, muted: false })
        break
      case 'rate':
        this.configure({ rate: command.value })
        break
      case 'close':
        this.close()
        break
      case 'select':
        await this.select(command.id)
        break
    }
    this.sync()
  }
  command(command: PlayerCommand) {
    void this.run(command).catch((error) => this.warn(error.message))
  }
  dispose() {
    this.disposed = true
    this.listeners.clear()
    this.close()
    this.analyser?.disconnect()
    void this.context?.close()
  }
}
