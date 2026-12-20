import { contextBridge, ipcRenderer } from 'electron'
import type { Bridge } from '../shared/bridge'
const bridge: Bridge = {
  read: () => ipcRenderer.invoke('hn:read'),
}
contextBridge.exposeInMainWorld('presence', bridge)
