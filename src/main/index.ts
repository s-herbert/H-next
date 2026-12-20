import { app, BrowserWindow, protocol, session } from 'electron'
import { join } from 'node:path'
import { mkdirSync } from 'node:fs'
import { pathToFileURL } from 'node:url'
import { identity, verifyProfile } from './profile'
import { Application } from './application'
protocol.registerSchemesAsPrivileged([
  {
    scheme: 'hn-module',
    privileges: { standard: true, secure: true, corsEnabled: true, supportFetchAPI: true },
  },
  {
    scheme: 'hn-media',
    privileges: {
      standard: true,
      secure: true,
      supportFetchAPI: true,
      corsEnabled: true,
      stream: true,
    },
  },
])

app.setName(identity.name)
app.setAppUserModelId(identity.id)
const profile = __VERIFY__
  ? verifyProfile(process.env, app.commandLine.getSwitchValue('user-data-dir'))
  : join(app.getPath('appData'), identity.name)
mkdirSync(profile, { recursive: true, mode: 0o700 })
app.setPath('userData', profile)
app.setPath('sessionData', profile)
if (__VERIFY__) {
  if (process.platform === 'darwin') app.setActivationPolicy('accessory')
  app.commandLine.appendSwitch('mute-audio')
  app.commandLine.appendSwitch('disable-background-networking')
}
if (!app.requestSingleInstanceLock()) app.quit()
else {
  let win: BrowserWindow | undefined
  let core: Application | undefined
  let quitting = false
  const focus = () => {
    if (!__VERIFY__ && win) {
      if (win.isMinimized()) win.restore()
      win.show()
      win.focus()
    }
  }
  app.on('second-instance', focus)
  app.on('activate', focus)
  app.on('window-all-closed', () => app.quit())
  app.on('before-quit', (event) => {
    if (!core) return
    event.preventDefault()
    if (quitting) return
    quitting = true
    void core
      .close()
      .catch((error) => console.error('Shutdown failed', error))
      .finally(() => {
        core = undefined
        app.quit()
      })
  })
  app.on('open-url', (event, url) => {
    event.preventDefault()
    if (!__VERIFY__ && url.startsWith(identity.scheme + '://')) focus()
  })
  void app
    .whenReady()
    .then(async () => {
      const sessionData = session.defaultSession
      sessionData.setPermissionRequestHandler((wc, permission, cb, details) => {
        const audio =
          permission === 'media' &&
          'mediaTypes' in details &&
          details.mediaTypes?.length === 1 &&
          details.mediaTypes[0] === 'audio'
        cb(!!audio && wc === win?.webContents && !!core?.micAllowed())
      })
      sessionData.setPermissionCheckHandler(
        (wc, permission) =>
          permission === 'media' && wc === win?.webContents && !!core?.micAllowed(),
      )
      const development = app.isPackaged
        ? undefined
        : __VERIFY__
          ? process.env.HN_DEV_URL
          : process.env.ELECTRON_RENDERER_URL
      if (__VERIFY__ && development && !/^http:\/\/127\.0\.0\.1:\d{1,5}$/.test(development))
        throw Error('Expected isolated dev server')
      if (__VERIFY__)
        sessionData.webRequest.onBeforeRequest(
          { urls: ['http://*/*', 'https://*/*', 'ws://*/*', 'wss://*/*'] },
          (details, cb) =>
            cb({
              cancel:
                !development ||
                new URL(details.url).origin.replace(/^ws:/, 'http:') !== development,
            }),
        )
      const page =
        development || pathToFileURL(join(import.meta.dirname, '../renderer/index.html')).href
      win = new BrowserWindow({
        width: 1360,
        height: 860,
        minWidth: 820,
        minHeight: 560,
        show: false,
        focusable: !__VERIFY__,
        skipTaskbar: __VERIFY__,
        backgroundColor: '#0c0d16',
        title: identity.name,
        autoHideMenuBar: true,
        titleBarStyle: process.platform === 'darwin' ? 'hiddenInset' : 'default',
        trafficLightPosition: { x: 20, y: 23 },
        webPreferences: {
          preload: join(import.meta.dirname, '../preload/index.cjs'),
          sandbox: true,
          contextIsolation: true,
          nodeIntegration: false,
          webSecurity: true,
          backgroundThrottling: !__VERIFY__,
        },
      })
      win.webContents.setWindowOpenHandler(() => ({ action: 'deny' }))
      win.webContents.on('will-navigate', (event) => event.preventDefault())
      core = new Application(win, profile)
      protocol.handle(
        'hn-module',
        (request) => core?.plugins.route(request) ?? new Response(null, { status: 410 }),
      )
      protocol.handle(
        'hn-media',
        (request) => core?.media.route(request) ?? new Response(null, { status: 410 }),
      )
      win.on('closed', () => {
        win = undefined
      })
      if (!__VERIFY__) win.once('ready-to-show', () => win?.show())
      await win.loadURL(page)
    })
    .catch((error) => {
      console.error('Startup failed', error)
      app.exit(1)
    })
}
