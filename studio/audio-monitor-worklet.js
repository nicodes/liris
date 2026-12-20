class LirisMonitorFilter extends AudioWorkletProcessor {
  static get parameterDescriptors() {
    return [{name: 'gain', defaultValue: 0, minValue: 0, maxValue: 1, automationRate: 'k-rate'}]
  }

  constructor({processorOptions: {channels, taps}}) {
    super()
    if (![44100, 48000].includes(sampleRate) || ![1, 2].includes(channels) ||
        !Array.isArray(taps) || taps.length !== 33 || taps.some(tap => !Number.isFinite(tap))) {
      throw new Error('Invalid monitor filter plan')
    }
    this.taps = taps
    this.history = Array.from({length: channels}, () => new Float64Array(taps.length))
    this.peaks = new Float64Array(channels)
    this.head = 0
    this.pending = 0
    this.meterFrames = Math.ceil(sampleRate / 20)
  }

  process([input], [output], {gain}) {
    if (!input.length) {
      for (const channel of this.history) channel.fill(0)
      this.peaks.fill(0)
      this.pending = this.head = 0
      return true
    }
    const length = this.taps.length
    for (let frame = 0; frame < output[0].length; frame++) {
      for (let channel = 0; channel < this.history.length; channel++) {
        const history = this.history[channel]
        const value = input[channel]?.[frame] ?? input[0][frame]
        history[this.head] = Number.isFinite(value) ? Math.max(-1, Math.min(1, value)) : 0
        let filtered = 0
        let index = this.head
        for (const weight of this.taps) {
          filtered += history[index] * weight
          index = index === 0 ? length - 1 : index - 1
        }
        const heard = Math.max(-1, Math.min(1, filtered)) * gain[0]
        output[channel][frame] = heard
        this.peaks[channel] = Math.max(this.peaks[channel], Math.abs(heard))
      }
      this.head = (this.head + 1) % length
      if (++this.pending === this.meterFrames) {
        this.port.postMessage(Array.from(this.peaks))
        this.peaks.fill(0)
        this.pending = 0
      }
    }
    return true
  }
}

registerProcessor('liris-monitor-filter', LirisMonitorFilter)
