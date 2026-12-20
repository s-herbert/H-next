import { readFileSync, realpathSync, lstatSync } from 'node:fs'
import { basename, dirname, join } from 'node:path'
import { tmpdir } from 'node:os'

export const identity = { name: 'H-next', id: 'org.hnext.presence', scheme: 'h-next' } as const

export function verifyProfile(env: NodeJS.ProcessEnv, commandPath: string) {
  const path = env.HN_PROFILE
  const seed = env.HN_SEED
  if (
    !path ||
    !seed ||
    !/^[a-zA-Z0-9_-]{1,64}$/.test(seed) ||
    path !== commandPath ||
    dirname(path) !== realpathSync(tmpdir()) ||
    !/^hn-check-[a-zA-Z0-9]{6}$/.test(basename(path)) ||
    realpathSync(path) !== path ||
    !lstatSync(join(path, 'seed')).isFile() ||
    readFileSync(join(path, 'seed'), 'utf8') !== seed
  )
    throw new Error('Missing isolated H-next profile')
  return path
}
