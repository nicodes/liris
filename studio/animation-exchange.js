/* global $, mode, request, boardHash, focusControl */
const AnimationExchangeStudio = (() => {
  const limit = 16 * 1024 * 1024
  const el = name => $('#studio-animation-' + name)
  let trigger
  let session

  function selected() {
    return session?.report?.compositions.find(comp => comp.id === el('composition').value)
  }

  function display() {
    const comp = selected()
    const losses = comp?.losses || []
    el('details').hidden = !comp
    el('summary').textContent = comp
      ? `${comp.width} × ${comp.height} · ${comp.fps.toFixed(3).replace(/\.?0+$/, '')} fps · ${comp.frames} frames · ${comp.editable_layers} editable layers · ${comp.editable_keys} keyframes`
      : ''
    el('losses').replaceChildren(...losses.map(loss => {
      const item = document.createElement('li')
      item.textContent = loss
      return item
    }))
    el('approve-label').hidden = !losses.length
    el('open-project').disabled = !comp || session.working || (losses.length > 0 && !el('approve').checked)
    el('file').disabled = Boolean(session?.importing)
    el('composition').disabled = Boolean(session?.importing)
    el('approve').disabled = Boolean(session?.importing)
    el('cancel').disabled = Boolean(session?.importing)
  }

  async function inspect(file) {
    session = { file, report: null, working: false, importing: false }
    const current = session
    el('approve').checked = false
    el('error').textContent = ''
    el('status').textContent = ''
    el('composition').replaceChildren()
    display()
    if (!file) return
    const extension = /\.([a-z]+)$/i.exec(file.name)?.[1].toLowerCase()
    current.format = {aep:'aep', aepx:'aepx', json:'lottie'}[extension]
    if (!current.format || !file.size || file.size > limit) {
      el('error').textContent = 'Choose an AEP, AEPX or Lottie JSON file up to 16 MiB.'
      return
    }
    current.working = true
    el('status').textContent = 'Reading animation…'
    try {
      const report = await request('/read-animation?format=' + current.format,{
        method:'POST', headers:{'Content-Type':'application/octet-stream'}, body:file,
      })
      if (current !== session) return
      current.report = report
      el('composition').replaceChildren(...report.compositions.map(comp => new Option(comp.name,comp.id)))
    } catch (error) {
      if (current === session) el('error').textContent = error.message
    } finally {
      if (current === session) {
        current.working = false
        el('status').textContent = ''
        display()
      }
    }
  }

  async function submit(event) {
    event.preventDefault()
    const comp = selected()
    if (!comp || el('open-project').disabled) return
    const current = session
    current.working = true
    current.importing = true
    display()
    el('error').textContent = ''
    el('status').textContent = 'Creating Video project…'
    const query = new URLSearchParams({format:current.format,composition:comp.id})
    if (el('approve').checked) query.set('allow_loss','true')
    try {
      const response = await request('/import-animation?' + query,{
        method:'POST', headers:{'Content-Type':'application/octet-stream'}, body:current.file,
      })
      if (!/^\/projects\/[a-f0-9]{32}\/$/.test(response.project?.url)) throw Error('Studio did not return a valid project.')
      location.assign(response.project.url + boardHash('video'))
    } catch(error) {
      el('error').textContent = error.message
    } finally {
      current.working = false
      current.importing = false
      el('status').textContent = ''
      display()
    }
  }

  function open(source) {
    if (mode !== 'video' || el('dialog').open) return
    trigger = source
    el('form').reset()
    el('dialog').showModal()
    inspect(null)
    el('file').focus()
  }

  function sync() {
    const action = el('open')
    if (action) action.hidden = mode !== 'video'
  }

  function bind() {
    document.body.insertAdjacentHTML('beforeend',`
      <dialog id="studio-animation-dialog" aria-labelledby="studio-animation-title">
        <header><h2 id="studio-animation-title">Import animation</h2><button id="studio-animation-cancel" type="button">Cancel</button></header>
        <form id="studio-animation-form">
          <label>Animation file <input id="studio-animation-file" type="file" accept=".aep,.aepx,.json"></label>
          <p id="studio-animation-status" role="status"></p>
          <p id="studio-animation-error" role="alert"></p>
          <section id="studio-animation-details" hidden>
            <label>Composition <select id="studio-animation-composition"></select></label>
            <p id="studio-animation-summary"></p>
            <ul id="studio-animation-losses"></ul>
            <label id="studio-animation-approve-label" hidden><input id="studio-animation-approve" type="checkbox"> Import with these omissions</label>
            <button id="studio-animation-open-project" type="submit" class="cta" disabled>Open new Video project</button>
          </section>
        </form>
      </dialog>`)
    el('file').addEventListener('change',() => inspect(el('file').files[0]))
    el('composition').addEventListener('change',() => {
      el('approve').checked = false
      el('error').textContent = ''
      display()
    })
    el('approve').addEventListener('change',display)
    el('form').addEventListener('submit',submit)
    el('cancel').addEventListener('click',() => el('dialog').close())
    el('dialog').addEventListener('cancel',event => { if (session?.importing) event.preventDefault() })
    el('dialog').addEventListener('close',() => {
      session = null
      focusControl(trigger)
    })
    sync()
  }

  return { bind, open, sync }
})()
