// A scalar Kalman filter over download speed, so the ETA does not chase every
// chunk. The state is bytes/second with a constant-velocity process model; the
// measurement is the instantaneous rate since the last update.

export class SpeedFilter {
  constructor({ process = 12, measurement = 60 } = {}) {
    this.process = process
    this.measurement = measurement
    this.reset()
  }

  reset() {
    this.speed = 0
    this.variance = 1
    this.started = false
  }

  update(measured, dt) {
    const step = Math.max(dt, 1e-3)
    const sample = Math.max(measured, 0)
    if (!this.started) {
      this.speed = sample
      this.started = true
      return this.speed
    }
    this.variance += this.process * step
    const gain = this.variance / (this.variance + this.measurement)
    this.speed += gain * (sample - this.speed)
    this.variance *= 1 - gain
    return this.speed
  }
}

export const remaining = (total, received) => Math.max(total - received, 0)

export const eta = (bytes, speed) => (speed > 1 ? bytes / speed : Infinity)
