export type Wire =
  | { kind: 'request'; id: string; method: string; data: unknown }
  | { kind: 'reply'; id: string; data?: unknown; error?: string }
  | { kind: 'cancel'; id: string }
type Handler = (method: string, data: unknown, signal: AbortSignal) => unknown
type Pending = (error: Error | undefined, data?: unknown) => void
export const reason = (error: unknown) =>
  error instanceof Error && error.message ? error.message : String(error || 'Request failed')
const closed = () => Error('Plugin connection closed')
function isWire(value: unknown): value is Wire {
  if (!value || typeof value !== 'object') return false
  const v = value as Partial<Wire>
  if (typeof v.id !== 'string' || !v.id || v.id.length > 80) return false
  switch (v.kind) {
    case 'request':
      return typeof v.method === 'string' && v.method.length <= 80
    case 'reply':
      return v.error === undefined || typeof v.error === 'string'
    case 'cancel':
      return true
    default:
      return false
  }
}
/** Both peers can initiate a request. No callbacks, native handles, or domain objects cross IPC. */
export class Rpc {
  private pending = new Map<string, Pending>()
  private incoming = new Map<string, AbortController>()
  private stopped = false
  constructor(
    private send: (message: Wire) => void,
    private handle?: Handler,
  ) {}
  get outstanding() {
    return this.pending.size + this.incoming.size
  }
  call(method: string, data: unknown, signal?: AbortSignal, timeout = 5000): Promise<unknown> {
    if (this.stopped) return Promise.reject(closed())
    if (signal?.aborted) return Promise.reject(signal.reason)
    if (this.pending.size >= 64) return Promise.reject(Error('Too many plugin requests'))
    const id = crypto.randomUUID()
    return new Promise((resolve, reject) => {
      const cancel = (error: Error) => {
        this.pending.get(id)?.(error)
        this.post({ kind: 'cancel', id })
      }
      const abort = () => cancel(Error(reason(signal?.reason)))
      const timer = setTimeout(() => cancel(Error('Plugin request timed out — ' + method)), timeout)
      signal?.addEventListener('abort', abort, { once: true })
      this.pending.set(id, (error, value) => {
        clearTimeout(timer)
        signal?.removeEventListener('abort', abort)
        this.pending.delete(id)
        if (error) reject(error)
        else resolve(value)
      })
      try {
        this.send({ kind: 'request', id, method, data })
      } catch (e) {
        this.pending.get(id)?.(Error(reason(e)))
      }
    })
  }
  private post(message: Wire) {
    if (this.stopped) return
    try {
      this.send(message)
    } catch {
      this.close()
    }
  }
  receive = (value: unknown) => {
    if (this.stopped || !isWire(value)) return
    const { id } = value
    if (value.kind === 'reply') {
      this.pending.get(id)?.(value.error !== undefined ? Error(value.error) : undefined, value.data)
      return
    }
    if (value.kind === 'cancel') {
      this.incoming.get(id)?.abort()
      this.incoming.delete(id)
      return
    }
    if (this.incoming.has(id)) return
    if (!this.handle || this.incoming.size >= 64) {
      this.post({ kind: 'reply', id, error: 'Plugin service unavailable' })
      return
    }
    const ctrl = new AbortController()
    this.incoming.set(id, ctrl)
    const finish = (reply: Wire) => {
      if (this.incoming.get(id) !== ctrl) return
      this.incoming.delete(id)
      this.post(reply)
    }
    void Promise.resolve()
      .then(() => {
        ctrl.signal.throwIfAborted()
        return this.handle!(value.method, value.data, ctrl.signal)
      })
      .then(
        (data) => finish({ kind: 'reply', id, data }),
        (e) => finish({ kind: 'reply', id, error: reason(e).slice(0, 1000) }),
      )
  }
  close() {
    this.stopped = true
    for (const done of this.pending.values()) done(closed())
    for (const controller of this.incoming.values()) controller.abort()
    this.incoming.clear()
  }
}
