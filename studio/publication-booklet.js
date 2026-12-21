const PublicationBookletStudio = (() => {
  const q = key => document.getElementById('publication-booklet-' + key)
  const markup = () => `
    <details id="publication-booklet-panel">
      <summary>Printer booklet</summary>
      <form id="publication-booklet-form">
        <label>Imposition <select id="publication-booklet-type">
          <option value="saddle-stitch">Saddle stitch</option>
          <option value="two-up-consecutive">Two-up consecutive</option>
        </select></label>
        <label>Space between pages (pt) <input id="publication-booklet-space" type="number" min="0" max="10000" step="any" value="0" required></label>
        <label>Booklet resolution <select id="publication-booklet-scale">
          <option value="1">96 ppi</option><option value="2" selected>192 ppi</option><option value="3">288 ppi</option>
        </select></label>
        <label id="publication-booklet-consent" hidden>
          <input type="checkbox" id="publication-booklet-allow"> Export only content that fits
        </label>
        <button type="submit">Review booklet</button>
      </form>
      <div id="publication-booklet-review" hidden>
        <label>PDF page <select id="publication-booklet-side"></select></label>
        <div id="publication-booklet-spread" aria-label="Left and right printer slots"></div>
        <button type="button" class="cta" id="publication-booklet-download">Download booklet PDF</button>
      </div>
      <p id="publication-booklet-status" role="status"></p>
    </details>`

  let invalidate = () => {}
  function mount({scope, readError, isCurrent, download}) {
    const form = q('form'), side = q('side'), button = q('download'), status = q('status')
    let review, transfer
    const matches = session => {
      const active = scope()
      return active && active.prefix === session.prefix && active.revision === session.revision
    }
    function clear(message = '') {
      review = undefined
      transfer?.abort()
      transfer = undefined
      q('review').hidden = true
      q('spread').replaceChildren()
      status.textContent = message
    }
    invalidate = () => {
      clear()
      q('consent').hidden = true
      q('allow').checked = false
    }
    function showSpread() {
      const plan = review?.report
      const item = plan?.sides[Number(side.value)]
      if (!item || !matches(review)) return
      const host = q('spread')
      const ratio = plan.page_width_pt / plan.page_height_pt
      host.style.gridTemplateColumns = `minmax(0,1fr) ${100 * plan.space_between_pt / plan.sheet_width_pt}% minmax(0,1fr)`
      host.replaceChildren(...['left','right'].map(position => {
        const page = item[position], figure = document.createElement('figure')
        figure.dataset.side = position
        const caption = document.createElement('figcaption')
        const label = position === 'left' ? 'Left' : 'Right'
        caption.textContent = page ? `${label} · Page ${page.page} · ${page.name}` : `${label} · Blank`
        const image = page ? document.createElement('img') : document.createElement('div')
        image.style.aspectRatio = ratio
        if (page) {
          image.alt = page.name
          image.src = review.prefix + '/publication-page.png?' + new URLSearchParams({
            revision:review.revision,board:page.id
          })
          image.addEventListener('error', () => {
            if (image.isConnected) status.textContent = 'Could not load the saved page preview. Review the current publication again.'
          })
        } else {
          image.setAttribute('aria-hidden','true')
        }
        figure.append(image,caption)
        return figure
      }))
    }

    form.addEventListener('input', () => clear())
    side.addEventListener('change', showSpread)
    form.addEventListener('submit', async event => {
      event.preventDefault()
      const active = scope()
      if (!active) return
      clear('Reviewing booklet…')
      const controller = new AbortController()
      transfer = controller
      const query = new URLSearchParams({revision:active.revision,type:q('type').value,
        space_between:q('space').value,scale:q('scale').value,allow_overset:q('allow').checked})
      try {
        const response = await fetch(active.prefix + '/publication-booklet?' + query,{signal:controller.signal})
        const {report} = await readError(response)
        if (transfer !== controller || !matches(active)) return
        review = {...active,query,report}
        const overset = report.overset.characters || report.overset.table_rows || report.overset.table_cells
        q('consent').hidden = !overset
        button.disabled = !report.export_allowed
        side.replaceChildren(...report.sides.map((item,index) => new Option(
          item.sheet ? `${item.pdf_page} · Sheet ${item.sheet}, ${item.face}` : String(item.pdf_page),String(index))))
        q('review').hidden = false
        showSpread()
        status.textContent = `${report.pdf_pages} PDF pages · ${report.blank_slots} blank slots` +
          (overset ? ` · Overset: ${report.overset.characters} characters, ${report.overset.table_rows} table rows, ${report.overset.table_cells} table cells.` : '')
      } catch (error) {
        if (transfer === controller) status.textContent = error.message
      } finally {
        if (transfer === controller) transfer = undefined
      }
    })

    button.addEventListener('click', async () => {
      const session = review
      if (!session || transfer || !matches(session) || !session.report.export_allowed) return
      const controller = new AbortController()
      transfer = controller
      button.disabled = true
      status.textContent = 'Preparing booklet PDF…'
      try {
        const response = await fetch(session.prefix + '/publication-booklet.pdf?' + session.query,{signal:controller.signal})
        if (!response.ok) await readError(response)
        if (response.headers.get('content-type')?.split(';')[0] !== 'application/pdf') throw Error('Expected a booklet PDF.')
        const pdf = await response.blob()
        if (await pdf.slice(0,5).text() !== '%PDF-') throw Error('The booklet PDF is incomplete.')
        if (!await isCurrent(session.revision, () => transfer === controller && review === session && matches(session))) return
        download(pdf,session.filename)
        status.textContent = 'Booklet PDF downloaded.'
      } catch (error) {
        if (transfer === controller) status.textContent = error.message
      } finally {
        if (transfer === controller) {
          transfer = undefined
          button.disabled = false
        }
      }
    })
  }

  return {markup,mount,reset:() => invalidate()}
})()
