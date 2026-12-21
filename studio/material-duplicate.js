const MaterialDuplicate = (() => {
  const field = id => document.querySelector('#material-duplicate-' + id)
  let host, draft

  function markup() {
    return `<dialog id="material-duplicate-dialog" aria-labelledby="material-duplicate-title">
      <form id="material-duplicate-form">
        <h2 id="material-duplicate-title">Duplicate graph nodes</h2>
        <fieldset id="material-duplicate-fields">
          <legend>Make editable copies</legend>
          <div class="pair">
            <label>Offset X<input id="material-duplicate-x" type="number" step="1" min="-8192" max="8192" value="40" required></label>
            <label>Offset Y<input id="material-duplicate-y" type="number" step="1" min="-8192" max="8192" value="40" required></label>
          </div>
          <label>Incoming links<select id="material-duplicate-incoming">
            <option value="keep">Keep shared inputs</option><option value="omit">Omit external inputs</option>
          </select></label>
          <div id="material-duplicate-nodes"></div>
        </fieldset>
        <div id="material-duplicate-summary" hidden>
          <p>Outputs and existing downstream links stay on the originals. Copies start with current values.</p>
          <ul id="material-duplicate-rows" aria-label="New nodes and reviewed links"></ul>
        </div>
        <p id="material-duplicate-status" role="status"></p>
        <div class="material-sbs-actions">
          <button type="submit" id="material-duplicate-preview">Review copies</button>
          <button type="button" id="material-duplicate-apply" class="cta" disabled>Duplicate reviewed nodes</button>
          <button type="button" id="material-duplicate-close">Close</button>
        </div>
      </form>
    </dialog>`
  }

  function validProject(session) {
    return host.visible() && host.prefix() === session.project && host.snapshot()?.material_graph
  }

  function sync() {
    if (!draft) return
    if (!validProject(draft)) { field('dialog').close(); return }
    const stale = host.snapshot().revision !== draft.revision || draft.stale
    if (stale) {
      draft.reviewed = null
      field('status').textContent = 'The graph changed. Reopen Duplicate graph nodes to review the current graph.'
    }
    const locked = draft.busy || stale
    field('fields').disabled = locked
    field('preview').disabled = locked || !field('nodes').querySelector('input[type=checkbox]:checked')
    field('apply').disabled = locked || !draft.reviewed
    field('summary').hidden = !draft.reviewed
  }

  function open(selected) {
    const state = host.snapshot()
    if (draft || !state?.material_graph?.nodes.length) return
    draft = {project:host.prefix(),revision:state.revision,busy:false}
    field('form').reset()
    field('status').textContent = ''
    field('nodes').replaceChildren(...state.material_graph.nodes.map(({id,label}) => {
      const row=document.createElement('div')
      const pick=document.createElement('label')
      const checked=document.createElement('input')
      checked.type='checkbox'
      checked.value=id
      checked.checked=id===selected
      pick.append(checked,document.createTextNode(`${label} (${id})`))
      const rename=document.createElement('label')
      const name=document.createElement('input')
      name.type='text'
      name.autocomplete='off'
      name.maxLength=48
      name.pattern='[A-Za-z_][A-Za-z0-9_.\\-]*'
      name.placeholder='Automatic'
      name.disabled=!checked.checked
      rename.append(document.createTextNode(`New ID for ${id}`),name)
      row.append(pick,rename)
      return row
    }))
    sync()
    field('dialog').showModal()
    field('nodes').querySelector('input')?.focus()
  }

  function invalidate() {
    if (!draft) return
    draft.reviewed = null
    field('status').textContent = ''
    for (const row of field('nodes').children) {
      row.querySelector('input[type=text]').disabled = !row.querySelector('input[type=checkbox]').checked
    }
    sync()
  }

  async function preview(event) {
    event.preventDefault()
    const session = draft
    if (!session || field('preview').disabled) return
    const nodes=[], assigned=[]
    for (const row of field('nodes').children) {
      const check=row.querySelector('input[type=checkbox]')
      if (!check.checked) continue
      nodes.push(check.value)
      const value=row.querySelector('input[type=text]').value.trim()
      if (value) assigned.push([check.value,value])
    }
    const edit={action:'duplicate',edit:{nodes,ids:Object.fromEntries(assigned),
      incoming:field('incoming').value,offset:[field('x').valueAsNumber,field('y').valueAsNumber]}}
    session.reviewed=null
    session.busy=true
    field('status').textContent='Reviewing copies…'
    sync()
    try {
      const response=await fetch(session.project+'/preview-edit',{method:'POST',headers:{'Content-Type':'application/json'},
        body:JSON.stringify({revision:session.revision,change:{op:'edit_material',edit}})})
      if (response.status===409) session.stale=true
      const report=await response.json()
      if (!response.ok) throw Error(report.error || 'Could not review copies.')
      if (draft!==session || !validProject(session) || host.snapshot().revision!==report.revision) return
      session.reviewed=edit
      const describe=(rows,kind)=>rows.map(link=>`${kind} · ${link.source} → ${link.node}.${link.port}`)
      const notes=[
        ...report.nodes.map(node=>`${node.source} → ${node.id} at (${node.at.join(', ')})`),
        ...describe(report.internal,'Copied link'),
        ...describe(report.shared_inputs,'Shared input'),
        ...describe(report.omitted_inputs,'Omitted input'),
        ...describe(report.unchanged_downstream,'Kept on original')
      ]
      field('rows').replaceChildren(...notes.map(note=>{
        const item=document.createElement('li')
        item.textContent=note
        return item
      }))
      field('status').textContent=`${report.nodes.length} copies ready. ${report.internal.length} internal links.`
    } catch (error) {
      if (draft===session) field('status').textContent=error.message
    } finally {
      session.busy=false
      if (draft===session) sync()
    }
  }

  async function apply() {
    const session=draft
    if (!session?.reviewed || field('apply').disabled) return
    session.busy=true
    sync()
    try {
      const saved=await host.commit(session.reviewed,session.revision,message=>{
        if (draft===session) field('status').textContent=message
      })
      if (saved && draft===session) field('dialog').close()
    } finally {
      session.busy=false
      if (draft===session) sync()
    }
  }

  function mount(context) {
    host=context
    field('form').addEventListener('input',invalidate)
    field('form').addEventListener('submit',preview)
    field('apply').addEventListener('click',apply)
    field('close').addEventListener('click',()=>field('dialog').close())
    field('dialog').addEventListener('close',()=>{
      draft=undefined
      document.querySelector('[data-material-action="duplicate"]')?.focus()
    })
  }

  return {markup,mount,open,sync}
})()
