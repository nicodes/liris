function inspectionMarkup() {
  return `<dialog id="inspection-dialog" aria-labelledby="inspection-title">
    <form>
      <h2 id="inspection-title">Inspect app</h2>
      <p id="inspection-status" role="status"></p>
      <div id="inspection-saved" hidden>
        <h3>Saved observations</h3><ul id="inspection-saved-steps"></ul>
        <button type="button" id="inspection-handoff">Download handoff ZIP</button>
      </div>
      <details id="inspection-local">
        <summary>Capture the local review queue sample</summary>
        <canvas id="inspection-card" width="320" height="176" aria-label="Review queue progress" role="img"></canvas>
        <p id="inspection-phase" role="status"></p>
        <div class="inspection-actions">
          <button type="button" id="inspection-review-item">Mark reviewed</button>
          <button type="button" id="inspection-send-item">Send item</button>
          <button type="button" id="inspection-observe">Capture current step</button>
        </div>
        <a id="inspection-download-sample" download>Download complete sample JSON</a>
      </details>
      <section aria-label="Capture evidence">
        <label>Observation JSON <input id="inspection-file" type="file" accept=".json,application/json"></label>
        <ul id="inspection-preview" hidden></ul>
        <label>Save observations <select id="inspection-mode">
          <option value="new">Start a capture</option>
          <option value="append">Append observations</option>
          <option value="replace">Replace saved capture</option>
        </select></label>
        <label><input id="inspection-approve" type="checkbox"> I approve recording evidence from this owned local sample</label>
        <div class="inspection-actions">
          <button type="button" id="inspection-save" disabled>Save evidence</button>
          <button type="button" id="inspection-refresh" hidden>Review latest</button>
        </div>
      </section>
      <section id="inspection-verify-section" aria-label="Verify independent sample" hidden>
        <label>Candidate JSON <input id="inspection-candidate" type="file" accept=".json,application/json"></label>
        <div class="inspection-actions">
          <label>Channel tolerance <input id="inspection-channel" type="number" min="0" max="255" step="1" value="0"></label>
          <label>Pixel tolerance <input id="inspection-pixels" type="number" min="0" max="2073600" step="1" value="0"></label>
        </div>
        <button type="button" id="inspection-verify" disabled>Verify candidate</button>
        <p id="inspection-result" role="status"></p><ul id="inspection-results" hidden></ul>
      </section>
      <p id="inspection-error" role="alert" hidden></p>
      <div class="inspection-actions"><button id="inspection-close" type="button">Close</button></div>
    </form>
  </dialog>`
}

function setupInspection(context) {
  const element = id => document.querySelector('#inspection-' + id)
  const dialog = element('dialog')
  const phases = [
    ['open', 'Open sample', 'Waiting'], ['review', 'Mark reviewed', 'Reviewed'], ['send', 'Send item', 'Sent']
  ]
  let pin, saved, draft, trace, phase, reviewed, working, stale, opener

  function sync() {
    element('save').disabled = !draft || !reviewed || !element('approve').checked || stale || working
    element('verify').disabled = !saved || !element('candidate').files.length || stale || working
    element('handoff').disabled = stale || working
    element('refresh').hidden = !stale
    element('close').disabled = working
    for (const id of ['file', 'mode', 'approve', 'candidate']) element(id).disabled = working
  }

  async function request(endpoint, fields = {}, body) {
    const params = new URLSearchParams({revision:pin, ...fields})
    const response = await fetch(`${context.prefix}/${endpoint}?${params}`, body === undefined ? {} : {
      method:'POST', headers:{'Content-Type':'application/json'}, body,
    })
    if (!response.ok && response.status === 409) stale = true
    return response
  }

  function list(target, values) {
    element(target).replaceChildren(...values.map(value => {
      const item = document.createElement('li')
      item.textContent = value
      return item
    }))
    element(target).hidden = !values.length
  }

  function showEvidence(target, evidence, inline) {
    const steps = evidence?.steps || []
    list(target, steps.map(step => step.action))
    const items = [...element(target).children]
    for (const [index, step] of steps.entries()) {
      if (!step.screenshot) continue
      const details = document.createElement('details')
      const label = document.createElement('summary')
      label.textContent = `PNG · ${step.screenshot.width} × ${step.screenshot.height}`
      const image = document.createElement('img')
      image.alt = `Screenshot after ${step.action}`
      details.append(label, image)
      details.addEventListener('toggle', () => {
        if (!details.open || image.getAttribute('src')) return
        if (inline) {
          const source = inline.steps[index]?.screenshot_png
          if (source) image.src = 'data:image/png;base64,' + source
        } else {
          image.src = `${context.prefix}/inspection-screenshot/${encodeURIComponent(step.id)}.png?revision=${pin}`
        }
      })
      items[index].append(details)
    }
  }

  function showError(error) {
    element('error').textContent = error?.message || ''
    element('error').hidden = !error
  }

  async function perform(action) {
    if (working) return
    working = true
    showError(null)
    sync()
    try { await action() } catch (error) { showError(error) }
    finally { working = false; sync() }
  }

  async function read() {
    pin = context.revision()
    const reply = await context.jsonReply(await request('inspection'))
    saved = reply.evidence
    stale = false
    element('saved').hidden = !saved
    element('verify-section').hidden = !saved
    const mode = element('mode')
    if (!saved) mode.value = 'new'
    else if (mode.value === 'new') mode.value = 'append'
    mode.querySelector('[value="new"]').disabled = Boolean(saved)
    mode.querySelector('[value="append"]').disabled = !saved
    mode.querySelector('[value="replace"]').disabled = !saved
    showEvidence('saved-steps', saved)
    element('status').textContent = saved ? `${saved.project_label} · ${saved.scope.local_boundary}` : ''
  }

  async function preview() {
    reviewed = false
    element('approve').checked = false
    if (!draft) { list('preview', []); return }
    const reply = await context.jsonReply(await request('inspection-preflight', {}, draft))
    showEvidence('preview', reply.evidence, JSON.parse(draft))
    reviewed = true
  }

  function paint() {
    const g = element('card').getContext('2d')
    const box = (fill, x, y, width, height) => { g.fillStyle = fill; g.fillRect(x, y, width, height) }
    box('#161f30', 0, 0, 320, 176)
    box('#27364b', 12, 12, 296, 152)
    box('#cde2ee', 26, 36, 268, 6)
    box('#111a27', 26, 68, 268, 50)
    for (let n = 0; n < phases.length; n++) box(n <= phase ? '#2ec5a6' : '#536980', 41 + 84*n, 86, 69, 14)
    element('phase').textContent = phases[phase][2]
    element('review-item').disabled = phase !== 0 || !trace.has('open')
    element('send-item').disabled = phase !== 1 || !trace.has('review')
    element('observe').disabled = trace.has(phases[phase][0])
  }

  function input(file) {
    if (!file) throw Error('Choose an observation JSON file.')
    if (!file.size || file.size > 4 * 1024 * 1024) throw Error('Choose a JSON file of at most 4 MiB.')
    return file
  }

  function observations() {
    return JSON.stringify({
      version:1, project_label:'Review queue',
      scope:{sample:'review-queue', implementation:'studio-sample', local_boundary:'The three-state review card in the local project dialog'},
      requirements:['An item starts waiting.', 'Reviewing an item makes Send available.', 'A sent item cannot be sent again.'],
      steps:[...trace.values()],
    })
  }

  element('review-item').addEventListener('click', () => { phase = 1; paint() })
  element('send-item').addEventListener('click', () => { phase = 2; paint() })
  element('observe').addEventListener('click', () => perform(async () => {
    const [id, action, label] = phases[phase]
    trace.set(id, {id, action, facts:[{id:'phase',value:label},{id:'can-send',value:phase===1}],
      screenshot_png:element('card').toDataURL('image/png').split(',')[1]})
    element('file').value = ''
    draft = observations()
    await preview()
    paint()
  }))
  element('file').addEventListener('change', () => perform(async () => {
    draft = null
    reviewed = false
    list('preview', [])
    draft = await input(element('file').files[0]).text()
    await preview()
  }))
  element('approve').addEventListener('change', sync)
  element('candidate').addEventListener('change', sync)
  element('save').addEventListener('click', () => perform(async () => {
    const response = await request('inspection-capture', {mode:element('mode').value, approve_owned:true}, draft)
    await context.jsonReply(response)
    draft = null
    await preview()
    await context.reload()
    await read()
  }))
  element('refresh').addEventListener('click', () => perform(async () => {
    await context.reload()
    await read()
    await preview()
  }))
  element('handoff').addEventListener('click', () => perform(async () => {
    const response = await request('inspection-handoff.zip')
    if (!response.ok) await context.jsonReply(response)
    const blob = await response.blob()
    if (await context.downloadCurrent(pin, () => dialog.open)) context.download(blob, 'inspection-handoff.zip')
  }))
  element('verify').addEventListener('click', () => perform(async () => {
    element('result').textContent = ''
    list('results', [])
    const fields = {channel:element('channel').value, pixels:element('pixels').value}
    if (!element('channel').reportValidity() || !element('pixels').reportValidity()) return
    const body = await input(element('candidate').files[0]).text()
    const result = await context.jsonReply(await request('inspection-verify', fields, body))
    element('result').textContent = result.passed ? 'Candidate passed' : 'Candidate failed'
    const rows = result.steps.map(step => {
      if (step.issues) return `${step.id}: missing observation`
      const reasons = []
      if (!step.behavior.passed) reasons.push('behavior differs')
      if (step.visual.status === 'missing_screenshot') reasons.push('screenshot missing')
      if (step.visual.status === 'different_dimensions') reasons.push('screenshot dimensions differ')
      if (step.visual.status === 'pixel_difference') reasons.push(`${step.visual.differing_pixels} differing pixels`)
      return `${step.id}: ${reasons.join(', ') || 'passed'}`
    })
    rows.push(...result.unexpected_observations.map(id => `${id}: unexpected observation`))
    list('results', rows)
  }))
  element('close').addEventListener('click', () => dialog.close())
  dialog.addEventListener('cancel', event => { if (working) event.preventDefault() })
  dialog.addEventListener('close', () => context.focus(opener))
  dialog.querySelector('form').addEventListener('submit', event => event.preventDefault())

  return async control => {
    if (dialog.open) return
    opener = control
    pin = context.revision()
    saved = null
    draft = null
    trace = new Map()
    phase = 0
    reviewed = working = stale = false
    element('approve').checked = false
    element('file').value = element('candidate').value = ''
    element('channel').value = element('pixels').value = '0'
    element('result').textContent = ''
    element('status').textContent = ''
    element('saved').hidden = element('verify-section').hidden = true
    list('results', [])
    list('preview', [])
    element('download-sample').href = context.prefix + '/inspection-sample.json'
    paint()
    dialog.showModal()
    await perform(read)
  }
}
