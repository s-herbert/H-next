import type { WordTiming } from './caption-types'

export interface CaptionUnit extends WordTiming {
  /** Exclusive source-word boundary, so streaming updates can preserve entered units. */
  sourceWordEndIndex: number
}

const MIN_GROUP_WORDS = 3
const MAX_GROUP_WORDS = 5
const MAX_GROUP_CHARACTERS = 40
const PHRASE_END = /[.!?;:]["'”’)]*$/u

/** Pack rapid runs into short units that give reveal/reflow time to settle. */
export const buildCaptionUnits = (
  words: WordTiming[],
  transitionMs: number,
  startIndex = 0,
  fitsCaption?: (text: string) => boolean,
): CaptionUnit[] => {
  const units: CaptionUnit[] = []
  const canJoin = (index: number): boolean =>
    index < words.length &&
    words[index].startMs - words[index - 1].startMs < transitionMs &&
    !PHRASE_END.test(words[index - 1].word)

  for (let start = startIndex; start < words.length; ) {
    let end = start + 1
    let text = words[start].word

    for (let next = end; next < words.length && next - start < MAX_GROUP_WORDS; next++) {
      if (!canJoin(next)) break
      const candidate = `${text} ${words[next].word}`
      if (candidate.length > MAX_GROUP_CHARACTERS) break

      if (
        next - start >= MIN_GROUP_WORDS &&
        words[next].startMs - words[start].startMs >= transitionMs
      ) {
        // Keep a short tail with its run instead of ending with one or two rapid arrivals.
        const tailFits =
          !canJoin(next + 1) ||
          (next - start + 2 <= MAX_GROUP_WORDS &&
            !canJoin(next + 2) &&
            candidate.length + 1 + words[next + 1].word.length <= MAX_GROUP_CHARACTERS)
        if (!tailFits) break
      }

      text = candidate
      end = next + 1
    }

    if (end - start < MIN_GROUP_WORDS) {
      end = start + 1
    }

    // Width can split a rapid group into pairs or singles without changing speech timing.
    for (let unitStart = start; unitStart < end; ) {
      let unitEnd = unitStart + 1
      let unitText = words[unitStart].word
      const charStartsMs = [...words[unitStart].charStartsMs]
      for (let next = unitEnd; next < end; next++) {
        const candidate = `${unitText} ${words[next].word}`
        if (fitsCaption && !fitsCaption(candidate)) break
        unitText = candidate
        // The joining space takes the next word's start, keeping offsets aligned with the text.
        charStartsMs.push(words[next].startMs, ...words[next].charStartsMs)
        unitEnd = next + 1
      }
      const last = words[unitEnd - 1]
      units.push({
        ...words[unitStart],
        word: unitText,
        charEndIndex: last.charEndIndex,
        endMs: last.endMs,
        charStartsMs,
        sourceWordEndIndex: unitEnd,
      })
      unitStart = unitEnd
    }
    start = end
  }

  return units
}
