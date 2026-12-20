import assert from 'node:assert/strict'

/** In-process contract harness for a trusted, compiled SDK v1 backend. */
export async function exercise(activate, manifest, check, overrides = {}) {
  const tools = new Map(),
    variables = new Map(),
    disposals = []
  const settings = Object.freeze({
    ...Object.fromEntries((manifest.settings ?? []).map((f) => [f.key, f.default])),
    ...overrides,
  })
  const copy = (value) => JSON.parse(JSON.stringify(value))
  let activated = false
  try {
    await activate({
      settings,
      tools: {
        register(tool, run) {
          assert(!activated, 'Tools must register during activation')
          assert(manifest.capabilities.includes('tools'))
          assert(!tools.has(tool.name), 'Tool already registered')
          assert.equal(typeof run, 'function')
          assert.equal(typeof tool.replayable, 'boolean')
          assert.equal(tool.parameters.type, 'object')
          if (tool.presentation.control) assert(manifest.capabilities.includes('controls'))
          const definition = copy(tool)
          assert.deepEqual(definition, tool, 'Use serializable tool descriptions')
          tools.set(tool.name, { definition, run })
        },
      },
      prompt: {
        register(key, read) {
          assert(!activated && manifest.capabilities.includes('context'))
          assert(!variables.has(key), 'Variable already registered')
          assert.equal(typeof read, 'function')
          variables.set(key, read)
        },
      },
      onDispose(fn) {
        assert.equal(typeof fn, 'function')
        disposals.push(fn)
      },
    })
    activated = true
    const effects = []
    const documents = new Map()
    await check({
      settings,
      effects,
      documents,
      tools,
      async values() {
        const entries = await Promise.all(
          [...variables].map(async ([name, read]) => {
            const value = await read()
            assert.equal(typeof value, 'string')
            return [name, value]
          }),
        )
        return Object.fromEntries(entries)
      },
      async call(name, args = {}, context = {}) {
        const tool = tools.get(name)
        assert(tool, 'Unknown tool ' + name)
        const value = await tool.run(copy(args), {
          signal: new AbortController().signal,
          manual: false,
          replay: false,
          effect: async (topic, data) => {
            assert(manifest.renderer)
            effects.push({ topic, data: copy(data) })
            return null
          },
          storage: manifest.capabilities.includes('storage')
            ? {
                async get(scope) {
                  return copy(documents.get(scope) ?? null)
                },
                async set(scope, value) {
                  documents.set(scope, copy(value))
                },
              }
            : undefined,
          ...context,
        })
        assert.equal(typeof value.success, 'boolean')
        assert.equal(typeof value.text, 'string')
        assert.deepEqual(copy(value), value)
        return value
      },
    })
  } finally {
    for (const dispose of disposals.reverse()) await dispose()
  }
}
