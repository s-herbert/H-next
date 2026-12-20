import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { mkdtempSync, realpathSync, writeFileSync, rmSync } from 'node:fs'
import { identity, verifyProfile } from '../src/main/profile'
import { Database } from '../src/main/database'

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
