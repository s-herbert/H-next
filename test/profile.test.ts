import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { mkdtempSync, realpathSync, writeFileSync, rmSync } from 'node:fs'
import { identity, verifyProfile } from '../src/main/profile'
import { Database } from '../src/main/database'
import { verificationTransport } from '../src/main/verification/fixture'

it('rejects a missing, mismatched or shared profile before startup', () => {
  expect(identity).toEqual({ name: 'H-next', id: 'org.hnext.presence', scheme: 'h-next' })
  const profile = realpathSync(mkdtempSync(join(tmpdir(), 'hn-check-')))
  const env = { HN_PROFILE: profile, HN_SEED: 'fixture' }
  try {
    expect(() => verifyProfile({}, '')).toThrow()
    expect(() => verifyProfile(env, profile)).toThrow()
    writeFileSync(join(profile, 'seed'), 'fixture')
    expect(() => verifyProfile(env, profile + '2')).toThrow()
    expect(() => verifyProfile({ ...env, HN_SEED: 'other' }, profile)).toThrow()
    expect(verifyProfile(env, profile)).toBe(profile)
  } finally {
    rmSync(profile, { recursive: true, force: true })
  }
})
it('only lets a verification request reach the exact temporary provider route', async () => {
  const outbound = jest
    .spyOn(globalThis, 'fetch')
    .mockImplementation(async () => new Response('fixture'))
  try {
    const post = { method: 'POST' }
    const host = 'http://127.0.0.1:49000/v1/chat/completions'
    const isolated = verificationTransport(49000)
    for (const url of [
      host + '/more',
      host.replace('49000', '49001'),
      host.replace('127.0.0.1', 'example.org'),
    ]) {
      await expect(isolated(url, post)).rejects.toThrow('Offline only')
    }
    await expect(verificationTransport()(host, post)).rejects.toThrow('Offline only')
    await expect(isolated(host)).rejects.toThrow('Offline only')
    await expect(
      isolated(host, { ...post, headers: { Authorization: 'fixture' } }),
    ).rejects.toThrow('Offline only')
    expect(outbound).not.toHaveBeenCalled()
    await isolated(host, post)
    expect(outbound).toHaveBeenCalledWith(host, { method: 'POST', redirect: 'error' })
  } finally {
    outbound.mockRestore()
  }
})

it('rolls back a failing nested transaction without dropping earlier state', () => {
  const db = new Database(':memory:')
  try {
    db.transaction(() => {
      db.write('test', { state: 'before' })
      expect(() =>
        db.transaction(() => {
          db.write('test', 'invalid')
          throw Error('failure')
        }),
      ).toThrow('failure')
    })
    expect(db.read('test', null)).toEqual({ state: 'before' })
  } finally {
    db.close()
  }
})
