import { DatabaseSync } from 'node:sqlite'
import type { PreparedSpeech } from '../../shared/playback'

type Sound = Extract<PreparedSpeech, { kind: 'audio' }>
export class SpeechCache {
  private db: DatabaseSync
  constructor(
    path: string,
    private readonly budget = 96 * 1024 * 1024,
    private readonly limit = 400,
  ) {
    this.db = new DatabaseSync(path)
    this.db.exec(`PRAGMA auto_vacuum=INCREMENTAL;
   CREATE TABLE IF NOT EXISTS clips(
     key TEXT PRIMARY KEY,mime TEXT NOT NULL,bytes BLOB NOT NULL,alignment TEXT,used INTEGER NOT NULL
   ) STRICT;
   CREATE INDEX IF NOT EXISTS by_usage ON clips(used DESC)`)
  }
  get(key: string): Sound | undefined {
    const row = this.db.prepare('SELECT mime,bytes,alignment FROM clips WHERE key=?').get(key)
    if (!row) return
    this.db.prepare('UPDATE clips SET used=? WHERE key=?').run(Date.now(), key)
    return {
      kind: 'audio',
      bytes: row.bytes as Uint8Array,
      mime: String(row.mime),
      alignment: row.alignment ? JSON.parse(String(row.alignment)) : undefined,
    }
  }
  put(key: string, clip: Sound) {
    if (clip.bytes.length > Math.min(this.budget, 16 * 1024 * 1024)) return
    this.db
      .prepare(`INSERT OR REPLACE INTO clips(key,mime,bytes,alignment,used) VALUES(?,?,?,?,?)`)
      .run(
        key,
        clip.mime,
        clip.bytes,
        clip.alignment ? JSON.stringify(clip.alignment) : null,
        Date.now(),
      )
    this.db
      .prepare(
        `DELETE FROM clips WHERE key IN (SELECT key FROM (
     SELECT key,row_number() OVER recent AS n,
       sum(length(bytes)+ifnull(length(alignment),0)) OVER recent AS size
     FROM clips WINDOW recent AS (ORDER BY used DESC,rowid DESC)) WHERE n>? OR size>?)`,
      )
      .run(this.limit, this.budget)
    this.db.exec('PRAGMA incremental_vacuum(100)')
  }
  clear() {
    this.db.exec('DELETE FROM clips; PRAGMA incremental_vacuum')
  }
  close() {
    this.db.close()
  }
}
