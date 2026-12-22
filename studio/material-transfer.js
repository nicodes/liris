const MaterialTransfer = (() => {
  const field = name => document.getElementById('material-transfer-' + name)
  let host, draft

  function markup() {
    return `<dialog id="material-transfer-dialog" aria-labelledby="material-transfer-title">
      <form id="material-transfer-form">
        <h2 id="material-transfer-title">Transfer material nodes</h2>
        <fieldset id="material-transfer-fields">
          <legend>Material branch</legend>
          <label>Operation <select id="material-transfer-operation">
            <option value="export">Export selected nodes</option><option value="paste">Paste a branch file</option>
          </select></label>
          <section id="material-transfer-export">
            <p>Download editable nodes with their current values and relative layout.</p>
            <div id="material-transfer-nodes" role="group" aria-label="Nodes to export"></div>
          </section>
          <section id="material-transfer-paste" hidden>
            <label>Branch JSON <input id="material-transfer-file" type="file" accept=".json,application/json"></label>
            <label>Links <select id="material-transfer-mode">
              <option value="internal">Keep internal links</option><option value="detached">Detach all links</option>
            </select></label>
            <div class="pair">
              <label>Offset X <input id="material-transfer-x" type="number" step="1" min="-8192" max="8192" value="40"></label>
              <label>Offset Y <input id="material-transfer-y" type="number" step="1" min="-8192" max="8192" value="40"></label>
            </div>
            <details id="material-transfer-options" hidden><summary>Custom IDs and external inputs</summary>
              <div id="material-transfer-ids"></div><div id="material-transfer-bindings"></div>
            </details>
          </section>
        </fieldset>
        <ul id="material-transfer-report" aria-label="Reviewed nodes and links" hidden></ul>
        <p id="material-transfer-status" role="status"></p>
        <div class="material-sbs-actions">
          <button type="submit" id="material-transfer-review">Download branch JSON</button>
          <button type="button" id="material-transfer-apply" class="cta" hidden disabled>Paste reviewed branch</button>
          <button type="button" id="material-transfer-close">Close</button>
        </div>
      </form>
    </dialog>`
  }

  function live(session) {
    return host.visible() && host.prefix() === session.project && host.snapshot()?.material_graph
  }

  function sync() {
    if (!draft) return
    if (!live(draft)) { field('dialog').close(); return }
    if (draft.stale || (host.snapshot().revision !== draft.revision && !draft.saving)) {
      draft.stale = true
      draft.review = null
      field('status').textContent = 'The graph changed. Reopen Transfer nodes to review the current graph.'
    }
    const paste = field('operation').value === 'paste'
    const locked = draft.busy || draft.stale
    field('fields').disabled = locked
    field('export').hidden = paste
    field('paste').hidden = !paste
    field('report').hidden = !paste || !draft.review
    field('review').textContent = paste ? 'Review branch' : 'Download branch JSON'
    field('review').disabled = locked || (paste ? !draft.text : !field('nodes').querySelector('input:checked'))
    field('apply').hidden = !paste
    field('apply').disabled = locked || !draft.review?.plan.can_apply
    field('bindings').hidden = field('mode').value === 'detached'
  }

  function line(label, input) {
    const row = document.createElement('label')
    row.append(document.createTextNode(label + ' '),input)
    return row
  }

  function open(selected) {
    const state = host.snapshot()
    if (draft || !state?.material_graph) return
    draft = {project:host.prefix(),revision:state.revision}
    field('form').reset()
    field('status').textContent = ''
    field('options').hidden = true
    field('options').open = false
    field('ids').replaceChildren()
    field('bindings').replaceChildren()
    field('nodes').replaceChildren(...state.material_graph.nodes.map(({id,label}) => {
      const input = document.createElement('input')
      input.type = 'checkbox'
      input.value = id
      input.checked = id === selected
      return line(`${label} (${id})`,input)
    }))
    sync()
    field('dialog').showModal()
    field('operation').focus()
  }

  async function fileChanged() {
    const session = draft
    if (!session) return
    const file = field('file').files[0]
    session.text = null
    session.review = null
    field('options').hidden = true
    field('ids').replaceChildren()
    field('bindings').replaceChildren()
    sync()
    if (!file) return
    try {
      if (file.size > 65536) throw Error('Material branch exceeds 64 KiB.')
      const text = new TextDecoder('utf-8',{fatal:true}).decode(await file.arrayBuffer())
      if (draft !== session || field('file').files[0] !== file) return
      session.text = text
      field('status').textContent = 'Branch file ready for review.'
    } catch (error) {
      if (draft === session && field('file').files[0] === file) field('status').textContent = error.message
    } finally {
      if (draft === session) sync()
    }
  }

  function populateOptions(plan) {
    if (!field('options').hidden) return
    const {nodes:local,ports} = host.snapshot().material_graph
    field('ids').replaceChildren(...plan.nodes.map(({source}) => {
      const input = document.createElement('input')
      input.dataset.source = source
      input.maxLength = 48
      input.placeholder = 'Automatic'
      return line('New ID for ' + source,input)
    }))
    const external = new Map(plan.external_inputs.map(input => [input.source,input.signal]))
    field('bindings').replaceChildren(...[...external].map(([source,signal]) => {
      const select = document.createElement('select')
      select.dataset.source = source
      select.add(new Option('Leave disconnected',''))
      for (const node of local.filter(node=>ports[node.id]?.output === signal)) {
        select.add(new Option(`${node.label} (${node.id})`,node.id))
      }
      return line(`Bind ${source} (${signal})`,select)
    }))
    field('options').hidden = false
  }

  function renderPlan(plan) {
    const wire = (label,rows) => rows.map(link => `${label} ${link.source} → ${link.node}.${link.port}`)
    const lines = [
      ...plan.nodes.map(node => `${node.source} → ${node.id} at (${node.at.join(', ')})`),
      ...wire('Attach',plan.links),
      ...wire('Omit',plan.omitted_internal),
      ...plan.external_inputs.map(link => `Foreign input ${link.source} → ${link.node}.${link.port}: ${link.bound_to || 'disconnected'}`),
      ...plan.missing_required_inputs.map(input => `Needs ${input.signal} for ${input.node}.${input.port}`),
      'Existing output bindings stay in place.'
    ]
    if (plan.seed_can_change_pixels) lines.push('The destination seed may change the pasted noise or random pattern.')
    field('report').replaceChildren(...lines.map(text => {
      const row = document.createElement('li')
      row.textContent = text
      return row
    }))
  }

  function assignments(container) {
    return Object.fromEntries([...field(container).querySelectorAll('[data-source]')]
      .filter(input=>input.value.trim()).map(input=>[input.dataset.source,input.value.trim()]))
  }

  async function review(event) {
    event.preventDefault()
    const session = draft
    if (!session || field('review').disabled) return
    const paste = field('operation').value === 'paste'
    const nodes = [...field('nodes').querySelectorAll('input:checked')].map(input => input.value)
    const edit = paste ? {action:'paste_branch',edit:{branch_json:session.text,mode:field('mode').value,
      offset:[field('x').valueAsNumber,field('y').valueAsNumber],ids:assignments('ids'),
      bindings:field('mode').value === 'internal' ? assignments('bindings') : {}}} : null
    session.busy = true
    session.review = null
    sync()
    field('status').textContent = 'Preparing material branch…'
    try {
      const response = paste
        ? await fetch(session.project + '/preview-edit',{method:'POST',headers:{'Content-Type':'application/json'},
          body:JSON.stringify({revision:session.revision,change:{op:'edit_material',edit}})})
        : await fetch(session.project + '/material-branch?' + new URLSearchParams({revision:session.revision,nodes:nodes.join(',')}))
      if (response.status === 409) session.stale = true
      const plan = await response.json()
      if (!response.ok) throw Error(plan.error || 'Material branch review failed.')
      if (draft !== session || !live(session) || host.snapshot().revision !== plan.revision) return
      if (paste) {
        session.review = {edit,plan}
        populateOptions(plan)
        renderPlan(plan)
        field('status').textContent = plan.can_apply ? `${plan.nodes.length} pasted nodes ready.` : plan.blocker
      } else {
        host.download(new Blob([JSON.stringify(plan.branch,null,2)+'\n'],{type:'application/json'}),'material-branch.json')
        field('status').textContent = `Exported ${nodes.length} material nodes.`
      }
    } catch (error) {
      if (draft === session) field('status').textContent = error.message
    } finally {
      session.busy = false
      if (draft === session) sync()
    }
  }

  async function apply() {
    const session = draft
    if (!session?.review || field('apply').disabled) return
    const {edit} = session.review
    session.busy = true
    session.saving = true
    sync()
    field('status').textContent = 'Pasting branch…'
    try {
      const saved = await host.commit(edit,session.revision,message => {
        if (draft === session) field('status').textContent = message
      })
      if (draft === session) {
        if (saved) field('dialog').close()
        else session.review = null
      }
    } finally {
      session.busy = session.saving = false
      if (draft === session && field('dialog').open) sync()
    }
  }

  function mount(context) {
    host = context
    field('form').addEventListener('input',()=>{
      if (!draft || draft.busy) return
      draft.review = null
      field('status').textContent = ''
      sync()
    })
    field('file').addEventListener('change',fileChanged)
    field('form').addEventListener('submit',review)
    field('apply').addEventListener('click',apply)
    field('close').addEventListener('click',()=>field('dialog').close())
    field('dialog').addEventListener('close',()=>{
      draft = undefined
      document.querySelector('[data-material-action="transfer"]')?.focus()
    })
  }

  return {markup,mount,open,sync}
})()
