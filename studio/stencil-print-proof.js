const StencilPrintProof = (() => {
  const markup = () => `
    <dialog id="stencil-print-proof-dialog" aria-labelledby="stencil-print-proof-title">
      <header class="between">
        <h2 id="stencil-print-proof-title">Print proof</h2>
        <button id="stencil-print-proof-close" type="button">Close</button>
      </header>
      <p>Review the saved stencil at actual size. Print at 100% on the chosen paper. The optional marks are for manual alignment.</p>
      <form id="stencil-print-proof-form">
        <div class="stencil-fields">
          <label>Paper
            <select id="stencil-print-proof-paper"><option value="letter">US Letter</option><option value="a4">A4</option></select>
          </label>
          <label>DPI <input id="stencil-print-proof-dpi" type="number" min="50" max="300" step="1" value="150" required></label>
          <label>Bleed (mm) <input id="stencil-print-proof-bleed" type="number" min="0" max="5" step="any" value="0" required></label>
          <label>Default fill <input id="stencil-print-proof-color" type="color" value="#222222"></label>
        </div>
        <p>Bleed can shrink holes and bridge narrow gaps.</p>
        <label><input id="stencil-print-proof-marks" type="checkbox" checked> Add manual alignment marks</label>
        <label><input id="stencil-print-proof-center" type="checkbox" checked> Center on paper</label>
        <fieldset id="stencil-print-proof-origin" hidden>
          <legend>Source origin from paper’s top left</legend>
          <div class="stencil-fields">
            <label>X (mm) <input id="stencil-print-proof-x" type="number" min="0" max="300" step="any" value="20" required disabled></label>
            <label>Y (mm) <input id="stencil-print-proof-y" type="number" min="0" max="300" step="any" value="20" required disabled></label>
          </div>
        </fieldset>
        <details>
          <summary>Individual piece colors</summary>
          <div class="stencil-fields" id="stencil-print-proof-pieces">
            <label>Piece <select id="stencil-print-proof-piece"></select></label>
            <label>Piece fill <input id="stencil-print-proof-piece-color" type="color" value="#222222"></label>
            <button id="stencil-print-proof-piece-set" type="button">Set piece color</button>
            <button id="stencil-print-proof-piece-reset" type="button">Use default</button>
          </div>
          <p id="stencil-print-proof-colors-status" role="status"></p>
        </details>
        <div class="stencil-fields">
          <button id="stencil-print-proof-review" type="submit">Preview print proof</button>
          <button id="stencil-print-proof-download" type="button" disabled>Download PNG</button>
        </div>
      </form>
      <p id="stencil-print-proof-status" role="status"></p>
      <img id="stencil-print-proof-image" alt="Colored physical-size paper proof" hidden>
    </dialog>`
  let stateSync

  function mount(api, stencil) {
    const get = id => document.getElementById('stencil-print-proof-' + id)
    const dialog = get('dialog'), opener = get('open'), form = get('form')
    const image = get('image'), status = get('status'), review = get('review'), download = get('download')
    const center = get('center'), piece = get('piece'), color = get('piece-color')
    const colorsStatus = get('colors-status')
    const colors = new Map()
    let session, project
    const number = value => String(Number(value.toFixed(4)))
    const numberField = id => get(id).valueAsNumber

    function clear() {
      session?.controller.abort()
      if (session?.url) URL.revokeObjectURL(session.url)
      session = undefined
      image.hidden = true
      image.removeAttribute('src')
      download.disabled = true
      review.disabled = false
    }

    function sync() {
      if (!dialog.open || !project) return
      if (project.prefix !== api.prefix() || project.revision !== api.snapshot()?.revision) {
        clear()
        project = undefined
        review.disabled = true
        status.textContent = 'The saved stencil changed. Close and reopen this proof.'
      }
    }

    function updatePiece() {
      color.value = colors.get(piece.value) ?? get('color').value
      const overridden = colors.has(piece.value)
      get('piece-reset').disabled = !overridden
      colorsStatus.textContent = `${piece.value}: ${overridden ? color.value : 'Default fill'} · ${colors.size} custom colors`
    }

    function invalidate() {
      if (!project) return
      clear()
      status.textContent = 'Preview to review these settings.'
    }

    opener.addEventListener('click', () => {
      const snapshot = api.snapshot()
      if (!snapshot || !stencil()) return
      clear()
      project = {prefix: api.prefix(), revision: snapshot.revision}
      colors.clear()
      piece.replaceChildren(...stencil().shapes.map(shape => new Option(shape.piece, shape.piece)))
      updatePiece()
      dialog.showModal()
      invalidate()
    })
    get('close').addEventListener('click', () => dialog.close())
    dialog.addEventListener('close', () => {
      clear()
      project = undefined
      opener.focus({preventScroll:true})
    })
    form.addEventListener('input', event => {
      if ([piece, color].includes(event.target)) return
      if (event.target === center) {
        get('origin').hidden = center.checked
        get('x').disabled = get('y').disabled = center.checked
      }
      if (event.target === get('color')) updatePiece()
      invalidate()
    })
    piece.addEventListener('change', updatePiece)
    get('piece-set').addEventListener('click', () => {
      colors.set(piece.value, color.value)
      updatePiece()
      invalidate()
    })
    get('piece-reset').addEventListener('click', () => {
      colors.delete(piece.value)
      updatePiece()
      invalidate()
    })

    form.addEventListener('submit', async event => {
      event.preventDefault()
      sync()
      if (!project) return
      clear()
      const current = {...project, controller:new AbortController()}
      session = current
      const spec = {
        paper:get('paper').value, dpi:numberField('dpi'), bleed_mm:numberField('bleed'),
        default_color:get('color').value, marks:get('marks').checked,
        colors:Array.from(colors, ([piece,color]) => ({piece,color})),
      }
      if (!center.checked) spec.origin_mm = [numberField('x'),numberField('y')]
      const options = {
        method:'POST', headers:{'Content-Type':'application/json'}, cache:'no-store',
        signal:current.controller.signal, body:JSON.stringify({revision:current.revision,spec}),
      }
      review.disabled = true
      status.textContent = 'Preparing print proof…'
      try {
        const endpoint = current.prefix + '/stencil-print-proof'
        const plan = await api.request(endpoint, options)
        if (session !== current || !dialog.open || plan.revision !== current.revision) return
        const response = await fetch(endpoint + '.png', options)
        if (!response.ok) throw new Error((await response.json()).error)
        const blob = await response.blob()
        sync()
        if (session !== current || !dialog.open) return
        current.blob = blob
        current.url = URL.createObjectURL(blob)
        image.src = current.url
        image.hidden = false
        download.disabled = false
        const dimensions = values => values.map(number).join(' × ')
        status.textContent = `${dimensions(plan.paper_size_mm)} mm · ${dimensions(plan.pixel_size)} px · Source at ${dimensions(plan.origin_mm)} mm · ${plan.registration_marks_mm.length} marks`
      } catch (error) {
        if (session === current && !current.controller.signal.aborted) {
          clear()
          status.textContent = error.message
        }
      } finally {
        if (session === current) review.disabled = false
      }
    })

    download.addEventListener('click', async () => {
      const current = session
      if (!current?.blob || download.disabled) return
      download.disabled = true
      try {
        if (await api.isCurrent(current.revision, () =>
          dialog.open && session === current && api.prefix() === current.prefix)) {
          api.download(current.blob, 'stencil-print-proof.png')
        } else {
          sync()
        }
      } catch (error) {
        if (session === current) {
          clear()
          status.textContent = error.message
        }
      } finally {
        if (session === current) download.disabled = false
      }
    })
    stateSync = sync
  }

  return {markup,mount,sync:() => stateSync?.()}
})()
