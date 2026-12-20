import { utilityProcess } from 'electron'
import { join } from 'node:path'
import type { FileReport, Transfer } from './fileImport'

export function importFile(
  profile: string,
  source: string,
  signal: AbortSignal,
  progress: (n: number) => void,
) {
  return new Promise<FileReport>((resolve, reject) => {
    signal.throwIfAborted()
    const child = utilityProcess.fork(join(import.meta.dirname, 'import-worker.js'), [], {
      serviceName: 'H-next JSONL import',
      stdio: 'ignore',
      env: {},
    })
    let result: FileReport | undefined, error: string | undefined
    const cancel = () => {
      child.kill()
    }
    signal.addEventListener('abort', cancel, { once: true })
    child.once('spawn', () => {
      if (signal.aborted) cancel()
    })
    child.on('message', (message: Transfer) => {
      if ('count' in message) {
        if (!signal.aborted) progress(message.count)
        return
      }
      if ('result' in message) result = message.result
      else error = message.error
      child.kill()
    })
    child.on('error', () => {
      error = 'Import worker stopped unexpectedly'
    })
    child.once('exit', () => {
      signal.removeEventListener('abort', cancel)
      if (result) resolve(result)
      else reject(signal.aborted ? signal.reason : Error(error ?? 'Import worker exited early'))
    })
    child.postMessage({ source, database: join(profile, 'presence.sqlite') })
  })
}
