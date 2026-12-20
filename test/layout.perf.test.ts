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
