import { Rpc, type Wire } from '../src/shared/rpc'
test('nested requests, unknown envelopes, stale replies, timeouts and cancellation release both peers', async () => {
  let last: Wire | undefined
  const a: Rpc = new Rpc(
    (w) => {
      last = w
      b.receive(structuredClone(w))
    },
    (_method, args) => Number(args) * 2,
  )
  const b: Rpc = new Rpc(
    (w) => a.receive(structuredClone(w)),
    (name, data, signal) => {
      if (name === 'nested') return b.call('double', data)
      if (name === 'error') throw Error('Plugin exception')
      return new Promise((_, reject) =>
        signal.addEventListener('abort', () => reject(signal.reason), { once: true }),
      )
    },
  )
  expect(await a.call('nested', 12)).toBe(24)
  for (const value of [
    null,
    false,
    {},
    { kind: 'cancel', id: 0 },
    { kind: 'request', method: 2, id: 'bad' },
  ])
    a.receive(value)
  await expect(a.call('error', null)).rejects.toThrow(/Plugin exception/)
  await expect(a.call('stall', null, undefined, 10)).rejects.toThrow(/timed out/)
  const ctrl = new AbortController()
  const request = a.call('stall', null, ctrl.signal)
  const id = last!.id
  await Promise.resolve()
  ctrl.abort()
  await expect(request).rejects.toThrow()
  a.receive({ kind: 'reply', id, data: 'stale' })
  expect(a.outstanding + b.outstanding).toBe(0)
  const failed = a.call('stall', null)
  a.close()
  b.close()
  await expect(failed).rejects.toThrow('closed')
  await expect(b.call('any', null)).rejects.toThrow('closed')
  expect(a.outstanding + b.outstanding).toBe(0)
})
test('request count is capped if the other side stops reading', async () => {
  const peer = new Rpc(() => {})
  const jobs = Array.from({ length: 64 }, () => peer.call('never', null))
  await expect(peer.call('overflow', null)).rejects.toThrow(/Too many/)
  peer.close()
  expect((await Promise.allSettled(jobs)).every((j) => j.status === 'rejected')).toBe(true)
  expect(peer.outstanding).toBe(0)
})
