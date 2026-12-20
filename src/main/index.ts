import { app, BrowserWindow, ipcMain, session } from 'electron'
import { join } from 'node:path'
import { mkdirSync } from 'node:fs'
import { pathToFileURL } from 'node:url'
import { identity, verifyProfile } from './profile'
import { Database } from './database'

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
  let db: Database | undefined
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
  app.on('will-quit', () => {
    db?.close()
  })
  void app
    .whenReady()
    .then(async () => {
      const sessionData = session.defaultSession
      sessionData.setPermissionRequestHandler((_wc, _permission, cb) => cb(false))
      sessionData.setPermissionCheckHandler(() => false)
      if (__VERIFY__)
        sessionData.webRequest.onBeforeRequest(
          { urls: ['http://*/*', 'https://*/*', 'ws://*/*', 'wss://*/*'] },
          (_details, cb) => cb({ cancel: true }),
        )
      db = new Database(join(profile, 'presence.sqlite'))
      const visits = db.read('visits', 0) + 1
      db.write('visits', visits)
      const page =
        (!__VERIFY__ && !app.isPackaged && process.env.ELECTRON_RENDERER_URL) ||
        pathToFileURL(join(import.meta.dirname, '../renderer/index.html')).href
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
      ipcMain.handle('hn:read', (event) => {
        if (event.sender !== win?.webContents || event.senderFrame !== win.webContents.mainFrame)
          throw Error('Unknown frame')
        return { name: identity.name, visits }
      })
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
