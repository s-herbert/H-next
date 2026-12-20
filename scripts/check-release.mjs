import assert from 'node:assert/strict'
import { existsSync, readFileSync, readdirSync } from 'node:fs'
import { join } from 'node:path'

// Inspect the production artifact without ever launching a personal profile.
// Functional packaged tests use their own, independently built verification app.
const mac = process.platform === 'darwin'
const arch = process.arch === 'x64' ? '' : '-' + process.arch
const platform = mac ? 'mac' : process.platform === 'win32' ? 'win' : 'linux'
const suffix = mac ? '' : '-unpacked'
const dir = join('dist', platform + arch + suffix)
const resources = join(dir, mac ? 'H-next.app/Contents/Resources' : 'resources')
const production = readFileSync(join(resources, 'app.asar'))
for (const marker of [
  'Missing isolated H-next profile',
  'HN_FIXTURE',
  'HN_PROFILE',
  'HN_DEV_URL',
  'loopbackPort',
  'hn:diagnostics',
  'window.__hn',
]) {
  assert(!production.includes(marker), 'Verification code leaked into production — ' + marker)
}
for (const file of [
  'main/index.js',
  'main/import-worker.js',
  'main/plugin-host.js',
  'preload/index.cjs',
  'renderer/index.html',
]) {
  const built = readFileSync(join('out', file))
  assert(built.length && production.includes(built), 'Production archive does not match ' + file)
}
const plugins = join(resources, 'plugins')
const expected = ['binaurals.zip']
assert.deepEqual(readdirSync(plugins).sort(), expected)
for (const name of expected) {
  assert(
    readFileSync(join(plugins, name)).equals(readFileSync(join('artifacts/plugins', name))),
    'Unexpected plugin bytes for ' + name,
  )
}
if (mac) assert(existsSync(join(resources, 'icon.icns')), 'Missing app icon')
console.log('PASS production archive', dir)
