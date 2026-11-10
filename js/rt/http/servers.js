// rt:http server registry — `serve` registers; the dispatch/flush seams iterate.

/** server id -> { handler, connectionCount } */
export const servers = new Map()
