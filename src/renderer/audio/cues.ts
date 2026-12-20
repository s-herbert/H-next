import type { TimedText } from '../../shared/playback'
import type { Settings } from '../../shared/settings'
import { buildCaptionUnits } from './CaptionUnitBuilder'

export interface Cue {
  messageId: string
  actionId: string
  phrase: string
  word: string
  group: string
  highlight: number
  index: number
  phraseStart: number
  count: number
}
export function captions(text: string, duration: number, timing?: TimedText[]) {
  const tokens = [...text.matchAll(/\S+/gu)]
  const words = tokens.map(({ 0: word, index: i }, index) => {
    const match = timing?.length === tokens.length ? timing[index] : undefined
    const startMs = 1000 * (match?.start ?? (duration * i) / text.length)
    const endMs = 1000 * (match?.end ?? (duration * (i + word.length)) / text.length)
    return {
      word,
      charStartIndex: i,
      charEndIndex: i + word.length,
      startMs,
      endMs,
      charStartsMs: Array.from(
        { length: word.length },
        (_, j) => startMs + (j * (endMs - startMs)) / word.length,
      ),
    }
  })
  const groups = buildCaptionUnits(words, 205)
  let from = 0
  return {
    words,
    seek(seconds: number, charIndex?: number) {
      let i = from
      const target = charIndex ?? seconds * 1000 + 55
      const at = (n: number) =>
        charIndex !== undefined ? words[n].charStartIndex : words[n].startMs
      while (i + 1 < words.length && at(i + 1) <= target) i++
      while (i > 0 && at(i) > target) i--
      from = i
      return i
    },
    cue(index: number, actionId: string, messageId: string): Cue {
      let start = 0,
        end = 0
      for (let i = 0; i < words.length; i++) {
        if (i - start >= 9 || (i > start && /[.!?…][”’"')]*$/.test(words[i - 1].word))) {
          if (i > index) {
            end = i
            break
          }
          start = i
        }
      }
      if (!end) end = words.length
      const word = words[index]?.word ?? ''
      return {
        messageId,
        actionId,
        word,
        index,
        phraseStart: start,
        highlight: index - start,
        count: words.length,
        group: groups.find((g) => g.sourceWordEndIndex > index)?.word ?? word,
        phrase: words
          .slice(start, end)
          .map((w) => w.word)
          .join(' '),
      }
    },
  }
}
export function cueText(cue: Cue | undefined, mode: Settings['display']['captions']) {
  if (!cue || mode === 'page') return
  return mode === 'words'
    ? { text: cue.group, key: cue.actionId + cue.group }
    : { text: cue.phrase, key: cue.actionId + '-' + cue.phraseStart, highlight: cue.highlight }
}
