import type { Renderer, AudioSession } from '@h/plugin-sdk'

function ramp(param: AudioParam, value: number, now: number, duration: number) {
  const current = param.value
  param.cancelScheduledValues(now)
  param.setValueAtTime(current, now)
  param.linearRampToValueAtTime(value, now + duration)
}

function stereo(session: AudioSession, leftHz: number, rightHz: number) {
  const { context, output } = session
  const left = context.createOscillator(),
    right = context.createOscillator()
  left.frequency.value = leftHz
  right.frequency.value = rightHz
  const pair = context.createChannelMerger(2)
  left.connect(pair, 0, 0)
  right.connect(pair, 0, 1)
  pair.connect(output)
  output.gain.value = 0
  left.start()
  right.start()
  return {
    tune(leftHz: number, rightHz: number, gain: number) {
      const time = context.currentTime
      ramp(left.frequency, leftHz, time, 1.5)
      ramp(right.frequency, rightHz, time, 1.5)
      ramp(output.gain, gain, time, 1.5)
    },
    async fade(seconds: number) {
      ramp(output.gain, 0, context.currentTime, seconds)
      await new Promise<void>((resolve) => setTimeout(resolve, seconds * 1000 + 12))
      left.stop()
      right.stop()
      left.disconnect()
      right.disconnect()
      pair.disconnect()
      await session.release()
    },
  }
}

export const activate: Renderer = (api) => {
  const audio = api.audio
  if (!audio) throw Error('Stereo audio is unavailable')
  let pair: ReturnType<typeof stereo> | undefined
  let closed = false
  const stop = async (duration: number) => {
    const current = pair
    pair = undefined
    await current?.fade(duration)
    return null
  }
  api.onEffect(async (topic, payload, signal) => {
    if (topic === 'stop') return stop(0.4)
    if (topic !== 'play' || !payload || typeof payload !== 'object' || Array.isArray(payload))
      throw Error('Invalid tone command')
    const { left, right, gain } = payload
    if (
      typeof left !== 'number' ||
      typeof right !== 'number' ||
      typeof gain !== 'number' ||
      !(left >= 80 && left <= 250 && right > left && right <= 290 && gain > 0 && gain <= 1 / 32)
    )
      throw Error('Invalid frequencies or level')
    if (!pair) {
      const session = await audio.open()
      if (closed || signal.aborted) {
        await session.release()
        throw Error('Playback cancelled')
      }
      pair = stereo(session, left, right)
    }
    pair.tune(left, right, gain)
    return null
  })
  api.onDispose(async () => {
    closed = true
    await stop(0.1)
  })
}
