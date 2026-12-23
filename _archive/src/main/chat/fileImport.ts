import { openSync, closeSync, readSync, fstatSync } from 'node:fs'
import { basename } from 'node:path'
import { Database } from '../database'
import { Repository } from './repository'
import { assignImport } from './presets'
import { translate } from './sillyTavern'

const maxBytes = 100 * 1024 * 1024
function* rows(fd: number) {
  const chunk = Buffer.allocUnsafe(64 * 1024)
  const decoder = new TextDecoder('utf8', { fatal: true })
  let partial = '',
    read = 0
  for (;;) {
    const count = readSync(fd, chunk, 0, chunk.length, null)
    if (!count) break
    read += count
    if (read > maxBytes) throw Error('Choose a JSONL file up to 100 MiB')
    const decoded = decoder.decode(chunk.subarray(0, count), { stream: true })
    let start = 0
    for (let next; (next = decoded.indexOf('\n', start)) >= 0; ) {
      yield partial + decoded.slice(start, next)
      partial = ''
      start = next + 1
    }
    partial += decoded.slice(start)
  }
  yield partial + decoder.decode()
}

/** A separate connection writes an entire new conversation in one transaction.
 * The active chat pointer changes only in the UI process after a valid commit. */
export function ingest(database: string, source: string, progress: (count: number) => void) {
  const fd = openSync(source, 'r')
  try {
    const file = fstatSync(fd)
    if (!file.isFile() || file.size > maxBytes) throw Error('Choose a JSONL file up to 100 MiB')
    const db = new Database(database)
    try {
      const repo = new Repository(db)
      return db.transaction(() => {
        let entries = 0
        const { info, report } = translate(
          rows(fd),
          basename(source, '.jsonl'),
          (chat, message) => {
            if (!entries) repo.insertConversation(chat)
            repo.insert(chat.id, message)
            if (++entries % 1000 === 0) progress(entries)
          },
        )
        db.run(
          'UPDATE conversations SET user=?,character=?,active_id=? WHERE id=?',
          info.user,
          info.character,
          info.activeId!,
          info.id,
        )
        assignImport(db, info)
        return { id: info.id, ...report }
      })
    } finally {
      db.close()
    }
  } finally {
    closeSync(fd)
  }
}
export type FileReport = ReturnType<typeof ingest>
export type Transfer = { count: number } | { error: string } | { result: FileReport }
