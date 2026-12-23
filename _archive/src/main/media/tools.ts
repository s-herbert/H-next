import type { Tool } from '../generation/types'
import { playerCommand } from '../../shared/media'
import type { Settings } from '../../shared/settings'
import type { Media } from './store'

export function builtins(media: Media, config: Settings) {
  const tools: Tool[] = []
  if (config.videoTools) {
    tools.push({
      name: 'video_controls',
      owner: 'core',
      replayable: true,
      description:
        'Control the current local video. Seek uses seconds. Volume ranges from 0 to 1. Speed uses rate.',
      parameters: {
        type: 'object',
        properties: {
          action: {
            type: 'string',
            enum: ['play', 'pause', 'previous', 'next', 'seek', 'volume', 'rate'],
          },
          value: { type: 'number' },
        },
        required: ['action'],
      },
      async execute(args, { signal }) {
        const command = playerCommand.parse(args)
        if (['frame', 'select', 'close', 'toggle'].includes(command.action))
          throw Error('Unsupported command')
        await media.control('video', command, signal)
        return { success: true, text: 'Video ' + command.action + ' completed.' }
      },
    })
  }
  if (config.shareFrames) {
    tools.push({
      name: 'inspect_video_frame',
      owner: 'core',
      replayable: false,
      immediate: true,
      description: 'Inspect the currently playing local video frame.',
      parameters: { type: 'object', properties: {} },
      async execute(_, { signal }) {
        const frame = await media.control('video', { action: 'frame' }, signal)
        if (!frame) throw Error('No current frame')
        return {
          success: true,
          text: 'Current video frame',
          image: media.image(frame, 'frame.jpg'),
        }
      },
    })
  }
  if (config.sidequestTools) {
    tools.push({
      name: 'start_sidequest',
      owner: 'core',
      replayable: false,
      description:
        'Start a separate branch of the story when the user wants a sidequest. Give it a short title.',
      parameters: {
        type: 'object',
        properties: {
          name: { type: 'string' },
          phases: { type: 'integer', minimum: 1, description: 'Optional planned number of phases' },
          totalMsgs: {
            type: 'integer',
            minimum: 1,
            description: 'Optional estimated message count',
          },
        },
        required: ['name'],
      },
      async execute(args) {
        if (typeof args.name !== 'string' || !args.name.trim() || args.name.length > 120)
          throw Error('Give the sidequest a short title')
        const count = (value: unknown) => {
          if (value == null) return
          if (typeof value !== 'number' || !Number.isSafeInteger(value) || value < 1)
            throw Error('Sidequest counts must be positive whole numbers')
          return value
        }
        return {
          success: true,
          text: 'Sidequest ready. Introduce the scene.',
          sidequest: {
            name: args.name.trim(),
            phases: count(args.phases),
            totalMsgs: count(args.totalMsgs),
          },
        }
      },
    })
  }
  return tools
}
