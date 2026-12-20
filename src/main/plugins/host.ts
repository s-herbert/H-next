import { serveBackend } from './backend'

const port = process.parentPort
const peer = serveBackend(
  (message) => port.postMessage(message),
  async (url) => (await import(/* @vite-ignore */ url)).activate,
)
port.on('message', (event) => peer.receive(event.data))
