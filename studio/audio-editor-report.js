const AudioEditorReport = (() => {
  const pageSize = 24
  const maxBytes = 12 * 1024 * 1024
  let dialog

  function create() {
    document.body.insertAdjacentHTML('beforeend', `
      <dialog id="audio-editor-report" aria-labelledby="audio-editor-report-title">
        <h2 id="audio-editor-report-title">CLAP editor report</h2>
        <p>Review a saved observation. Module identity and capture history are unverified.</p>
        <form>
          <label>Editor review JSON <input name="report" type="file" accept=".json,application/json" aria-describedby="audio-editor-report-limits" required></label>
          <p id="audio-editor-report-limits">Snapshot reports up to 6 MiB. Interaction reports up to 12 MiB.</p>
          <div class="png-actions">
            <button type="submit" class="cta">Inspect report</button>
            <button type="button" data-close>Close</button>
          </div>
        </form>
        <p role="status"></p>
        <section aria-label="Editor observation" hidden>
          <dl></dl>
          <div data-captures>
            <figure>
              <figcaption>Snapshot</figcaption>
              <img alt="Saved CLAP editor snapshot">
            </figure>
            <figure hidden>
              <figcaption>After click</figcaption>
              <img alt="Saved CLAP editor snapshot after the click">
            </figure>
          </div>
          <details>
            <summary>Capture limitations</summary>
            <ul></ul>
          </details>
          <h3>Parameter observations</h3>
          <p data-page-status aria-live="polite"></p>
          <div class="png-actions" data-pager hidden>
            <button type="button" data-prev>Previous parameters</button>
            <button type="button" data-next>Next parameters</button>
          </div>
          <ol aria-label="Parameters"></ol>
        </section>
      </dialog>`)
    const root = document.getElementById('audio-editor-report')
    const form = root.querySelector('form')
    const input = form.elements.report
    const status = root.querySelector('[role=status]')
    const result = root.querySelector('section')
    const [before, after] = result.querySelectorAll('img')
    const afterFigure = after.closest('figure')
    let pending, parameters = [], afterValues, page = 0, opener
    function clear() {
      pending?.abort()
      pending = null
      parameters = []
      afterValues = null
      before.removeAttribute('src')
      after.removeAttribute('src')
      afterFigure.hidden = true
      result.hidden = true
      status.textContent = ''
    }
    function setPage(index) {
      page = index
      const from = index * pageSize
      const end = Math.min(from + pageSize, parameters.length)
      result.querySelector('[data-page-status]').textContent = parameters.length
        ? `Parameters ${from + 1}–${end} of ${parameters.length}` : 'No parameter observations.'
      result.querySelector('[data-pager]').hidden = parameters.length <= pageSize
      result.querySelector('[data-prev]').disabled = index === 0
      result.querySelector('[data-next]').disabled = end === parameters.length
      const list = result.querySelector('ol')
      list.start = from + 1
      list.replaceChildren(...parameters.slice(from, end).map(({parameter, current}, index) => {
        const item = document.createElement('li')
        const unit = parameter.unit ? ` ${parameter.unit}` : ''
        const format = value => value === null ? 'Unavailable' : value + unit
        const observed = afterValues
          ? 'Before ' + format(current) + ' · After ' + format(afterValues[from + index])
          : 'Observed ' + format(current)
        item.textContent = (parameter.name || 'Unnamed parameter') + ' (ID ' + parameter.id
          + ') · ' + observed + ' · Default ' + parameter.default + unit
          + ' · Range ' + parameter.minimum + '–' + parameter.maximum + unit
        return item
      }))
    }
    result.querySelector('[data-prev]').onclick = () => setPage(page - 1)
    result.querySelector('[data-next]').onclick = () => setPage(page + 1)
    root.querySelector('[data-close]').onclick = () => root.close()
    input.addEventListener('change', clear)
    root.addEventListener('close', () => {
      clear()
      form.reset()
      opener?.focus()
      opener = null
    })
    form.addEventListener('submit', async event => {
      event.preventDefault()
      const file = input.files[0]
      clear()
      if (!file || file.size > maxBytes) {
        status.textContent = 'Choose an editor report JSON file of at most 12 MiB.'
        return
      }
      const controller = new AbortController()
      pending = controller
      status.textContent = 'Inspecting report…'
      try {
        const response = await fetch('/inspect-clap-editor-report', {
          method: 'POST',
          headers: {'Content-Type': 'application/json'},
          body: file,
          signal: controller.signal,
        })
        const data = await response.json()
        if (pending !== controller || !root.open) return
        if (!response.ok) throw new Error(data.error || 'Could not inspect the report.')
        const observation = data.observation
        const metadata = [
          ['Reported effect', observation.effect],
          ['Reported module SHA-256', observation.plugin_sha256],
          ['Capture environment', observation.platform],
          ['Snapshot dimensions', `${observation.image.width} × ${observation.image.height} px`],
        ]
        const interaction = observation.interaction
        if (interaction) {
          const {click, changed_pixels, parameter_changed} = interaction
          const targetIndex = observation.parameters.findIndex(({parameter}) => parameter.id === click.parameter)
          const {parameter: target, current} = observation.parameters[targetIndex]
          const unit = target.unit ? ' ' + target.unit : ''
          metadata.push(
            ['Click position', click.x + ', ' + click.y + ' px'],
            ['Requested parameter', (target.name || 'Unnamed parameter') + ' (ID ' + target.id + ')'],
            ['Before value', current + unit],
            ['After value', interaction.values[targetIndex] + unit],
            ['Parameter result', parameter_changed ? 'Observed value changed' : 'No observed value change'],
            ['Changed pixels', changed_pixels.toLocaleString()],
            ['Before PNG SHA-256', data.png_sha256],
            ['After PNG SHA-256', data.after.png_sha256],
          )
        } else {
          metadata.push(['Snapshot PNG SHA-256', data.png_sha256])
        }
        result.querySelector('dl').replaceChildren(...metadata.flatMap(([label, value]) => {
          const term = document.createElement('dt')
          const description = document.createElement('dd')
          term.textContent = label
          description.textContent = value
          return [term, description]
        }))
        result.querySelector('ul').replaceChildren(...observation.limitations.map(limit => {
          const item = document.createElement('li')
          item.textContent = limit
          return item
        }))
        parameters = observation.parameters
        afterValues = interaction?.values
        setPage(0)
        before.closest('figure').querySelector('figcaption').textContent = interaction ? 'Before click' : 'Snapshot'
        before.src = 'data:image/png;base64,' + observation.image.data
        if (interaction) {
          after.src = 'data:image/png;base64,' + interaction.image.data
          afterFigure.hidden = false
        }
        result.hidden = false
        status.textContent = 'Report validated.'
      } catch (error) {
        if (pending === controller) status.textContent = error.message
      } finally {
        if (pending === controller) pending = null
      }
    })
    return {open(control) {
      opener = control
      root.showModal()
      input.focus()
    }}
  }

  return {open(control) {
    dialog ??= create()
    dialog.open(control)
  }}
})()
