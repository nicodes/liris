/* global $, doc, busy, importing, drag, mode, project, projectPrefix, boardHash, say, request,
          jsonReply, apply, reloadState, saveDownload, downloadIsCurrent, focusControl */
const PhotoDepth = (() => {
  let session
  const input = id => $('#photo-depth-' + id)
  const formats = [
    ['tiff', 32, 'TIFF · 32-bit float'],
    ['png', 16, 'PNG · 16-bit'],
    ['tiff', 16, 'TIFF · 16-bit'],
    ['hdr', 32, 'Radiance HDR · RGBE'],
    ['png', 8, 'PNG · 8-bit'],
    ['tiff', 8, 'TIFF · 8-bit'],
    ['jpeg', 8, 'JPEG · 8-bit'],
  ]
  const fields = ['x', 'y', 'width', 'height']
  const url = (endpoint, revision, fields = {}) =>
    projectPrefix + '/' + endpoint + '?' + new URLSearchParams({revision, ...fields})
  const active = () => mode === 'photo' && Boolean(doc?.depth_photo)
  const range = values => values.map(value => Number(value.toPrecision(5))).join(' to ')
  const form = () => input('form')
  const tell = value => { input('status').textContent = value }
  const error = value => { input('error').textContent = value || '' }
  const conflict = () => !session?.state || session.state.revision !== doc.revision

  function sync() {
    input('export-menu').hidden = !active()
    input('edit-menu').hidden = !active()
    if (!session || !input('dialog').open) return
    const stale = session.state && conflict()
    input('latest').hidden = !stale && Boolean(session.state)
    input('latest').disabled = session.working
    input('controls').disabled = stale || session.working || !session.state
    input('download').disabled = stale || session.working || !session.report
      || session.report.requires_allow_loss && !input('allow-loss').checked
    if (stale) {
      tell('This project changed. Load the latest source and review your settings before saving.')
      input('review').textContent = ''
    }
  }

  function values() {
    return {
      exposure: input('exposure').valueAsNumber,
      crop: fields.map(key => input(key).valueAsNumber),
    }
  }

  function describe(state) {
    const encoding = state.source_encoding === 'rgbe-shared-exponent'
      ? 'Radiance RGBE source (8-bit mantissas)'
      : `${state.source_format.toUpperCase()} ${state.source_sample_depth}-bit ${state.source_encoding === 'float32' ? 'float ' : ''}source`
    return `Revision ${state.revision} · ${state.source_width} × ${state.source_height} px · ${encoding} · ${state.color.transfer} (${state.color.profile}) · Linear range ${range(state.linear_range)}. The canvas displays an 8-bit preview.`
  }

  function fill(state, draft) {
    const saved = {exposure: state.exposure, crop: state.crop}
    const edit = draft || saved
    input('exposure').value = edit.exposure
    fields.forEach((key, index) => {
      const field = input(key)
      field.value = edit.crop[index]
      field.max = [state.source_width - 1, state.source_height - 1, state.source_width, state.source_height][index]
    })
    input('current').textContent = describe(state)
    input('review').textContent = draft
      ? `Review · Saved exposure ${saved.exposure} EV and crop ${saved.crop.join(', ')}. Your form keeps ${draft.exposure} EV and crop ${draft.crop.join(', ')}.`
      : ''
    session.state = state
    session.report = null
    input('report').textContent = ''
    input('allow-wrap').hidden = true
    input('allow-loss').checked = false
  }

  async function load(review = false) {
    if (!session || session.working) return
    const current = session
    const draft = review && current.state ? values() : null
    current.working = true
    sync()
    error('')
    tell('Reading source…')
    try {
      if (review) await reloadState()
      const revision = doc.revision
      const state = await request(url('photo-depth.json', revision))
      if (session !== current) return
      fill(state, draft)
      tell('')
    } catch (failure) {
      error(failure.message)
      tell('')
    } finally {
      current.working = false
      sync()
    }
  }

  function open(opener, exporting) {
    if (!active() || busy || session?.working) return
    const dialog = input('dialog')
    if (dialog.open) return
    session = {opener, working: false}
    form().reset()
    input('quality').disabled = true
    input('quality-wrap').hidden = true
    input('current').textContent = ''
    input('review').textContent = ''
    input('report').textContent = ''
    input('latest').hidden = true
    input('allow-wrap').hidden = true
    input('convert-confirm').hidden = true
    dialog.showModal()
    load().then(() => {
      if (!dialog.open || !session?.state) return
      if (exporting) input('format').focus()
      else input('exposure').focus()
    })
  }

  async function save(edit) {
    if (!session || conflict() || session.working) return
    const current = session
    const revision = current.state.revision
    current.working = true
    sync()
    error('')
    try {
      const saved = await apply([{op: 'edit_depth_photo', edit}], revision, error)
      current.working = false
      if (!saved) return
      if (edit.action === 'convert_to_eight') {
        input('dialog').close()
        say('Converted to 8-bit. Undo restores the high-depth source.')
      } else {
        await load()
        if (session === current && !conflict()) tell('Saved.')
      }
    } finally {
      current.working = false
      sync()
    }
  }

  function outputOptions() {
    const [format, depth] = formats[Number(input('format').value)]
    return {format, depth, ...(format === 'jpeg' ? {quality: input('quality').valueAsNumber} : {})}
  }

  function invalidateReport() {
    if (!session) return
    session.report = null
    input('report').textContent = ''
    input('allow-loss').checked = false
    input('allow-wrap').hidden = true
    input('quality-wrap').hidden = outputOptions().format !== 'jpeg'
    sync()
  }

  async function inspect() {
    if (!session || conflict() || session.working) return
    if (!input('quality-wrap').hidden && !input('quality').reportValidity()) return
    invalidateReport()
    const current = session
    current.working = true
    sync()
    error('')
    try {
      const report = await request(url('depth-export.json', current.state.revision, outputOptions()))
      if (session !== current || conflict()) return
      current.report = report
      input('report').textContent = `${report.width} × ${report.height} px · ${report.sample_depth}-bit ${report.encoding} · ${report.color} · Peak linear value ${Number(report.peak_linear.toPrecision(5))}.`
        + (report.losses.length ? ' ' + report.losses.join('. ') + '.' : '')
      input('allow-wrap').hidden = !report.requires_allow_loss
      tell('')
    } catch (failure) {
      error(failure.message)
    } finally {
      current.working = false
      sync()
    }
  }

  async function download() {
    if (!session?.report || conflict() || input('download').disabled) return
    const current = session
    const revision = current.state.revision
    const options = outputOptions()
    current.working = true
    sync()
    error('')
    try {
      const response = await fetch(url('depth-image', revision, {...options, allow_loss: input('allow-loss').checked}))
      if (!response.ok) await jsonReply(response)
      const blob = await response.blob()
      if (!await downloadIsCurrent(revision, () => session === current && active())) return
      const filename = /filename="([^"]+)"/.exec(response.headers.get('Content-Disposition') || '')?.[1]
        || project.filename.replace(/\.json$/i, '') + '.' + options.format.replace('jpeg', 'jpg')
      saveDownload(blob, filename)
      tell('Download prepared.')
    } catch (failure) {
      error(failure.message)
    } finally {
      current.working = false
      sync()
    }
  }

  async function importFile(event) {
    const field = event.currentTarget
    const file = field.files[0]
    field.value = ''
    if (!file || importing || busy) return
    if (!file.size || file.size > 16 * 1024 * 1024) {
      say('Choose a nonempty PNG, TIFF, JPEG or Radiance HDR file of at most 16 MiB.', true)
      return
    }
    importing = true
    try {
      const created = await request('/import-depth-photo', {
        method: 'POST', headers: {'Content-Type': 'application/octet-stream', 'X-Liris-Filename': encodeURIComponent(file.name)}, body: file,
      })
      if (!/^\/projects\/[a-f0-9]{32}\/$/.test(created.url)) throw Error('Studio did not return a valid project')
      location.assign(created.url + boardHash('photo'))
    } catch (failure) {
      say(failure.message, true)
    } finally {
      importing = false
    }
  }

  function pick() {
    if (busy || importing || drag) return
    const menu = $('#project-menu')
    if (menu.matches(':popover-open')) menu.hidePopover()
    input('file').click()
  }

  function bind() {
    document.body.insertAdjacentHTML('beforeend', `
      <input id="photo-depth-file" type="file" accept=".png,.tif,.tiff,.jpg,.jpeg,.hdr,.rgbe" hidden>
      <dialog id="photo-depth-dialog" aria-labelledby="photo-depth-title">
        <header><h2 id="photo-depth-title">High-depth Photo</h2><button type="button" id="photo-depth-close">Close</button></header>
        <p id="photo-depth-current"></p>
        <p id="photo-depth-review"></p>
        <p id="photo-depth-status" role="status"></p>
        <p id="photo-depth-error" role="alert"></p>
        <button type="button" id="photo-depth-latest" hidden>Load latest for review</button>
        <form id="photo-depth-form">
          <fieldset id="photo-depth-controls" disabled>
            <legend>Source edits</legend>
            <label>Exposure (EV) <input id="photo-depth-exposure" type="number" min="-12" max="12" step="any" required></label>
            <fieldset class="photo-depth-crop"><legend>Crop in source pixels</legend>
              ${fields.map((key, index) => `<label>${['X','Y','Width','Height'][index]} <input id="photo-depth-${key}" type="number" min="${index < 2 ? 0 : 1}" step="1" required></label>`).join('')}
            </fieldset>
            <div class="photo-depth-actions">
              <button type="submit" id="photo-depth-apply" class="cta">Save edits</button>
              <button type="button" id="photo-depth-reset">Use full source</button>
              <button type="button" id="photo-depth-convert">Convert to 8-bit…</button>
            </div>
            <div id="photo-depth-convert-confirm" hidden>
              <p>Conversion keeps the current 8-bit display rendition for unrestricted editing. Undo can restore the original linear source.</p>
              <button type="button" id="photo-depth-convert-apply">Confirm 8-bit conversion</button>
            </div>
            <fieldset class="photo-depth-output"><legend>Export saved image</legend>
              <label>Format <select id="photo-depth-format">${formats.map((format, index) => `<option value="${index}">${format[2]}</option>`).join('')}</select></label>
              <label id="photo-depth-quality-wrap" hidden>JPEG quality <input id="photo-depth-quality" type="number" min="1" max="100" value="94" required></label>
              <button type="button" id="photo-depth-inspect">Inspect export</button>
              <p id="photo-depth-report" role="status"></p>
              <label id="photo-depth-allow-wrap" hidden><input type="checkbox" id="photo-depth-allow-loss"> Accept reported export loss</label>
              <button type="button" id="photo-depth-download" disabled>Download</button>
            </fieldset>
          </fieldset>
        </form>
      </dialog>`)
    input('file').addEventListener('change', importFile)
    input('close').addEventListener('click', () => { if (!session?.working) input('dialog').close() })
    input('dialog').addEventListener('cancel', event => { if (session?.working) event.preventDefault() })
    input('dialog').addEventListener('close', () => {
      const opener = session?.opener
      session = null
      focusControl(opener) || focusControl($('#stage'))
    })
    form().addEventListener('submit', event => {
      event.preventDefault()
      save({action: 'adjust', ...values()})
    })
    const quality = input('quality')
    input('format').addEventListener('change', () => {
      quality.disabled = outputOptions().format !== 'jpeg'
      invalidateReport()
    })
    quality.disabled = true
    quality.addEventListener('input', invalidateReport)
    input('reset').addEventListener('click', () => {
      if (!session?.state) return
      const crop = [0, 0, session.state.source_width, session.state.source_height]
      fields.forEach((key, index) => { input(key).value = crop[index] })
      tell('Full-source crop selected. Save edits to apply.')
    })
    input('convert').addEventListener('click', () => {
      input('convert-confirm').hidden = !input('convert-confirm').hidden
      if (!input('convert-confirm').hidden) input('convert-apply').focus()
    })
    input('convert-apply').addEventListener('click', () => save({action: 'convert_to_eight'}))
    input('latest').addEventListener('click', () => load(true))
    input('inspect').addEventListener('click', inspect)
    input('allow-loss').addEventListener('change', sync)
    input('download').addEventListener('click', download)
  }

  return {active, bind, open, pick, sync}
})()
