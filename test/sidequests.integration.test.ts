import { setup } from './services'
import { onDisk } from './disk'
import { Media } from '../src/main/media/store'
import { builtins } from '../src/main/media/tools'
import { questVariables } from '../src/main/generation/prompt'

it('opens an accepted sidequest after a failed follow-up and retains plan, parent and partial reply on relaunch', () =>
  onDisk(async (disk) => {
    const s = setup(disk)
    const media = new Media(disk.db, () => {})
    const tool = builtins(media, s.settings).find((t) => t.name === 'start_sidequest')!
    s.tools.register(tool)
    const args = { name: 'Echo', phases: 3, totalMsgs: 22 }
    const before = disk.chat.current.id
    s.model.scripts.push(
      { chunks: [], toolCalls: [{ id: 'call', name: tool.name, args }] },
      { chunks: ['Follow me…'], error: 'Interrupted' },
    )
    await s.turns.run({ type: 'send', text: 'Take me there.' })
    expect(s.events).toContainEqual({ kind: 'error', text: 'Interrupted' })
    media.close()
    const chat = disk.restart()
    expect(chat.sidequest).toMatchObject({ ...args, origin: before })
    expect(questVariables(chat.sidequest)).toMatchObject({
      'sq.name': 'Echo',
      'sq.phases': '3',
      'sq.totalMsgs': '22',
    })
    expect(chat.context(null).map((m) => m.role)).toEqual(['user', 'assistant', 'tool'])
    const link = chat.sidequest!
    chat.open(link.origin)
    expect(chat.active).toMatchObject({ id: link.anchor, status: 'failed', content: 'Follow me…' })
    expect(chat.history(undefined, true).at(-1)).toMatchObject({
      status: 'complete',
      toolName: 'start_sidequest',
    })
    expect(questVariables(chat.sidequest)).not.toHaveProperty('sq.name')
  }))
it('malformed phase counts do not navigate, and a stopped follow-up stays on its parent', () =>
  onDisk(async (disk) => {
    const s = setup(disk),
      media = new Media(disk.db, () => {})
    const tool = builtins(media, s.settings).find((t) => t.name === 'start_sidequest')!
    s.tools.register(tool)
    const call = { id: 'sq', name: tool.name, args: { name: 'Trip' } }
    s.model.scripts.push(
      { chunks: [], toolCalls: [{ ...call, args: { ...call.args, phases: 1.2 } }] },
      { chunks: ['What should we do?'] },
      { chunks: [], toolCalls: [call] },
      { chunks: ['Go'], abortAfterFirst: true },
    )
    await s.turns.run({ type: 'send', text: 'Go' })
    expect(disk.chat.list()).toHaveLength(1)
    expect(disk.chat.history(undefined, true).at(-1)?.status).toBe('failed')
    await s.turns.run({ type: 'send', text: 'Try again' })
    expect(disk.chat.list()).toHaveLength(1)
    expect(s.active().status).toBe('cancelled')
    media.close()
  }))
