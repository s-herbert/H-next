import { setTimeout as delay } from 'node:timers/promises'
import type { Delta, Model, Request } from '../generation/types'
import { encode, type ResolveImage } from './encode'
import { decode } from './decode'
import { requestSignal, requireOk } from './http'
import type { Credential } from '../../shared/settings'

type Secret = (id: Credential) => string
const scenes = [
  '“Wait. Do you hear that?”\n\n*Mara turns the dial a fraction. Beneath the static, three notes repeat.*',
  '*She traces a small arc across the glass.* “There, just above the water. It only lights up when we go quiet.”',
  '“I logged every signal for six years.” *A smile flickers.* “This is the first one that waited for an answer.”',
  '*The lamp goes out. For a moment, the stars are bright enough to cast shadows.*\n\n“Your turn.”',
]
export class Models implements Model {
  private preview = 0
  constructor(
    private readonly secret: Secret,
    private readonly image: ResolveImage,
    private readonly transport: typeof fetch = fetch,
  ) {}
  async *stream(request: Request, signal: AbortSignal): AsyncGenerator<Delta> {
    signal.throwIfAborted()
    const p = request.profile
    if (p.protocol === 'demo') {
      const text = scenes[this.preview++ % scenes.length]
      for (const chunk of text.match(/\S+\s*/g) ?? []) {
        await delay(58, undefined, { signal })
        yield { content: chunk }
      }
      return
    }
    const key = this.secret(`profile.${p.id}`)
    if (
      !key &&
      (!['openai', 'responses'].includes(p.protocol) ||
        !['localhost', '127.0.0.1', '[::1]'].includes(new URL(p.baseUrl).hostname))
    )
      throw Error('Add an API key for ' + p.name + ' in Settings')
    const { url, headers, body } = encode(request, key, this.image)
    const response = await this.transport(url, {
      headers,
      body: JSON.stringify(body),
      method: 'POST',
      signal: requestSignal(signal),
      redirect: 'error',
    })
    requireOk(response, p.name)
    yield* decode(response, p.protocol)
  }
}
