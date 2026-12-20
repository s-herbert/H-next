import { utilityProcess } from 'electron'
import { join } from 'node:path'
import { Rpc } from '../../shared/rpc'
import type { HostFactory } from './runtime'

export const launchHost: HostFactory = (id, handler, lost) => {
  const child = utilityProcess.fork(join(import.meta.dirname, 'plugin-host.js'), [], {
    serviceName: 'H-next plugin · ' + id,
    stdio: 'ignore',
    env: Object.fromEntries(
      ['PATH', 'HOME', 'TMPDIR', 'TEMP', 'LANG', 'SYSTEMROOT'].flatMap((k) =>
        process.env[k] ? [[k, process.env[k]!]] : [],
      ),
    ),
  })
  let closed = false
  const peer = new Rpc((message) => child.postMessage(message), handler)
  child.on('message', peer.receive)
  child.on('error', () => peer.close())
  const ended = new Promise<void>((resolve) => {
    child.once('exit', (code) => {
      peer.close()
      if (!closed) lost('Plugin process exited (' + code + ')')
      closed = true
      resolve()
    })
  })
  return {
    peer,
    async stop() {
      if (closed) return
      closed = true
      peer.close()
      child.kill()
      let timer: ReturnType<typeof setTimeout> | undefined
      await Promise.race([
        ended,
        new Promise<void>((resolve) => {
          timer = setTimeout(resolve, 1000)
        }),
      ])
      clearTimeout(timer)
    },
  }
}
