import { mkdirSync, mkdtempSync, readFileSync, writeFileSync } from 'node:fs'
import { scenarios } from './scenarios'
import { adapt } from './adapter'
import { onDisk } from './disk'
import { driver } from './services'
import baseline from './fixtures/reference.json'

const report: Record<string, unknown[]> = {}
const reference: Record<string, unknown[]> = process.env.H_PARITY_REFERENCE
  ? JSON.parse(readFileSync(process.env.H_PARITY_REFERENCE, 'utf8'))
  : baseline

for (const [name, scenario] of Object.entries(scenarios)) {
  it(name, async () => {
    for (let iteration = 0; iteration < 2; iteration++) {
      await onDisk(async (disk) => {
        const { app, finish } = adapt(driver(disk))
        await scenario(app)
        const observations = finish()
        if (!iteration) report[name] = observations
        expect(observations).toEqual(report[name])
        expect(observations).toEqual(reference[name])
      })
    }
  })
}
afterAll(() => {
  mkdirSync('artifacts/parity', { recursive: true })
  const output = mkdtempSync('artifacts/parity/run-') + '/next.json'
  writeFileSync(output, JSON.stringify(report, null, 2) + '\n')
  process.stdout.write('H-next comparison report ' + output + '\n')
})
