import { createHash } from 'node:crypto'
import {
  lstatSync,
  existsSync,
  readFileSync,
  readdirSync,
  mkdirSync,
  renameSync,
  mkdtempSync,
  rmSync,
  writeFileSync,
} from 'node:fs'
import { join } from 'node:path'
import { unzipSync } from 'fflate'
import { compatible, manifestSchema, pluginId } from './manifest'
import type { Offer } from '../../shared/plugins'

const limit = 4 * 1024 * 1024
const names = ['manifest.json', 'backend.mjs', 'renderer.mjs']
type Contents = Record<string, Uint8Array>
export type Bundle = { offer: Offer; files: Contents }
const encoder = new TextDecoder('utf-8', { fatal: true })
function check(name: string, size: number) {
  if (!names.includes(name))
    throw Error(
      'Expected only manifest.json, backend.mjs and optional renderer.mjs in the package root',
    )
  if (size < 1 || size > limit || (name === 'manifest.json' && size > 65536))
    throw Error('Invalid plugin file size')
}
function archive(input: Buffer) {
  const seen = new Map<string, number>()
  let total = 0
  const files = unzipSync(input, {
    filter: (entry) => {
      const { name, originalSize, attrs } = entry
      check(name, originalSize)
      if (seen.has(name) || (attrs ?? 0) >>> 28 === 10) throw Error('Duplicate file or link')
      total += originalSize
      if (total > limit) throw Error('Expanded package exceeds 4 MiB')
      seen.set(name, originalSize)
      return true
    },
  })
  for (const [name, size] of seen)
    if (files[name]?.length !== size) throw Error('Invalid ZIP file size')
  return files
}
function directory(path: string) {
  if (!lstatSync(path).isDirectory()) throw Error('Expected a plugin folder without links')
  return readdirSync(path).filter((f) => f !== '.DS_Store')
}
function folder(path: string): Contents {
  const files: Contents = {}
  let total = 0
  for (const name of directory(path)) {
    const file = join(path, name),
      info = lstatSync(file)
    if (!info.isFile()) throw Error('Plugin folders cannot contain links or subfolders')
    check(name, info.size)
    total += info.size
    if (total > limit) throw Error('Package exceeds 4 MiB')
    files[name] = readFileSync(file)
  }
  return files
}

/** Never extract user-controlled paths. Preview and installation use the identical validated bytes. */
export function inspect(path: string, bundled = false): Bundle {
  const info = lstatSync(path)
  if (!info.isDirectory() && (!info.isFile() || info.size > limit))
    throw Error('Select a plugin folder or ZIP up to 4 MiB')
  const files = info.isDirectory() ? folder(path) : archive(readFileSync(path))
  const raw = files['manifest.json']
  if (!raw || !files['backend.mjs']) throw Error('Missing plugin manifest or backend')
  const parsed = manifestSchema.safeParse(JSON.parse(encoder.decode(raw)))
  if (!parsed.success)
    throw Error(
      'Invalid manifest — ' +
        parsed.error.issues[0].path.join('.') +
        ' ' +
        parsed.error.issues[0].message,
    )
  const manifest = parsed.data
  if (!!manifest.renderer !== !!files['renderer.mjs'])
    throw Error('Renderer must match the manifest')
  const hash = createHash('sha256')
  for (const name of names) {
    if (!files[name]) continue
    encoder.decode(files[name])
    hash.update(name + '#' + files[name].length + '#').update(files[name])
  }
  return {
    files,
    offer: { hash: hash.digest('hex'), manifest, compatible: compatible(manifest), bundled },
  }
}

export class Packages {
  readonly root: string
  constructor(
    profile: string,
    readonly bundled: string,
  ) {
    this.root = join(profile, 'plugins')
    mkdirSync(this.root, { recursive: true, mode: 0o700 })
    if (!lstatSync(this.root).isDirectory()) throw Error('Expected a local plugins directory')
  }
  offers() {
    return existsSync(this.bundled)
      ? directory(this.bundled)
          .filter((x) => x.endsWith('.zip'))
          .map((x) => join(this.bundled, x))
      : []
  }
  installed() {
    return directory(this.root).filter((s) => !s.startsWith('.'))
  }
  path(id: string) {
    return join(this.root, pluginId.parse(id))
  }
  load(id: string) {
    const path = this.path(id)
    if (!lstatSync(path).isDirectory()) throw Error('Expected an installed plugin folder')
    const bundle = inspect(path)
    if (bundle.offer.manifest.id !== id) throw Error('Plugin identifier changed')
    return bundle
  }
  install(bundle: Bundle) {
    const { offer, files } = bundle
    const path = this.path(offer.manifest.id)
    if (existsSync(path)) throw Error('Remove the installed version first')
    const stage = mkdtempSync(join(this.root, '.install-'))
    try {
      for (const name of names)
        if (files[name]) writeFileSync(join(stage, name), files[name], { flag: 'wx', mode: 0o600 })
      renameSync(stage, path)
    } catch (e) {
      rmSync(stage, { recursive: true, force: true })
      throw e
    }
  }
  remove(id: string) {
    const path = this.path(id)
    if (directory(path).some((name) => !names.includes(name)))
      throw Error('Move extra files out of the plugin folder first')
    for (const name of names) {
      const file = join(path, name)
      if (existsSync(file) && !lstatSync(file).isFile()) throw Error('Unexpected plugin file')
    }
    rmSync(path, { recursive: true })
  }
}
