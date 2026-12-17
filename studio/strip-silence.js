const stripSilenceFields = [
  ['start', 'First sample', 0, null, 1],
  ['end', 'End sample, exclusive', 1, null, 1],
  ['threshold_db', 'Threshold (dBFS)', -144, 0, 0.1, -48],
  ['min_length_ms', 'Minimum silence (ms)', 0, 60000, 0.1, 50],
  ['pad_before_ms', 'Padding before (ms)', 0, 60000, 0.1, 5],
  ['pad_after_ms', 'Padding after (ms)', 0, 60000, 0.1, 20],
]

function stripSilenceMarkup() {
  return `<dialog id="strip-silence-dialog" aria-labelledby="strip-silence-heading">
    <form>
      <h2 id="strip-silence-heading">Strip silence</h2>
      <p>Review quiet gaps before removing them. The retained audio stays at its original position.</p>
      <label>Audio track <select id="strip-silence-track"></select></label>
      <fieldset id="strip-silence-options">
        ${stripSilenceFields.map(([key, label, min, max, step, value]) => `
          <label>${label}<input id="strip-silence-${key}" type="number" min="${min}"
            ${max === null ? '' : `max="${max}"`} step="${step}" value="${value ?? ''}" required></label>`).join('')}
      </fieldset>
      <section id="strip-silence-review" aria-label="Silence removal preview" hidden>
        <p id="strip-silence-summary"></p>
        <div id="strip-silence-ranges" aria-hidden="true"></div>
        <ol id="strip-silence-list"></ol>
      </section>
      <p id="strip-silence-status" role="status"></p>
      <p id="strip-silence-error" role="alert" hidden></p>
      <div class="strip-silence-actions">
        <button type="button" id="strip-silence-preview">Preview</button>
        <button type="button" id="strip-silence-apply" class="cta" disabled>Remove silence</button>
        <button type="button" id="strip-silence-latest" hidden>Load latest revision</button>
        <button type="button" id="strip-silence-close">Close</button>
      </div>
    </form>
  </dialog>`
}

function setupStripSilence(context) {
  const element = id => document.querySelector('#strip-silence-' + id)
  const dialog = element('dialog')
  const inputs = stripSilenceFields.map(([key]) => element(key))
  let revision, tracks = [], preview, busy = false, stale = false

  function sync() {
    const track = tracks.find(track => track.id === element('track').value)
    const invalid = inputs.some(input => !input.checkValidity()) || element('start').valueAsNumber >= element('end').valueAsNumber
    element('track').disabled = busy || !tracks.length
    element('options').disabled = busy || !track || track.locked
    element('preview').disabled = busy || stale || !track || track.locked || invalid
    element('apply').disabled = busy || stale || !(preview?.plan.removed_frames > 0)
    element('latest').hidden = !stale
    element('latest').disabled = busy
    element('close').disabled = busy
    element('review').hidden = !preview
  }

  function setRange() {
    const track = tracks.find(track => track.id === element('track').value)
    element('start').value = track?.start ?? ''
    element('end').value = track?.end ?? ''
  }

  function clearPreview() {
    preview = null
    element('error').hidden = true
    element('status').textContent = ''
    sync()
  }

  async function request(verb, options) {
    const query = options ? '' : '?' + new URLSearchParams({revision})
    const response = await fetch(`${context.prefix}/${verb}${query}`, options ? {
      method: 'POST', headers: {'Content-Type': 'application/json'},
      body: JSON.stringify({revision, options}),
    } : undefined)
    if (response.status === 409) {
      stale = true
      preview = null
    }
    return context.reply(response)
  }

  async function run(action) {
    if (busy) return
    busy = true
    element('error').hidden = true
    element('status').textContent = ''
    sync()
    try { await action() }
    catch (error) {
      element('error').textContent = error.message
      element('error').hidden = false
    } finally { busy = false; sync() }
  }

  async function refresh() {
    revision = context.revision()
    const selected = element('track').value
    const reply = await request('strip-silence-tracks')
    tracks = reply.tracks
    element('track').replaceChildren(...tracks.map(track => {
      const option = new Option(track.name + (track.locked ? ' (locked)' : ''), track.id)
      option.disabled = track.locked
      return option
    }))
    element('track').value = tracks.find(track => track.id === selected && !track.locked)?.id
      ?? tracks.find(track => !track.locked)?.id ?? ''
    setRange()
    preview = null
    stale = false
    if (!tracks.some(track => !track.locked)) element('status').textContent = 'Add an unlocked audio clip to strip silence.'
  }

  element('track').addEventListener('change', () => { setRange(); clearPreview() })
  for (const input of inputs) input.addEventListener('input', clearPreview)
  element('preview').addEventListener('click', () => run(async () => {
    preview = null
    const options = Object.fromEntries(stripSilenceFields.map(([key]) => [key, element(key).valueAsNumber]))
    options.track = element('track').value
    preview = await request('preview-strip-silence', options)
    const {selection, kept, clips, removed_frames, sample_rate} = preview.plan
    const seconds = (removed_frames / sample_rate).toLocaleString(undefined, {maximumFractionDigits: 3})
    element('summary').textContent = removed_frames
      ? `Remove ${removed_frames.toLocaleString()} samples (${seconds} s) across ${clips.length} ${clips.length === 1 ? 'clip' : 'clips'}.`
      : 'No quiet audio to remove with these settings.'
    const width = selection.end - selection.start
    element('ranges').replaceChildren(...kept.map(range => {
      const bar = document.createElement('span')
      bar.style.left = `${100 * (range.start - selection.start) / width}%`
      bar.style.width = `${100 * (range.end - range.start) / width}%`
      return bar
    }))
    element('list').replaceChildren(...clips.flatMap(clip => clip.removed.map(range => {
      const item = document.createElement('li')
      item.textContent = `${clip.id} · remove samples ${range.start}–${range.end}${clip.muted ? ' · muted clip' : ''}`
      return item
    })))
  }))
  element('apply').addEventListener('click', () => run(async () => {
    if (!preview?.plan.removed_frames) return
    const reply = await request('strip-silence', preview.options)
    await context.reload()
    await refresh()
    element('status').textContent = reply.changed ? 'Silence removed. Undo restores the original clips.' : 'There was no quiet audio to remove.'
  }))
  element('latest').addEventListener('click', () => run(async () => {
    await context.reload()
    await refresh()
    element('status').textContent = 'Latest revision loaded. Preview again before removing silence.'
  }))
  element('close').addEventListener('click', () => dialog.close())
  dialog.querySelector('form').addEventListener('submit', event => event.preventDefault())
  dialog.addEventListener('cancel', event => { if (busy) event.preventDefault() })
  dialog.addEventListener('close', context.focus)
  return () => {
    if (dialog.open) return
    preview = null
    tracks = []
    stale = false
    dialog.querySelector('form').reset()
    dialog.showModal()
    run(refresh)
  }
}
