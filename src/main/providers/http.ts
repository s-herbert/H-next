export type ObjectValue = Record<string, unknown>
export function object(value: unknown): ObjectValue {
  return value && typeof value === 'object' && !Array.isArray(value) ? (value as ObjectValue) : {}
}
export const array = (x: unknown): ObjectValue[] => (Array.isArray(x) ? x.map(object) : [])
export const str = (value: unknown) => (typeof value === 'string' ? value : '')
export const num = (value: unknown) =>
  typeof value === 'number' && Number.isFinite(value) ? value : 0
export const requestSignal = (signal: AbortSignal, ms = 180000) =>
  AbortSignal.any([signal, AbortSignal.timeout(ms)])
export function requireOk(response: Response, name: string) {
  if (!response.ok) {
    void response.body?.cancel().catch(() => {})
    const hint =
      response.status === 401 || response.status === 403
        ? 'Check access and API key.'
        : response.status === 404
          ? 'Check the base URL and model name.'
          : response.status === 429
            ? 'Check rate limits and available credit.'
            : response.status === 400
              ? 'Check model settings and tool support.'
              : 'Try again later.'
    throw Error(`${name} returned HTTP ${response.status}. ${hint}`)
  }
}
function json(text: string) {
  try {
    return JSON.parse(text) as unknown
  } catch {
    throw Error('Malformed provider response')
  }
}

export async function* events(response: Response): AsyncGenerator<ObjectValue | 'done'> {
  const type = response.headers.get('content-type') ?? ''
  if (type.includes('application/json')) {
    const data = json(await response.text())
    if (Array.isArray(data)) for (const entry of data) yield object(entry)
    else yield object(data)
    yield 'done'
    return
  }
  if (!response.body) throw Error('Empty provider response')
  const reader = response.body.getReader(),
    decoder = new TextDecoder()
  let partial = '',
    data = '',
    eof = false
  try {
    while (!eof) {
      const next = await reader.read()
      eof = next.done
      partial += decoder.decode(next.value, { stream: !eof })
      if (eof) partial += '\n\n'
      if (data.length + partial.length > 16_777_216) throw Error('Provider event too large')
      const lines = partial.split(/\r?\n/)
      partial = lines.pop()!
      for (const line of lines) {
        if (line.startsWith('data:')) data += (data ? '\n' : '') + line.slice(5).trimStart()
        else if (!line.trim() && data) {
          if (data.trim() === '[DONE]') {
            yield 'done'
            return
          }
          yield object(json(data))
          data = ''
        }
      }
    }
  } finally {
    if (!eof) await reader.cancel().catch(() => {})
    reader.releaseLock()
  }
}
