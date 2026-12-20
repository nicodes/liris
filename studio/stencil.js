const StencilEditor = (() => {
  const svgNS = 'http://www.w3.org/2000/svg'
  const mm = value => String(Number(value.toFixed(6)))
  const element = id => document.getElementById('stencil-' + id)
  const markup = () => `
    <dialog id="stencil-dialog" aria-labelledby="stencil-title">
      <header><h2 id="stencil-title">Stencil</h2><button type="button" id="stencil-close">Close</button></header>
      <div class="stencil-content">
        <form id="stencil-import">
          <label>Artwork <input id="stencil-file" type="file" accept=".svg,.png,.jpg,.jpeg" required></label>
          <div class="stencil-fields" id="stencil-raster" hidden>
            <label>Threshold <input id="stencil-threshold" disabled type="number" min="0" max="255" step="1" value="128" required></label>
            <label>Source DPI <input id="stencil-dpi" disabled type="number" min="12" max="1200" step="any" value="96" required></label>
          </div>
          <label id="stencil-replace-field" hidden><input id="stencil-replace" type="checkbox"> Replace saved stencil</label>
          <button id="stencil-import-submit" type="submit">Import artwork</button>
        </form>
        <p id="stencil-error" role="alert" hidden></p>
        <p id="stencil-status" role="status"></p>
        <div class="stencil-fields">
          <button id="stencil-undo" type="button">Undo</button>
          <button id="stencil-redo" type="button">Redo</button>
          <button id="stencil-reload" type="button">Reload saved stencil</button>
        </div>
        <div id="stencil-saved" class="stencil-layout" hidden>
          <section class="stencil-paper" aria-label="Cut preview">
            <svg id="stencil-preview" role="img" aria-label="Stencil on its physical sheet"></svg>
            <div class="stencil-fields">
              <button id="stencil-prepare" type="button" aria-haspopup="dialog">Prepare sheets</button>
              <button id="stencil-placement-open" type="button" aria-haspopup="dialog">Place copies…</button>
              <button id="stencil-download" type="button">Download SVG</button>
              <button id="stencil-registration-open" type="button" aria-haspopup="dialog">Manual registration…</button>
              <button id="stencil-print-proof-open" type="button" aria-haspopup="dialog">Print proof…</button>
            </div>
          </section>
          <section class="stencil-geometry" aria-label="Stencil geometry">
            <form id="stencil-sheet">
              <div class="stencil-fields">
                <label>Width (mm) <input id="stencil-width" type="number" min="0.01" max="10000" step="any" required></label>
                <label>Height (mm) <input id="stencil-height" type="number" min="0.01" max="10000" step="any" required></label>
              </div>
              <button type="submit">Resize sheet</button>
            </form>
            <label for="stencil-contour">Contour</label>
            <select id="stencil-contour"></select>
            <p id="stencil-measure"></p>
            <div id="stencil-details" hidden>
              <form id="stencil-point-form">
                <label for="stencil-point">Path point</label>
                <select id="stencil-point"></select>
                <div class="stencil-fields">
                  <label>X (mm) <input id="stencil-x" type="number" step="any" required></label>
                  <label>Y (mm) <input id="stencil-y" type="number" step="any" required></label>
                </div>
                <button type="submit">Set point</button>
              </form>
              <form id="stencil-move">
                <div class="stencil-fields">
                  <label>Move X (mm) <input id="stencil-dx" type="number" step="any" value="0" required></label>
                  <label>Move Y (mm) <input id="stencil-dy" type="number" step="any" value="0" required></label>
                </div>
                <button type="submit">Move contour</button>
              </form>
              <button id="stencil-remove" type="button">Remove contour</button>
            </div>
          </section>
        </div>
      </div>
    </dialog>
    ${StencilProductionEditor.markup()}
    ${StencilRegistration.markup()}
    ${StencilPlacement.markup()}
    ${StencilPrintProof.markup()}`

  function mount(api) {
    const dialog = element('dialog')
    const preview = element('preview')
    let snapshot
    let stencil
    let selected
    let pointIndex = 0
    let pending = false

    const report = message => {
      element('error').textContent = message
      element('error').hidden = !message
    }
    const status = message => { element('status').textContent = message }
    const number = id => element(id).valueAsNumber
    const contours = () => stencil?.shapes.flatMap(shape => shape.contours) ?? []
    const selection = () => contours().find(contour => contour.id === selected)
    const option = (label, value) => new Option(label, value)
    const svg = (name, props) => {
      const node = document.createElementNS(svgNS, name)
      for (const [key, value] of Object.entries(props)) node.setAttribute(key, value)
      return node
    }
    const endpoint = (name, revision = snapshot.revision) =>
      api.prefix() + '/' + name + '?revision=' + revision

    function draw() {
      if (!stencil) return
      const {width, height, shapes} = stencil
      preview.setAttribute('viewBox', `0 0 ${width} ${height}`)
      preview.style.aspectRatio = `${width} / ${height}`
      preview.replaceChildren()
      for (const shape of shapes) {
        preview.append(svg('path', {
          d: shape.contours.map(contour => contour.d).join(' '),
          'fill-rule': shape.rule, class: 'stencil-silhouette',
        }))
        for (const contour of shape.contours) {
          const path = svg('path', {
            d: contour.d, 'data-contour': contour.id, fill: 'none',
            class: contour.id === selected ? 'stencil-outline selected' : 'stencil-outline',
            'vector-effect': 'non-scaling-stroke',
          })
          preview.append(path)
        }
      }
      const contour = selection()
      if (!contour) return
      const radius = Math.min(width, height) * 0.009
      const dots = new Set(contour.points.slice(0, 400).map((_, index) => index))
      dots.add(pointIndex)
      for (const index of dots) {
        const point = contour.points[index]
        if (!point) continue
        preview.append(svg('circle', {
          cx: point.x, cy: point.y, r: radius,
          'data-point': index,
          class: `stencil-dot ${point.role}${index === pointIndex ? ' selected' : ''}`,
          'vector-effect': 'non-scaling-stroke',
        }))
      }
    }

    function showPoint(index) {
      const point = selection()?.points[index]
      if (!point) return
      pointIndex = index
      element('point').value = String(index)
      element('x').value = point.x
      element('y').value = point.y
      draw()
    }

    function select(id) {
      selected = id
      const contour = selection()
      element('details').hidden = !contour
      if (!contour) {
        element('measure').textContent = ''
        draw()
        return
      }
      element('contour').value = id
      const [x0, y0, x1, y1] = contour.bounds
      element('measure').textContent = `${mm(x1 - x0)} × ${mm(y1 - y0)} mm · ${contour.winding}`
      const points = document.createDocumentFragment()
      for (const [index, point] of contour.points.entries()) {
        points.append(option(`${point.command}${point.segment} · ${point.role} ${point.point + 1}`, index))
      }
      element('point').replaceChildren(points)
      showPoint(Math.min(pointIndex, contour.points.length - 1))
    }

    async function load() {
      snapshot = api.snapshot()
      const revision = snapshot.revision
      stencil = undefined
      element('saved').hidden = true
      element('replace-field').hidden = !snapshot.stencil
      element('replace').checked = false
      if (!snapshot.stencil) {
        status('Import SVG outlines or trace a high-contrast PNG or JPEG.')
        return
      }
      status('Loading saved contours…')
      stencil = await api.request(endpoint('stencil', revision))
      if (!dialog.open) return
      element('saved').hidden = false
      element('width').value = stencil.width
      element('height').value = stencil.height
      element('contour').replaceChildren(...contours().map((contour, index) =>
        option(`Contour ${index + 1} · ${contour.id}`, contour.id)))
      select(selection()?.id ?? contours()[0]?.id)
      status(`${stencil.contour_count} closed ${stencil.contour_count === 1 ? 'contour' : 'contours'} · ${mm(stencil.width)} × ${mm(stencil.height)} mm`)
    }

    async function during(task) {
      if (pending || !dialog.open) return false
      pending = true
      dialog.setAttribute('aria-busy', 'true')
      element('placement-open').disabled = true
      report('')
      try {
        return await task()
      } catch (error) {
        report(error.message)
        return false
      } finally {
        pending = false
        dialog.removeAttribute('aria-busy')
        element('placement-open').disabled = false
      }
    }

    StencilProductionEditor.mount(api, () => during(load))
    StencilRegistration.mount(api)
    StencilPlacement.mount(api, () => stencil, () => selected, () => during(load))
    StencilPrintProof.mount(api, () => stencil)

    const commit = change => during(async () => {
      if (await api.commit([change], snapshot.revision, report)) {
        if (dialog.open) await load()
        return true
      }
      return false
    })
    const edit = edit => commit({op: 'edit_stencil', edit})
    const onSubmit = (id, handler) => element(id).addEventListener('submit', event => {
      event.preventDefault()
      handler()
    })

    const open = () => {
      dialog.showModal()
      during(load)
    }
    element('open').addEventListener('click', open)
    document.querySelector('[data-stencil-open]').addEventListener('click', open)
    element('close').addEventListener('click', () => dialog.close())
    element('reload').addEventListener('click', () => during(async () => {
      await api.reload()
      await load()
    }))
    element('file').addEventListener('change', () => {
      const raster = /\.(png|jpe?g)$/i.test(element('file').files[0]?.name ?? '')
      element('raster').hidden = !raster
      element('threshold').disabled = element('dpi').disabled = !raster
      element('import-submit').textContent = raster ? 'Trace image' : 'Import artwork'
    })
    onSubmit('import', () => during(async () => {
      const file = element('file').files[0]
      const replace = element('replace').checked
      const revision = snapshot.revision
      if (snapshot.stencil && !replace) throw new Error('Select Replace saved stencil to import over existing artwork.')
      let change
      if (/\.svg$/i.test(file.name)) {
        if (file.size > 4 * 1024 * 1024) throw new Error('Choose an SVG up to 4 MiB.')
        const text = new TextDecoder('utf-8', {fatal: true}).decode(await file.arrayBuffer())
        change = {op: 'import_stencil', svg: text, replace}
      } else if (/\.(png|jpe?g)$/i.test(file.name)) {
        if (file.size > 16 * 1024 * 1024) throw new Error('Choose a PNG or JPEG up to 16 MiB.')
        const threshold = number('threshold'), dpi = number('dpi')
        const data = await new Promise((resolve, reject) => {
          const reader = new FileReader()
          reader.onload = () => resolve(reader.result.split(',')[1])
          reader.onerror = () => reject(new Error('The image file could not be read.'))
          reader.readAsDataURL(file)
        })
        change = {op: 'trace_stencil', image_data: data, threshold, dpi, replace}
      } else {
        throw new Error('Choose an SVG, PNG or JPEG file.')
      }
      if (!dialog.open) return
      if (await api.commit([change], revision, report) && dialog.open) {
        element('file').value = ''
        element('file').dispatchEvent(new Event('change'))
        selected = undefined
        pointIndex = 0
        await load()
      }
    }))
    element('contour').addEventListener('change', event => {
      pointIndex = 0
      select(event.target.value)
    })
    element('point').addEventListener('change', event => showPoint(Number(event.target.value)))
    preview.addEventListener('click', event => {
      if (event.target.dataset.contour) {
        pointIndex = 0
        select(event.target.dataset.contour)
      } else if (event.target.dataset.point !== undefined) {
        showPoint(Number(event.target.dataset.point))
      }
    })
    onSubmit('sheet', () => edit({kind: 'set_sheet', width: number('width'), height: number('height')}))
    onSubmit('move', async () => {
      if (await edit({kind: 'move_contour', id: selected, dx: number('dx'), dy: number('dy')})) {
        element('dx').value = element('dy').value = 0
      }
    })
    onSubmit('point-form', () => {
      const point = selection()?.points[pointIndex]
      if (point) edit({kind: 'set_contour_point', id: selected, segment: point.segment,
        point: point.point, x: number('x'), y: number('y')})
    })
    element('remove').addEventListener('click', () => edit({kind: 'remove_contour', id: selected}))
    for (const action of ['undo', 'redo']) {
      element(action).addEventListener('click', () => during(async () => {
        if (await api.undo(action, snapshot.revision, report) && dialog.open) await load()
      }))
    }
    element('download').addEventListener('click', () => during(async () => {
      const revision = snapshot.revision
      const response = await fetch(endpoint('stencil.svg', revision), {cache: 'no-store'})
      if (!response.ok) {
        const error = await response.json()
        throw new Error(error.error ?? 'The saved stencil could not be exported.')
      }
      const blob = await response.blob()
      if (!await api.isCurrent(revision, () => dialog.open)) return
      const filename = response.headers.get('Content-Disposition')?.match(/filename="([^"]+)"/)?.[1]
      api.download(blob, filename ?? 'stencil.svg')
    }))
  }

  return {markup, mount}
})()
