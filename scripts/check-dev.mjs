import { resolveConfig } from 'electron-vite'
import { createServer } from 'vite'
import { writeFileSync } from 'node:fs'

const { config } = await resolveConfig({ mode: 'verification' }, 'serve', 'development')
const renderer = config?.renderer
if (!renderer) throw Error('Missing renderer config')
const server = await createServer({
  ...renderer,
  server: { ...renderer.server, host: '127.0.0.1', port: 0, strictPort: true, open: false },
})
let sockets = 0
server.ws.on('connection', () => {
  sockets++
})
try {
  await server.listen()
  const { address, port } = server.httpServer.address()
  if (address !== '127.0.0.1') throw Error('Expected loopback server')
  const url = 'http://127.0.0.1:' + port
  process.env.HN_DEV_URL = url
  writeFileSync('artifacts/dev-index.html', await (await fetch(url)).text())
  if (process.argv.length === 2) process.argv.push('startup')
  await import('./electron.mjs')
  if (!sockets) throw Error('The development UI never connected to the Vite refresh server')
  console.log('Refresh connections', sockets)
} finally {
  await server.close()
}
