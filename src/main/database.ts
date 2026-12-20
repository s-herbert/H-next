import { DatabaseSync, type StatementSync, type SQLInputValue } from 'node:sqlite'

import { chatSchema } from './chat/schema'
const schema = [
  `CREATE TABLE preferences(key TEXT PRIMARY KEY,value TEXT NOT NULL CHECK(json_valid(value))) STRICT;`,
  chatSchema,
  `CREATE TABLE images(id TEXT PRIMARY KEY,mime TEXT NOT NULL,bytes BLOB NOT NULL) STRICT;`,
  `CREATE TABLE story_prompts(
    conversation TEXT PRIMARY KEY REFERENCES conversations(id) ON DELETE CASCADE,
    selected TEXT NOT NULL,
    local TEXT CHECK(local IS NULL OR json_valid(local))
  ) STRICT;`,
  `CREATE INDEX attachments ON messages(json_extract(image,'$.id')) WHERE image IS NOT NULL;
  CREATE TRIGGER release_attachment AFTER DELETE ON messages WHEN old.image IS NOT NULL BEGIN
    DELETE FROM images WHERE id=json_extract(old.image,'$.id')
    AND NOT EXISTS (SELECT 1 FROM messages WHERE image IS NOT NULL AND json_extract(image,'$.id')=images.id);
  END;`,
  `ALTER TABLE sidequests ADD COLUMN phases INTEGER CHECK(phases>0);
   ALTER TABLE sidequests ADD COLUMN total_msgs INTEGER CHECK(total_msgs>0);`,
]

export class Database {
  readonly connection: DatabaseSync
  private cache = new Map<string, StatementSync>()
  private depth = 0
  constructor(path: string) {
    this.connection = new DatabaseSync(path)
    try {
      this.connection.exec(
        'PRAGMA busy_timeout=5000; PRAGMA journal_mode=WAL; PRAGMA foreign_keys=ON; PRAGMA synchronous=NORMAL;',
      )
      const current = this.get<{ user_version: number }>('PRAGMA user_version')!.user_version
      if (current > schema.length) throw new Error('This profile requires a newer H-next version')
      for (let i = current; i < schema.length; i++) {
        this.transaction(() => {
          this.connection.exec(schema[i])
          this.connection.exec('PRAGMA user_version=' + (i + 1))
        })
      }
    } catch (error) {
      this.connection.close()
      throw error
    }
  }
  private prepare(sql: string) {
    let s = this.cache.get(sql)
    if (!s) {
      s = this.connection.prepare(sql)
      if (this.cache.size >= 180) this.cache.delete(this.cache.keys().next().value!)
      this.cache.set(sql, s)
    }
    return s
  }
  get<T>(sql: string, ...args: SQLInputValue[]): T | undefined {
    return this.prepare(sql).get(...args) as T | undefined
  }
  all<T>(sql: string, ...args: SQLInputValue[]): T[] {
    return this.prepare(sql).all(...args) as T[]
  }
  run(sql: string, ...args: SQLInputValue[]) {
    return this.prepare(sql).run(...args)
  }
  transaction<T>(fn: () => T): T {
    const marker = 'nested_' + this.depth
    const nested = this.depth > 0
    this.connection.exec(nested ? 'SAVEPOINT ' + marker : 'BEGIN IMMEDIATE')
    this.depth++
    try {
      const out = fn()
      if (out instanceof Promise) throw new TypeError('SQLite transactions must be synchronous')
      this.connection.exec(nested ? 'RELEASE ' + marker : 'COMMIT')
      return out
    } catch (error) {
      this.connection.exec(nested ? 'ROLLBACK TO ' + marker + '; RELEASE ' + marker : 'ROLLBACK')
      throw error
    } finally {
      this.depth--
    }
  }
  read<T>(key: string, fallback: T): T {
    const row = this.get<{ value: string }>('SELECT value FROM preferences WHERE key=?', key)
    return row ? (JSON.parse(row.value) as T) : fallback
  }
  write(key: string, value: unknown) {
    this.run(
      'INSERT INTO preferences(key,value) VALUES (?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value',
      key,
      JSON.stringify(value),
    )
  }
  close() {
    this.cache.clear()
    this.connection.close()
  }
}
