import {
  presetOf,
  presetSchema,
  localStory,
  type Settings,
  type Preset,
  type CredentialChanges,
} from '../../shared/settings'
import type { Conversation } from '../../shared/chat'
import type { Database } from '../database'
import type { Preferences } from '../settings'
import type { Conversations } from './conversations'

type Selection = { selected: string; local: string | null }
export function assign(db: Database, id: string, selected: string, local?: Preset) {
  db.run(
    `INSERT INTO story_prompts(conversation,selected,local) VALUES(?,?,?)
    ON CONFLICT(conversation) DO UPDATE SET selected=excluded.selected,local=excluded.local`,
    id,
    selected,
    local ? JSON.stringify(local) : null,
  )
}
export function assignImport(db: Database, info: Conversation) {
  const speaker = (name: string, fallback: string) => name.trim().slice(0, 120) || fallback
  assign(db, info.id, localStory, {
    id: localStory,
    name: 'Imported story',
    user: speaker(info.user, 'You'),
    character: speaker(info.character, 'Companion'),
    persona: '',
    scenario: '',
    greeting: '',
    description: '',
    variables: {},
    blocks: [
      {
        id: 'character',
        kind: 'text',
        title: 'Character',
        enabled: true,
        role: 'system',
        keywords: [],
        content:
          'Continue the existing roleplay as {{char}} with {{user}}. Keep the established setting, tone and relationships. Leave {{user}}’s decisions to them.\n{{description}}\n{{persona}}\n{{scenario}}',
      },
      {
        id: 'history',
        kind: 'history',
        title: 'Conversation',
        enabled: true,
        role: 'user',
        keywords: [],
        content: '',
      },
    ],
  })
}

/** Providers and shared templates are profile settings. Each story selects a template.
 * An imported chat can also keep a private editable preset without filling the shared list. */
export class Stories {
  constructor(
    private chat: Conversations,
    private preferences: Preferences,
  ) {
    if (!this.selection()) this.bind(presetOf(preferences.value))
  }
  private selection() {
    return this.chat.db.get<Selection>(
      'SELECT selected,local FROM story_prompts WHERE conversation=?',
      this.chat.current.id,
    )
  }
  get value() {
    const shared = this.preferences.value
    const row = this.selection()
    if (!row) return shared
    const local = row.local ? presetSchema.parse(JSON.parse(row.local)) : undefined
    const presets = local ? [local, ...shared.presets] : shared.presets
    const presetId = presets.some((p) => p.id === row.selected)
      ? row.selected
      : (local?.id ?? shared.presetId)
    return { ...shared, presetId, presets }
  }
  bind(preset: Preset) {
    this.select(preset, preset.id === localStory ? preset : undefined)
  }
  private select(preset: Preset, local?: Preset, save?: () => void) {
    const { db, current, tree } = this.chat
    db.transaction(() => {
      assign(db, current.id, preset.id, local)
      if (!tree.byId.size)
        db.run(
          'UPDATE conversations SET user=?,character=? WHERE id=?',
          preset.user,
          preset.character,
          current.id,
        )
      save?.()
    })
    if (!tree.byId.size) Object.assign(current, { user: preset.user, character: preset.character })
  }
  save(value: Settings, keys?: CredentialChanges) {
    const local = value.presets.find((p) => p.id === localStory)
    const presets = value.presets.filter((p) => p.id !== localStory)
    if (!presets.length) throw Error('Keep one shared preset')
    if (presets.length > 100) throw Error('Keep up to 100 shared presets')
    if (local && !this.selection()?.local) throw Error('This local prompt belongs to another chat')
    const selected = presetOf(value)
    const previous = this.preferences.value
    const presetId =
      value.presetId !== localStory
        ? value.presetId
        : (presets.find((p) => p.id === previous.presetId)?.id ?? presets[0].id)
    this.select(selected, local, () => this.preferences.save({ ...value, presets, presetId }, keys))
  }
}
