const MaterialLayout=(()=>{
  const field=id=>document.querySelector('#material-layout-'+id)
  let host,session

  function markup() {
    return `<dialog id="material-layout-dialog" aria-labelledby="material-layout-heading">
      <h2 id="material-layout-heading">Lay out selected nodes</h2>
      <label>Operation<select id="material-layout-mode">
        <option value="left">Align left</option><option value="right">Align right</option>
        <option value="top">Align top</option><option value="bottom">Align bottom</option>
        <option value="hcenter">Center horizontally</option><option value="vcenter">Center vertically</option>
        <option value="hdistribute">Distribute horizontally</option><option value="vdistribute">Distribute vertically</option>
      </select></label>
      <fieldset id="material-layout-selection">
        <legend>Select nodes</legend>
        <div id="material-layout-nodes"></div>
      </fieldset>
      <ul id="material-layout-rows" aria-label="Before and after coordinates" hidden></ul>
      <p id="material-layout-status" role="status"></p>
      <div class="material-sbs-actions">
        <button type="button" id="material-layout-refresh" hidden>Review latest graph</button>
        <button type="button" id="material-layout-preview">Preview layout</button>
        <button type="button" id="material-layout-apply" class="cta" disabled>Apply layout</button>
        <button type="button" id="material-layout-close">Close</button>
      </div>
    </dialog>`
  }

  function sync() {
    if (!session) return
    const state=host.snapshot()
    if (!host.visible() || host.prefix()!==session.project || !state?.material_graph) {
      field('dialog').close()
      return
    }
    if (state.revision!==session.revision) session.stale=true
    if (session.stale) session.review=undefined
    const items=state.material_graph.nodes
    const key=JSON.stringify(items.map(({id,label})=>[id,label]))
    if (session.items!==key) {
      session.items=key
      field('nodes').replaceChildren(...items.map(({id,label})=>{
        const row=document.createElement('label'), checkbox=document.createElement('input')
        checkbox.type='checkbox'
        checkbox.value=id
        row.append(checkbox,document.createTextNode(`${label} (${id})`))
        return row
      }))
    }
    for (const control of field('nodes').querySelectorAll('input')) control.checked=session.nodes.has(control.value)
    const missing=[...session.nodes].some(id=>!items.some(node=>node.id===id))
    const mode=field('mode')
    const blocked=session.stale || session.busy
    const minimum=mode.value.endsWith('distribute')?3:2
    field('selection').disabled=blocked
    mode.disabled=blocked
    field('preview').disabled=blocked || missing || session.nodes.size<minimum
    field('apply').disabled=blocked || !session.review?.changed
    field('rows').hidden=!session.review
    field('refresh').hidden=!session.stale
    field('refresh').disabled=session.busy
    if (session.stale && !session.busy) field('status').textContent='The graph changed. Review latest graph before applying this layout.'
    else if (missing && !session.busy) field('status').textContent='Part of the selection was removed. Review latest graph.'
  }

  function invalidate() {
    session.review=undefined
    field('status').textContent=''
    field('rows').replaceChildren()
    sync()
  }

  async function preview() {
    const draft=session
    const edit={action:'layout',layout:{mode:field('mode').value,nodes:[...draft.nodes]}}
    invalidate()
    draft.busy=true
    sync()
    try {
      const response=await fetch(draft.project+'/preview-edit',{method:'POST',headers:{'Content-Type':'application/json'},
        body:JSON.stringify({revision:draft.revision,change:{op:'edit_material',edit}})})
      if (response.status===409) draft.stale=true
      const report=await response.json()
      if (!response.ok) throw new Error(report.error || 'Could not preview the layout.')
      if (session!==draft || draft.stale || host.snapshot().revision!==report.revision) return
      draft.review={edit,revision:report.revision,changed:report.changed}
      field('rows').replaceChildren(...report.nodes.map(row=>{
        const item=document.createElement('li')
        item.textContent=`${row.label} (${row.id}) · (${row.before.join(', ')}) → (${row.after.join(', ')})`
        return item
      }))
      field('status').textContent=report.changed?
        `${report.changed} of ${report.nodes.length} selected nodes will move.`:'The selected nodes already match this layout.'
    } catch (error) {
      if (session===draft) field('status').textContent=error.message
    } finally {
      draft.busy=false
      if (session===draft) sync()
    }
  }

  async function apply() {
    const draft=session
    if (!draft.review?.changed || draft.busy || draft.stale) return
    draft.busy=true
    sync()
    try {
      const {edit,revision}=draft.review
      const saved=await host.commit(edit,revision,message=>{
        if (session===draft) field('status').textContent=message
      })
      if (saved && session===draft) field('dialog').close()
    } finally {
      draft.busy=false
      if (session===draft) sync()
    }
  }

  function mount(context) {
    host=context
    field('close').addEventListener('click',()=>field('dialog').close())
    field('dialog').addEventListener('close',()=>{session=undefined})
    field('mode').addEventListener('change',invalidate)
    field('nodes').addEventListener('change',event=>{
      const checkbox=event.target
      if (!checkbox.matches('input[type=checkbox]')) return
      if (checkbox.checked) session.nodes.add(checkbox.value)
      else session.nodes.delete(checkbox.value)
      invalidate()
    })
    field('preview').addEventListener('click',preview)
    field('apply').addEventListener('click',apply)
    field('refresh').addEventListener('click',async()=>{
      const draft=session
      draft.busy=true
      sync()
      try {
        await host.reload()
        if (session===draft) {
          const state=host.snapshot()
          const valid=new Set(state.material_graph.nodes.map(node=>node.id))
          draft.nodes=new Set([...draft.nodes].filter(id=>valid.has(id)))
          draft.revision=state.revision
          draft.stale=false
          invalidate()
        }
      } catch (error) {
        if (session===draft) field('status').textContent=error.message
      } finally {
        draft.busy=false
        if (session===draft) {
          sync()
          const target=field('preview').disabled?field('mode'):field('preview')
          if (!target.disabled) target.focus()
        }
      }
    })
  }

  function open(selected) {
    const state=host.snapshot()
    if (session || !host.visible() || state.material_graph?.nodes.length<2) return
    session={project:host.prefix(),revision:state.revision,nodes:new Set(selected?[selected]:[])}
    field('mode').value='left'
    invalidate()
    field('dialog').showModal()
    field('mode').focus()
  }

  return {markup,mount,open,sync}
})()
