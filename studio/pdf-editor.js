const PdfEditor = (() => {
  const el = id => document.getElementById('pdf-' + id)
  const pt = value => String(Number(value.toFixed(3)))
  const svgNS = 'http://www.w3.org/2000/svg'
  const markup = () => `
    <dialog id="pdf-dialog" aria-labelledby="pdf-title">
      <header><h2 id="pdf-title">PDF pages</h2><button id="pdf-close" type="button">Close</button></header>
      <div class="pdf-import-row">
        <form id="pdf-import">
          <label>Local PDF <input id="pdf-file" type="file" accept=".pdf,application/pdf" required></label>
          <label id="pdf-replace-field" hidden><input id="pdf-replace" type="checkbox"> Replace saved PDF</label>
          <button type="submit">Import PDF</button>
        </form>
        <button id="pdf-reload" type="button">Reload saved state</button>
      </div>
      <p id="pdf-error" role="alert" hidden></p>
      <p id="pdf-status" role="status"></p>
      <div id="pdf-saved" class="pdf-layout" hidden>
        <aside aria-label="PDF page and search controls">
          <label for="pdf-page">Page</label>
          <select id="pdf-page"></select>
          <div class="pdf-actions">
            <button id="pdf-rotate-left" type="button">Rotate left</button>
            <button id="pdf-rotate-right" type="button">Rotate right</button>
            <button id="pdf-move-up" type="button">Move earlier</button>
            <button id="pdf-move-down" type="button">Move later</button>
            <button id="pdf-remove-page" type="button">Remove page</button>
          </div>
          <form id="pdf-search">
            <label>Find text <input id="pdf-query" type="search" maxlength="256" required></label>
            <button type="submit">Find</button>
          </form>
          <p id="pdf-search-status" role="status"></p>
          <ul id="pdf-results" aria-label="Search results"></ul>
          <button id="pdf-save-location" type="button" hidden>Save selected location</button>
          <label for="pdf-location">Saved locations</label>
          <select id="pdf-location"></select>
          <button id="pdf-remove-location" type="button" hidden>Remove location</button>
        </aside>
        <section aria-label="PDF page preview">
          <div id="pdf-preview-frame">
            <img id="pdf-preview" alt="PDF page preview">
            <svg id="pdf-overlay" aria-hidden="true"></svg>
          </div>
          <p id="pdf-preview-warning" role="status" hidden></p>
          <details><summary>Page text</summary><pre id="pdf-text"></pre></details>
          <div class="pdf-actions">
            <button id="pdf-undo" type="button">Undo</button>
            <button id="pdf-redo" type="button">Redo</button>
            <button id="pdf-download" type="button">Download PDF</button>
          </div>
        </section>
        <section class="pdf-annotations" aria-label="Page annotations">
          <label for="pdf-annotation">Annotation</label>
          <select id="pdf-annotation"></select>
          <form id="pdf-annotation-form">
            <label>Type
              <select id="pdf-kind"><option value="note">Note</option><option value="highlight">Highlight</option></select>
            </label>
            <label>Bounds (unrotated points)
              <input id="pdf-bounds" type="text" aria-describedby="pdf-bounds-help" placeholder="x0, y0, x1, y1" required>
            </label>
            <small id="pdf-bounds-help">Click the page to place a note or select a match to use its bounds.</small>
            <label>Text <textarea id="pdf-comment" rows="3" maxlength="4096"></textarea></label>
            <button type="submit">Save annotation</button>
          </form>
          <button id="pdf-remove-annotation" type="button" hidden>Remove annotation</button>
        </section>
      </div>
    </dialog>`

  function mount(api) {
    const dialog = el('dialog')
    let snapshot
    let documentPdf
    let selectedId
    let selectedAnnotation = ''
    let selectedHit
    let hits = []
    let query = ''
    let incompletePages = 0
    let pending = false

    const error = message => {
      el('error').textContent = message
      el('error').hidden = !message
    }
    const status = text => { el('status').textContent = text }
    const endpoint = (name, args = {}) =>
      api.prefix() + '/' + name + '?' + new URLSearchParams({revision: snapshot.revision, ...args})
    const selectedPage = () => documentPdf?.selected
    const svg = (name, attrs) => {
      const entry = document.createElementNS(svgNS, name)
      for (const [key, value] of Object.entries(attrs)) entry.setAttribute(key, value)
      return entry
    }

    async function during(action) {
      if (pending || !dialog.open) return
      pending = true
      dialog.setAttribute('aria-busy', 'true')
      error('')
      try {
        return await action()
      } catch (failure) {
        error(failure.message)
      } finally {
        pending = false
        dialog.removeAttribute('aria-busy')
      }
    }

    function clearSearch() {
      selectedHit = null
      hits = []
      query = ''
      incompletePages = 0
      el('results').replaceChildren()
      el('search-status').textContent = ''
      el('location').value = ''
      el('remove-location').hidden = true
      el('save-location').hidden = true
    }

    function displayBounds(bounds, matrix) {
      const [a,b,c,d,e,f] = matrix
      const [x0,y0,x1,y1] = bounds
      const corners = [[x0,y0],[x0,y1],[x1,y0],[x1,y1]]
      const xs = corners.map(([x,y]) => a*x+c*y+e)
      const ys = corners.map(([x,y]) => b*x+d*y+f)
      return [Math.min(...xs),Math.min(...ys),Math.max(...xs),Math.max(...ys)]
    }

    function drawOverlay() {
      const page = selectedPage()
      if (!page) return
      const overlay = el('overlay')
      overlay.setAttribute('viewBox', `0 0 ${page.width} ${page.height}`)
      overlay.replaceChildren()
      const rectangle = (bounds, className, data = {}) => {
        const [x,y,x1,y1] = bounds
        overlay.append(svg('rect', {x,y,width:x1-x,height:y1-y,class:className,
          'vector-effect':'non-scaling-stroke', ...data}))
      }
      for (const annotation of page.annotations) {
        const selected = annotation.id === selectedAnnotation
        rectangle(annotation.display_bounds, `pdf-mark ${annotation.kind}${selected ? ' selected' : ''}`,
          {'data-annotation':annotation.id})
      }
      if (selectedHit?.page === page.id) {
        rectangle(displayBounds(selectedHit.bounds,page.source_to_display), 'pdf-match')
      }
    }

    function annotationForm(id, suggested = null) {
      selectedAnnotation = id
      const annotation = selectedPage()?.annotations.find(item => item.id === id)
      el('annotation').value = id
      el('kind').value = annotation?.kind ?? (suggested ? 'highlight' : 'note')
      el('bounds').value = (annotation?.bounds ?? suggested)?.join(', ') ?? ''
      el('comment').value = annotation?.text ?? ''
      el('remove-annotation').hidden = !annotation
      drawOverlay()
    }

    async function showPage(id, focus = null) {
      const data = await api.request(endpoint('pdf-pages', {page:id}), {cache:'no-store'})
      if (!dialog.open) return
      const page = data.selected
      // Change the visible target and its related controls only after the page has loaded.
      if (focus || selectedId !== page.id) {
        selectedHit = focus
        selectedAnnotation = ''
      } else if (selectedHit && !hits.includes(selectedHit)) {
        selectedHit = data.locations.find(item => item.id === selectedHit.id) ?? null
      }
      el('save-location').hidden = !hits.includes(selectedHit)
      documentPdf = data
      selectedId = page.id
      el('page').replaceChildren(...data.pages.map(item =>
        new Option(`Page ${item.position} · ${pt(item.width)} × ${pt(item.height)} pt`,item.id)))
      el('page').value = page.id
      el('move-up').disabled = page.position <= 1
      el('move-down').disabled = page.position >= data.pages.length
      el('remove-page').disabled = data.pages.length <= 1
      el('preview-frame').style.aspectRatio = `${page.width} / ${page.height}`
      el('preview').hidden = false
      el('preview').src = endpoint('pdf-page.svg', {page:page.id})
      el('preview').alt = `PDF page ${page.position}`
      el('preview-warning').textContent = (page.warnings ?? []).join(' ')
      el('preview-warning').hidden = !(page.warnings?.length)
      el('text').textContent = page.text ?? ''
      el('annotation').replaceChildren(new Option('New annotation',''),...page.annotations.map(item =>
        new Option(`${item.kind === 'note' ? 'Note' : 'Highlight'} · ${item.text || item.id}`,item.id)))
      annotationForm(page.annotations.some(item => item.id === selectedAnnotation) ? selectedAnnotation : '',
        selectedHit?.page === page.id ? selectedHit.bounds : null)
      const location = selectedHit?.id ?? ''
      el('location').replaceChildren(new Option('Choose a saved location',''),
        ...data.locations.map(item => new Option(`${item.query} · Page ${item.position}`,item.id)))
      el('location').value = data.locations.some(item => item.id === location) ? location : ''
      el('remove-location').hidden = !el('location').value
      status(`Page ${page.position} of ${data.pages.length} · ${page.rotation}° clockwise`)
    }

    function showResults() {
      const resultStatus = `${hits.length} ${hits.length===1?'match':'matches'}`
      const warning = incompletePages ? ` · Limited search on ${incompletePages} pages` : ''
      const truncated = hits.length>160 ? ' · First 160 shown' : ''
      el('search-status').textContent = resultStatus + warning + truncated
      const buttons = hits.slice(0,160).map(hit => {
        const item = document.createElement('li')
        const button = document.createElement('button')
        button.type = 'button'
        button.textContent = `Page ${hit.position} · ${hit.snippet}`
        button.addEventListener('click', () => during(async () => {
          await showPage(hit.page, hit)
        }))
        item.append(button)
        return item
      })
      el('results').replaceChildren(...buttons)
    }

    async function load() {
      snapshot = api.snapshot()
      el('saved').hidden = true
      el('replace-field').hidden = !snapshot.pdf
      el('replace').checked = false
      if (!snapshot.pdf) {
        documentPdf = null
        selectedId = null
        status('Import a local PDF to organize pages, search text and add annotations.')
        return
      }
      status('Loading saved PDF…')
      const info = await api.request(endpoint('pdf-pages'), {cache:'no-store'})
      if (!dialog.open) return
      const positions = new Map(info.pages.map(page => [page.id, page.position]))
      if (selectedHit && !positions.has(selectedHit.page)) {
        selectedHit = null
        el('save-location').hidden = true
      }
      hits = hits.filter(hit => positions.has(hit.page))
      for (const hit of hits) hit.position = positions.get(hit.page)
      hits.sort((a,b) => a.position - b.position)
      if (query) showResults()
      const page = info.pages.find(item => item.id === selectedId) ?? info.pages[0]
      await showPage(page.id)
      el('saved').hidden = false
    }

    const commit = edit => during(async () => {
      if (await api.commit([{op:'edit_pdf',edit}],snapshot.revision,error) && dialog.open) await load()
    })
    const submit = (id, handler) => el(id).addEventListener('submit', event => {
      event.preventDefault()
      handler()
    })
    const click = (id, handler) => el(id).addEventListener('click', handler)

    click('open', () => {
      clearSearch()
      dialog.showModal()
      during(load)
    })
    click('close', () => dialog.close())
    click('reload', () => during(async () => {
      clearSearch()
      await api.reload()
      await load()
    }))
    submit('import', () => during(async () => {
      const file = el('file').files[0]
      if (!file || file.size > 8*1024*1024) throw new Error('Choose a PDF of up to 8 MiB.')
      const replace = el('replace').checked
      if (snapshot.pdf && !replace) throw new Error('Select Replace saved PDF to use new source pages.')
      const revision = snapshot.revision
      const data = await new Promise((resolve,reject) => {
        const reader = new FileReader()
        reader.onload = () => resolve(reader.result.split(',')[1])
        reader.onerror = () => reject(new Error('Could not read the local PDF.'))
        reader.readAsDataURL(file)
      })
      if (!dialog.open) return
      if (await api.commit([{op:'import_pdf',data,replace}],revision,error) && dialog.open) {
        el('file').value = ''
        selectedId = null
        selectedAnnotation = ''
        clearSearch()
        await load()
      }
    }))
    el('page').addEventListener('change', event => {
      const id = event.target.value
      event.target.value = selectedId
      if (id !== selectedId) during(() => showPage(id))
    })
    click('rotate-left', () => commit({kind:'rotate_page',page:selectedId,degrees:-90}))
    click('rotate-right', () => commit({kind:'rotate_page',page:selectedId,degrees:90}))
    click('move-up', () => commit({kind:'move_page',page:selectedId,to:selectedPage().position-1}))
    click('move-down', () => commit({kind:'move_page',page:selectedId,to:selectedPage().position+1}))
    click('remove-page', () => commit({kind:'remove_page',page:selectedId}))
    el('preview').addEventListener('error', () => {
      if (!selectedPage() || !dialog.open) return
      el('preview-warning').hidden = false
      el('preview-warning').textContent = (selectedPage().warnings ?? []).join(' ')
        || 'The local page preview is unavailable. The edited PDF remains available for download.'
    })
    el('annotation').addEventListener('change', event => annotationForm(event.target.value))
    el('overlay').addEventListener('click', event => {
      const page = selectedPage()
      if (!page || pending) return
      if (event.target.dataset.annotation) {
        annotationForm(event.target.dataset.annotation)
        return
      }
      const box = el('overlay').getBoundingClientRect()
      const x = (event.clientX - box.left)*page.width/box.width
      const y = (event.clientY - box.top)*page.height/box.height
      const [a,b,c,d,e,f] = page.source_to_display
      const sourceX = Math.max(0,Math.min(page.source_width - 1,d*(x-e)-c*(y-f)))
      const sourceY = Math.max(0,Math.min(page.source_height - 1,-b*(x-e)+a*(y-f)))
      annotationForm('')
      el('bounds').value = [sourceX,sourceY,Math.min(page.source_width,sourceX+18),
        Math.min(page.source_height,sourceY+18)].map(pt).join(', ')
      el('comment').focus()
    })
    submit('annotation-form', () => {
      const pieces = el('bounds').value.split(',')
      const bounds = pieces.map(Number)
      if (pieces.length !== 4 || pieces.some(value => !value.trim()) || bounds.some(value => !Number.isFinite(value))) {
        error('Enter four point coordinates separated by commas.')
        return
      }
      const id = selectedAnnotation || 'annotation-' + crypto.randomUUID()
      selectedAnnotation = id
      commit({kind:'set_annotation',id,page:selectedId,annotation:el('kind').value,bounds,text:el('comment').value})
    })
    click('remove-annotation', () => {
      const id = selectedAnnotation
      if (id) commit({kind:'remove_annotation',id})
    })
    submit('search', () => during(async () => {
      clearSearch()
      query = el('query').value
      const report = await api.request(endpoint('pdf-search',{query}), {cache:'no-store'})
      hits = report.hits
      incompletePages = report.incomplete_pages.length
      showResults()
      drawOverlay()
    }))
    click('save-location', () => {
      if (!hits.includes(selectedHit) || selectedHit.page !== selectedId) return
      const local = hits.filter(hit => hit.page === selectedHit.page).indexOf(selectedHit) + 1
      commit({kind:'save_location',id:'location-' + crypto.randomUUID(),
        query,page:selectedHit.page,hit:local})
    })
    el('location').addEventListener('change', event => {
      const location = documentPdf?.locations.find(item => item.id === event.target.value)
      event.target.value = selectedHit?.id ?? ''
      if (pending) return
      if (location) {
        during(() => showPage(location.page, location))
      } else {
        selectedHit = null
        event.target.value = ''
        el('remove-location').hidden = true
        drawOverlay()
      }
    })
    click('remove-location', () => {
      const id = el('location').value
      if (id) commit({kind:'remove_location',id})
    })
    for (const action of ['undo','redo']) {
      click(action, () => during(async () => {
        if (await api.history(action,snapshot.revision,error) && dialog.open) await load()
      }))
    }
    click('download', () => during(async () => {
      const revision = snapshot.revision
      const response = await fetch(endpoint('pdf-export.pdf'),{cache:'no-store'})
      if (!response.ok) throw new Error((await response.json()).error ?? 'Could not export the PDF.')
      const data = await response.blob()
      if (!await api.isCurrent(revision, () => dialog.open)) return
      const filename = response.headers.get('Content-Disposition')?.match(/filename="([^"]+)"/)?.[1]
      api.download(data,filename ?? 'reviewed.pdf')
    }))
  }

  return {markup,mount}
})()
