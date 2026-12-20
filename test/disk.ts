import { mkdtempSync, rmSync, mkdirSync, writeFileSync, copyFileSync, existsSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { Database } from '../src/main/database'
import { Conversations } from '../src/main/chat/conversations'

export class Disk {
  readonly dir = mkdtempSync(join(tmpdir(), 'hn-test-'))
  readonly file = join(this.dir, 'test.sqlite')
  db = new Database(this.file)
  chat = new Conversations(this.db)
  restart() {
    this.db.close()
    this.db = new Database(this.file)
    this.chat = new Conversations(this.db)
    return this.chat
  }
  close() {
    this.db.close()
    rmSync(this.dir, { recursive: true, force: true })
  }
}
export async function onDisk(run: (fixture: Disk) => unknown) {
  const disk = new Disk()
  try {
    await run(disk)
  } catch (error) {
    mkdirSync('artifacts/failures', { recursive: true })
    const dir = mkdtempSync('artifacts/failures/test-')
    const name = expect.getState().currentTestName ?? ''
    const rerun = 'pnpm test -t ' + JSON.stringify(name)
    writeFileSync(
      join(dir, 'failure.json'),
      JSON.stringify(
        {
          name,
          rerun,
          error: String(error),
          assertion: (error as { matcherResult?: unknown }).matcherResult,
        },
        null,
        2,
      ),
    )
    for (const suffix of ['', '-wal', '-shm'])
      if (existsSync(disk.file + suffix))
        copyFileSync(disk.file + suffix, join(dir, 'test.sqlite' + suffix))
    process.stderr.write('Evidence ' + dir + '\nRerun ' + rerun + '\n')
    throw error
  } finally {
    disk.close()
  }
}
