export interface Snapshot {
  name: string
  visits: number
}
export type Bridge = { read: () => Promise<Snapshot> }
