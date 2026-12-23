import type { Settings } from '../../shared/settings'
import type { MediaSettings } from '../../shared/media'
import {
  DeckTransitionAnimator,
  type SlotTransform,
  type MessageTransitionAnimator,
} from './DeckTransitionAnimator'
import { SwipeTransitionAnimator } from './SwipeTransitionAnimator'
import { landscape } from './landscape'
import { createLayout, paint } from './layout'
import { screenVertex, ambient, wordVertex, wordFragment } from './shaders'

type GL = WebGL2RenderingContext
export interface StageInput {
  key: string
  text: string
  cover: boolean
  display: Settings['display']
  highlight?: number
  page: number
  movement: 'older' | 'newer' | 'left' | 'right'
  video: HTMLVideoElement | null
  media: MediaSettings
}
export type Inspector = {
  webgl: boolean
  visible: string
  pages: number
  page: number
  frames: number
  videoFrames: number
  video: boolean
  layers: number
  highlight?: number
}
function program(gl: GL, vs: string, fs: string) {
  const p = gl.createProgram()!
  for (const [type, source] of [
    [gl.VERTEX_SHADER, vs],
    [gl.FRAGMENT_SHADER, fs],
  ] as const) {
    const s = gl.createShader(type)!
    gl.shaderSource(s, source)
    gl.compileShader(s)
    if (!gl.getShaderParameter(s, gl.COMPILE_STATUS))
      throw Error(gl.getShaderInfoLog(s) ?? 'Shader failed')
    gl.attachShader(p, s)
    gl.deleteShader(s)
  }
  gl.linkProgram(p)
  if (!gl.getProgramParameter(p, gl.LINK_STATUS))
    throw Error(gl.getProgramInfoLog(p) ?? 'Shader link failed')
  const names = new Map<string, WebGLUniformLocation | null>()
  return {
    use: () => gl.useProgram(p),
    location: (key: string) => {
      if (!names.has(key)) names.set(key, gl.getUniformLocation(p, key))
      return names.get(key)!
    },
    free: () => gl.deleteProgram(p),
  }
}
function texture(gl: GL) {
  const t = gl.createTexture()!
  gl.bindTexture(gl.TEXTURE_2D, t)
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR)
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR)
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE)
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE)
  gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, 1, 1, 0, gl.RGBA, gl.UNSIGNED_BYTE, null)
  return t
}
function upload(gl: GL, target: WebGLTexture, source: TexImageSource) {
  gl.bindTexture(gl.TEXTURE_2D, target)
  gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, source)
}
function slot(gl: GL) {
  return { atlas: texture(gl), buffer: gl.createBuffer()!, count: 0 }
}
const rest = { scale: 1, opacity: 1, x: 0, z: 0 }

export function createStage(
  canvas: HTMLCanvasElement,
  report: (page: number, pages: number) => void,
  failure: () => void,
) {
  const gl = canvas.getContext('webgl2', {
    alpha: false,
    antialias: false,
    powerPreference: 'low-power',
  })!
  if (!gl) throw Error('WebGL 2 is unavailable')
  const backdrop = program(gl, screenVertex, ambient)
  const words = program(gl, wordVertex, wordFragment)
  const sky = texture(gl)
  let frame = texture(gl)
  const scratch = document.createElement('canvas').getContext('2d')!
  let current = slot(gl),
    outgoing = slot(gl)
  let w = 0,
    h = 0,
    ratio = 1
  let input: StageInput | undefined
  let changed = true,
    newSky = true,
    dirty = true
  let animation: MessageTransitionAnimator | undefined
  let lastDraw = 0,
    lastFrame = -1,
    raf = 0,
    disposed = false
  let reading = 0
  const inspector: Inspector = {
    webgl: true,
    visible: '',
    pages: 1,
    page: 0,
    frames: 0,
    videoFrames: 0,
    video: false,
    layers: 1,
  }
  const births = new Map<number, number>()
  let pageIndex = 0
  let compose: ReturnType<typeof createLayout> | undefined
  let videoCallback: number | undefined
  let frameReady = false
  function follow(video: HTMLVideoElement | null) {
    if (!video) return
    videoCallback = video.requestVideoFrameCallback(() => {
      if (disposed || input?.video !== video) return
      frameReady = true
      dirty = true
      follow(video)
    })
  }
  function unfollow() {
    if (videoCallback !== undefined) input?.video?.cancelVideoFrameCallback(videoCallback)
    videoCallback = undefined
  }
  function update(next: StageInput) {
    const old = input
    newSky ||= old?.display.scene !== next.display.scene
    const moved = old?.key !== next.key || old?.page !== next.page
    if (
      old?.key !== next.key ||
      old?.display.font !== next.display.font ||
      old.display.size !== next.display.size
    )
      compose = undefined
    changed ||=
      moved ||
      old?.text !== next.text ||
      old?.highlight !== next.highlight ||
      old?.display.font !== next.display.font ||
      old?.display.size !== next.display.size
    if (old?.display.motion && !next.display.motion) {
      // Settle all word reveals before the last frame of a still scene.
      animation?.cancel()
      outgoing.count = 0
      births.clear()
      changed = true
    }
    if (moved) {
      births.clear()
      if (old && next.display.motion && current.count && old.text) {
        ;[current, outgoing] = [outgoing, current]
        animation?.cancel()
        animation =
          next.movement === 'left' || next.movement === 'right'
            ? new SwipeTransitionAnimator()
            : new DeckTransitionAnimator()
        animation.start(
          next.movement === 'older' || next.movement === 'left' ? 'backward' : 'forward',
          () => {
            outgoing.count = 0
          },
        )
      }
    }
    if (old?.video !== next.video) {
      unfollow()
      follow(next.video)
      frameReady = true
      gl.deleteTexture(frame)
      frame = texture(gl)
      lastFrame = -1
      inspector.video = false
    }
    dirty ||=
      changed ||
      newSky ||
      old?.video !== next.video ||
      old?.cover !== next.cover ||
      old?.media.effect !== next.media.effect ||
      old?.media.fit !== next.media.fit ||
      old?.display.motion !== next.display.motion ||
      old?.display.dim !== next.display.dim ||
      old?.display.speed !== next.display.speed
    input = next
  }
  function resize() {
    const width = canvas.clientWidth,
      height = canvas.clientHeight
    const dpr = Math.min(
      devicePixelRatio || 1,
      2,
      3200 / Math.max(1, width),
      2200 / Math.max(1, height),
    )
    if ((width === w && height === h && ratio === dpr) || !width || !height) return
    w = width
    h = height
    compose = undefined
    ratio = dpr
    canvas.width = Math.round(w * ratio)
    canvas.height = Math.round(h * ratio)
    gl.viewport(0, 0, canvas.width, canvas.height)
    newSky = true
    changed = true
    dirty = true
  }
  function refresh(v: StageInput, now: number) {
    changed = false
    compose ??= createLayout(scratch, w, h, v.display)
    const laid = compose(v.text)
    const pages = laid.pages.length
    const page = v.page < 0 ? pages - 1 : Math.min(pages - 1, v.page)
    if (pageIndex !== page) births.clear()
    pageIndex = page
    const view = laid.pages[page]
    if (inspector.pages !== pages || inspector.page !== page) report(page, pages)
    inspector.page = page
    inspector.pages = pages
    inspector.visible = view.lines
      .flatMap((l) => l.words)
      .map((word, i, all) => (i > 0 && all[i - 1].index !== word.index ? ' ' : '') + word.text)
      .join('')
    inspector.highlight = v.highlight
    if (!view.lines.length) {
      current.count = 0
      return
    }
    const vertices = paint(scratch, v.display, laid, view, w, h, ratio, v.highlight, (word) => {
      let start = births.get(word.index)
      if (start === undefined) {
        start = v.display.motion
          ? now + Math.min(210, word.index * 10) / v.display.speed
          : now - 10000
        births.set(word.index, start)
      }
      return start
    })
    upload(gl, current.atlas, scratch.canvas)
    gl.bindBuffer(gl.ARRAY_BUFFER, current.buffer)
    gl.bufferData(gl.ARRAY_BUFFER, vertices, gl.DYNAMIC_DRAW)
    current.count = vertices.length / 6
  }
  function show(layer: ReturnType<typeof slot>, transform: SlotTransform) {
    if (!layer.count || transform.opacity < 0.001) return
    gl.bindTexture(gl.TEXTURE_2D, layer.atlas)
    gl.bindBuffer(gl.ARRAY_BUFFER, layer.buffer)
    for (let i = 0; i < 4; i++) {
      gl.enableVertexAttribArray(i)
      gl.vertexAttribPointer(i, i < 2 ? 2 : 1, gl.FLOAT, false, 24, [0, 8, 16, 20][i])
    }
    gl.uniform3f(words.location('transform'), transform.x, transform.scale, transform.opacity)
    gl.drawArrays(gl.TRIANGLES, 0, layer.count)
  }
  function draw(v: StageInput, now: number, dt: number) {
    const video = v.video
    const showVideo = !!video && video.readyState >= 2 && video.videoWidth > 0
    gl.activeTexture(gl.TEXTURE0)
    if (newSky) {
      upload(gl, sky, landscape(canvas.width, canvas.height, v.display.scene))
      newSky = false
    }
    if (changed) refresh(v, now)
    animation?.tick(now)
    const moving = v.display.motion
    const target = v.cover ? 0 : 1
    reading = moving ? reading + (target - reading) * (1 - Math.exp(-dt / 230)) : target
    backdrop.use()
    gl.disable(gl.BLEND)
    for (let i = 0; i < 4; i++) gl.disableVertexAttribArray(i)
    gl.bindTexture(gl.TEXTURE_2D, sky)
    gl.uniform1i(backdrop.location('picture'), 0)
    gl.activeTexture(gl.TEXTURE1)
    gl.bindTexture(gl.TEXTURE_2D, frame)
    let mx = 0,
      my = 0
    if (showVideo) {
      if (frameReady || lastFrame < 0) {
        frameReady = false
        upload(gl, frame, video)
        lastFrame = video.currentTime
        inspector.videoFrames++
      }
      const a = video.videoWidth / video.videoHeight / (w / h)
      const fit = v.media.fit === 'contain' ? Math.min : Math.max
      mx = fit(1, a)
      my = fit(1, 1 / a)
    }
    inspector.video = showVideo
    inspector.layers = 1 + Number(!!current.count) + Number(!!outgoing.count) + Number(showVideo)
    gl.uniform1i(backdrop.location('frame'), 1)
    gl.uniform2f(backdrop.location('movie'), mx, my)
    gl.uniform1i(
      backdrop.location('effect'),
      ['none', 'dream', 'chroma', 'scanline', 'swirl'].indexOf(v.media.effect),
    )
    gl.uniform1f(backdrop.location('dim'), v.display.dim)
    gl.uniform1f(backdrop.location('aspect'), w / h)
    gl.uniform1f(backdrop.location('reading'), reading)
    gl.uniform1f(backdrop.location('clock'), now / 1000)
    gl.uniform1f(backdrop.location('motion'), moving ? 1 : 0)
    gl.drawArrays(gl.TRIANGLES, 0, 3)
    gl.activeTexture(gl.TEXTURE0)
    gl.enable(gl.BLEND)
    gl.blendFunc(gl.SRC_ALPHA, gl.ONE_MINUS_SRC_ALPHA)
    words.use()
    gl.uniform1i(words.location('atlas'), 0)
    gl.uniform1f(words.location('now'), now)
    gl.uniform1f(words.location('speed'), v.display.speed)
    gl.uniform1f(words.location('aspect'), w / h)
    if (animation?.isTransitioning) show(outgoing, animation.getTransitTransform())
    show(current, animation?.isTransitioning ? animation.getActiveTransform() : rest)
    inspector.frames++
  }
  function tick(now: number) {
    if (disposed) return
    const dt = now - lastDraw
    if (
      input &&
      w &&
      h &&
      (dirty || animation?.isTransitioning || (input.display.motion && dt >= 32))
    ) {
      try {
        draw(input, now, dt)
        lastDraw = now
        dirty = false
      } catch (error) {
        console.error('Scene failure', error)
        failure()
        return
      }
    }
    raf = requestAnimationFrame(tick)
  }
  const observer = new ResizeObserver(resize)
  observer.observe(canvas)
  resize()
  const onLost = (event: Event) => {
    event.preventDefault()
    failure()
  }
  canvas.addEventListener('webglcontextlost', onLost)
  const onFonts = () => {
    compose = undefined
    changed = true
    dirty = true
  }
  window.addEventListener('fonts-ready', onFonts)
  raf = requestAnimationFrame(tick)
  return {
    update,
    inspector,
    dispose() {
      disposed = true
      unfollow()
      cancelAnimationFrame(raf)
      canvas.removeEventListener('webglcontextlost', onLost)
      observer.disconnect()
      window.removeEventListener('fonts-ready', onFonts)
      for (const layer of [current, outgoing]) {
        gl.deleteBuffer(layer.buffer)
        gl.deleteTexture(layer.atlas)
      }
      gl.deleteTexture(sky)
      gl.deleteTexture(frame)
      backdrop.free()
      words.free()
      scratch.canvas.width = 0
    },
  }
}
