import { scenarios } from './scenarios'
import reference from './fixtures/reference.json'
import { aliases } from './adapter'

it('has a synthetic H reference for each portable scenario', () => {
  expect(Object.keys(reference)).toEqual(Object.keys(scenarios))
  expect(JSON.stringify(reference)).not.toMatch(/\/Users\/|\/Volumes\/|Bearer |sk-[a-zA-Z0-9]{12}/)
})
it('aliases preserve relationships across snapshots', () => {
  const name = aliases()
  expect(['b', 'a', 'b', undefined, 'c'].map(name)).toEqual(['m1', 'm2', 'm1', null, 'm3'])
})
