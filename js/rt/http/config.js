// rt:http serve config — normalize the plain-HTTP/HTTPS bind options.

export function normalizeServeConfig(config) {
  if (typeof config === 'number') {
    return { host: '127.0.0.1', port: config, backlog: 1024, tls: null, reload: false, h2c: false }
  }
  if (config && typeof config === 'object') {
    return {
      host: config.host ?? '127.0.0.1',
      port: config.port ?? 0,
      backlog: config.backlog ?? 1024,
      tls: config.tls ?? null,
      // Several processes may share one addr:port through the kernel's
      // SO_REUSEPORT accept balancing.
      reusePort: config.reusePort === true,
      reload: config.reload === true,
      // Cleartext prior-knowledge h2c (with an HTTP/1.1 fallback) on one listener.
      h2c: config.h2c === true,
      // State-plane adoption: serve connections handed in over this channel.
      adoptTls: config.adoptTls != null ? String(config.adoptTls) : null,
    }
  }
  throw new TypeError('serve(config, handler): config must be a port number or an object')
}
