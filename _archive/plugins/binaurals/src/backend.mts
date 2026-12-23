import type { Backend, ToolResult, Execution } from '@h/plugin-sdk'

const presets = { deep_theta: 5, theta: 7, alpha: 10, delta: 2, focus: 14 }
const levels = { low: 0.42, med: 0.55, full: 0.75 }
const inRange = (v: unknown, min: number, max: number): v is number =>
  typeof v === 'number' && Number.isFinite(v) && v >= min && v <= max
const invalid = (text: string): ToolResult => ({ success: false, text })

export const activate: Backend = (api) => {
  let playing: { label: string; since: number } | undefined
  api.prompt.register('binaural.status', () => {
    if (!playing) return 'off'
    const elapsed = Math.max(0, Math.floor((Date.now() - playing.since) / 1000))
    return `playing | ${playing.label} | elapsed ${Math.floor(elapsed / 60)}m${String(elapsed % 60).padStart(2, '0')}s`
  })
  const remember = async (run: Execution, label: string) => {
    if (run.manual || run.replay || !run.storage) return
    await run.storage.set('message', { lastAction: label })
  }
  api.tools.register(
    {
      name: 'play_binaural',
      description:
        'Start or adjust a stereo pair of quiet tones. Use a preset, a custom difference in Hz, or the listener’s defaults. A preset overrides beatFreq.',
      replayable: true,
      parameters: {
        type: 'object',
        properties: {
          preset: {
            type: 'string',
            enum: Object.keys(presets),
            description: 'deep_theta 5 Hz, theta 7 Hz, alpha 10 Hz, delta 2 Hz, focus 14 Hz',
          },
          baseFreq: {
            type: 'number',
            minimum: 80,
            maximum: 250,
            description: 'Left channel frequency in Hz',
          },
          beatFreq: {
            type: 'number',
            minimum: 0.5,
            maximum: 40,
            description: 'Right channel offset in Hz',
          },
          volume: { type: 'string', enum: Object.keys(levels) },
        },
        additionalProperties: false,
      },
      presentation: { label: 'Play tones', icon: 'wave', control: 'start' },
    },
    async (args, run) => {
      const { settings } = api
      const preset =
        args.preset === undefined
          ? args.beatFreq === undefined
            ? settings.preset
            : 'custom'
          : args.preset
      if (typeof preset !== 'string' || (preset !== 'custom' && !Object.hasOwn(presets, preset)))
        return invalid('Unknown preset')
      const baseFreq = args.baseFreq === undefined ? settings.baseFreq : args.baseFreq
      const beatFreq =
        preset === 'custom'
          ? args.beatFreq === undefined
            ? settings.beatFreq
            : args.beatFreq
          : presets[preset as keyof typeof presets]
      const volume = args.volume === undefined ? settings.volume : args.volume
      if (!inRange(baseFreq, 80, 250)) return invalid('baseFreq must be between 80 and 250 Hz')
      if (!inRange(beatFreq, 0.5, 40)) return invalid('beatFreq must be between 0.5 and 40 Hz')
      if (typeof volume !== 'string' || !Object.hasOwn(levels, volume))
        return invalid('Choose low, med or full volume')
      const left = baseFreq,
        right = baseFreq + beatFreq,
        gain = levels[volume as keyof typeof levels] / 32
      const label = `L ${left.toFixed(1)} Hz · R ${right.toFixed(1)} Hz · beat ${beatFreq.toFixed(1)} Hz · ${volume}`
      await run.effect('play', { left, right, gain })
      playing = { label, since: Date.now() }
      await remember(run, label)
      return { success: true, text: 'Playing ' + label, status: { active: true, label } }
    },
  )
  api.tools.register(
    {
      name: 'stop_binaural',
      description: 'Fade out the stereo tones.',
      replayable: true,
      parameters: { type: 'object', properties: {}, additionalProperties: false },
      presentation: { label: 'Stop tones', icon: 'stop', control: 'stop' },
    },
    async (_args, run) => {
      await run.effect('stop', null)
      playing = undefined
      await remember(run, 'off')
      return { success: true, text: 'Tones stopped', status: { active: false, label: 'Off' } }
    },
  )
  api.onDispose(() => {
    playing = undefined
  })
}
