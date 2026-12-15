// SBS preflight and guarded exchange for the active material graph.
const MaterialSbs = (() => {
  const $ = selector => document.querySelector(selector)
  let host, review, working = false
  const dialog = () => $('#material-sbs-dialog')
  const accept = () => $('#material-sbs-allow-loss')
  const status = message => $('#material-sbs-status').textContent = message

  function markup() {
    return `<dialog id="material-sbs-dialog" aria-labelledby="material-sbs-title">
      <h2 id="material-sbs-title"></h2>
      <p id="material-sbs-status" role="status"></p>
      <div id="material-sbs-report" hidden></div>
      <label id="material-sbs-ack" hidden><input type="checkbox" id="material-sbs-allow-loss">Accept the listed losses</label>
      <div class="material-sbs-actions">
        <button type="button" id="material-sbs-confirm" disabled></button>
        <button type="button" id="material-sbs-close">Close</button>
      </div>
    </dialog>`
  }

  function mount(context) {
    host = context
    $('#material-import-sbs').addEventListener('click',() => $('#material-sbs-file').click())
    $('#material-sbs-file').addEventListener('change',event => {
      const file = event.target.files[0]
      event.target.value = ''
      if (file) preflight(file)
    })
    $('#material-export-sbs').addEventListener('click',() => preflight(null))
    $('#material-sbs-confirm').addEventListener('click',exchange)
    $('#material-sbs-close').addEventListener('click',() => dialog().close())
    accept().addEventListener('change',sync)
  }

  function sync() {
    $('#material-sbs-confirm').disabled = working || !review?.report ||
      review.report.requires_allow_loss && !accept().checked
  }

  async function request(url,file) {
    const response = await fetch(url,file ? {method:'POST',headers:{'Content-Type':'application/xml'},body:file} : {})
    if (!response.ok) throw Error((await response.json()).error || 'SBS exchange failed.')
    return response
  }

  async function preflight(file) {
    if (working || dialog().open) return
    const item = {file,revision:host.snapshot().revision,prefix:host.prefix()}
    review = item
    working = true
    $('#material-sbs-title').textContent = file ? 'Import SBS' : 'Export SBS'
    $('#material-sbs-confirm').textContent = file ? 'Import graph' : 'Download SBS'
    $('#material-sbs-report').hidden = true
    $('#material-sbs-ack').hidden = true
    accept().checked = false
    status('Checking editable SBS…')
    sync()
    dialog().showModal()
    try {
      if (file?.size > 4*1024*1024) throw Error('Choose an XML .sbs file of at most 4 MiB.')
      const endpoint = file ? '/preview-material.sbs' : '/material-sbs.json'
      const response = await request(`${item.prefix}${endpoint}?revision=${item.revision}`,file)
      const report = await response.json()
      if (!await host.isCurrent(item.revision) || host.prefix() !== item.prefix) {
        throw Error('The project changed. Open a new SBS review.')
      }
      item.report = report
      show(report)
      status(file ? 'Ready to attach the editable material.' : 'Ready to download the editable graph.')
    } catch (error) { status(error.message) }
    finally { working = false; sync() }
  }

  function show(report) {
    const target = $('#material-sbs-report')
    const details = document.createElement('p')
    details.textContent = `${report.name} · ${report.nodes} nodes · ${report.outputs.length} outputs · Seed ${report.seed}`
    target.replaceChildren(details)
    for (const [title,entries] of [['Exchange losses',report.losses],['Exchange notes',report.warnings]]) {
      if (!entries.length) continue
      const heading = document.createElement('h3')
      heading.textContent = title
      const list = document.createElement('ul')
      for (const message of entries) {
        const item = document.createElement('li')
        item.textContent = message
        list.append(item)
      }
      target.append(heading,list)
    }
    target.hidden = false
    $('#material-sbs-ack').hidden = !report.requires_allow_loss
  }

  async function exchange() {
    if ($('#material-sbs-confirm').disabled || !review?.report) return
    const {file,revision,prefix} = review
    const endpoint = file ? '/import-material.sbs' : '/material.sbs'
    working = true
    sync()
    status(file ? 'Importing graph…' : 'Preparing SBS…')
    try {
      if (host.prefix() !== prefix) throw Error('The project changed. Open a new SBS review.')
      const response = await request(`${prefix}${endpoint}?revision=${revision}&allow_loss=${accept().checked}`,file)
      if (file) await host.reload()
      else {
        const data = await response.blob()
        if (!await host.isCurrent(revision) || host.prefix() !== prefix) {
          throw Error('The project changed. Open a new SBS review.')
        }
        const filename = response.headers.get('Content-Disposition')?.match(/filename="([a-z0-9._-]+)"/i)?.[1] ?? 'material.sbs'
        host.download(data,filename)
      }
      dialog().close()
    } catch (error) { review = null; status(error.message) }
    finally { working = false; sync() }
  }

  return {markup,mount}
})()
