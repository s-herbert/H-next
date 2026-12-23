declare const __VERIFY__: boolean
interface Window {
  __hn?: Record<string, unknown>
  presence: import('./shared/bridge').Bridge
}
