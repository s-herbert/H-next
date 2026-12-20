import type { Settings } from '../../shared/settings'
type Display = Settings['display']
const fonts = {
  ink: '"Shantell Sans Variable"',
  serif: '"Newsreader Variable"',
  sans: '"Manrope Variable"',
  candy: '"DynaPuff Variable"',
}
export type Word = { text: string; width: number; style: string; index: number; emphasis: boolean }
type Line = { words: Word[]; width: number; space: number; top: number }
export type Page = { lines: Line[]; height: number }
type Layout = { pages: Page[]; lineHeight: number; size: number; max: number }
export const captionSize = (w: number, h: number, display: Display) =>
  Math.min(display.size, Math.max(19, w * 0.055), h * 0.088)

type Flow = {
  pages: Page[]
  line: Line
  gap: number
  emphasis: boolean
  bold: boolean
  index: number
}
/** Finalized text stays measured while streaming. Preview the unfinished word on a copy
 * of the open line and page, so appending punctuation can still change its wrapping. */
export function createLayout(
  ctx: CanvasRenderingContext2D,
  w: number,
  h: number,
  display: Display,
) {
  const max = Math.min(w * 0.76, 1040),
    size = captionSize(w, h, display)
  const lineHeight = size * 1.42
  const font = (strong: boolean) =>
    `${strong ? 750 : display.font === 'serif' ? 500 : display.font === 'candy' ? 540 : 530} ${size}px ${fonts[display.font]},sans-serif`
  const regular = font(false),
    heavy = font(true)
  ctx.font = regular
  const space = ctx.measureText(' ').width
  const line = (): Line => ({ words: [], width: 0, space, top: 0 })
  const blank = (): Flow => ({
    pages: [{ lines: [], height: 0 }],
    line: line(),
    gap: 0,
    bold: false,
    emphasis: false,
    index: 0,
  })
  function push(s: Flow) {
    if (!s.line.words.length) return
    let page = s.pages.at(-1)!
    if (page.lines.length && page.height + lineHeight + s.gap > h * 0.455) {
      page = { lines: [], height: 0 }
      s.pages.push(page)
      s.gap = 0
    }
    s.line.top = page.height + s.gap
    page.lines.push(s.line)
    page.height = s.line.top + lineHeight
    s.line = line()
    s.gap = 0
  }
  function add(s: Flow, word: Word) {
    if (s.line.width + space + word.width > max) push(s)
    s.line.width += word.width + (s.line.words.length ? space : 0)
    s.line.words.push(word)
  }
  const segmenter = new Intl.Segmenter()
  type Fragment = { text: string; width: number; end: number }
  let openRun: { token: string; style: string; parts: Fragment[] } | undefined
  function wrap(token: string, style: string) {
    // Scripts without spaces can arrive as one growing token. A combining
    // character can affect the last line break, so keep two fragments editable.
    const prior = openRun
    const parts =
      prior && prior.style === style && token.startsWith(prior.token)
        ? prior.parts.slice(0, -2)
        : []
    const start = parts.at(-1)?.end ?? 0
    const rest = token.slice(start)
    ctx.font = style
    const width = ctx.measureText(rest).width
    if (width <= max) {
      parts.push({ text: rest, width, end: token.length })
      openRun = undefined
      return parts
    }
    let from = 0,
      legal = 0,
      phrase = 0,
      previous = ''
    const take = (end: number) => {
      const text = rest.slice(from, end)
      parts.push({ text, width: ctx.measureText(text).width, end: start + end })
      from = end
    }
    for (const { segment, index } of segmenter.segment(rest)) {
      // Avoid stranding terminal punctuation or an opening quote at a line break.
      if (
        !/^[、。，．！？：；」』》）】…’”.,!?:;)]/u.test(segment) &&
        !/[「『《（【‘“(]$/u.test(previous)
      ) {
        legal = index
        if (/[、。，．！？；]$/u.test(previous)) phrase = index
      }
      if (index > from && ctx.measureText(rest.slice(from, index + segment.length)).width > max) {
        const cut = phrase - from >= (index - from) * 0.5 ? phrase : legal > from ? legal : index
        take(cut)
      }
      previous = segment
    }
    if (from < rest.length) take(rest.length)
    openRun = { token, style, parts }
    return parts
  }
  function consume(s: Flow, chunk: string) {
    if (chunk.includes('\n')) {
      push(s)
      s.gap = Math.min(lineHeight * 0.65, s.gap + lineHeight * 0.32)
      return
    }
    const token = chunk.replace(/\*{1,2}/g, '')
    const emphasis = s.emphasis || (chunk.startsWith('*') && !chunk.startsWith('**'))
    const style = s.bold || chunk.startsWith('**') ? heavy : regular
    if ((chunk.match(/\*\*/g)?.length ?? 0) % 2) s.bold = !s.bold
    if ((chunk.replaceAll('**', '').match(/\*/g)?.length ?? 0) % 2) s.emphasis = !s.emphasis
    if (!token) return
    const index = s.index++
    for (const { text, width } of wrap(token, style))
      add(s, { text, width, index, style, emphasis })
  }
  let flow = blank(),
    committed = 0,
    previous = '',
    cached: Layout | undefined
  return (text: string): Layout => {
    if (cached && text === previous) return cached
    if (!text.startsWith(previous)) {
      flow = blank()
      committed = 0
      openRun = undefined
    }
    const tail = text.slice(committed)
    let until = tail.length,
      pending = ''
    for (const m of tail.matchAll(/\r?\n|\S+/gu)) {
      if (m.index + m[0].length === tail.length && !m[0].endsWith('\n')) {
        pending = m[0]
        until = m.index
      } else consume(flow, m[0])
    }
    committed += until
    previous = text
    const pages = flow.pages.slice(),
      page = pages.at(-1)!
    pages[pages.length - 1] = { ...page, lines: page.lines.slice() }
    const preview = { ...flow, pages, line: { ...flow.line, words: flow.line.words.slice() } }
    if (pending) consume(preview, pending)
    push(preview)
    cached = { pages, lineHeight, size, max }
    return cached
  }
}
export function paint(
  ctx: CanvasRenderingContext2D,
  display: Display,
  laid: Layout,
  page: Page,
  w: number,
  h: number,
  ratio: number,
  highlight: number | undefined,
  born: (word: Word) => number,
) {
  const { lineHeight, size, max } = laid
  const boxWidth = max + 48,
    boxHeight = page.height + 48
  const width = Math.ceil(boxWidth * ratio),
    height = Math.ceil(boxHeight * ratio)
  if (ctx.canvas.width !== width) ctx.canvas.width = width
  if (ctx.canvas.height !== height) ctx.canvas.height = height
  ctx.setTransform(ratio, 0, 0, ratio, 0, 0)
  ctx.clearRect(0, 0, boxWidth, boxHeight)
  const vertices: number[] = []
  const quad = (x: number, y: number, endX: number, started: number) => {
    const u = (x * ratio) / width,
      v = (y * ratio) / height,
      r = (endX * ratio) / width,
      b = ((y + lineHeight) * ratio) / height
    const left = 0.5 + (x - boxWidth / 2) / w,
      right = 0.5 + (endX - boxWidth / 2) / w
    const top = 0.45 + (y - boxHeight / 2) / h,
      bottom = top + lineHeight / h
    vertices.push(
      left,
      top,
      u,
      v,
      started,
      0,
      right,
      top,
      r,
      v,
      started,
      1,
      right,
      bottom,
      r,
      b,
      started,
      1,
      left,
      top,
      u,
      v,
      started,
      0,
      right,
      bottom,
      r,
      b,
      started,
      1,
      left,
      bottom,
      u,
      b,
      started,
      0,
    )
  }
  for (const line of page.lines) {
    const y = line.top + 24
    let x = (boxWidth - line.width) / 2
    for (const [j, word] of line.words.entries()) {
      const current = highlight === word.index
      ctx.font = word.style
      ctx.textBaseline = 'alphabetic'
      const gradient = ctx.createLinearGradient(0, y, 0, y + lineHeight)
      gradient.addColorStop(0.17, current ? '#fffae4' : word.emphasis ? '#ffddc4' : '#fffdfa')
      gradient.addColorStop(
        0.82,
        current
          ? '#ffc590'
          : word.emphasis
            ? '#edaa98'
            : display.font === 'candy'
              ? '#bfcdfa'
              : '#eae8f1',
      )
      ctx.fillStyle = gradient
      ctx.shadowColor = current ? '#ffad61cc' : '#0c0d1f99'
      ctx.shadowBlur = ratio * (current ? 9 : 3)
      const baseline = y + lineHeight * 0.5 + size * (display.font === 'serif' ? 0.31 : 0.35)
      ctx.fillText(word.text, x, baseline)
      quad(
        x - (j === 0 ? 16 : line.space / 2),
        y,
        x + word.width + (j === line.words.length - 1 ? 16 : line.space / 2),
        born(word),
      )
      x += word.width + line.space
    }
  }
  return new Float32Array(vertices)
}
