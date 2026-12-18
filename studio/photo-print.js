/* global $, apply, busy, doc, edit, focusControl, jsonReply, mode, photoLibraryState, projectPrefix, saveDownload, downloadIsCurrent */
const PhotoPrint = (() => {
  const field = name => $('#photo-print-' + name)
  let session
  const margins = ['top', 'right', 'bottom', 'left']
  const coordinates = ['x', 'y', 'width', 'height']
  const number = (name, label, min = 0, step = 'any') =>
    `<label>${label}<input type="number" id="photo-print-${name}" min="${min}" step="${step}" required></label>`

  function markup() {
    return `<dialog id="photo-print-dialog" aria-labelledby="photo-print-title">
      <header class="photo-library-heading">
        <h2 id="photo-print-title" tabindex="-1">Print layout</h2>
        <button id="photo-print-close" type="button">Close</button>
      </header>
      <div class="photo-print-body">
        <section class="photo-print-proof" aria-label="Print proof">
          <div class="photo-print-pages">
            <button type="button" id="photo-print-prev">Previous</button>
            <output id="photo-print-page" aria-live="polite"></output>
            <button type="button" id="photo-print-next">Next</button>
            <button type="button" id="photo-print-add-page">Add page</button>
            <button type="button" id="photo-print-remove-page">Remove empty page</button>
          </div>
          <div id="photo-print-board">
            <img id="photo-print-image" alt="" hidden>
            <div id="photo-print-guide" aria-hidden="true"></div>
            <div id="photo-print-overlays" aria-label="Cells on this page"></div>
          </div>
        </section>
        <div class="photo-print-controls">
          <details open>
            <summary>Paper and output</summary>
            <form id="photo-print-settings">
              <fieldset id="photo-print-settings-fields" disabled>
                <label>Paper<select id="photo-print-paper"><option value="letter">Letter</option><option value="a4">A4</option><option value="custom">Custom</option></select></label>
                ${number('custom-width', 'Paper width (in)', 1)}
                ${number('custom-height', 'Paper height (in)', 1)}
                <label>Orientation<select id="photo-print-orientation"><option value="portrait">Portrait</option><option value="landscape">Landscape</option></select></label>
                ${margins.map(side => number('margin-' + side, side[0].toUpperCase() + side.slice(1) + ' margin (in)')).join('')}
                ${number('ppi', 'Resolution (ppi)', 72, 1)}
                <label>Photo fit<select id="photo-print-fit"><option value="fit">Fit entire photo</option><option value="fill">Fill cell and crop</option></select></label>
                <label>Paper color<input type="color" id="photo-print-background"></label>
                <button type="submit">Save paper settings</button>
              </fieldset>
            </form>
          </details>
          <details open>
            <summary>Photo cells</summary>
            <form id="photo-print-cell">
              <fieldset id="photo-print-cell-fields" disabled>
                <label>Cell<select id="photo-print-cell-id"></select></label>
                <label>Source photo<select id="photo-print-source"></select></label>
                ${number('cell-page', 'Cell page', 1, 1)}
                ${coordinates.map(key => number(key, key.toUpperCase()[0] + key.slice(1) + ' (in)', key.length === 1 ? 0 : 0.1)).join('')}
                <p id="photo-print-crop" role="status" hidden>Fill crops this photo to the cell.</p>
                <div class="photo-print-actions">
                  <button type="submit" id="photo-print-save-cell">Add cell</button>
                  <button type="button" id="photo-print-remove-cell">Remove cell</button>
                  <button type="button" id="photo-print-back">Send to back</button>
                  <button type="button" id="photo-print-front">Bring to front</button>
                </div>
              </fieldset>
            </form>
          </details>
          <details>
            <summary>Templates</summary>
            <form id="photo-print-templates">
              <fieldset id="photo-print-template-fields" disabled>
                <label>Template name<input id="photo-print-template-name" maxlength="160" required></label>
                <button type="submit" id="photo-print-save-template">Save layout as template</button>
                <label>Saved template<select id="photo-print-template-id"></select></label>
                <div class="photo-print-actions">
                  <button type="button" id="photo-print-apply-template">Replace layout</button>
                  <button type="button" id="photo-print-export-template">Export template</button>
                  <button type="button" id="photo-print-remove-template">Remove template</button>
                  <button type="button" id="photo-print-import-template">Import template…</button>
                  <input type="file" id="photo-print-template-file" accept=".json,application/json" hidden>
                </div>
              </fieldset>
            </form>
          </details>
        </div>
      </div>
      <footer>
        <p id="photo-print-status" role="status"></p>
        <div class="photo-print-actions">
          <button type="button" id="photo-print-reload">Reload saved layout</button>
          <button type="button" id="photo-print-undo">Undo</button>
          <button type="button" id="photo-print-redo">Redo</button>
          <button type="button" id="photo-print-png">Download page PNG</button>
          <button type="button" id="photo-print-pdf" class="cta">Download PDF</button>
        </div>
      </footer>
    </dialog>`
  }

  const status = text => { field('status').textContent = text }
  const options = (name, items, selected) => {
    field(name).replaceChildren(...items.map(([id, label]) => new Option(label, id, false, id === selected)))
  }
  const view = () => session?.view
  const selectedCell = () => view()?.cells.find(item => item.cell.id === session.cell)
  const current = s => session === s && mode === 'photo' && field('dialog').open
  const pinned = s => current(s) && s.view?.revision === doc.revision
  const canEdit = () => session && pinned(session) && !session.saving && !session.loading

  function clearImage(s) {
    s.proof?.abort()
    s.proof = null
    if (s.image) URL.revokeObjectURL(s.image)
    s.image = ''
    field('image').hidden = true
    field('image').removeAttribute('src')
  }

  function setRect(element, rect, plan) {
    for (const [style, value] of Object.entries({
      left: rect.x / plan.width, top: rect.y / plan.height,
      width: rect.width / plan.width, height: rect.height / plan.height,
    })) element.style[style] = value * 100 + '%'
  }

  function paintControls() {
    const s = session, plan = view()
    if (!plan) return
    const {settings, pages} = plan.layout
    field('page').value = `Page ${s.page} of ${pages}`
    field('board').style.aspectRatio = `${plan.width} / ${plan.height}`
    setRect(field('guide'), plan.printable, plan)
    const displayed = plan.cells.filter(item => item.cell.page === s.page)
    field('overlays').replaceChildren(...displayed.map(item => {
      const button = document.createElement('button')
      button.type = 'button'
      button.dataset.printCell = item.cell.id
      button.title = item.name || 'Empty cell'
      button.setAttribute('aria-label', `${button.title}, ${item.cell.id}`)
      button.setAttribute('aria-pressed', String(s.cell === item.cell.id))
      if (!item.cell.photo) button.classList.add('empty')
      setRect(button, item.cell.rect, plan)
      return button
    }))
    const cell = selectedCell()
    options('cell-id', [['','New cell'],...displayed.map(item => [item.cell.id,item.name || item.cell.id])], s.cell)
    options('source', [['','Empty cell'],...photoLibraryState().photos.map(photo => [photo.id,photo.name])],
      cell?.cell.photo || (cell ? '' : s.initialPhoto))
    const area = plan.printable
    const rect = cell?.cell.rect ?? {x:area.x,y:area.y,width:Math.min(area.width,4),height:Math.min(area.height,3)}
    for (const key of coordinates) field(key).value = Number(rect[key].toFixed(6))
    field('cell-page').value = s.page
    field('cell-page').max = pages
    field('crop').hidden = !cell?.cropped
    field('save-cell').textContent = cell ? 'Save cell' : 'Add cell'
    field('paper').value = settings.paper
    field('custom-width').value = settings.custom_width
    field('custom-height').value = settings.custom_height
    field('orientation').value = settings.landscape ? 'landscape' : 'portrait'
    for (const margin of margins) field('margin-' + margin).value = settings.margins[margin]
    field('ppi').value = settings.ppi
    field('fit').value = settings.fit
    field('background').value = '#' + settings.background.map(value => value.toString(16).padStart(2,'0')).join('')
    const previous = field('template-id').value
    options('template-id', [['','Choose a template'],...plan.templates.map(item => [item.id,item.name])], previous)
    sync()
  }

  function sync() {
    const s = session
    if (!s) return
    if (mode !== 'photo') { field('dialog').close(); return }
    const plan = view(), stale = plan && plan.revision !== doc.revision
    if (stale && !s.saving && !s.loading) {
      clearImage(s)
      if (!s.dirty && s.requestedRevision !== doc.revision) { load(); return }
      status('The project changed. Reload the print layout before saving.')
    }
    const ready = canEdit(), reserved = !ready || Boolean(s.dirty), cell = selectedCell()
    for (const kind of ['settings','cell','template']) field(kind + '-fields').disabled = !ready
    for (const part of ['custom-width','custom-height']) {
      const show = field('paper').value === 'custom'
      field(part).disabled = !show
      field(part).closest('label').hidden = !show
    }
    field('cell-id').disabled = Boolean(s.dirty)
    field('prev').disabled = reserved || s.page <= 1
    field('next').disabled = reserved || s.page >= (plan?.layout.pages ?? 1)
    field('add-page').disabled = reserved || plan?.layout.pages >= 50
    field('remove-page').disabled = reserved || plan?.layout.pages <= 1 || plan?.layout.cells.some(cell => cell.page === s.page)
    for (const name of ['remove-cell','back','front']) field(name).disabled = reserved || !cell
    for (const name of ['apply-template','export-template','remove-template']) field(name).disabled = reserved || !field('template-id').value
    field('save-template').disabled = reserved || !plan?.saved
    for (const name of ['png','pdf']) field(name).disabled = reserved || Boolean(s.proof || s.download)
    for (const name of ['undo','redo','import-template']) field(name).disabled = reserved
    field('reload').disabled = s.loading || s.saving
    field('settings').querySelector('button').disabled = s.dirty === 'cell'
    field('save-cell').disabled = s.dirty === 'settings'
  }

  async function load() {
    const s = session
    if (!s || s.loading || s.saving) return
    s.read?.abort()
    clearImage(s)
    const controller = s.read = new AbortController()
    const revision = s.requestedRevision = doc.revision
    s.loading = true
    status('Loading print layout…')
    sync()
    try {
      const response = await fetch(projectPrefix + '/photo-print-layout?' + new URLSearchParams({revision}),
        {cache:'no-store',signal:controller.signal})
      const plan = await jsonReply(response)
      if (!current(s) || controller.signal.aborted || plan.revision !== doc.revision) return
      s.view = plan
      s.page = Math.min(s.page, plan.layout.pages)
      if (!plan.layout.cells.some(cell => cell.id === s.cell && cell.page === s.page)) s.cell = ''
      paintControls()
      status('')
      proof()
    } catch (error) {
      if (current(s) && !controller.signal.aborted) status(error.message)
    } finally {
      if (current(s)) { s.loading = false; sync() }
    }
  }

  function requestPage(endpoint, payload, signal) {
    return fetch(projectPrefix + '/' + endpoint,{
      method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify(payload),signal,
    })
  }

  async function proof() {
    const s = session
    if (!s || !pinned(s)) return
    clearImage(s)
    const controller = s.proof = new AbortController()
    sync()
    const {revision} = s.view, page = s.page
    try {
      let response
      for (const delay of [120, 240, 480, 960, 0]) {
        if (!pinned(s) || controller.signal.aborted) return
        response = await requestPage('photo-print-page.png',{revision,page},controller.signal)
        if (response.status !== 503 || !delay) break
        // An aborted proof can still be releasing the shared render permit.
        await response.text()
        await new Promise(resolve => setTimeout(resolve, delay))
      }
      if (!response.ok) await jsonReply(response)
      const image = await response.blob()
      if (!pinned(s) || controller.signal.aborted || page !== s.page) return
      s.image = URL.createObjectURL(image)
      field('image').src = s.image
      field('image').alt = `Proof for print page ${page}`
      field('image').hidden = false
    } catch (error) {
      if (pinned(s) && !controller.signal.aborted) status(error.message)
    } finally {
      if (current(s) && s.proof === controller) { s.proof = null; sync() }
    }
  }

  async function save(change, location = {}, history) {
    const s = session
    if (!canEdit() || busy) return
    s.saving = true
    status('Saving print layout…')
    sync()
    const revision = s.view.revision, report = message => status(message)
    try {
      const ok = history
        ? await edit(history, undefined, revision, report)
        : await apply([{op:'edit_photo_print',edit:change}], revision, report)
      if (!ok || !current(s)) return
      s.dirty = ''
      Object.assign(s, location)
      s.saving = false
      await load()
    } finally {
      if (current(s)) { s.saving = false; sync() }
    }
  }

  function freshId(prefix, values) {
    let next = 1
    const ids = new Set(values.map(item => item.id))
    while (ids.has(prefix + next)) next++
    return prefix + next
  }

  function changePage(delta) {
    if (!canEdit() || session.dirty) return
    session.page += delta
    session.cell = ''
    paintControls()
    proof()
  }

  async function download(kind) {
    const s = session
    if (!canEdit() || s.dirty || s.download) return
    const controller = s.download = new AbortController()
    const revision = s.view.revision, page = s.page
    sync()
    const active = () => pinned(s) && !controller.signal.aborted
    try {
      let blob, filename
      if (kind === 'template') {
        const params = new URLSearchParams({revision,id:field('template-id').value})
        const response = await fetch(projectPrefix + '/photo-print-template?' + params, {signal:controller.signal})
        const data = await jsonReply(response)
        if (data.revision !== revision) return
        blob = new Blob([JSON.stringify(data.template, null, 2)],{type:'application/json'})
        filename = data.template.id + '.json'
      } else {
        const pdf = kind === 'pdf', endpoint = pdf ? 'photo-print.pdf' : 'photo-print-page.png'
        const response = await requestPage(endpoint, pdf ? {revision} : {revision,page}, controller.signal)
        if (!response.ok) await jsonReply(response)
        blob = await response.blob()
        filename = pdf ? 'print-layout.pdf' : `print-page-${page}.png`
      }
      if (await downloadIsCurrent(revision,active)) saveDownload(blob,filename)
    } catch (error) {
      if (current(s) && !controller.signal.aborted) status(error.message)
    } finally {
      if (current(s)) { s.download = null; sync() }
    }
  }

  function bind() {
    const dialog = field('dialog'), open = $('#photo-library-print-open')
    open.addEventListener('click', () => {
      if (mode !== 'photo' || session || busy) return
      session = {page:1,cell:'',initialPhoto:$('#photo-library-meta')?.dataset.photo || '',dirty:''}
      dialog.showModal()
      focusControl(field('title'))
      load()
    })
    field('close').addEventListener('click', () => dialog.close())
    dialog.addEventListener('close', () => {
      if (!session) return
      session.read?.abort()
      session.download?.abort()
      clearImage(session)
      session = null
      focusControl(open)
    })
    field('reload').addEventListener('click', () => { session.dirty = ''; load() })
    field('undo').addEventListener('click', () => save(null,{},'undo'))
    field('redo').addEventListener('click', () => save(null,{},'redo'))
    field('prev').addEventListener('click', () => changePage(-1))
    field('next').addEventListener('click', () => changePage(1))
    field('add-page').addEventListener('click', () => save({action:'add_page'},{page:view().layout.pages + 1,cell:''}))
    field('remove-page').addEventListener('click', () => save({action:'remove_page',page:session.page},{page:Math.min(session.page,view().layout.pages - 1),cell:''}))
    const pick = id => {
      if (!canEdit() || session.dirty) return
      session.cell = id
      paintControls()
    }
    field('overlays').addEventListener('click', event => {
      const button = event.target.closest('[data-print-cell]')
      if (!button) return
      pick(button.dataset.printCell)
      field('cell-id').focus()
    })
    field('cell-id').addEventListener('change', event => pick(event.target.value))
    field('settings').addEventListener('input', () => { session.dirty = 'settings'; sync() })
    field('cell').addEventListener('input', event => {
      if (event.target !== field('cell-id')) { session.dirty = 'cell'; sync() }
    })
    field('settings').addEventListener('submit', event => {
      event.preventDefault()
      const settings = {
        paper:field('paper').value, landscape:field('orientation').value === 'landscape',
        custom_width:field('custom-width').valueAsNumber,custom_height:field('custom-height').valueAsNumber,
        ppi:field('ppi').valueAsNumber,fit:field('fit').value,
        margins:Object.fromEntries(margins.map(side => [side,field('margin-' + side).valueAsNumber])),
        background:field('background').value.slice(1).match(/../g).map(channel => Number.parseInt(channel,16)),
      }
      save({action:'set_settings',settings})
    })
    field('cell').addEventListener('submit', event => {
      event.preventDefault()
      const id = session.cell || freshId('cell-',view().layout.cells), page = field('cell-page').valueAsNumber
      const rect = Object.fromEntries(coordinates.map(key => [key,field(key).valueAsNumber]))
      const photo = field('source').value || null
      save({action:session.cell ? 'set_cell' : 'add_cell',cell:{id,page,rect,photo}}, {cell:id,page})
    })
    field('remove-cell').addEventListener('click', () => save({action:'remove_cell',id:session.cell},{cell:''}))
    for (const side of ['back','front']) field(side).addEventListener('click', () =>
      save({action:'stack_cell',id:session.cell,order:'to_' + side}))
    field('template-id').addEventListener('change', sync)
    field('templates').addEventListener('submit', event => {
      event.preventDefault()
      const name = field('template-name').value.trim()
      if (name) save({action:'save_template',id:freshId('template-',view().templates),name})
    })
    field('apply-template').addEventListener('click', () =>
      save({action:'apply_template',id:field('template-id').value},{page:1,cell:''}))
    field('remove-template').addEventListener('click', () =>
      save({action:'remove_template',id:field('template-id').value}))
    field('import-template').addEventListener('click', () => field('template-file').click())
    field('template-file').addEventListener('change', async event => {
      const s = session, file = event.target.files[0]
      event.target.value = ''
      if (!file || !canEdit() || s.dirty) return
      if (file.size > 256 * 1024) { status('Print template exceeds 256 KiB.'); return }
      try {
        const template = JSON.parse(await file.text())
        if (pinned(s) && !s.dirty) await save({action:'import_template',template})
      } catch (error) { if (current(s)) status(error.message) }
    })
    for (const [button,format] of [['export-template','template'],['png','png'],['pdf','pdf']]) {
      field(button).addEventListener('click', () => download(format))
    }
  }

  return {markup,bind,sync}
})()
