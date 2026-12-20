import { Dictation } from '../src/renderer/audio/dictation'
const tick = () => new Promise<void>((resolve) => setImmediate(resolve))
const fake = () => {
  const stop = jest.fn(),
    received = jest.fn(),
    error = jest.fn(),
    update = jest.fn()
  const stream = { getTracks: () => [{ stop }] } as unknown as MediaStream
  const recorder = {
    stream,
    state: 'recording',
    start: jest.fn(),
    stop: jest.fn(),
  } as unknown as MediaRecorder
  const open = jest.fn(async () => stream)
  const transcribe = jest.fn(async () => 'new words')
  const mic = new Dictation({
    allow: async () => true,
    open,
    create: () => recorder,
    transcribe,
    received,
    error,
    update,
  })
  return { mic, open, stream, stop, recorder, transcribe, received, error, update }
}
it('closes a late permission result without starting a recorder in another chat', async () => {
  const t = fake()
  let accept!: (s: MediaStream) => void
  t.open.mockImplementation(
    () =>
      new Promise((r) => {
        accept = r
      }),
  )
  const task = t.mic.toggle()
  await tick()
  t.mic.cancel()
  accept(t.stream)
  await task
  expect(t.stop).toHaveBeenCalledTimes(1)
  expect(t.recorder.start).not.toHaveBeenCalled()
  expect(t.update).toHaveBeenLastCalledWith('idle')
})
it('drops a late transcription after switching conversations', async () => {
  const t = fake()
  let reply!: (s: string) => void
  t.transcribe.mockImplementation(
    () =>
      new Promise((r) => {
        reply = r
      }),
  )
  await t.mic.toggle()
  t.recorder.ondataavailable?.({ data: new Blob(['voice']) } as BlobEvent)
  t.recorder.onstop?.(new Event('stop'))
  await tick()
  expect(t.transcribe).toHaveBeenCalledWith(new TextEncoder().encode('voice'))
  t.mic.cancel()
  reply('previous chat')
  await tick()
  expect(t.received).not.toHaveBeenCalled()
  expect(t.stop).toHaveBeenCalledTimes(1)
})
it('releases the recording timer and track on error or cancellation', async () => {
  jest.useFakeTimers()
  try {
    for (const how of ['cancel', 'error']) {
      const t = fake()
      await t.mic.toggle()
      expect(jest.getTimerCount()).toBe(1)
      if (how === 'cancel') t.mic.cancel()
      else t.recorder.onerror?.(new Event('error') as ErrorEvent)
      expect(jest.getTimerCount()).toBe(0)
      expect(t.stop).toHaveBeenCalledTimes(1)
      expect(t.error).toHaveBeenCalledTimes(how === 'error' ? 1 : 0)
    }
  } finally {
    jest.useRealTimers()
  }
})
