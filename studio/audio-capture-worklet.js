class LirisCaptureProcessor extends AudioWorkletProcessor {
  constructor(options) {
    super()
    const {channels, maxFrames} = options.processorOptions
    this.channels = channels
    this.maxFrames = maxFrames
    this.frames = 0
    this.pending = 0
    this.peaks = new Float32Array(channels)
    this.meterFrames = Math.max(1, Math.round(sampleRate / 20))
    this.nextMeter = this.meterFrames
    this.writeBuffer()
    this.port.onmessage = event => {
      if (event.data === 'stop') this.stop()
    }
  }

  writeBuffer() {
    this.samples = new ArrayBuffer(1024 * this.channels * 4)
    this.writer = new DataView(this.samples)
  }

  flush() {
    if (!this.pending) return
    const samples = this.pending === this.samples.byteLength ? this.samples : this.samples.slice(0, this.pending)
    this.port.postMessage({type: 'samples', samples}, [samples])
    this.pending = 0
    this.writeBuffer()
  }

  stop() {
    if (this.done) return
    this.done = true
    this.flush()
    this.port.postMessage({type: 'stopped'})
  }

  process([input]) {
    if (this.done) return false
    if (!input?.length) return true
    const remaining = Math.min(input[0].length, this.maxFrames - this.frames)
    for (let frame = 0; frame < remaining; frame++) {
      for (let channel = 0; channel < this.channels; channel++) {
        const value = input[channel]?.[frame] ?? input[0][frame]
        const safe = Number.isFinite(value) ? Math.max(-1, Math.min(1, value)) : 0
        this.writer.setFloat32(this.pending, safe, true)
        this.peaks[channel] = Math.max(this.peaks[channel], Math.abs(safe))
        this.pending += 4
      }
      if (this.pending === this.samples.byteLength) this.flush()
      if (this.frames + frame + 1 === this.nextMeter) {
        this.port.postMessage({type: 'peaks', peaks: Array.from(this.peaks)})
        this.peaks.fill(0)
        this.nextMeter += this.meterFrames
      }
    }
    this.frames += remaining
    if (this.frames === this.maxFrames) this.stop()
    return !this.done
  }
}

registerProcessor('liris-pcm-capture', LirisCaptureProcessor)
