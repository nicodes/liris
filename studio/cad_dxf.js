// The sketch exchange dialog uses the same guarded preflight and edit paths as the CLI.
const DraftDxf = (() => {
  const $ = selector => document.querySelector(selector)
  const mediaTypes = {dxf:'application/dxf',dwg:'application/acad'}
  let host, busy = false, pending

  function markup() {
    return `<dialog id="cad-dxf-dialog" aria-labelledby="cad-dxf-title">
      <h2 id="cad-dxf-title"></h2>
      <p id="cad-dxf-file-label"></p>
      <p id="cad-dxf-status" role="status"></p>
      <div id="cad-dxf-report" hidden></div>
      <label class="cad-check" id="cad-dxf-acknowledge" hidden>
        <input id="cad-dxf-allow-loss" type="checkbox">Accept the listed losses
      </label>
      <div class="cad-form-actions">
        <button type="button" id="cad-dxf-confirm" disabled></button>
        <button type="button" id="cad-dxf-close">Close</button>
      </div>
    </dialog>`
  }

  function mount(context) {
    host = context
    for (const format of Object.keys(mediaTypes)) {
      const input = $(`#cad-${format}-input`)
      $(`#cad-${format}-import`).addEventListener('click', () => input.click())
      input.addEventListener('change', () => {
        const file = input.files[0]
        input.value = ''
        if (file) preview(file, format)
      })
    }
    $('#inspector').addEventListener('click', event => {
      const button = event.target.closest('#cad-dxf-export, #cad-dwg-export')
      if (button && host.visible()) preview(null, button.id === 'cad-dwg-export' ? 'dwg' : 'dxf')
    })
    $('#cad-dxf-close').addEventListener('click', () => $('#cad-dxf-dialog').close())
    $('#cad-dxf-allow-loss').addEventListener('input', updateConfirm)
    $('#cad-dxf-confirm').addEventListener('click', exchange)
  }

  function updateConfirm() {
    $('#cad-dxf-confirm').disabled = busy || !pending?.report ||
      (pending.report.requires_allow_loss && !$('#cad-dxf-allow-loss').checked)
  }

  async function fetchChecked(path, {file,format,prefix}) {
    const response = await fetch(path,file ? {method:'POST',headers:{'Content-Type':mediaTypes[format]},body:file} : {})
    if (!response.ok) {
      const error = await response.json()
      if (response.status === 409 && host.prefix() === prefix) await host.reload()
      throw Error(error.error ?? 'Drawing exchange failed.')
    }
    return response
  }

  async function preview(file, format) {
    if (busy || !host.visible()) return
    const state = host.snapshot()
    const item = {file,format,revision:state.revision,prefix:host.prefix()}
    pending = item
    busy = true
    $('#cad-dxf-title').textContent = (file ? 'Import ' : 'Export ') + format.toUpperCase()
    $('#cad-dxf-file-label').textContent = file?.name ?? 'Editable model-space drawing'
    $('#cad-dxf-file-label').hidden = false
    $('#cad-dxf-confirm').textContent = file ? 'Import sketch' : 'Download ' + format.toUpperCase()
    $('#cad-dxf-status').textContent = 'Checking drawing…'
    $('#cad-dxf-report').hidden = true
    $('#cad-dxf-acknowledge').hidden = true
    $('#cad-dxf-allow-loss').checked = false
    updateConfirm()
    $('#cad-dxf-dialog').showModal()
    try {
      if (file && file.size > 8 * 1024 * 1024) throw Error('Choose a drawing file of at most 8 MiB.')
      const endpoint = file ? '/preview-sketch.' + format : '/sketch-' + format + '.json'
      const response = await fetchChecked(item.prefix + endpoint + '?revision=' + item.revision,item)
      const report = await response.json()
      if (!await host.isCurrent(item.revision) || host.prefix() !== item.prefix) {
        throw Error('The project changed. Close this review and open it again.')
      }
      item.report = report
      showReport(report)
      $('#cad-dxf-status').textContent = file ? 'Ready to attach an editable sketch to this project.' : 'Ready to download.'
    } catch (error) {
      $('#cad-dxf-status').textContent = error.message
    } finally {
      busy = false
      updateConfirm()
    }
  }

  function showReport(report) {
    const target = $('#cad-dxf-report')
    const summary = document.createElement('p')
    const counts = [
      [report.layers,'layer'],[report.entities,'primitive'],[report.blocks,'block'],
      [report.instances,'instance'],[report.hatches,'hatch','hatches'],[report.measurements,'dimension'],
    ]
    const labels = counts.filter(([count]) => count > 0)
      .map(([count,one,many = one + 's']) => count + ' ' + (count === 1 ? one : many))
    summary.textContent = [report.version,report.unit,...labels].filter(Boolean).join(' · ')
    target.replaceChildren(summary)
    for (const [title,entries] of [['Losses',report.losses],['Exchange notes',report.warnings]]) {
      if (!entries.length) continue
      const label = document.createElement('h3')
      label.textContent = title
      const list = document.createElement('ul')
      for (const message of entries) {
        const item = document.createElement('li')
        item.textContent = message
        list.append(item)
      }
      target.append(label,list)
    }
    target.hidden = false
    $('#cad-dxf-acknowledge').hidden = !report.requires_allow_loss
  }

  async function exchange() {
    if (busy || !pending?.report || $('#cad-dxf-confirm').disabled) return
    const {file,format,revision,prefix} = pending
    busy = true
    updateConfirm()
    $('#cad-dxf-status').textContent = file ? 'Importing sketch…' : 'Preparing download…'
    const endpoint = (file ? '/import-sketch.' : '/sketch.') + format
    const url = prefix + endpoint + '?revision=' + revision + '&allow_loss=' + $('#cad-dxf-allow-loss').checked
    try {
      if (host.prefix() !== prefix) throw Error('The project changed. Close this review and open it again.')
      const response = await fetchChecked(url,pending)
      if (file) {
        await host.reload()
        host.notify(format.toUpperCase() + ' sketch imported.')
      } else {
        const blob = await response.blob()
        if (!await host.isCurrent(revision) || host.prefix() !== prefix) {
          throw Error('The project changed. Close this review and export again.')
        }
        const filename = response.headers.get('Content-Disposition')?.match(/filename="([a-z0-9._-]+)"/i)?.[1] ?? 'drawing.' + format
        host.download(blob,filename)
      }
      $('#cad-dxf-dialog').close()
    } catch (error) {
      pending = null
      $('#cad-dxf-status').textContent = error.message
    } finally {
      busy = false
      updateConfirm()
    }
  }

  return {markup,mount}
})()
