import { contextBridge, ipcRenderer, webUtils } from 'electron'
import type { Bridge, Event } from '../shared/bridge'
import type { Wire } from '../shared/rpc'
const bridge: Bridge = {
  pluginsReady: () => ipcRenderer.invoke('hn:plugins-ready'),
  plugin: (action) => ipcRenderer.invoke('hn:plugin', action),
  onPlugin(callback) {
    const handler = (_: Electron.IpcRendererEvent, wire: Wire) => callback(wire)
    ipcRenderer.on('hn:module', handler)
    return () => {
      ipcRenderer.off('hn:module', handler)
    }
  },
  pluginReply: (message) => ipcRenderer.send('hn:module-reply', message),
  read: () => ipcRenderer.invoke('hn:read'),
  act: (action) => ipcRenderer.invoke('hn:act', action),
  list: (offset) => ipcRenderer.invoke('hn:list', offset),
  history: (offset) => ipcRenderer.invoke('hn:history', offset),
  preview: (settings) => ipcRenderer.invoke('hn:preview', settings),
  search: (query) => ipcRenderer.invoke('hn:search', query),
  ack: (id, error) => ipcRenderer.send('hn:ack', { id, error }),
  media: () => ipcRenderer.invoke('hn:media'),
  progress: (state) => ipcRenderer.send('hn:progress', state),
  reply: (data) => ipcRenderer.send('hn:reply', data),
  drop: (files) =>
    ipcRenderer.invoke(
      'hn:drop',
      files.map((file) => webUtils.getPathForFile(file)),
    ),
  subscribe(callback) {
    const handler = (_: Electron.IpcRendererEvent, event: Event) => callback(event)
    ipcRenderer.on('hn:event', handler)
    return () => {
      ipcRenderer.off('hn:event', handler)
    }
  },
  ...(__VERIFY__ ? { diagnostics: () => ipcRenderer.invoke('hn:diagnostics') } : {}),
}
contextBridge.exposeInMainWorld('presence', bridge)
