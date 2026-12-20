/* global $, apply, busy, doc, focusControl, jsonReply, mode, projectPrefix, reloadState, request */
const PhotoLayerComps = (() => {
  const field = id => $('#photo-comp-' + id)
  const options = ['visibility', 'position', 'appearance']
  let session

  function markup() {
    return `<dialog id="photo-comp-dialog" aria-labelledby="photo-comp-title">
      <header class="photo-smart-header">
        <h2 id="photo-comp-title" tabindex="-1">Layer compositions</h2>
        <button type="button" id="photo-comp-close">Close</button>
      </header>
      <p id="photo-comp-status" role="status"></p>
      <p id="photo-comp-error" role="alert" hidden></p>
      <button type="button" id="photo-comp-reload" hidden>Reload compositions</button>
      <div class="photo-comp-layout">
        <section class="photo-comp-list" aria-label="Saved composition">
          <label for="photo-comp-choice">Composition</label>
          <select id="photo-comp-choice" size="5"></select>
          <p id="photo-comp-active" class="muted"></p>
          <p id="photo-comp-missing" class="muted" hidden></p>
          <div class="photo-comp-actions">
            <button type="button" id="photo-comp-preview">Preview</button>
            <button type="button" id="photo-comp-apply" class="cta">Apply composition</button>
            <button type="button" id="photo-comp-previous">Previous</button>
            <button type="button" id="photo-comp-next">Next</button>
          </div>
          <figure id="photo-comp-proof" hidden>
            <img id="photo-comp-image" alt="Proposed composition of the current artwork">
            <figcaption id="photo-comp-report" class="muted"></figcaption>
          </figure>
          <div class="photo-comp-actions">
            <button type="button" id="photo-comp-preview-working">Preview working state</button>
            <button type="button" id="photo-comp-restore">Restore working state</button>
          </div>
        </section>
        <form id="photo-comp-settings">
          <fieldset id="photo-comp-fields">
            <label>Name <input type="text" id="photo-comp-name" maxlength="80" required></label>
            <label>Comment <textarea id="photo-comp-comment" maxlength="500" rows="2"></textarea></label>
            <fieldset class="photo-comp-options">
              <legend>Properties to apply</legend>
              <label><input type="checkbox" id="photo-comp-visibility">Visibility</label>
              <label><input type="checkbox" id="photo-comp-position">Position</label>
              <label><input type="checkbox" id="photo-comp-appearance">Opacity and blend</label>
            </fieldset>
            <div class="photo-comp-actions">
              <button type="submit" id="photo-comp-capture">Capture current</button>
              <button type="button" id="photo-comp-save-options">Save options</button>
            </div>
            <details id="photo-comp-manage">
              <summary>Manage composition</summary>
              <div class="photo-comp-actions">
                <label>Update <select id="photo-comp-category"><option value="all">All properties</option><option value="visibility">Visibility</option><option value="position">Position</option><option value="appearance">Opacity and blend</option></select></label>
                <button type="button" id="photo-comp-update">Update from current</button>
              </div>
              <div class="photo-comp-actions">
                <button type="button" id="photo-comp-duplicate">Duplicate</button>
                <button type="button" id="photo-comp-up">Move up</button>
                <button type="button" id="photo-comp-down">Move down</button>
                <button type="button" id="photo-comp-clear-missing">Clear missing entries</button>
                <button type="button" id="photo-comp-remove">Remove</button>
              </div>
            </details>
          </fieldset>
        </form>
      </div>
    </dialog>`
  }

  const selected = () => session?.data?.comps.find(comp => comp.id === field('choice').value)
  const list = () => session?.data?.comps ?? []
  const stale = () => session?.revision !== doc?.revision
  const query = (endpoint, params) => `${projectPrefix}/${endpoint}?${new URLSearchParams(params)}`

  function status(message = '', error = '') {
    field('status').textContent = message
    field('error').textContent = error
    field('error').hidden = !error
  }

  function discardPreview() {
    if (session?.url) {
      URL.revokeObjectURL(session.url)
      session.url = undefined
    }
    field('image').removeAttribute('src')
    field('proof').hidden = true
  }

  function sync() {
    if (!session) return
    const comp = selected()
    const disabled = session.working || stale() || !session.data
    const index = list().indexOf(comp)
    field('dialog').setAttribute('aria-busy', String(session.working))
    field('reload').hidden = !stale() && !!session.data
    field('reload').disabled = session.working
    field('close').disabled = session.working
    field('choice').disabled = session.working || !list().length
    field('fields').disabled = disabled
    for (const id of ['apply', 'preview', 'save-options', 'update', 'duplicate', 'remove']) field(id).disabled = disabled || !comp
    for (const id of ['previous', 'next']) field(id).disabled = disabled || !list().length
    for (const id of ['preview-working', 'restore']) field(id).disabled = disabled || !session.data.can_restore
    field('manage').hidden = !comp
    field('capture').disabled = disabled || list().length >= session.data.maximum_comps
    field('up').disabled = index <= 0
    field('down').disabled = index < 0 || index === list().length - 1
    field('clear-missing').disabled = !comp?.missing_layers.length
    if (!session.working && stale()) {
      discardPreview()
      status('', 'The project changed. Reload before previewing or applying a composition.')
    }
  }

  function showSelected() {
    const comp = selected()
    field('name').value = comp?.name ?? `Composition ${list().length + 1}`
    field('comment').value = comp?.comment ?? ''
    for (const id of options) field(id).checked = comp?.options[id] ?? true
    const active = list().find(item => item.id === session?.data?.last_applied)
    field('active').textContent = active ? `Last applied ${active.name}.` : 'Working state'
    field('missing').textContent = comp?.missing_layers.length ? `Missing layers or groups: ${comp.missing_layers.join(', ')}` : ''
    field('missing').hidden = !field('missing').textContent
    discardPreview()
    sync()
  }

  async function load(preferred, refresh = false) {
    const current = session
    current.working = true
    sync()
    try {
      if (refresh) await reloadState()
      current.revision = doc.revision
      current.data = await request(query('layer-comps', {revision: current.revision}), {cache: 'no-store'})
      field('choice').replaceChildren(...list().map(comp => new Option(comp.name, comp.id)))
      const next = [preferred, current.data.last_applied, list()[0]?.id].find(id => list().some(comp => comp.id === id))
      if (next) field('choice').value = next
      showSelected()
      status(list().length ? '' : 'Capture the current layer properties to create a composition.')
    } catch (error) {
      status('', error.message)
    } finally {
      current.working = false
      sync()
    }
  }

  async function open(opener) {
    if (mode !== 'photo' || busy || session) return
    if (opener.closest('#project-menu')) $('#project-menu').hidePopover()
    session = {opener, revision: doc.revision, working: false}
    field('dialog').showModal()
    field('title').focus()
    await load()
  }

  const editsFromForm = () => ({
    name: field('name').value.trim(),
    comment: field('comment').value,
    options: Object.fromEntries(options.map(id => [id, field(id).checked])),
  })
  function newId() {
    let number = 1
    const ids = new Set(list().map(comp => comp.id))
    while (ids.has('comp-' + number)) number++
    return 'comp-' + number
  }

  function describe(report) {
    const text = [`${report.changed} ${report.changed === 1 ? 'object' : 'objects'} would change.`]
    if (report.missing.length) text.push(`Skipped missing objects: ${report.missing.join(', ')}.`)
    if (report.position_skipped.length) text.push(`Kept current positions: ${report.position_skipped.join(', ')}.`)
    if (report.preserved.length) {
      text.push(`Later edits kept: ${report.preserved.map(change => `${change.id} (${change.fields.join(', ')})`).join('; ')}.`)
    }
    return text.join(' ')
  }

  async function inspect(id) {
    const data = await request(query('layer-comp-preview.json', {revision: session.revision, id}), {cache: 'no-store'})
    if (data.report.locked.length) throw new Error(`Unlock these objects before applying: ${data.report.locked.join(', ')}.`)
    return data.report
  }

  async function preview(id) {
    if (!session || !id || stale() || session.working) return
    session.working = true
    discardPreview()
    sync()
    status('Rendering preview…')
    try {
      const report = await inspect(id)
      const response = await fetch(query('layer-comp-preview.png', {revision: session.revision, id}), {cache: 'no-store'})
      if (!response.ok) await jsonReply(response)
      const png = await response.blob()
      if (png.type !== 'image/png') throw new Error('Studio did not return a preview image.')
      if (stale()) throw new Error('Reload the current project before previewing.')
      session.url = URL.createObjectURL(png)
      field('image').src = session.url
      field('report').textContent = describe(report)
      field('proof').hidden = false
      status('Preview ready.')
    } catch (error) {
      status('', error.message)
    } finally {
      session.working = false
      sync()
    }
  }

  async function commit(edit, message, preferred, inspectId) {
    if (!session || stale() || session.working || !session.data || busy) return
    session.working = true
    status('Saving composition…')
    sync()
    let error
    try {
      const report = inspectId ? await inspect(inspectId) : null
      const saved = await apply([{op: 'edit_layer_comps', edit}], session.revision, reason => { error = reason })
      if (!saved) throw new Error(error || 'The composition could not be saved.')
      await load(preferred)
      if (report?.preserved.length || report?.missing.length || report?.position_skipped.length) {
        message += ' ' + describe(report).replace(/^.*?would change\. /, '')
      }
      status(message)
    } catch (failure) {
      status('', failure.message)
    } finally {
      session.working = false
      sync()
    }
  }

  function navigate(step) {
    const comps = list()
    const current = comps.findIndex(comp => comp.id === session?.data?.last_applied)
    const index = current === -1 ? (step === 1 ? 0 : comps.length - 1) : (current + step + comps.length) % comps.length
    const comp = comps[index]
    if (comp) commit({action: step === 1 ? 'next' : 'previous'}, 'Composition applied.', comp.id, comp.id)
  }

  function bind() {
    const on = (id, action) => field(id).addEventListener('click', action)
    const selectEdit = (action, message, extra = () => ({})) => {
      const comp = selected()
      if (comp) commit({action, id: comp.id, ...extra(comp)}, message, comp.id)
    }
    field('choice').addEventListener('change', () => { status(); showSelected() })
    field('settings').addEventListener('submit', event => {
      event.preventDefault()
      if (event.submitter !== field('capture')) return
      const id = newId()
      commit({action: 'capture', id, ...editsFromForm()}, 'Composition captured.', id)
    })
    on('close', () => field('dialog').close())
    on('reload', () => load(selected()?.id, true))
    on('preview', () => preview(selected()?.id))
    on('preview-working', () => preview('@working'))
    on('apply', () => {
      const comp = selected()
      if (comp) commit({action: 'apply', id: comp.id}, 'Composition applied.', comp.id, comp.id)
    })
    on('previous', () => navigate(-1))
    on('next', () => navigate(1))
    on('restore', () => commit({action: 'restore'}, 'Working state restored.', selected()?.id, '@working'))
    on('save-options', () => {
      if (field('settings').reportValidity()) selectEdit('set_options', 'Options saved.', editsFromForm)
    })
    on('update', () => selectEdit('update', 'Composition updated.', () => ({what: field('category').value})))
    on('duplicate', () => {
      const comp = selected()
      const id = newId()
      if (comp) commit({action: 'duplicate', id: comp.id, new_id: id}, 'Composition duplicated.', id)
    })
    on('up', () => selectEdit('reorder', 'Composition moved.', comp => ({index: list().indexOf(comp) - 1})))
    on('down', () => selectEdit('reorder', 'Composition moved.', comp => ({index: list().indexOf(comp) + 1})))
    on('clear-missing', () => selectEdit('clear_missing', 'Missing entries cleared.'))
    on('remove', () => selectEdit('remove', 'Composition removed.'))
    field('dialog').addEventListener('cancel', event => { if (session?.working) event.preventDefault() })
    field('dialog').addEventListener('close', () => {
      const opener = session?.opener
      discardPreview()
      session = undefined
      focusControl(opener) || focusControl($('.project-name'))
    })
  }

  return {markup, bind, open, sync}
})()
