import { join } from 'node:path'
import { tmpdir } from 'node:os'
import {
  existsSync,
  mkdirSync,
  mkdtempSync,
  rmSync,
  symlinkSync,
  writeFileSync,
  readFileSync,
} from 'node:fs'
import { zipSync } from 'fflate'
import { Packages, inspect } from '../src/main/plugins/bundles'
import {
  manifestSchema,
  compatible,
  preferences,
  version,
  pluginId,
} from '../src/main/plugins/manifest'
import type { Manifest } from '@h/plugin-sdk'
import sample from '../plugins/binaurals/manifest.json'
import sdk from '../packages/plugin-sdk/package.json'

const manifest: Manifest = manifestSchema.parse(sample)
let root: string, folder: string, zip: string, packages: Packages
const bytes = (text: string) => Buffer.from(text)
const files = {
  'manifest.json': bytes(JSON.stringify(manifest)),
  'renderer.mjs': bytes('renderer'),
  'backend.mjs': bytes('backend'),
}
beforeEach(() => {
  root = mkdtempSync(join(tmpdir(), 'hn-install-'))
  folder = join(root, 'files')
  mkdirSync(folder)
  for (const [file, data] of Object.entries(files)) writeFileSync(join(folder, file), data)
  zip = join(root, 'bundle.zip')
  writeFileSync(zip, zipSync(files))
  packages = new Packages(root, join(root, 'missing'))
})
afterEach(() => rmSync(root, { recursive: true, force: true }))

test('ZIP and folder yield identical packaged bytes, preview survives source changes', () => {
  const preview = inspect(folder)
  expect(inspect(zip).offer).toEqual(preview.offer)
  expect(sdk.version).toBe(version)
  expect(preview.offer.compatible).toBe(true)
  expect(compatible({ ...manifest, apiVersion: '^2.0.0' })).toBe(false)
  writeFileSync(join(folder, 'backend.mjs'), 'different')
  expect(inspect(folder).offer.hash).not.toEqual(preview.offer.hash)
  packages.install(preview)
  expect(packages.load(manifest.id).offer).toEqual(preview.offer)
  expect(() => packages.install(preview)).toThrow(/installed/)
  writeFileSync(join(packages.path(manifest.id), 'notes.txt'), 'retain')
  expect(() => packages.remove(manifest.id)).toThrow(/extra files/)
  expect(readFileSync(join(packages.path(manifest.id), 'notes.txt'), 'utf8')).toEqual('retain')
})
test('invalid package and preference values cannot become paths or defaults', () => {
  for (const id of [
    '../escape',
    '/absolute',
    'core',
    'constructor',
    'a\\\\b',
    '__proto__',
    '.',
    '',
  ])
    expect(pluginId.safeParse(id).success).toBe(false)
  for (const patch of [
    { version: '1.x' },
    { apiVersion: 'future' },
    { backend: '../file' },
    { capabilities: ['unknown'] },
    { renderer: undefined },
    {
      settings: [
        { key: 'test', label: 'test', type: 'range', min: 0, max: 1, default: 0.2, step: 0.5 },
      ],
    },
  ]) {
    expect(manifestSchema.safeParse({ ...manifest, ...patch }).success).toBe(false)
  }
  const defaults = preferences(manifest, {})
  expect(
    preferences(manifest, { preset: 'invalid', baseFreq: -20, beatFreq: 0.6, unused: true }),
  ).toEqual(defaults)
  expect(() => preferences(manifest, { ...defaults, baseFreq: 1 }, true)).toThrow()
  expect(() => preferences(manifest, { ...defaults, other: true }, true)).toThrow()
})
test('rejects links, directory traversal, oversized or corrupt inputs, and missing entries', () => {
  const backend = join(folder, 'backend.mjs')
  rmSync(backend)
  symlinkSync(zip, backend)
  expect(() => inspect(folder)).toThrow(/links/)
  writeFileSync(zip, 'not an archive')
  expect(() => inspect(zip)).toThrow()
  const invalid: Record<string, Uint8Array>[] = [
    { '../oops': bytes('x') },
    { '/tmp/a': bytes('escape') },
    { 'backend.mjs': Buffer.alloc(4 * 1024 * 1024 + 1) },
    { 'manifest.json': Buffer.alloc(67000) },
    { 'renderer.mjs': bytes('') },
  ]
  for (const extra of invalid) {
    writeFileSync(zip, zipSync({ ...files, ...extra }))
    expect(() => inspect(zip)).toThrow()
  }
  expect(existsSync(join(root, 'oops'))).toBe(false)
  writeFileSync(zip, zipSync({ 'manifest.json': files['manifest.json'] }))
  expect(() => inspect(zip)).toThrow(/Missing/)
})
