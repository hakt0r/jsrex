// BIG-REQUESTS — Enable just lifts the request-size ceiling for the client.

const ENABLE = 0

export const extension = {
  name: 'BIG-REQUESTS',
  handle(ctx) {
    const { req, client } = ctx
    if (req.data !== ENABLE) return ctx.bad()
    client.bigRequests = true
    client.maxRequestWords = 4 * 1024 * 1024
    return ctx.reply(0, (w) => w.u32(client.maxRequestWords))
  },
}
