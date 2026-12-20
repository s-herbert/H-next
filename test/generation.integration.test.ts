import { onDisk } from './disk'
import { setup } from './services'
import { Preferences, type Vault } from '../src/main/settings'
import { defaults } from '../src/shared/settings'
import { expand } from '../src/main/generation/prompt'

it('prevents rejected prefixes from reaching the screen, disk or speech', () =>
  onDisk(async (disk) => {
    const s = setup(disk)
    s.settings.rejectionPrefixes = ['blocked text']
    s.settings.speech.auto = true
    s.model.scripts.push({ chunks: ['  BLO', 'cked', ' text example'] })
    await expect(s.turns.run({ type: 'send', text: 'question' })).rejects.toThrow('blocked opening')
    expect(s.actions).toHaveLength(0)
    expect(s.events.some((e) => e.kind === 'delta')).toBe(false)
    expect(disk.restart().active).toMatchObject({ content: '', status: 'failed' })
  }))
it('preserves a partial continuation, tool result and literal arguments on disk', () =>
  onDisk(async (disk) => {
    const s = setup(disk)
    const args = { label: 'ok', file_name: 'one', fileName: 'two' }
    s.model.scripts.push(
      { chunks: [], toolCalls: [{ name: 'echo', id: 'c', args }] },
      { chunks: ['prefix'], error: 'offline' },
    )
    await expect(s.turns.run({ type: 'send', text: 'go' })).rejects.toThrow('offline')
    const chat = disk.restart()
    expect(chat.active).toMatchObject({
      content: 'prefix',
      status: 'failed',
      toolCalls: [{ args }],
    })
    expect(chat.history(undefined, true).at(-1)?.content).toBe('ok')
  }))
it('branches an edited user message without changing the original request', () =>
  onDisk(async (d) => {
    const s = setup(d)
    s.model.scripts.push({ chunks: ['one'] }, { chunks: ['two'] })
    await s.turns.run({ type: 'send', text: 'old' })
    const original = s.active()
    await s.turns.run({ type: 'rewrite', id: original.parentMessageId!, text: 'new' })
    expect(s.model.requests.at(-1)).toEqual([{ role: 'user', content: 'new' }])
    expect(d.chat.history(original.id).map((m) => m.content)).toEqual(['old', 'one'])
    expect(d.chat.history().map((m) => m.content)).toEqual(['new', 'two'])
  }))
it('expands variables once, preserves unresolved tokens and adds conditional blocks in order', () =>
  onDisk(async (disk) => {
    expect(expand('{{unknown}} {{var}}', { var: '{{var}}' })).toBe('{{unknown}} {{var}}')
    const s = setup(disk)
    const p = s.settings.presets[0]
    const block = {
      id: 'post',
      title: 'After',
      kind: 'text' as const,
      enabled: true,
      role: 'system' as const,
      keywords: ['bell'],
      content: 'A {{char}}',
    }
    p.blocks.push(block, { ...block, id: 'silent', keywords: ['unused'] })
    s.model.scripts.push({ chunks: ['Ding'] })
    await s.turns.run({ type: 'send', text: 'Ring the BELL' })
    expect(s.model.requests[0].map((m) => m.content)).toEqual(['Ring the BELL', 'A Mara'])
  }))
it('binds credentials to endpoint and protocol, removes stale secrets and never falls back to plaintext', () =>
  onDisk(({ db }) => {
    const vault: Vault = {
      isEncryptionAvailable: () => true,
      encryptString: (x) => Buffer.from('test-' + x),
      decryptString: (b) => b.toString().slice(5),
    }
    const p = new Preferences(db, vault)
    p.save(defaults, { 'profile.openai': 'synthetic-secret' })
    expect(p.secret('profile.openai')).toBe('synthetic-secret')
    expect(JSON.stringify(p.value)).not.toContain('synthetic-secret')
    const changed = structuredClone(p.value)
    changed.profiles.find((entry) => entry.id === 'openai')!.baseUrl = 'https://example.test/v1'
    p.save(changed)
    expect(p.secret('profile.openai')).toBe('')
    p.save(defaults)
    expect(p.secret('profile.openai')).toBe('')
    vault.isEncryptionAvailable = () => false
    expect(() => p.save(defaults, { 'profile.openai': 'example' })).toThrow('unavailable')
    expect(p.configured()).toEqual([])
    changed.profiles[2].baseUrl = 'http://example.test'
    expect(() => p.save(changed)).toThrow('HTTPS')
  }))

it('keeps the original request through tool continuations even with a one-message window', () =>
  onDisk(async (disk) => {
    const s = setup(disk)
    for (const p of s.settings.profiles) p.contextMessages = 1
    const call = { name: 'echo', id: 'c', args: { label: 'heard' } }
    s.model.scripts.push(
      { chunks: [], toolCalls: [call] },
      { chunks: ['Ready.'] },
      { chunks: ['Another.'] },
      { chunks: [], toolCalls: [call] },
      { chunks: ['Answered.'] },
    )
    await s.turns.run({ type: 'continue' })
    const cue = { role: 'user', content: 'Continue the scene from here.' }
    expect(s.model.requests[0]).toEqual([cue])
    expect(s.model.requests[1]).toMatchObject([
      cue,
      { role: 'assistant', toolCalls: [call] },
      { content: 'heard' },
    ])
    await s.turns.run({ type: 'retry', id: s.active().id })
    expect(s.model.requests[2]).toEqual([cue])
    await s.turns.run({ type: 'send', text: 'answer this' })
    expect(s.model.requests.at(-1)?.map((m) => m.content)).toEqual(['answer this', '', 'heard'])
    expect(disk.chat.history().map((m) => m.content)).toEqual([
      'Another.',
      'answer this',
      'Answered.',
    ])
  }))
