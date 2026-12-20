/* global $, doc, jsonReply, mode, projectPrefix, reloadState */
const ThumbnailStudio = (() => {
  const el = name => $('#thumbnail-' + name)
  let session, pending, reviewed, currentPreview
  const supported = () => mode === 'video' || mode === 'photo'
  const own = () => doc?.episode?.thumbnail
  const cropFields = (prefix = '') => `
    <label>Focal X (%)<input name="${prefix}x" type="number" min="0" max="100" step=".01" value="50" required></label>
    <label>Focal Y (%)<input name="${prefix}y" type="number" min="0" max="100" step=".01" value="50" required></label>
    <label>Zoom (%)<input name="${prefix}zoom" type="number" min="100" max="400" step=".01" value="100" required></label>`

  function markup() {
    return `<dialog id="thumbnail-dialog" aria-labelledby="thumbnail-heading">
      <header class="video-track-heading">
        <h2 id="thumbnail-heading">Episode thumbnail</h2>
        <form method="dialog"><button type="submit">Close</button></form>
      </header>
      <form id="thumbnail-create">
        <div class="thumbnail-fields">
          <label>Approved frame (from 0)<input name="frame" type="number" min="0" step="1" value="0" required></label>
          <label>Variant ID<input name="variant" value="thumbnail" maxlength="128" required></label>
          ${cropFields()}
          <label>Title<input name="title" maxlength="128"></label>
        </div>
        <div class="thumbnail-actions">
          <button type="submit">Preview candidate</button>
          <button type="button" id="thumbnail-save">Create editable Photo project</button>
        </div>
      </form>
      <form id="thumbnail-crop" hidden>
        <div class="thumbnail-fields">${cropFields()}</div>
        <button type="submit">Save focal crop</button>
      </form>
      <div id="thumbnail-comparison" class="thumbnail-comparison" hidden>
        <figure><img id="thumbnail-proof" alt="Current small thumbnail proof"><figcaption>Current proof</figcaption></figure>
        <figure id="thumbnail-previous" hidden><img id="thumbnail-previous-proof" alt="Previous small thumbnail proof"><figcaption>Previous proof</figcaption></figure>
      </div>
      <details id="thumbnail-native" hidden>
        <summary>Original frame</summary>
        <img id="thumbnail-original" alt="Native original frame for choosing the focal point">
      </details>
      <p id="thumbnail-source"></p>
      <p id="thumbnail-status" role="status"></p>
    </dialog>`
  }

  function crop(fields) {
    const bp = name => Math.round(fields[name].valueAsNumber * 100)
    return {focus_x_bp:bp('x'),focus_y_bp:bp('y'),zoom_bp:bp('zoom')}
  }

  function spec(fields) {
    return {variant:fields.variant.value,title:fields.title.value,crop:crop(fields)}
  }

  function sourceDescription(source) {
    const seconds = source.presentation_timestamp * source.time_base.numerator / source.time_base.denominator
      - source.container_origin_us / 1e6
    el('source').textContent = `Frame ${source.program_frame} · Source ${seconds.toFixed(6)} s · ${source.width} × ${source.height}`
    el('source').title = `Original PTS ${source.presentation_timestamp} at ${source.time_base.numerator}/${source.time_base.denominator}, container origin ${source.container_origin_us} µs`
  }

  function imageURL(encoded) {
    const bytes = Uint8Array.from(atob(encoded), char => char.charCodeAt(0))
    return URL.createObjectURL(new Blob([bytes],{type:'image/png'}))
  }

  function clearImages() {
    for (const name of ['proof','previous-proof','original']) {
      const image = el(name)
      if (image.src.startsWith('blob:')) URL.revokeObjectURL(image.src)
      image.removeAttribute('src')
    }
    currentPreview = null
    el('comparison').hidden = true
    el('native').hidden = true
    el('previous').hidden = true
  }

  function sync() {
    el('open').hidden = !supported()
    if (!session || !el('dialog').open) return
    if (!supported() || session.prefix !== projectPrefix) {
      el('dialog').close()
      return
    }
    const existing = own()
    el('crop').hidden = !existing
    el('create').hidden = Boolean(existing)
    const hasProgram = Boolean(doc?.episode?.program)
    el('create').elements.frame.max = Math.max(0,(doc?.timeline?.frames || 1) - 1)
    el('create').querySelector('button[type=submit]').disabled = Boolean(pending) || !hasProgram
    const original = existing && doc?.layers?.find(layer => layer.id === 'thumbnail-frame')?.raster?.asset
    const frameChanged = Boolean(existing && original !== existing.frame_asset)
    el('crop').querySelector('button[type=submit]').disabled = Boolean(pending) || frameChanged
    if (frameChanged) el('status').textContent = 'The original frame layer changed. Restore it before adjusting the focal crop.'
    el('save').disabled = Boolean(pending) || !reviewed || reviewed.revision !== doc.revision
  }

  async function action(payload) {
    if (!session || pending) return
    const scope = session
    const revision = doc.revision
    pending = true
    el('status').textContent = 'Working…'
    sync()
    try {
      const response = await fetch(`${scope.prefix}/episode-thumbnail?revision=${revision}`, {
        method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify(payload),
      })
      if (response.status === 409 && scope === session) {
        reviewed = null
        await reloadState()
      }
      const data = await jsonReply(response)
      if (scope !== session) return
      if (payload.action === 'preview') {
        reviewed = {revision,payload}
        const previous = el('previous-proof')
        if (previous.src.startsWith('blob:')) URL.revokeObjectURL(previous.src)
        if (currentPreview) {
          previous.src = currentPreview
          el('previous').hidden = false
        }
        currentPreview = imageURL(data.proof_png)
        el('proof').src = currentPreview
        const original = el('original')
        if (original.src.startsWith('blob:')) URL.revokeObjectURL(original.src)
        original.src = imageURL(data.original_png)
        el('native').hidden = false
        el('comparison').hidden = false
        sourceDescription(data.source)
        el('status').textContent = 'Candidate ready.'
      } else if (payload.action === 'create') {
        location.assign(data.url + '#workspace=photo')
      } else {
        await reloadState()
        el('status').textContent = 'Focal crop saved.'
      }
    } catch (error) {
      if (scope === session) el('status').textContent = error.message
    } finally {
      pending = false
      sync()
    }
  }

  function mount() {
    el('open').addEventListener('click', () => {
      const existing = own()
      session = {prefix:projectPrefix}
      reviewed = null
      $('#project-menu').hidePopover()
      clearImages()
      el('create').reset()
      el('crop').reset()
      el('source').textContent = ''
      el('source').removeAttribute('title')
      el('status').textContent = ''
      if (existing) {
        sourceDescription(existing.frame)
        el('crop').elements.x.value = existing.crop.focus_x_bp / 100
        el('crop').elements.y.value = existing.crop.focus_y_bp / 100
        el('crop').elements.zoom.value = existing.crop.zoom_bp / 100
      } else if (!doc?.episode?.program) {
        el('status').textContent = 'Apply an approved episode before choosing a frame.'
      }
      el('dialog').showModal()
      sync()
    })
    el('dialog').addEventListener('close', () => {
      session = null
      clearImages()
      el('open').focus()
    })
    el('create').addEventListener('input', () => { reviewed = null; sync() })
    el('create').addEventListener('submit', event => {
      event.preventDefault()
      const fields=event.currentTarget.elements
      action({action:'preview',frame:fields.frame.valueAsNumber,spec:spec(fields)})
    })
    el('save').addEventListener('click', () => {
      if (reviewed?.revision === doc.revision) action({...reviewed.payload, action:'create'})
    })
    el('crop').addEventListener('submit', event => {
      event.preventDefault()
      action({action:'crop',crop:crop(event.currentTarget.elements)})
    })
    el('original').addEventListener('pointerup', event => {
      const bounds=event.currentTarget.getBoundingClientRect()
      const fields=el('create').elements
      fields.x.value=Math.min(100,Math.max(0,100*(event.clientX-bounds.left)/bounds.width)).toFixed(2)
      fields.y.value=Math.min(100,Math.max(0,100*(event.clientY-bounds.top)/bounds.height)).toFixed(2)
      reviewed=null
      sync()
    })
  }

  return {markup,mount,sync}
})()
