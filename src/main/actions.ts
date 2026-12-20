import { z } from 'zod'
import { settingsSchema } from '../shared/settings'
import type { Action } from '../shared/bridge'
const bytes = z.custom<Uint8Array>((v) => v instanceof Uint8Array && v.length <= 12 * 1024 * 1024)
const id = z.string().min(1).max(300)
const text = z.string().max(200000)
export const offset = z.number().int().min(0).max(10000000)
export const replySchema = z.object({ id, error: text.optional(), frame: bytes.optional() })
export const ackSchema = z.object({ id, error: text.optional() })
export const actionSchema: z.ZodType<Action> = z.discriminatedUnion('type', [
  z.object({
    type: z.literal('send'),
    text,
    attachment: z.object({ name: z.string().max(1024), bytes }).optional(),
  }),
  z.object({
    type: z.enum([
      'continue',
      'cancel',
      'stop',
      'clearQueue',
      'import',
      'export',
      'pickMedia',
      'purgeVoice',
      'allowMic',
      'summary',
    ]),
  }),
  z.object({ type: z.literal('create'), title: z.string().max(250).optional() }),
  z.object({
    type: z.enum([
      'open',
      'removeConversation',
      'select',
      'hide',
      'delete',
      'retry',
      'speak',
      'skip',
      'removeTrack',
    ]),
    id,
  }),
  z.object({
    type: z.literal('startSidequest'),
    text,
    plan: z
      .object({
        phases: z.number().int().positive().optional(),
        totalMsgs: z.number().int().positive().optional(),
      })
      .optional(),
  }),
  z.object({ type: z.enum(['rename', 'endSidequest']), text }),
  z.object({ type: z.enum(['rewrite', 'edit']), id, text }),
  z.object({ type: z.literal('replay'), id, call: id }),
  z.object({
    type: z.literal('save'),
    settings: settingsSchema,
    keys: z.record(z.string().max(100), z.string().max(8192)).optional(),
  }),
  z.object({ type: z.literal('transcribe'), bytes }),
  z.object({ type: z.literal('reorder'), id, before: id }),
])
