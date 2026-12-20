import { resolve, join } from 'node:path'
import { existsSync, readFileSync, readdirSync } from 'node:fs'
import assert from 'node:assert/strict'

export function verificationApp() {
  const root = resolve('artifacts/packaged')
  const name = 'H-next Verification'
  const mac = process.platform === 'darwin'
  const suffix = process.platform === 'win32' ? '.exe' : ''
  const entries = readdirSync(root, { withFileTypes: true })
    .filter((x) => x.isDirectory())
    .map((x) => join(root, x.name))
  for (const dir of entries) {
    const executable = mac
      ? join(dir, name + '.app/Contents/MacOS', name)
      : join(dir, name + suffix)
    if (!existsSync(executable)) continue
    const resources = mac ? join(dir, name + '.app/Contents/Resources') : join(dir, 'resources')
    const archive = readFileSync(join(resources, 'app.asar'))
    assert(
      archive.includes('Missing isolated H-next profile') && archive.includes('HN_FIXTURE'),
      'Refusing to launch an ordinary build',
    )
    assert(
      readFileSync('artifacts/plugins/binaurals.zip').equals(
        readFileSync(join(resources, 'plugins/binaurals.zip')),
      ),
    )
    return executable
  }
  throw Error('Build the hidden verification app first')
}
