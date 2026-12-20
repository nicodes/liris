function audioRecordingDialog() {
  return `<dialog id="audio-recording-dialog" aria-labelledby="audio-recording-title">
    <h2 id="audio-recording-title">Record a take</h2>
    <p id="audio-recording-position" class="muted"></p>
    <div class="audio-record-fields">
      <label>Input<select id="audio-recording-input"><option value="microphone">Microphone</option><option value="midi">MIDI input</option></select></label>
      <label>Take ID<input id="audio-recording-id" type="text" spellcheck="false" maxlength="64"></label>
      <label id="audio-recording-channels-field">Channels<select id="audio-recording-channels"><option value="1">Mono</option><option value="2">Stereo</option></select></label>
      <label id="audio-recording-track-field" hidden>Beats track<input id="audio-recording-track" type="number" min="1" max="16" value="1" step="1"></label>
      <label id="audio-recording-port-field" hidden>MIDI device<select id="audio-recording-port"></select></label>
    </div>
    <div class="audio-record-readout">
      <output id="audio-recording-time" role="timer" aria-live="off" aria-label="Recorded duration">0:00.000</output>
      <p id="audio-recording-status" role="status">Start requests access to your selected input.</p>
    </div>
    <fieldset id="audio-recording-monitor-field" aria-describedby="audio-recording-monitor-help">
      <legend>Microphone monitor</legend>
      <div class="audio-input-peaks">
        <div><span>Input peak</span><output id="audio-recording-peak-left-text">−∞ dBFS</output>
          <meter id="audio-recording-peak-left" min="0" max="1" value="0" aria-label="Input peak"></meter></div>
        <div id="audio-recording-peak-right-field" hidden><span>Right peak</span>
          <output id="audio-recording-peak-right-text">−∞ dBFS</output>
          <meter id="audio-recording-peak-right" min="0" max="1" value="0" aria-label="Right input peak"></meter></div>
      </div>
      <p id="audio-recording-monitor-help" class="muted">Monitoring starts off. It changes only what you hear. Use headphones to reduce feedback through the microphone.</p>
      <p id="audio-recording-filter-help" class="muted">The built-in low-pass monitor uses a cutoff of 500–12,000 Hz at 44.1 or 48 kHz. The take stays dry.</p>
      <div class="audio-monitor-controls">
        <label>Monitor signal<select id="audio-recording-monitor-mode" aria-describedby="audio-recording-filter-help">
          <option value="dry">Dry</option><option value="low-pass">Low-pass</option>
        </select></label>
        <label id="audio-recording-monitor-cutoff-field" hidden>Cutoff (Hz)
          <input id="audio-recording-monitor-cutoff" type="number" min="500" max="12000" step="1" value="2300">
        </label>
        <button type="button" id="audio-recording-monitor" aria-pressed="false" disabled>Monitor input</button>
        <label>Monitor gain (dB) <input id="audio-recording-monitor-gain" type="range" min="-36" max="-12" step="1" value="-24" disabled></label>
        <output for="audio-recording-monitor-gain" id="audio-recording-monitor-gain-text">−24 dB</output>
        <label id="audio-recording-monitor-peak-field" hidden>Monitor peak
          <meter id="audio-recording-monitor-peak" min="0" max="1" value="0"></meter>
        </label>
      </div>
    </fieldset>
    <div class="audio-record-actions">
      <button type="button" id="audio-recording-start" class="cta">Start recording</button>
      <button type="button" id="audio-recording-stop" hidden>Stop</button>
      <button type="button" id="audio-recording-preview" hidden>Preview take</button>
      <button type="button" id="audio-recording-download" hidden>Save source…</button>
      <button type="button" id="audio-recording-review" hidden>Review latest</button>
      <button type="button" id="audio-recording-keep" class="cta" hidden>Keep take</button>
      <button type="button" id="audio-recording-discard">Cancel</button>
    </div>
  </dialog>`
}

function createAudioRecorder(hooks) {
  const fields = Object.fromEntries(['dialog', 'position', 'input', 'id', 'channels', 'channels-field',
    'track', 'track-field', 'port', 'port-field', 'time', 'status', 'start', 'stop', 'preview',
    'download', 'review', 'keep', 'discard', 'monitor-field', 'monitor', 'monitor-gain', 'monitor-gain-text',
    'monitor-mode', 'monitor-cutoff-field', 'monitor-cutoff', 'monitor-peak-field', 'monitor-peak',
    'peak-left', 'peak-left-text', 'peak-right-field', 'peak-right', 'peak-right-text'].map(key => [key, document.getElementById('audio-recording-' + key)]))
  const maxSeconds = 30, maxMidiEvents = 8192
  let take, midiAccess, audition
  const time = (frames, rate) => {
    const ms = Math.floor(1000 * frames / rate)
    return `${Math.floor(ms / 60000)}:${String(Math.floor(ms / 1000) % 60).padStart(2, '0')}.${String(ms % 1000).padStart(3, '0')}`
  }
  const status = message => { fields.status.textContent = message }
  const isCurrent = capture => take === capture
  const isCapturing = () => ['recording', 'stopping'].includes(take?.phase)
  const Context = () => window.AudioContext || window.webkitAudioContext

  function meter(peaks = []) {
    for (const [index, side] of ['left','right'].entries()) {
      const amount = Math.max(0, Math.min(1, Number(peaks[index]) || 0))
      fields['peak-'+side].value = amount
      fields['peak-'+side+'-text'].value = amount ? `${(20*Math.log10(amount)).toFixed(1)} dBFS` : '−∞ dBFS'
    }
  }

  function muteMonitor(capture) {
    const monitor = capture?.monitor
    if (!monitor) return
    capture.monitor = null
    monitor.abort?.abort()
    fields['monitor-peak'].value = 0
    if (monitor.output) {
      monitor.output.gain.value = 0
      monitor.output.disconnect()
    }
    if (monitor.filter) {
      monitor.filter.onprocessorerror = null
      monitor.filter.port.onmessage = null
      monitor.filter.port.close()
      monitor.filter.disconnect()
    }
    try { capture.source?.disconnect(monitor.filter || monitor.output) } catch {}
  }

  function updateMonitorGain() {
    const db = fields['monitor-gain'].valueAsNumber
    const bounded = Number.isFinite(db) ? Math.min(-12, Math.max(-36, db)) : -24
    fields['monitor-gain-text'].value = `${bounded} dB`
    const monitor = take?.monitor
    if (monitor?.output) {
      const gain = monitor.filter?.parameters.get('gain') ?? monitor.output.gain
      gain.value = 10 ** (bounded / 20)
    }
  }

  function clockMatches(capture) {
    const latest = hooks.clock()
    return latest.prefix === capture.clock.prefix && latest.revision === capture.clock.revision
      && latest.rate === capture.clock.rate
  }

  function canMonitor(capture) {
    return fields.dialog.open && !document.hidden && capture?.kind === 'microphone'
      && capture.phase === 'recording' && capture.context?.state === 'running'
      && capture.stream?.getAudioTracks().some(track => !track.muted && track.readyState === 'live')
      && !capture.monitorBlocked && clockMatches(capture)
  }

  async function toggleMonitor() {
    const capture = take
    if (capture?.monitor) {
      muteMonitor(capture)
      render()
      return
    }
    if (!canMonitor(capture)) return
    const wet = fields['monitor-mode'].value === 'low-pass'
    const cutoff = fields['monitor-cutoff'].valueAsNumber
    if (wet && (!Number.isInteger(cutoff) || cutoff < 500 || cutoff > 12000)) {
      fields['monitor-cutoff'].reportValidity()
      return
    }
    const monitor = capture.monitor = {abort: wet ? new AbortController() : null}
    render()
    try {
      let plan
      if (wet) {
        plan = await hooks.monitorPlan(capture.clock, capture.rate, cutoff, monitor.abort.signal)
        if (plan.version !== 1 || plan.kind !== 'low_pass_fir' || plan.sample_rate !== capture.rate
          || plan.cutoff_hz !== cutoff) throw new Error('Unexpected monitor filter plan.')
        if (capture.monitor !== monitor) return
        capture.monitorModule ??= capture.context.audioWorklet.addModule('/audio-monitor-worklet.js')
          .catch(error => { capture.monitorModule = null; throw error })
        await capture.monitorModule
        if (capture.monitor !== monitor) return
      }
      if (!canMonitor(capture)) {
        muteMonitor(capture)
        render()
        return
      }
      const output = monitor.output = capture.context.createGain()
      output.gain.value = 0
      if (wet) {
        const filter = monitor.filter = new AudioWorkletNode(capture.context, 'liris-monitor-filter', {
          numberOfInputs: 1, numberOfOutputs: 1, channelCount: capture.channels,
          channelCountMode: 'explicit', outputChannelCount: [capture.channels],
          processorOptions: {channels: capture.channels, taps: plan.taps},
        })
        filter.onprocessorerror = () => {
          if (capture.monitor !== monitor) return
          muteMonitor(capture)
          status('The monitor stopped. Recording continues.')
          render()
        }
        filter.port.onmessage = ({data}) => {
          if (capture.monitor === monitor && Array.isArray(data)) {
            fields['monitor-peak'].value = Math.max(0, ...data)
          }
        }
        capture.source.connect(filter)
        filter.connect(output)
        output.gain.value = 1
      } else {
        capture.source.connect(output)
      }
      output.connect(capture.context.destination)
      updateMonitorGain()
    } catch (error) {
      if (capture.monitor !== monitor) return
      muteMonitor(capture)
      status(error.message || 'Input monitoring is unavailable.')
    }
    render()
  }

  function syncMonitor(message) {
    if (take?.kind !== 'microphone' || take.phase !== 'recording') return
    if (message) take.monitorBlocked = true
    if (canMonitor(take) || (!take.monitor && !message && clockMatches(take))) return
    muteMonitor(take)
    status(message || 'The project changed. Monitoring is off. The take remains dry.')
    render()
  }

  function render() {
    const phase = take?.phase || 'idle'
    const draft = phase === 'review' || phase === 'keeping'
    const midi = (take?.kind || fields.input.value) === 'midi'
    fields.dialog.dataset.phase = phase
    fields['monitor-field'].hidden = midi || phase !== 'recording'
    const monitoring = Boolean(take?.monitor?.output)
    const pending = Boolean(take?.monitor && !monitoring)
    const wetAvailable = [44100, 48000].includes(take?.rate)
    if (!wetAvailable) fields['monitor-mode'].value = 'dry'
    const wet = fields['monitor-mode'].value === 'low-pass'
    fields['monitor-mode'].disabled = !wetAvailable || monitoring || pending
    fields['monitor-cutoff-field'].hidden = !wet
    fields['monitor-cutoff'].disabled = monitoring || pending
    fields.monitor.disabled = (!canMonitor(take) && !pending) || (wet && !wetAvailable)
    fields.monitor.setAttribute('aria-pressed', String(monitoring))
    fields.monitor.textContent = pending ? 'Cancel monitor' : monitoring ? 'Mute monitor' : 'Monitor input'
    fields['monitor-gain'].disabled = !monitoring
    fields['monitor-peak-field'].hidden = !monitoring || !wet
    fields['peak-right-field'].hidden = take?.channels !== 2
    fields.input.disabled = phase !== 'idle'
    fields.id.disabled = phase !== 'idle' && phase !== 'review'
    fields['channels-field'].hidden = midi
    fields.channels.disabled = phase !== 'idle'
    fields['track-field'].hidden = !midi
    fields.track.disabled = phase !== 'idle'
    fields['port-field'].hidden = !midi || fields.port.options.length < 2
    fields.port.disabled = phase !== 'idle'
    fields.start.hidden = phase !== 'idle'
    fields.stop.hidden = !isCapturing()
    fields.stop.disabled = phase === 'stopping'
    fields.preview.hidden = fields.download.hidden = fields.keep.hidden = !draft
    fields.preview.disabled = fields.download.disabled = fields.discard.disabled = phase === 'keeping'
    fields.preview.textContent = audition ? 'Stop preview' : 'Preview take'
    fields.review.hidden = !draft || !take?.needsReview
    fields.review.disabled = phase === 'keeping'
    fields.keep.disabled = phase === 'keeping' || Boolean(take?.needsReview)
    fields.discard.textContent = draft ? 'Discard take' : 'Cancel'
  }

  function position(clock) {
    fields.position.textContent = `Starts at ${time(clock.start, clock.rate)} · sample ${clock.start.toLocaleString()}`
  }

  function tick(capture) {
    if (!isCurrent(capture)) return
    fields.time.value = time(
      capture.kind === 'midi' && capture.phase === 'recording' ? timestamp(capture) : capture.frames,
      capture.kind === 'midi' ? capture.clock.rate : capture.rate || capture.clock.rate)
  }

  function refreshPorts() {
    const selected = fields.port.value
    const inputs = [...(midiAccess?.inputs.values() || [])].filter(port => port.state !== 'disconnected')
    fields.port.replaceChildren(...inputs.map((input, i) => new Option(input.name || `MIDI input ${i + 1}`, input.id)))
    if (inputs.some(port => port.id === selected)) fields.port.value = selected
    return inputs.find(port => port.id === fields.port.value)
  }

  function stopTracks(capture) {
    if (!capture.stream) return
    for (const track of capture.stream.getTracks()) {
      track.removeEventListener('ended', capture.onEnded)
      track.removeEventListener('mute', capture.onMuted)
      track.removeEventListener('unmute', capture.onUnmuted)
      track.stop()
    }
    capture.stream = null
  }

  function release(capture) {
    muteMonitor(capture)
    meter()
    clearTimeout(capture.armTimeout)
    clearInterval(capture.timer)
    clearTimeout(capture.deadline)
    clearTimeout(capture.flushTimeout)
    stopTracks(capture)
    if (capture.port) {
      capture.port.removeEventListener('midimessage', capture.onMIDI)
      capture.port.removeEventListener('statechange', capture.onMIDIPort)
      capture.port.close?.()?.catch(() => {})
      capture.port = null
    }
    if (capture.node) {
      capture.node.port.onmessage = null
      capture.node.port.close?.()
      capture.node.disconnect()
      capture.node = null
    }
    capture.source?.disconnect()
    capture.source = null
    capture.context?.removeEventListener('statechange', capture.onContextState)
    capture.context?.close().catch(() => {})
    capture.context = null
  }

  function startTimer(capture, milliseconds) {
    clearTimeout(capture.armTimeout)
    capture.epoch = performance.now()
    capture.timer = setInterval(() => tick(capture), 100)
    capture.deadline = setTimeout(() => stop(capture), milliseconds)
    capture.phase = 'recording'
    status(capture.kind === 'microphone' ? 'Recording microphone…' : 'Recording MIDI…')
    render()
  }

  async function startMicrophone(capture) {
    if (!navigator.mediaDevices?.getUserMedia || !Context() || !window.AudioWorkletNode) {
      throw new Error('Microphone recording is unavailable in this browser.')
    }
    const context = capture.context = new (Context())({sampleRate: capture.clock.rate, latencyHint:'interactive'})
    capture.onContextState = () => {
      if (!isCurrent(capture)) return
      if (context.state !== 'running') {
        muteMonitor(capture)
        meter()
      }
      render()
    }
    context.addEventListener('statechange', capture.onContextState)
    const resume = context.resume().then(() => null, error => error)
    const stream = await navigator.mediaDevices.getUserMedia({video: false, audio: {
      channelCount: {ideal: capture.channels}, echoCancellation: false, noiseSuppression: false, autoGainControl: false,
    }})
    if (!isCurrent(capture)) {
      for (const track of stream.getTracks()) track.stop()
      return
    }
    capture.stream = stream
    capture.onEnded = () => stop(capture)
    capture.onMuted = () => {
      muteMonitor(capture)
      meter()
      render()
    }
    capture.onUnmuted = render
    for (const track of stream.getTracks()) {
      track.addEventListener('ended', capture.onEnded)
      track.addEventListener('mute', capture.onMuted)
      track.addEventListener('unmute', capture.onUnmuted)
    }
    const error = await resume
    if (error) throw error
    await context.audioWorklet.addModule('/audio-capture-worklet.js')
    if (!isCurrent(capture)) return
    if (!stream.getAudioTracks().some(track => track.readyState !== 'ended')) {
      throw new Error('The microphone stopped before capture began.')
    }
    capture.rate = context.sampleRate
    capture.maxFrames = Math.min(maxSeconds * capture.rate, Math.floor(capture.clock.remaining * capture.rate / capture.clock.rate))
    const node = capture.node = new AudioWorkletNode(context, 'liris-pcm-capture', {
      numberOfInputs: 1, numberOfOutputs: 1, channelCount: capture.channels, channelCountMode: 'explicit',
      processorOptions: {channels: capture.channels, maxFrames: capture.maxFrames},
    })
    node.port.onmessage = ({data}) => {
      if (!isCurrent(capture) || !isCapturing()) return
      if (data.type === 'peaks') {
        if (capture.phase === 'recording') meter(data.peaks)
        return
      }
      if (data.type === 'stopped') {
        finish(capture)
        return
      }
      const stride = capture.channels * 4
      if (data.type !== 'samples' || !(data.samples instanceof ArrayBuffer) || data.samples.byteLength % stride) return
      const frames = Math.min(data.samples.byteLength / stride, capture.maxFrames - capture.frames)
      if (frames > 0) {
        capture.chunks.push(frames * stride === data.samples.byteLength ? data.samples : data.samples.slice(0, frames * stride))
        capture.frames += frames
      }
      if (capture.frames === capture.maxFrames) stop(capture)
    }
    node.onprocessorerror = () => {
      if (isCurrent(capture) && isCapturing()) finish(capture, 'The capture processor stopped. Review the recorded portion.')
    }
    capture.source = context.createMediaStreamSource(stream)
    capture.source.connect(node)
    node.connect(context.destination)
    startTimer(capture, 1000 * capture.maxFrames / capture.rate)
  }

  function timestamp(capture, now = performance.now()) {
    return Math.max(capture.frames, Math.min(capture.maxFrames, Math.round((now - capture.epoch) * capture.clock.rate / 1000)))
  }

  async function startMidi(capture) {
    if (!navigator.requestMIDIAccess) throw new Error('Web MIDI input is unavailable in this browser.')
    const access = midiAccess || await navigator.requestMIDIAccess({sysex: false})
    if (!isCurrent(capture)) return
    midiAccess = access
    const port = refreshPorts()
    if (!port) throw new Error('Connect a MIDI input and start again.')
    capture.port = port
    capture.maxFrames = Math.min(maxSeconds * capture.clock.rate, capture.clock.remaining,
      Math.floor(16 * 4 * 60 * capture.clock.rate / capture.clock.bpm))
    capture.onMIDI = event => {
      if (!isCurrent(capture) || capture.phase !== 'recording') return
      const data = Array.from(event.data || [])
      if (data[0] < 0x80 || data[0] > 0xef || data.length !== (data[0] >= 0xc0 && data[0] <= 0xdf ? 2 : 3)
        || data.slice(1).some(byte => byte > 127)) return
      const now = performance.now(), when = event.timeStamp
      const frame = timestamp(capture, Number.isFinite(when) && when >= capture.epoch && when <= now ? when : now)
      capture.frames = frame
      capture.messages.push({type: 'message', frame, data})
      if (capture.messages.length >= maxMidiEvents || frame === capture.maxFrames) stop(capture)
    }
    capture.onMIDIPort = () => { if (port.state === 'disconnected') stop(capture) }
    port.addEventListener('midimessage', capture.onMIDI)
    port.addEventListener('statechange', capture.onMIDIPort)
    startTimer(capture, 1000 * capture.maxFrames / capture.clock.rate)
  }

  async function start() {
    if (take || !window.isSecureContext) {
      if (!window.isSecureContext) status('Open Studio on secure localhost to record.')
      return
    }
    const kind = fields.input.value
    const id = fields.id.value.trim(), track = fields.track.valueAsNumber - 1
    if (!hooks.available(id, kind)) { status('Enter an unused ID that starts with a letter or underscore.'); return }
    if (kind === 'midi' && (!Number.isInteger(track) || track < 0 || track > 15)) { status('Choose a Beats track from 1 to 16.'); return }
    hooks.pause()
    const clock = hooks.clock()
    if (clock.remaining < 1) { status('Move the playhead before the end of the project.'); return }
    const capture = take = {phase: 'arming', kind, clock, channels: Number(fields.channels.value), track,
      frames: 0, chunks: [], messages: []}
    capture.armTimeout = setTimeout(() => {
      if (!isCurrent(capture) || capture.phase !== 'arming') return
      take = null
      release(capture)
      status('Input access timed out. Start again to request access.')
      render()
    }, 30_000)
    position(clock)
    status(kind === 'microphone' ? 'Waiting for microphone access…' : 'Waiting for MIDI access…')
    render()
    try {
      await (kind === 'microphone' ? startMicrophone(capture) : startMidi(capture))
    } catch (error) {
      if (isCurrent(capture)) {
        release(capture)
        take = null
        status(error.message || 'The selected input is unavailable.')
        render()
      }
    }
  }

  function stop(capture = take) {
    if (!capture || !isCurrent(capture) || capture.phase !== 'recording') return
    if (capture.kind === 'midi') {
      capture.frames = Math.max(1, timestamp(capture))
      finish(capture)
    } else {
      muteMonitor(capture)
      meter()
      capture.phase = 'stopping'
      clearTimeout(capture.deadline)
      stopTracks(capture)
      capture.flushTimeout = setTimeout(() => finish(capture, 'Review the recorded portion.'), 500)
      status('Stopping microphone…')
      render()
      capture.node.port.postMessage('stop')
    }
  }

  function finish(capture, message = 'Preview your take, then keep or discard it.') {
    if (!isCurrent(capture)) return
    release(capture)
    const playable = capture.kind === 'microphone' ? capture.frames > 0
      : capture.messages.some(({data}) => data[0] >> 4 === 9 && data[2] > 0)
    if (playable) {
      capture.phase = 'review'
      tick(capture)
      status(message)
    } else {
      take = null
      status(capture.kind === 'midi' ? 'No MIDI notes were captured.' : 'No microphone samples were captured.')
    }
    render()
  }

  function body(capture) {
    if (capture.kind === 'microphone') return new Blob(capture.chunks, {type: 'application/octet-stream'})
    const lines = capture.messages.map(message => JSON.stringify(message) + '\n')
    return new Blob([...lines, JSON.stringify({type: 'stop', frame: capture.frames}) + '\n'], {type: 'application/x-ndjson'})
  }

  function wave(capture) {
    const header = new ArrayBuffer(56), out = new DataView(header), bytes = capture.frames * capture.channels * 4
    const tag = (at, value) => { for (let i = 0; i < 4; i++) out.setUint8(at + i, value.charCodeAt(i)) }
    tag(0, 'RIFF'); out.setUint32(4, 48 + bytes, true); tag(8, 'WAVE')
    tag(12, 'fmt '); out.setUint32(16, 16, true); out.setUint16(20, 3, true)
    out.setUint16(22, capture.channels, true); out.setUint32(24, capture.rate, true)
    out.setUint32(28, capture.rate * capture.channels * 4, true); out.setUint16(32, capture.channels * 4, true); out.setUint16(34, 32, true)
    tag(36, 'fact'); out.setUint32(40, 4, true); out.setUint32(44, capture.frames, true)
    tag(48, 'data'); out.setUint32(52, bytes, true)
    return new Blob([header, ...capture.chunks], {type: 'audio/wav'})
  }

  function stopPreview() {
    if (!audition) return
    const player = audition
    audition = null
    player.abort.abort()
    if (player.source) {
      player.source.onended = null
      player.source.stop()
      player.source.disconnect()
    }
    player.context?.close().catch(() => {})
    render()
  }

  function path(capture, preview = false) {
    const clock = capture.clock
    const options = new URLSearchParams({id: fields.id.value.trim(), revision: clock.revision, start: preview ? 0 : clock.start})
    if (capture.kind === 'microphone') {
      options.set('sample-rate', capture.rate)
      options.set('channels', capture.channels)
      options.set('format', 'f32le')
    } else options.set('track', capture.track)
    const verb = preview ? 'preview-record-midi' : capture.kind === 'microphone' ? 'record-pcm' : 'record-midi'
    return `${clock.prefix}/${verb}?${options}`
  }

  async function post(capture, preview, signal) {
    const upload = body(capture)
    const response = await fetch(path(capture, preview), {method: 'POST', headers: {'Content-Type': upload.type}, body: upload, signal})
    if (!response.ok) {
      const detail = await response.json().catch(() => ({}))
      const error = new Error(detail.error || 'Studio could not process the take.')
      error.conflict = response.status === 409
      throw error
    }
    return response
  }

  async function preview() {
    if (audition) { stopPreview(); return }
    const capture = take
    if (!capture || capture.phase !== 'review') return
    const player = audition = {abort: new AbortController()}
    try {
      player.context = new (Context())()
      const resume = player.context.resume().then(() => null, error => error)
      render()
      const bytes = capture.kind === 'microphone' ? await wave(capture).arrayBuffer()
        : await (await post(capture, true, player.abort.signal)).arrayBuffer()
      if (audition !== player) return
      const error = await resume
      if (error) throw error
      const buffer = await player.context.decodeAudioData(bytes)
      if (audition !== player) return
      const source = player.source = player.context.createBufferSource()
      source.buffer = buffer
      source.onended = stopPreview
      source.connect(player.context.destination)
      source.start()
    } catch (error) {
      if (audition !== player) return
      stopPreview()
      if (error.conflict) {
        capture.needsReview = true
        render()
      }
      status(error.message || 'Could not play the take.')
    }
  }

  async function keep() {
    const capture = take, id = fields.id.value.trim()
    if (!capture || capture.phase !== 'review' || capture.needsReview) return
    if (!hooks.available(id, capture.kind)) {
      status('Enter a valid unused take ID before keeping this take.')
      return
    }
    stopPreview()
    capture.phase = 'keeping'
    capture.request = new AbortController()
    status('Saving take…')
    render()
    try {
      const report = await (await post(capture, false, capture.request.signal)).json()
      if (!isCurrent(capture)) return
      take = null
      fields.dialog.close()
      await hooks.saved(report, capture.kind)
    } catch (error) {
      if (!isCurrent(capture)) return
      capture.phase = 'review'
      capture.needsReview = error.conflict || error instanceof TypeError
      status(error.conflict ? 'The project changed. Review the latest revision before keeping your take.' : error.message)
      render()
    }
  }

  async function review() {
    const capture = take
    if (!capture?.needsReview || capture.phase !== 'review') return
    try {
      await hooks.refresh()
      if (!isCurrent(capture)) return
      const latest = hooks.clock()
      if (latest.prefix !== capture.clock.prefix || latest.rate !== capture.clock.rate
        || (capture.kind === 'midi' && latest.bpm !== capture.clock.bpm)) {
        status('The project clock changed. Save the source or discard this take.')
        return
      }
      capture.clock.revision = latest.revision
      capture.needsReview = false
      status(`Reviewed revision ${latest.revision}. Keep the take to save it at the captured position.`)
      render()
    } catch (error) { status(error.message || 'Could not review the latest save.') }
  }

  function download() {
    if (take?.phase !== 'review') return
    const midi = take.kind === 'midi'
    const link = document.createElement('a')
    const file = midi ? body(take) : wave(take)
    const filename = /^[A-Za-z0-9_-]+$/.test(fields.id.value) ? fields.id.value : 'take'
    link.href = URL.createObjectURL(file)
    link.download = filename + (midi ? '.ndjson' : '.wav')
    link.click()
    setTimeout(() => URL.revokeObjectURL(link.href), 1000)
  }

  function discard() {
    if (take?.phase === 'keeping') return
    const capture = take
    take = null
    if (capture) release(capture)
    stopPreview()
    fields.dialog.close()
  }

  function leave() {
    if (take?.phase === 'recording') stop(take)
    else if (take?.phase === 'arming') {
      const capture = take
      take = null
      release(capture)
    }
    stopPreview()
    if (fields.dialog.open) fields.dialog.close()
  }

  fields.monitor.addEventListener('click', toggleMonitor)
  fields['monitor-mode'].addEventListener('change', render)
  fields['monitor-gain'].addEventListener('input', updateMonitorGain)
  document.addEventListener('visibilitychange', () => {
    if (document.hidden) muteMonitor(take)
    render()
  })
  fields.input.addEventListener('change', render)
  fields.start.addEventListener('click', start)
  fields.stop.addEventListener('click', () => stop())
  fields.preview.addEventListener('click', preview)
  fields.keep.addEventListener('click', keep)
  fields.review.addEventListener('click', review)
  fields.download.addEventListener('click', download)
  fields.discard.addEventListener('click', discard)
  fields.dialog.addEventListener('cancel', event => {
    event.preventDefault()
    if (take?.phase === 'recording') stop()
    else if (take?.phase === 'review') status('Keep or discard this take to close recording.')
    else if (!take || take.phase === 'arming') discard()
  })
  fields.dialog.addEventListener('close', () => {
    if (take?.phase === 'arming' || take?.phase === 'recording' || audition) leave()
  })
  window.addEventListener('pagehide', () => {
    if (take) release(take)
    take = null
    stopPreview()
  })

  return {
    leave,
    syncMonitor,
    show() {
      hooks.pause()
      if (!take) {
        fields.id.value = hooks.nextId()
        fields.time.value = '0:00.000'
        fields['monitor-mode'].value = 'dry'
        fields['monitor-cutoff'].value = 2300
        fields['monitor-gain'].value = -24
        updateMonitorGain()
        meter()
        position(hooks.clock())
        status('Start requests access to your selected input.')
      }
      render()
      if (!fields.dialog.open) fields.dialog.showModal()
    },
  }
}
