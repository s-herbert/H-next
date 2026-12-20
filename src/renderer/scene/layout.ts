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
export function layout(
  ctx: CanvasRenderingContext2D,
  text: string,
  w: number,
  h: number,
  display: Display,
): Layout {
  const max = Math.min(w * 0.76, 1040),
    size = captionSize(w, h, display)
  const lineHeight = size * 1.42
  const normal = (strong: boolean) =>
    `${strong ? 750 : display.font === 'serif' ? 500 : display.font === 'candy' ? 540 : 530} ${size}px ${fonts[display.font]},sans-serif`
  ctx.font = normal(false)
  const space = ctx.measureText(' ').width
  const pages: Page[] = [{ lines: [], height: 0 }]
  let page = pages[0]
  let line: Line = { words: [], width: 0, space, top: 0 }
  let gap = 0
  function push() {
    if (!line.words.length) return
    if (page.lines.length && page.height + lineHeight + gap > h * 0.455) {
      page = { lines: [], height: 0 }
      pages.push(page)
      gap = 0
    }
    line.top = page.height + gap
    page.lines.push(line)
    page.height = line.top + lineHeight
    line = { words: [], width: 0, space, top: 0 }
    gap = 0
  }
  function add(word: Word) {
    if (line.width + space + word.width > max) push()
    line.width += word.width + (line.words.length ? space : 0)
    line.words.push(word)
  }
  let emphasis = false,
    bold = false,
    index = 0
  for (const chunk of text.match(/\r?\n|[^\s]+/gu) ?? []) {
    if (chunk.includes('\n')) {
      push()
      gap = Math.min(lineHeight * 0.65, gap + lineHeight * 0.32)
      continue
    }
    const token = chunk.replace(/\*{1,2}/g, '')
    const accent = emphasis || (chunk.startsWith('*') && !chunk.startsWith('**'))
    const style = normal(bold || chunk.startsWith('**'))
    if ((chunk.match(/\*\*/g)?.length ?? 0) % 2) bold = !bold
    if ((chunk.replaceAll('**', '').match(/\*/g)?.length ?? 0) % 2) emphasis = !emphasis
    if (!token) continue
    ctx.font = style
    const measure = (word: string) => ctx.measureText(word).width
    const width = measure(token)
    if (width <= max) add({ text: token, width, index, style, emphasis: accent })
    else {
      let part = ''
      for (const letter of new Intl.Segmenter().segment(token)) {
        if (part && measure(part + letter.segment) > max) {
          add({ text: part, width: measure(part), index, style, emphasis: accent })
          part = ''
        }
        part += letter.segment
      }
      if (part) add({ text: part, width: measure(part), index, style, emphasis: accent })
    }
    index++
  }
  push()
  return { pages, lineHeight, size, max }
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
