import { ingest, type Transfer } from './fileImport'

const send = (message: Transfer) => process.parentPort.postMessage(message)
process.parentPort.once('message', ({ data }) => {
  try {
    const result = ingest(data.database, data.source, (count) => send({ count }))
    send({ result })
  } catch (error) {
    send({ error: error instanceof Error ? error.message : 'Could not import this file' })
  }
})
