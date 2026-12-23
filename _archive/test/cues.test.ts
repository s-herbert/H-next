import { captions, cueText } from '../src/renderer/audio/cues'
import { Tree } from '../src/main/chat/tree'
import { materialize } from '../src/main/chat/repository'
it('seeks forward and backward on actual alignment and keeps sentence boundaries', () => {
  const track = captions('One two. Three', 3, [
    { text: 'One', start: 0, end: 0.1 },
    { text: 'two.', start: 0.1, end: 1 },
    { text: 'Three', start: 2, end: 3 },
  ])
  expect(track.seek(2.1)).toBe(2)
  expect(track.cue(2, 'x', 'y').phrase).toBe('Three')
  expect(track.seek(0.4)).toBe(1)
  expect(track.cue(1, 'x', 'y').highlight).toBe(1)
  expect(cueText(track.cue(0, 'x', 'y'), 'words')?.text).toBe('One')
  const rapid = captions('One two three', 0.3)
  expect(cueText(rapid.cue(1, 'x', 'y'), 'words')?.text).toBe('One two three')
  expect(track.seek(0, 0)).toBe(0)
  expect(cueText(track.cue(0, 'x', 'y'), 'page')).toBeUndefined()
})
it('stops iteration on a corrupt parent cycle', () => {
  const a = materialize({ role: 'user', content: 'a', id: 'a', parentMessageId: 'b' })
  const b = materialize({ role: 'assistant', content: 'b', id: 'b', parentMessageId: 'a' })
  expect(() => new Tree([a, b]).path(a.id)).toThrow('Cycle')
})
