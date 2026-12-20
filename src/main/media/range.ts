import { createReadStream } from 'node:fs'
import { stat } from 'node:fs/promises'
import { Readable } from 'node:stream'

export function byteRange(header: string | null, size: number) {
  if (!header) return { start: 0, end: size - 1 }
  const match = /^bytes=(\d*)-(\d*)$/.exec(header)
  if (!match || (!match[1] && !match[2])) return
  const start = match[1] ? Number(match[1]) : Math.max(0, size - Number(match[2]))
  const end = match[1] && match[2] ? Math.min(size - 1, Number(match[2])) : size - 1
  if (!Number.isSafeInteger(start) || !Number.isSafeInteger(end) || start > end || start >= size)
    return
  return { start, end }
}
export async function serve(path: string, mime: string, request: Request) {
  const { size } = await stat(path)
  const range = request.headers.get('range')
  const bounds = byteRange(range, size)
  if (!bounds)
    return new Response(null, { status: 416, headers: { 'Content-Range': 'bytes */' + size } })
  const { start, end } = bounds
  const headers = new Headers({
    'Accept-Ranges': 'bytes',
    'Content-Type': mime,
    'Content-Length': String(end - start + 1),
    'Access-Control-Allow-Origin': '*',
    'Cache-Control': 'no-store',
    'X-Content-Type-Options': 'nosniff',
  })
  if (range) headers.set('Content-Range', `bytes ${start}-${end}/${size}`)
  let body: ReadableStream<Uint8Array> | null = null
  if (request.method !== 'HEAD' && size) {
    const stream = createReadStream(path, {
      start,
      end,
      signal: request.signal,
      highWaterMark: 128 * 1024,
    })
    body = Readable.toWeb(stream, {
      strategy: { highWaterMark: 2, size: () => 1 },
    }) as ReadableStream<Uint8Array>
  }
  return new Response(body, { headers, status: range ? 206 : 200 })
}
