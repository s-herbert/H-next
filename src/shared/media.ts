import { z } from 'zod'
export const kindSchema = z.enum(['audio', 'video'])
export type Kind = z.infer<typeof kindSchema>
export const mediaSettings = z.object({
  volume: z.number().min(0).max(1),
  muted: z.boolean(),
  loop: z.enum(['off', 'all', 'one']),
  shuffle: z.boolean(),
  rate: z.number().min(0.25).max(3),
  effect: z.enum(['none', 'dream', 'chroma', 'scanline', 'swirl']),
  delay: z.number().min(0).max(2),
  fit: z.enum(['contain', 'cover']),
})
export const progressSchema = z.object({
  kind: kindSchema,
  id: z.string().max(80).optional(),
  time: z.number().min(0),
  duration: z.number().min(0),
  playing: z.boolean(),
  settings: mediaSettings,
})
export type Progress = z.infer<typeof progressSchema>
export type MediaSettings = z.infer<typeof mediaSettings>
export const playerCommand = z.discriminatedUnion('action', [
  z.object({ action: z.enum(['play', 'pause', 'toggle', 'next', 'previous', 'close', 'frame']) }),
  z.object({ action: z.literal('seek'), value: z.number().min(0) }),
  z.object({ action: z.literal('volume'), value: z.number().min(0).max(1) }),
  z.object({ action: z.literal('rate'), value: z.number().min(0.25).max(3) }),
  z.object({ action: z.literal('select'), id: z.string() }),
])
export type PlayerCommand = z.infer<typeof playerCommand>
export type Track = { id: string; name: string; kind: Kind }
export type Player = { tracks: Track[]; progress: Progress }
export type MediaState = Record<Kind, Player>
export const initialProgress = (kind: Kind): Progress => ({
  kind,
  time: 0,
  duration: 0,
  playing: false,
  settings: {
    volume: kind === 'audio' ? 0.45 : 0.75,
    muted: false,
    loop: 'off',
    shuffle: false,
    rate: 1,
    effect: 'none',
    delay: 0,
    fit: 'contain',
  },
})
export const mediaUrl = (id: string) => 'hn-media://local/' + id
export interface PlayerReply {
  id: string
  error?: string
  frame?: Uint8Array
}
export type MediaEvent =
  | { kind: 'playlist'; media: MediaState; start?: Track }
  | { kind: 'control'; id: string; deck: Kind; command: PlayerCommand }
