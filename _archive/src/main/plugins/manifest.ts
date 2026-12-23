import { z } from 'zod'
import { valid, validRange, satisfies } from 'semver'
import type { Manifest, Field, Settings, ToolDefinition, ToolResult } from '@h/plugin-sdk'
import type { PluginAction } from '../../shared/plugins'
export const version = '1.0.0'
export const compatible = (m: Manifest) => satisfies(version, m.apiVersion)
const label = z.string().trim().min(1).max(90)
const key = z
  .string()
  .regex(/^[a-zA-Z][a-zA-Z0-9_-]{0,62}$/)
  .refine((k) => !Object.hasOwn(Object.prototype, k))
export const pluginId = z
  .string()
  .regex(/^[a-z][a-z0-9-]{1,60}$/)
  .refine((k) => k !== 'core' && !Object.hasOwn(Object.prototype, k))
const slot = { key, label }
const field: z.ZodType<Field> = z
  .discriminatedUnion('type', [
    z.strictObject({
      ...slot,
      type: z.literal('range'),
      min: z.number(),
      max: z.number(),
      step: z.number().positive(),
      default: z.number(),
      unit: label.optional(),
    }),
    z.strictObject({
      ...slot,
      type: z.literal('select'),
      options: z
        .array(z.strictObject({ id: key, label }))
        .min(1)
        .max(64),
      default: key,
    }),
    z.strictObject({ ...slot, type: z.literal('toggle'), default: z.boolean() }),
  ])
  .refine(
    (f) => f.type !== 'select' || new Set(f.options.map((o) => o.id)).size === f.options.length,
  )
function accepts(field: Field, value: unknown) {
  switch (field.type) {
    case 'toggle':
      return typeof value === 'boolean'
    case 'select':
      return field.options.some((o) => o.id === value)
    case 'range': {
      if (
        typeof value !== 'number' ||
        !(field.min < field.max && value >= field.min && value <= field.max)
      )
        return false
      const n = (value - field.min) / field.step
      return Number.isFinite(n) && Math.abs(n - Math.round(n)) < 1e-6
    }
  }
}
export function preferences(m: Manifest, saved: Settings, strict = false): Settings {
  const schema = m.settings ?? []
  if (strict && Object.keys(saved).some((k) => !schema.some((f) => f.key === k)))
    throw Error('Unknown plugin setting')
  return Object.fromEntries(
    schema.map((f) => {
      const value = saved[f.key]
      if (accepts(f, value)) return [f.key, value]
      if (strict) throw Error('Check ' + f.label)
      return [f.key, f.default]
    }),
  )
}
export const manifestSchema: z.ZodType<Manifest> = z
  .strictObject({
    id: pluginId,
    name: label,
    version: label.refine((s) => !!valid(s)),
    apiVersion: label.refine((s) => !!validRange(s)),
    description: z.string().trim().min(1).max(1000),
    capabilities: z.array(z.enum(['tools', 'audio', 'storage', 'controls', 'context'])).max(5),
    backend: z.literal('backend.mjs'),
    renderer: z.literal('renderer.mjs').optional(),
    settings: z.array(field).max(32).optional(),
  })
  .refine((m) => !m.capabilities.includes('audio') || !!m.renderer, 'Audio requires a renderer')
  .refine((m) => new Set(m.capabilities).size === m.capabilities.length, 'Duplicate capabilities')
  .refine(
    (m) =>
      !m.settings ||
      (m.settings.every((f) => accepts(f, f.default)) &&
        new Set(m.settings.map((f) => f.key)).size === m.settings.length),
    'Invalid or duplicate settings',
  )

const name = z.string().regex(/^[a-zA-Z][a-zA-Z0-9_]{0,63}$/)
const tool: z.ZodType<ToolDefinition> = z.strictObject({
  name,
  description: z.string().min(1).max(3000),
  parameters: z
    .record(z.string(), z.unknown())
    .refine((x) => x.type === 'object' && JSON.stringify(x).length < 32000),
  replayable: z.boolean(),
  presentation: z.strictObject({
    label,
    icon: z.enum(['wave', 'play', 'stop', 'spark']),
    control: z.enum(['start', 'stop', 'action']).optional(),
  }),
})
export const variable = z.string().regex(/^[a-zA-Z][\w-]{0,40}\.[\w.-]{1,60}$/)
export const registrations = z.strictObject({
  tools: z.array(tool).max(32),
  variables: z.array(variable).max(32),
})
export const resultSchema: z.ZodType<ToolResult> = z.strictObject({
  success: z.boolean(),
  text: z.string().max(16384),
  status: z.strictObject({ active: z.boolean(), label: z.string().max(250) }).optional(),
})
const settings = z.record(key, z.union([z.boolean(), z.string().max(90), z.number()]))
export const pluginAction: z.ZodType<PluginAction> = z.union([
  z.strictObject({ type: z.literal('pick'), format: z.enum(['zip', 'folder']) }),
  z.strictObject({ type: z.literal('install'), hash: z.string().regex(/^[0-9a-f]{64}$/) }),
  z.strictObject({ type: z.enum(['enable', 'disable', 'reload']), id: pluginId }),
  z.strictObject({ type: z.literal('settings'), id: pluginId, settings }),
  z.strictObject({ type: z.literal('watch'), id: pluginId, watch: z.boolean() }),
  z.strictObject({ type: z.literal('uninstall'), id: pluginId, purge: z.boolean() }),
  z.strictObject({ type: z.literal('control'), id: pluginId, name }),
])
