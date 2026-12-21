/* global $, jsonReply */
const VideoRecordingPreview = (() => {
  const el = name => $('#recording-preview-' + name)
  let context = null
  let request = null
  let urls = []

  function markup() {
    return `<section class="recording-preview" aria-labelledby="recording-preview-heading">
      <h3 id="recording-preview-heading">Source preview</h3>
      <form id="recording-preview-form">
        <label>Playback media<select name="representation">
          <option value="original">Original recording</option>
          <option value="proxy">Cached proxy</option>
          <option value="proxy-or-original">Proxy with original fallback</option>
        </select></label>
        <label>Read by<select name="clock">
          <option value="time">Source time</option>
          <option value="frame">Project frame</option>
        </select></label>
        <label data-recording-time>Source seconds<input name="time" value="0" maxlength="32" required></label>
        <label data-recording-frame hidden>Frame (from 0)<input name="frame" type="number" min="0" step="1" value="0" disabled required></label>
        <label>Audio length (ms)<input name="duration" type="number" min="1" max="2000" step="1" value="500" required></label>
        <button type="submit">Preview recording</button>
      </form>
      <p id="recording-preview-status" role="status"></p>
      <img id="recording-preview-picture" alt="Recording picture at the requested time" hidden>
      <audio id="recording-preview-sound" controls preload="metadata" aria-label="Recording sound from the requested time" hidden></audio>
    </section>`
  }

  function clearMedia() {
    for (const url of urls) URL.revokeObjectURL(url)
    urls = []
    for (const kind of ['picture','sound']) {
      const media = el(kind)
      if (kind === 'sound') media.pause()
      media.removeAttribute('src')
      if (kind === 'sound') media.load()
      media.hidden = true
    }
  }

  function invalidate(message = '') {
    request?.abort()
    request = null
    clearMedia()
    el('status').textContent = message
    el('form').querySelector('button').disabled = !context
  }

  function sync(next) {
    if (context?.prefix === next?.prefix && context?.id === next?.id && context?.revision === next?.revision) return
    const changed = context?.id === next?.id && context?.revision !== next?.revision
    context = next
    invalidate(changed ? 'Project updated. Preview again for the current revision.' : '')
  }

  function show(kind, base64, type) {
    const bytes = Uint8Array.from(atob(base64), character => character.charCodeAt(0))
    const url = URL.createObjectURL(new Blob([bytes], {type}))
    urls.push(url)
    el(kind).src = url
    el(kind).hidden = false
  }

  async function preview(event) {
    event.preventDefault()
    if (!context || request) return
    clearMedia()
    const form = event.currentTarget
    const {prefix, id, revision} = context
    const fields = form.elements
    const position = fields.clock.value === 'frame'
      ? {frame:fields.frame.valueAsNumber} : {time:fields.time.value.trim()}
    const controller = new AbortController()
    request = controller
    form.querySelector('button').disabled = true
    el('status').textContent = 'Decoding preview…'
    try {
      const data = await jsonReply(await fetch(`${prefix}/recording-preview?revision=${revision}`, {
        method:'POST', headers:{'Content-Type':'application/json'},
        body:JSON.stringify({id, ...position, duration_ms:fields.duration.valueAsNumber,
          representation:fields.representation.value}),
        signal:controller.signal,
      }))
      if (request !== controller) return
      const picture = data.picture
      show('picture', picture.png, 'image/png')
      const seconds = picture.timestamp * picture.time_base.numerator / picture.time_base.denominator
        - data.container_origin_us / 1e6
      const media = data.representation === 'proxy' ? 'Cached proxy' : 'Original recording'
      const fallback = data.fallback_reason ? ` ${data.fallback_reason}.` : ''
      const actual = `${media} · Picture at ${seconds.toFixed(6)} s.${fallback}`
      if (data.sound) {
        show('sound', data.sound.wav, 'audio/wav')
        el('status').textContent = actual + ` Audio ${(data.sound.sample_count / data.sound.sample_rate).toFixed(3)} s.`
      } else {
        el('status').textContent = actual + ' This recording has no audio stream.'
      }
    } catch (error) {
      if (request === controller) el('status').textContent = error.message
    } finally {
      if (request === controller) {
        request = null
        form.querySelector('button').disabled = !context
      }
    }
  }

  function mount() {
    const form = el('form')
    form.addEventListener('submit', preview)
    form.addEventListener('input', () => invalidate())
    form.elements.clock.addEventListener('change', () => {
      const frame = form.elements.clock.value === 'frame'
      form.elements.time.disabled = frame
      form.elements.frame.disabled = !frame
      form.querySelector('[data-recording-time]').hidden = frame
      form.querySelector('[data-recording-frame]').hidden = !frame
    })
    invalidate()
  }

  function seekSource(us) {
    if (!context || !Number.isSafeInteger(us) || us<0) return
    const form=el('form'), fields=form.elements
    fields.clock.value='time'
    fields.clock.dispatchEvent(new Event('change'))
    fields.time.value=`${Math.floor(us/1000000)}.${String(us%1000000).padStart(6,'0')}`
    invalidate()
    fields.time.focus()
    form.requestSubmit()
  }

  return {markup,mount,sync,seekSource}
})()
