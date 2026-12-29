export interface Line {
  s: number
  t: number
  x: string
  c?: string
}
export interface Stats {
  state: string
  cpu: number
  memory: number
  disk: number
  netRx: number
  netTx: number
  players: number | null
  maxPlayers?: number | null
  startedAt?: number | null
}
