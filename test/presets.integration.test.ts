import { onDisk } from './disk'
import { setup } from './services'
import { Preferences, type Vault } from '../src/main/settings'
import { Stories } from '../src/main/chat/presets'
import { presetOf, localStory } from '../src/shared/settings'
import { importJsonl, exportJsonl } from '../src/main/chat/sillyTavern'
import { Turns } from '../src/main/generation/turns'

const vault: Vault = {
  isEncryptionAvailable: () => false,
  encryptString: () => {
    throw Error('Unused')
  },
  decryptString: () => {
    throw Error('Unused')
  },
}
it('retains local and shared presets, follows sidequests and keeps imported speaker headers', () =>
  onDisk((d) => {
    const prefs = new Preferences(d.db, vault)
    const stories = new Stories(d.chat, prefs)
    const original = d.chat.current.id
    const saved = structuredClone(stories.value)
    presetOf(saved).character = 'Aria'
    stories.save(saved)
    expect(d.chat.current.character).toBe('Aria')
    importJsonl(d.chat, '{"character_name":"Sol","user_name":"Rae"}\n{"name":"Sol","mes":"Hello"}')
    const imported = d.chat.current.id
    const changed = stories.value
    expect(presetOf(changed)).toMatchObject({ user: 'Rae', character: 'Sol', id: localStory })
    presetOf(changed).description = 'Local character'
    presetOf(changed).overrides = [{ owner: 'unknown', name: 'future_tool', enabled: false }]
    stories.save(changed)
    expect(JSON.stringify(prefs.value)).not.toContain('Local character')
    d.chat.startSidequest('A path')
    expect(presetOf(stories.value)).toMatchObject({ description: 'Local character' })
    d.chat.endSidequest('Return')
    expect(d.chat.current.id).toBe(imported)
    d.chat.open(original)
    expect(presetOf(stories.value).character).toBe('Aria')
    expect(stories.value.presets).toHaveLength(1)
    const reopened = d.restart()
    const resumed = new Stories(reopened, new Preferences(d.db, vault))
    reopened.open(imported)
    expect(presetOf(resumed.value)).toMatchObject({
      description: 'Local character',
      overrides: [{ owner: 'unknown' }],
    })
    const shared = { ...resumed.value, presetId: 'lantern' }
    resumed.save(shared)
    expect(presetOf(resumed.value).character).toBe('Aria')
    expect(JSON.parse(exportJsonl(reopened).text.split('\n')[0])).toMatchObject({
      character_name: 'Sol',
      user_name: 'Rae',
    })
    reopened.open(original)
    expect(resumed.value.presets).toHaveLength(1)
    reopened.removeConversation(imported)
    expect(d.db.get('SELECT * FROM story_prompts WHERE conversation=?', imported)).toBeUndefined()
  }))
it('scopes action rules to an owner and rejects unadvertised calls', () =>
  onDisk(async (disk) => {
    const s = setup(disk)
    const p = presetOf(s.settings)
    p.overrides = [
      { name: 'echo', owner: 'other', enabled: false },
      { name: 'echo', owner: 'fixture', enabled: true, description: 'A custom instruction' },
    ]
    s.model.scripts.push(
      { chunks: ['One'] },
      { chunks: ['Two'], toolCalls: [{ id: 'attempt', name: 'echo', args: {} }] },
    )
    await s.turns.run({ type: 'send', text: 'Test' })
    expect(s.model.offered[0]).toMatchObject([
      { name: 'echo', description: 'A custom instruction' },
    ])
    p.overrides[1].enabled = false
    await s.turns.run({ type: 'send', text: 'Again' })
    expect(s.model.offered[1]).toEqual([])
    expect(disk.chat.tree.children(s.active().id)[0].status).toBe('skipped')
    expect(s.actions).toEqual([])
    await s.close()
  }))
it('the next model round sees updated context after a tool and retains the same branch', () =>
  onDisk(async (disk) => {
    const s = setup(disk)
    presetOf(s.settings).blocks.unshift({
      id: 'state',
      title: 'State',
      kind: 'text',
      role: 'system',
      enabled: true,
      keywords: [],
      content: 'Current {{example.value}}',
    })
    const turns = new Turns({
      chat: s.chat,
      model: s.model,
      lane: s.lane,
      tools: s.tools,
      event: () => {},
      settings: () => s.settings,
      variables: async () => ({ 'example.value': s.actions.length ? 'on' : 'off' }),
    })
    s.model.scripts.push(
      { chunks: [], toolCalls: [{ id: 'e', name: 'echo', args: { label: 'ok' } }] },
      { chunks: ['reply'] },
    )
    await turns.run({ type: 'send', text: 'hello' })
    expect(s.model.requests.map((r) => r[0].content)).toEqual(['Current off', 'Current on'])
    expect(s.model.requests[1].filter((m) => m.content === 'hello')).toHaveLength(1)
    expect(s.model.requests[1].at(-1)).toMatchObject({
      content: 'ok',
      toolResult: { toolName: 'echo' },
    })
    await s.close()
  }))
