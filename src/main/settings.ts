import { createHash } from 'node:crypto'
import {
  defaults,
  settingsSchema,
  type Credential,
  type CredentialChanges,
  type Settings,
} from '../shared/settings'
import type { Database } from './database'

export interface Vault {
  encryptString(text: string): Buffer
  decryptString(bytes: Buffer): string
  isEncryptionAvailable(): boolean
  getSelectedStorageBackend?(): string
}
export function endpoint(base: string) {
  const url = new URL(base)
  if (
    url.username ||
    url.password ||
    url.search ||
    url.hash ||
    (url.protocol !== 'https:' &&
      !(url.protocol === 'http:' && ['localhost', '127.0.0.1', '[::1]'].includes(url.hostname)))
  )
    throw Error(
      'Choose an HTTPS API base or a local HTTP server without credentials or query parameters',
    )
  return url.href.replace(/\/+$/, '')
}
function scope(id: Credential, settings: Settings) {
  if (['elevenlabs', 'gemini-voice', 'deepgram'].includes(id)) return 'credential.' + id
  const profile = settings.profiles.find((p) => 'profile.' + p.id === id)
  if (!profile || profile.protocol === 'demo') throw Error('Unknown credential target')
  const route = profile.protocol + ' ' + endpoint(profile.baseUrl)
  return 'credential.' + id + '.' + createHash('sha256').update(route).digest('hex')
}
export class Preferences {
  value: Settings
  constructor(
    private readonly db: Database,
    private readonly vault: Vault,
  ) {
    this.value = settingsSchema.parse(db.read('settings', defaults))
  }
  get secure() {
    return (
      this.vault.isEncryptionAvailable() &&
      (process.platform !== 'linux' || this.vault.getSelectedStorageBackend?.() !== 'basic_text')
    )
  }
  private keys(settings: Settings): Credential[] {
    return [
      'elevenlabs',
      'gemini-voice',
      'deepgram',
      ...settings.profiles
        .filter((p) => p.protocol !== 'demo')
        .map((p) => ('profile.' + p.id) as Credential),
    ]
  }
  configured() {
    return this.keys(this.value).filter(
      (id) => !!this.db.read<string | null>(scope(id, this.value), null),
    )
  }
  secret(id: Credential) {
    const encrypted = this.db.read<string | null>(scope(id, this.value), null)
    if (!encrypted) return ''
    if (!this.secure) throw Error('Unlock system key storage to use this provider')
    return this.vault.decryptString(Buffer.from(encrypted, 'base64'))
  }
  save(input: unknown, secrets: CredentialChanges = {}) {
    const next = settingsSchema.parse(input)
    for (const profile of next.profiles)
      if (profile.protocol !== 'demo') {
        profile.baseUrl = endpoint(profile.baseUrl)
        if (!profile.model.trim()) throw Error('Choose a model')
      }
    const keep = new Set(this.keys(next).map((id) => scope(id, next)))
    this.db.transaction(() => {
      for (const id of this.keys(this.value)) {
        const old = scope(id, this.value)
        if (!keep.has(old)) this.db.run('DELETE FROM preferences WHERE key=?', old)
      }
      for (const [target, value] of Object.entries(secrets)) {
        if (typeof value !== 'string' || value.length > 8192) throw Error('Invalid credential')
        const key = scope(target as Credential, next)
        if (!value.trim()) this.db.run('DELETE FROM preferences WHERE key=?', key)
        else {
          if (!this.secure) throw Error('Secure key storage unavailable. No key was saved.')
          this.db.write(key, this.vault.encryptString(value.trim()).toString('base64'))
        }
      }
      this.db.write('settings', next)
    })
    this.value = next
  }
}
