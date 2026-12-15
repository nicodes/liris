const StencilProductionEditor = (() => {
  const el = name => document.getElementById('stencil-production-' + name)
  const mm = value => String(Number(value.toFixed(4)))
  const svgNS = 'http://www.w3.org/2000/svg'
  const markup = () => `
    <dialog id="stencil-production-dialog" aria-labelledby="stencil-production-title">
      <header>
        <h2 id="stencil-production-title">Prepare stencil sheets</h2>
        <button type="button" id="stencil-production-close">Close</button>
      </header>
      <p id="stencil-production-error" role="alert" hidden></p>
      <p id="stencil-production-status" role="status"></p>
      <ul id="stencil-production-topology" aria-label="Kerf geometry changes" hidden></ul>
      <button id="stencil-production-reload" type="button">Reload saved settings</button>
      <div class="stencil-production-layout">
        <section aria-label="Stock settings">
          <form id="stencil-production-form">
            <label>Kerf width (mm)
              <input id="stencil-production-kerf" type="number" min="0" max="5" step="any" value="0" required>
            </label>
            <label>Kerf boundary mode
              <select id="stencil-production-mode">
                <option value="merge">Merge overlapping material</option>
                <option value="separate">Keep regions and small holes separate</option>
              </select>
            </label>
            <label><input id="stencil-production-tile" type="checkbox"> Tile across stock sheets</label>
            <div id="stencil-production-stock" class="stencil-fields" hidden>
              <label>Stock width (mm)<input id="stencil-production-width" type="number" min="0.01" max="10000" step="any" value="100" required></label>
              <label>Stock height (mm)<input id="stencil-production-height" type="number" min="0.01" max="10000" step="any" value="100" required></label>
              <label>Overlap (mm)<input id="stencil-production-overlap" type="number" min="0" step="any" value="5" required></label>
            </div>
            <label><input id="stencil-production-registration" type="checkbox"> Registration marks and overlap guides</label>
            <button id="stencil-production-save" type="submit">Save sheet settings</button>
          </form>
          <svg id="stencil-production-map" role="img" aria-label="Sheet positions on the design page"></svg>
        </section>
        <section aria-label="Selected sheet">
          <label for="stencil-production-sheet">Sheet</label>
          <select id="stencil-production-sheet"></select>
          <p id="stencil-production-measure"></p>
          <svg id="stencil-production-preview" role="img" aria-label="Sheet-local cut geometry"></svg>
          <label><input id="stencil-production-travel" type="checkbox"> Show dry-run travel</label>
          <p id="stencil-production-distances" role="status" hidden></p>
          <div class="stencil-fields">
            <button type="button" id="stencil-production-svg">Download SVG</button>
            <button type="button" id="stencil-production-dxf">Download DXF</button>
            <button type="button" id="stencil-production-dry">Download dry run</button>
          </div>
        </section>
      </div>
    </dialog>`

  function mount(api, refreshStencil) {
    const dialog = el('dialog')
    let layout
    let revision
    let selected = 1
    let moves
    let busy = false

    const status = text => { el('status').textContent = text }
    const error = text => {
      el('error').textContent = text
      el('error').hidden = !text
    }
    const url = (endpoint, sheet = selected) =>
      api.prefix() + '/' + endpoint + '?revision=' + revision + '&sheet=' + sheet
    const svg = (name, attrs) => {
      const element = document.createElementNS(svgNS, name)
      for (const [key, value] of Object.entries(attrs)) element.setAttribute(key, value)
      return element
    }
    const setupSvg = (view, width, height) => {
      view.setAttribute('viewBox', `0 0 ${width} ${height}`)
      view.style.aspectRatio = `${width} / ${height}`
      view.replaceChildren()
    }

    function syncFields() {
      const enabled = el('tile').checked
      el('stock').hidden = !enabled
      for (const key of ['width', 'height', 'overlap']) el(key).disabled = !enabled
    }

    function settings(values) {
      el('kerf').value = values.kerf
      el('mode').value = values.kerf_mode ?? 'merge'
      el('tile').checked = Boolean(values.tiles)
      el('width').value = values.tiles?.width ?? Math.min(layout.page_width, 100)
      el('height').value = values.tiles?.height ?? Math.min(layout.page_height, 100)
      el('overlap').value = values.tiles?.overlap ?? Math.min(5, layout.page_width / 4, layout.page_height / 4)
      el('registration').checked = values.registration
      syncFields()
    }

    async function during(action) {
      if (busy || !dialog.open) return
      busy = true
      dialog.setAttribute('aria-busy', 'true')
      for (const key of ['sheet', 'travel', 'svg', 'dxf', 'dry', 'save', 'reload']) el(key).disabled = true
      error('')
      try {
        await action()
      } catch (failure) {
        error(failure.message)
      } finally {
        busy = false
        dialog.removeAttribute('aria-busy')
        for (const key of ['sheet', 'travel', 'svg', 'dxf', 'dry']) el(key).disabled = !layout
        el('save').disabled = !api.snapshot().stencil
        el('reload').disabled = false
      }
    }

    function draw() {
      if (!layout) return
      const sheet = layout.selected
      const map = el('map')
      setupSvg(map, layout.page_width, layout.page_height)
      for (const tile of layout.sheets) {
        const rect = svg('rect', {
          x: tile.origin[0], y: tile.origin[1], width: tile.width, height: tile.height,
          'vector-effect': 'non-scaling-stroke', 'data-sheet': tile.sheet,
          class: tile.sheet === selected ? 'production-tile selected' : 'production-tile',
        })
        map.append(rect)
      }
      // Keep the active sheet outline visible where the stock edges overlap.
      const active = map.querySelector('.selected')
      if (active) map.append(active)

      const view = el('preview')
      setupSvg(view, sheet.width, sheet.height)
      for (const [kind, paths] of [['guides', sheet.guides], ['registration', sheet.registration], ['cut', sheet.cut]]) {
        for (const path of paths) {
          const d = 'M ' + path.points.map(point => point.join(' ')).join(' L ') + (path.closed ? ' Z' : '')
          view.append(svg('path', {d, class: `production-${kind}`, 'vector-effect': 'non-scaling-stroke'}))
        }
      }
      if (el('travel').checked && moves) {
        for (const path of moves.paths) {
          if (path.travel_length_mm === 0) continue
          const [x1, y1] = path.travel_from, [x2, y2] = path.travel_to
          view.append(svg('line', {x1, y1, x2, y2, class: 'production-travel', 'vector-effect': 'non-scaling-stroke'}))
        }
      }
      el('distances').hidden = !el('travel').checked || !moves
      if (moves) {
        el('distances').textContent = `${mm(moves.cut_length_mm)} mm cut · ${mm(moves.travel_length_mm)} mm travel`
      }
      el('measure').textContent =
        `${mm(sheet.width)} × ${mm(sheet.height)} mm · page origin (${mm(sheet.origin[0])}, ${mm(sheet.origin[1])}) mm · ${sheet.paths} ${sheet.paths === 1 ? 'path' : 'paths'}`
    }

    function showTopology(changes) {
      const list = el('topology')
      list.replaceChildren()
      const say = text => {
        const item = document.createElement('li')
        item.textContent = text
        list.append(item)
      }
      const describe = ({source_shape, bounds}) => {
        const [x0, y0, x1, y1] = bounds
        return `shape ${source_shape}, from (${mm(x0)}, ${mm(y0)}) to (${mm(x1)}, ${mm(y1)}) mm`
      }
      for (const hole of changes.collapsed_holes) say('Kerf collapsed a hole in ' + describe(hole) + '.')
      for (const hole of changes.retained_holes) say('Kept the original sub-kerf hole in ' + describe(hole) + '.')
      for (const region of changes.combined_material) {
        say(`Kerf combined ${region.source_regions} material regions into boundary ${region.prepared_path} before tiling.`)
      }
      if (changes.source_contours !== changes.filled_boundaries) {
        say(`Source fill rules resolve ${changes.source_contours} contours into ${changes.filled_boundaries} boundaries before kerf.`)
      }
      list.hidden = !list.childElementCount
    }

    async function showSheet(number, updateSettings) {
      const next = await api.request(url('stencil-production', number), {cache: 'no-store'})
      if (!dialog.open) return
      selected = number
      layout = next
      moves = null
      if (updateSettings) settings(layout.settings)
      showTopology(layout.topology)
      el('sheet').replaceChildren(...layout.sheets.map(sheet => new Option(
        `Sheet ${sheet.sheet} · Row ${sheet.row}, column ${sheet.column}`, sheet.sheet)))
      el('sheet').value = String(selected)
      status(`${layout.sheets.length} ${layout.sheets.length === 1 ? 'sheet' : 'sheets'} · ${mm(layout.page_width)} × ${mm(layout.page_height)} mm design`)
      if (el('travel').checked) moves = await api.request(url('stencil-dry-run'), {cache: 'no-store'})
      draw()
    }

    async function load() {
      revision = api.snapshot().revision
      layout = null
      status('Loading saved sheet geometry…')
      for (const key of ['sheet', 'map', 'preview']) el(key).replaceChildren()
      el('measure').textContent = ''
      el('distances').hidden = true
      el('topology').hidden = true
      try {
        // Settings remain editable even if a later artwork edit invalidated a kerf result.
        const saved = api.snapshot().stencil
        if (saved) {
          layout = {page_width: saved.width, page_height: saved.height}
          settings(saved.production ?? {kerf: 0, registration: false})
          layout = null
        }
        await showSheet(1, true)
      } catch (failure) {
        status('Sheet preview is unavailable')
        throw failure
      }
    }

    document.getElementById('stencil-prepare').addEventListener('click', () => {
      dialog.showModal()
      during(load)
    })
    el('close').addEventListener('click', () => dialog.close())
    dialog.addEventListener('close', refreshStencil)
    el('tile').addEventListener('change', syncFields)
    el('reload').addEventListener('click', () => during(async () => {
      await api.reload()
      await load()
    }))
    el('form').addEventListener('submit', event => {
      event.preventDefault()
      during(async () => {
        const number = key => el(key).valueAsNumber
        const production = {kerf: number('kerf'), kerf_mode: el('mode').value, registration: el('registration').checked}
        if (el('tile').checked) {
          production.tiles = {width: number('width'), height: number('height'), overlap: number('overlap')}
        }
        const change = {op: 'edit_stencil', edit: {kind: 'set_production', production}}
        if (await api.commit([change], revision, error) && dialog.open) await load()
      })
    })
    el('sheet').addEventListener('change', event => {
      const number = Number(event.target.value)
      during(async () => {
        try {
          await showSheet(number, false)
        } finally {
          el('sheet').value = String(selected)
        }
      })
    })
    el('map').addEventListener('click', event => {
      const number = Number(event.target.dataset.sheet)
      if (number && number !== selected) during(() => showSheet(number, false))
    })
    el('travel').addEventListener('change', () => during(async () => {
      if (el('travel').checked && !moves) {
        try {
          moves = await api.request(url('stencil-dry-run'), {cache: 'no-store'})
        } catch (failure) {
          el('travel').checked = false
          throw failure
        }
      }
      draw()
    }))
    for (const format of ['svg', 'dxf', 'dry']) {
      el(format).addEventListener('click', () => during(async () => {
        const endpoint = format === 'dry' ? 'stencil-dry-run' : 'stencil-sheet.' + format
        const response = await fetch(url(endpoint), {cache: 'no-store'})
        if (!response.ok) {
          const failure = await response.json()
          throw new Error(failure.error ?? 'Could not download the saved sheet.')
        }
        const blob = await response.blob()
        if (!await api.isCurrent(revision, () => dialog.open)) return
        const filename = response.headers.get('Content-Disposition')?.match(/filename="([^"]+)"/)?.[1]
        const suffix = format === 'dry' ? '-dry-run.json' : '.' + format
        api.download(blob, filename ?? `stencil-sheet-${selected}${suffix}`)
      }))
    }
  }

  return {markup, mount}
})()
