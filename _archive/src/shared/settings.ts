import { z } from 'zod'

const id = z.string().regex(/^[a-zA-Z0-9_.-]{1,80}$/)
const label = z.string().trim().min(1).max(120)
const text = z.string().max(200000)
const dictionary = z.record(z.string().regex(/^[\w.-]{1,80}$/), z.string().max(50000))
const blockSchema = z.object({
  id,
  title: label,
  role: z.enum(['system', 'user', 'assistant']),
  kind: z.enum(['text', 'history']),
  enabled: z.boolean(),
  content: text,
  keywords: z.array(label).max(200),
})
const overrideSchema = z.object({
  owner: id,
  name: id,
  enabled: z.boolean(),
  description: z.string().max(3000).optional(),
})
export type Override = z.infer<typeof overrideSchema>
export type ToolInfo = Pick<Override, 'owner' | 'name'> & { description: string }
export const actionKey = ({ owner, name }: Pick<Override, 'owner' | 'name'>) => owner + '/' + name
export const localStory = 'local-story'
export const presetSchema = z
  .object({
    id,
    name: label,
    blocks: z.array(blockSchema).min(1).max(200),
    variables: dictionary,
    description: text,
    scenario: text,
    user: label,
    character: label,
    persona: text,
    greeting: text,
    overrides: z
      .array(overrideSchema)
      .max(512)
      .refine((a) => new Set(a.map(actionKey)).size === a.length, 'Duplicate tool rule')
      .optional(),
  })
  .refine(
    (p) => p.blocks.filter((b) => b.kind === 'history' && b.enabled).length === 1,
    'A prompt needs one active history block',
  )
export type Preset = z.infer<typeof presetSchema>
export type PromptBlock = z.infer<typeof blockSchema>
const profileSchema = z.object({
  id,
  name: label,
  protocol: z.enum(['demo', 'openai', 'responses', 'anthropic', 'gemini']),
  effort: z.enum(['low', 'medium', 'high', 'xhigh']).optional(),
  baseUrl: z.string().max(500),
  model: z.string().max(200),
  temperature: z.number().min(0).max(2),
  topP: z.number().min(0).max(1),
  maxTokens: z.number().int().min(32).max(131072),
  contextMessages: z.number().int().min(1).max(100000),
  tools: z.boolean(),
  streaming: z.boolean(),
  safety: z.enum(['provider', 'BLOCK_NONE', 'BLOCK_ONLY_HIGH', 'BLOCK_MEDIUM_AND_ABOVE']),
})
export type Profile = z.infer<typeof profileSchema>
export const speechSchema = z.object({
  engine: z.enum(['system', 'elevenlabs', 'gemini']),
  auto: z.boolean(),
  stream: z.boolean(),
  volume: z.number().min(0).max(1),
  rate: z.number().min(0.5).max(2),
  voice: z.string().max(200),
  model: z.string().max(200),
  replacements: z
    .array(z.object({ from: z.string().min(1).max(250), to: z.string().max(500) }))
    .max(500),
  vocabulary: z.array(label).max(100),
  sttModel: label,
})
export type SpeechSettings = z.infer<typeof speechSchema>
export const settingsSchema = z
  .object({
    profiles: z.array(profileSchema).min(1).max(60),
    profileId: id,
    presets: z.array(presetSchema).min(1).max(101),
    presetId: id,
    rejectionPrefixes: z.array(z.string().trim().min(1).max(500)).max(200),
    speech: speechSchema,
    display: z.object({
      font: z.enum(['ink', 'serif', 'sans', 'candy']),
      size: z.number().int().min(20).max(70),
      captions: z.enum(['words', 'lines', 'page']),
      motion: z.boolean(),
      scene: z.enum(['aurora', 'dusk', 'tide', 'midnight']),
      showThoughts: z.boolean(),
      speed: z.number().min(0.4).max(3),
      dim: z.number().min(0).max(1),
    }),
    videoTools: z.boolean(),
    shareFrames: z.boolean(),
    sidequestTools: z.boolean(),
  })
  .superRefine((s, ctx) => {
    for (const [items, selected] of [
      [s.profiles, s.profileId],
      [s.presets, s.presetId],
    ] as const) {
      const ids = new Set(items.map((entry) => entry.id))
      if (ids.size !== items.length || !ids.has(selected))
        ctx.addIssue({ code: 'custom', message: 'Choose one unique profile and prompt' })
    }
    for (const p of s.presets) {
      if (new Set(p.blocks.map((b) => b.id)).size !== p.blocks.length)
        ctx.addIssue({ code: 'custom', message: 'Duplicate prompt block' })
    }
  })
export type Settings = z.infer<typeof settingsSchema>
export const profileOf = (s: Settings) => s.profiles.find((p) => p.id === s.profileId)!
export const presetOf = (s: Settings) => s.presets.find((p) => p.id === s.presetId)!

export function profile(
  id: string,
  name: string,
  protocol: Profile['protocol'],
  baseUrl: string,
  model: string,
  tools = true,
): Profile {
  return {
    id,
    name,
    protocol,
    baseUrl,
    model,
    tools,
    streaming: true,
    temperature: 0.85,
    topP: 1,
    maxTokens: 2048,
    contextMessages: 120,
    safety: 'provider',
  }
}
export const reasoningProfile = (p: Profile) =>
  p.protocol === 'responses' &&
  (!!p.effort || /^(?:o\d|gpt-(?:[5-9]|\d{2,})\b|muse-spark)/i.test(p.model))
export const defaults: Settings = {
  profileId: 'local-preview',
  profiles: [
    profile('local-preview', 'Offline preview', 'demo', '', 'Story sampler', false),
    profile('ollama', 'Ollama', 'openai', 'http://127.0.0.1:11434/v1', 'llama3.2', false),
    profile('openai-responses', 'OpenAI', 'responses', 'https://api.openai.com/v1', 'gpt-5.4-mini'),
    profile(
      'openai',
      'OpenAI Chat Completions',
      'openai',
      'https://api.openai.com/v1',
      'gpt-4.1-mini',
    ),
    profile('claude', 'Claude', 'anthropic', 'https://api.anthropic.com/v1', 'claude-sonnet-4-5'),
    profile(
      'gemini',
      'Gemini',
      'gemini',
      'https://generativelanguage.googleapis.com/v1beta',
      'gemini-2.5-flash',
    ),
    profile('deepseek', 'DeepSeek', 'openai', 'https://api.deepseek.com', 'deepseek-chat'),
    profile('grok', 'Grok', 'openai', 'https://api.x.ai/v1', 'grok-4'),
    profile('glm', 'GLM', 'openai', 'https://api.z.ai/api/paas/v4', 'glm-4.6'),
    profile('moonshot', 'Moonshot', 'openai', 'https://api.moonshot.ai/v1', 'kimi-k2-0905-preview'),
    profile('meta', 'Meta', 'responses', 'https://api.meta.ai/v1', 'muse-spark-1.3'),
    profile(
      'custom',
      'OpenAI compatible',
      'openai',
      'http://127.0.0.1:1234/v1',
      'local-model',
      false,
    ),
  ],
  presetId: 'lantern',
  presets: [
    {
      id: 'lantern',
      name: 'The observatory',
      user: 'You',
      character: 'Mara',
      description:
        'A night astronomer with a dry sense of humor and a habit of naming unlikely constellations.',
      persona: '',
      scenario: 'At a seaside observatory, the long silence of a radio telescope has just broken.',
      greeting: '',
      variables: {},
      blocks: [
        {
          id: 'main',
          title: 'Character',
          role: 'system',
          kind: 'text',
          enabled: true,
          keywords: [],
          content:
            'Write as {{char}} in a roleplay with {{user}}. Stay in the scene. Give {{user}} room to choose their own actions.\n{{description}}\n{{persona}}',
        },
        {
          id: 'scene',
          title: 'Setting',
          role: 'system',
          kind: 'text',
          enabled: true,
          keywords: [],
          content: '{{scenario}}',
        },
        {
          id: 'history',
          title: 'Conversation',
          role: 'user',
          kind: 'history',
          enabled: true,
          keywords: [],
          content: '',
        },
      ],
    },
  ],
  rejectionPrefixes: [],
  videoTools: true,
  shareFrames: false,
  sidequestTools: true,
  speech: {
    engine: 'system',
    auto: false,
    stream: true,
    volume: 0.8,
    rate: 1,
    voice: '',
    model: '',
    replacements: [],
    vocabulary: [],
    sttModel: 'nova-3',
  },
  display: {
    font: 'ink',
    size: 38,
    captions: 'lines',
    motion: true,
    scene: 'aurora',
    showThoughts: false,
    speed: 1,
    dim: 0.32,
  },
}
export type Credential = 'elevenlabs' | 'gemini-voice' | 'deepgram' | `profile.${string}`
export type CredentialChanges = Partial<Record<Credential, string>>
