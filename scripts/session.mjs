import { verificationApp } from './packaged.mjs'
import { _electron as electron } from 'playwright'
import {
  realpathSync,
  mkdtempSync,
  mkdirSync,
  writeFileSync,
  readFileSync,
  copyFileSync,
  rmSync,
  existsSync,
} from 'node:fs'
import { join, resolve } from 'node:path'
import { tmpdir } from 'node:os'
import assert from 'node:assert/strict'

export async function session(scenario, workflow) {
  const seed = process.env.HN_SEED ?? scenario + '-01'
  assert.match(seed, /^[a-zA-Z0-9_-]{1,64}$/)
  const packaged = process.env.HN_PACKAGED === '1'
  const main = resolve('.verification/main/index.js')
  assert(
    readFileSync(main, 'utf8').includes('Missing isolated H-next profile'),
    'Build with pnpm build:e2e first',
  )
  const root = resolve('artifacts/e2e')
  mkdirSync(root, { recursive: true })
  const dir = mkdtempSync(join(root, seed + '-'))
  const profile = realpathSync(mkdtempSync(join(tmpdir(), 'hn-check-')))
  writeFileSync(join(profile, 'seed'), seed)
  const rerun =
    'HN_SEED=' +
    seed +
    ' pnpm ' +
    (packaged ? 'test:packaged' : process.env.HN_DEV_URL ? 'test:dev' : 'test:e2e') +
    ' ' +
    scenario
  console.log('Evidence', dir)
  const env = Object.fromEntries(
    [
      'PATH',
      'LANG',
      'USER',
      'TMPDIR',
      'TMP',
      'TEMP',
      'DISPLAY',
      'XAUTHORITY',
      'XDG_RUNTIME_DIR',
      'WAYLAND_DISPLAY',
      'SystemRoot',
    ]
      .filter((k) => process.env[k])
      .map((k) => [k, process.env[k]]),
  )
  async function launch(name, fixture, run) {
    const path = (ext) => join(dir, name + '.' + ext)
    const errors = []
    const logs = []
    writeFileSync(path('fixture.json'), JSON.stringify({ seed, rerun, fixture }, null, 2))
    let app,
      page,
      tracing = false,
      failed = false
    try {
      app = await electron.launch({
        executablePath: packaged ? verificationApp() : undefined,
        args: [...(packaged ? [] : [main]), '--user-data-dir=' + profile],
        timeout: 30000,
        env: {
          ...env,
          HOME: profile,
          APPDATA: profile,
          LOCALAPPDATA: profile,
          HN_PROFILE: profile,
          HN_SEED: seed,
          HN_FIXTURE: JSON.stringify(fixture),
          ...(process.env.HN_DEV_URL ? { HN_DEV_URL: process.env.HN_DEV_URL } : {}),
        },
      })
      app.on('console', (msg) => logs.push('main ' + msg.text()))
      page = await app.firstWindow({ timeout: 12000 })
      const paths = await app.evaluate(({ app }) => [
        app.getName(),
        app.getPath('userData'),
        app.getPath('sessionData'),
        app.isPackaged,
      ])
      assert.deepEqual(paths, ['H-next', profile, profile, packaged])
      await app.context().tracing.start({ screenshots: true, snapshots: true, sources: true })
      tracing = true
      page.setDefaultTimeout(9000)
      page.on('console', (msg) => logs.push('renderer ' + msg.text()))
      page.on('pageerror', (error) => errors.push(String(error)))
      await run(page, app, path)
      const windows = await app.evaluate(({ BrowserWindow }) =>
        BrowserWindow.getAllWindows().map((w) => [w.isVisible(), w.isFocused(), w.isFocusable()]),
      )
      assert.deepEqual(windows, [[false, false, false]])
      assert.deepEqual(errors, [])
      writeFileSync(path('result.json'), JSON.stringify({ paths, windows, errors }, null, 2))
    } catch (error) {
      failed = true
      console.error('Rerun', rerun)
      if (page && !page.isClosed()) {
        await page.screenshot({ path: path('png'), timeout: 3000 }).catch(() => {})
        logs.push(
          await page
            .evaluate(() =>
              JSON.stringify({
                text: document.body.innerText.slice(0, 1200),
                diagnostics: window.__hn,
              }),
            )
            .catch(() => ''),
        )
      }
      writeFileSync(
        path('failure.json'),
        JSON.stringify(
          {
            seed,
            rerun,
            errors,
            logs,
            error: String(error),
            expected: error.expected,
            actual: error.actual,
          },
          null,
          2,
        ),
      )
      throw error
    } finally {
      try {
        if (tracing) await app.context().tracing.stop({ path: path('zip') })
      } finally {
        await app?.close()
        writeFileSync(path('log'), logs.join('\n'))
        if (failed && existsSync(join(profile, 'presence.sqlite')))
          copyFileSync(join(profile, 'presence.sqlite'), path('sqlite'))
      }
    }
  }
  try {
    await workflow({ dir, profile, launch })
    console.log('PASS', scenario)
    return dir
  } finally {
    rmSync(profile, { recursive: true, force: true })
  }
}
