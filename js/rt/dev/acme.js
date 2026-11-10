import { acmeCertificate as issue } from '../acme/engine.js'
import { defaultTlsDir } from './paths.js'

export const acmeCertificate = (options = {}) => issue({ ...options, dir: options.dir ?? defaultTlsDir() })
