import { mkdirSync, writeFileSync } from 'node:fs'
import { createLayout } from '../src/renderer/scene/layout'
import { defaults } from '../src/shared/settings'

function canvas() {
  const measureText = jest.fn((word: string) => ({ width: Array.from(word).length * 13 }))
  return { ctx: { measureText, font: '' } as unknown as CanvasRenderingContext2D, measureText }
}
const setup = (c = canvas()) => createLayout(c.ctx, 380, 250, defaults.display)
test('streamed markup, split unicode, paragraphs, wraps and replacement match a fresh page layout', () => {
  const next = setup()
  let prefix = ''
  for (const str of [
    'A** ',
    'word*',
    '* with *dou',
    'ble lines*',
    '.\r',
    '\n',
    '\nThe wind ',
    '👩‍',
    '🚀 is rising — ',
    'wake up! '.repeat(100),
    '**a** ',
    ' x'.repeat(50),
    '𠀄'.repeat(100),
  ]) {
    prefix += str
    expect(next(prefix)).toEqual(setup()(prefix))
  }
  const changed = 'Replaced ' + prefix.slice(-250)
  expect(next(changed)).toEqual(setup()(changed))
  expect(next('')).toEqual(setup()(''))
})
test('1000 streamed words are measured once each and repeated highlighting costs no new measurements', () => {
  const c = canvas(),
    append = setup(c)
  let text = ''
  for (let n = 0; n < 1000; n++) {
    text += n + ' '
    append(text)
  }
  expect(c.measureText).toHaveBeenCalledTimes(1001)
  const pages = append(text)
  expect(append(text)).toBe(pages)
  expect(c.measureText).toHaveBeenCalledTimes(1001)
  expect(pages.pages.length).toBeGreaterThan(40)
})

test('streams unbroken CJK runs and graphemes without repeatedly measuring completed lines', () => {
  let measures = 0
  const ctx = {
    font: '',
    measureText(text: string) {
      measures++
      return { width: Array.from(text).length * 13 }
    },
  } as unknown as CanvasRenderingContext2D
  const append = createLayout(ctx, 380, 250, defaults.display)
  let text = '*'
  for (let n = 0; n < 1000; n++) {
    text += '昨日星の海'[n % 5]
    append(text)
  }
  const count = measures
  for (const suffix of ['👩', '‍', '🚀', '*', ' finish', '\nNew text.']) {
    text += suffix
    expect(append(text)).toEqual(setup()(text))
  }
  mkdirSync('artifacts/perf', { recursive: true })
  writeFileSync(
    'artifacts/perf/layout.json',
    JSON.stringify({ cjkCharacters: 1000, canvasMeasurements: count }, null, 2) + '\n',
  )
  expect(count).toBeLessThan(50000)
})

test('keeps closing punctuation with its preceding character across streamed lines', () => {
  const append = setup()
  let text = ''
  for (const chunk of [
    '月'.repeat(22),
    '。',
    '星'.repeat(17) + '「',
    '川'.repeat(21),
    '」雨。',
    '遠くの海。'.repeat(30),
  ]) {
    text += chunk
    const result = append(text)
    expect(result).toEqual(setup()(text))
    const parts = result.pages.flatMap((page) =>
      page.lines.flatMap((line) => line.words.map((w) => w.text)),
    )
    expect(parts.join('')).toBe(text)
    expect(parts.every((part) => !/^[。」]/u.test(part))).toBe(true)
  }
})
