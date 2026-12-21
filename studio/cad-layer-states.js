const DraftLayerStates = (() => {
  const markup = () => `
    <dialog id="cad-layer-states" aria-labelledby="cad-layer-states-title">
      <h2 id="cad-layer-states-title">Sketch layer states</h2>
      <p>Save layer visibility, color and geometry locks. Names, order and geometry stay in place when you restore.</p>
      <fieldset>
        <legend>Save a layer state</legend>
        <label>New state name <input id="cad-state-name" maxlength="128"></label>
        <button type="button" id="cad-state-save">Save current layers</button>
      </fieldset>
      <fieldset id="cad-state-existing">
        <legend>Manage saved layer states</legend>
        <label>Saved layer state <select id="cad-state-list"></select></label>
        <label>Saved state name <input id="cad-state-rename-name" maxlength="128"></label>
        <div class="png-actions">
          <button type="button" id="cad-state-rename">Rename state</button>
          <button type="button" id="cad-state-replace">Replace with current layers</button>
          <button type="button" id="cad-state-delete">Delete state</button>
        </div>
        <div class="png-actions">
          <button type="button" id="cad-state-preview">Preview layer restore</button>
          <button type="button" id="cad-state-restore" class="cta">Restore reviewed layers</button>
        </div>
      </fieldset>
      <ul aria-label="Layer restore changes" id="cad-state-result" hidden></ul>
      <p id="cad-state-status" role="status"></p>
      <div class="png-actions">
        <button type="button" id="cad-state-close">Close</button>
      </div>
    </dialog>`
  let open, sync

  function mount(host) {
    const node = key=>document.getElementById('cad-state-'+key)
    const dialog = document.getElementById('cad-layer-states')
    const names = node('list'), status = node('status'), result = node('result')
    const library = ()=>host.snapshot()?.sketch?.layer_states
    const states = ()=>library()?.states ?? []
    const selected = ()=>states().find(state=>state.id===names.value)
    const current = ()=>host.snapshot()?.revision
    let opener, prefix, plan, busy=false, loadedRevision
    const display = layer=>`${layer.visible ? 'Visible' : 'Hidden'}, ${layer.color}, ${layer.locked ? 'locked' : 'unlocked'}`
    function message(text) {
      status.textContent=text
    }
    function clearPlan() {
      plan=undefined
      result.replaceChildren()
      result.hidden=true
    }
    function populate(preferred=names.value) {
      const saved=states()
      names.replaceChildren(...saved.map(state=>new Option(state.name,state.id)))
      if (saved.some(state=>state.id===preferred)) names.value=preferred
      node('rename-name').value=selected()?.name ?? ''
      loadedRevision=current()
    }
    function ready() {
      const state=selected()
      node('existing').disabled=busy || !state
      node('save').disabled=busy || !node('name').value.trim() || states().length>=(library()?.maximum ?? 32)
      node('close').disabled=busy
      node('rename').disabled=!state || !node('rename-name').value.trim() || state.name===node('rename-name').value.trim()
      node('restore').disabled=!plan?.report.changed || plan.revision!==current() || plan.edit.id!==state?.id
    }
    sync = ()=>{
      if (!dialog.open) return
      if (!host.visible() || prefix!==host.prefix() || !host.snapshot()?.sketch) {
        dialog.close()
        return
      }
      if (!busy && loadedRevision!==current()) {
        clearPlan()
        populate()
        message('The sketch changed. Review the current layers before restoring.')
      }
      ready()
    }
    open = control=>{
      if (!host.visible() || dialog.open) return
      opener=control
      prefix=host.prefix()
      node('name').value=''
      clearPlan()
      populate()
      message(states().length ? '' : 'No saved layer states.')
      ready()
      dialog.showModal()
      node('name').focus()
    }

    const run = async work=>{
      if (busy || !dialog.open) return
      busy=true
      ready()
      try { await work() }
      catch (error) { message(error.message) }
      finally { busy=false;sync() }
    }
    async function commit(edit,revision,notice) {
      let failure
      if (await host.commit({action:'layer_state',edit},revision,error=>{failure=error})) {
        clearPlan()
        populate(edit.id)
        message(notice)
      } else {
        clearPlan()
        populate()
        message(failure || 'The layer state change could not be saved.')
      }
    }
    names.addEventListener('change',()=>{
      node('rename-name').value=selected()?.name ?? ''
      clearPlan()
      message('')
      ready()
    })
    node('name').addEventListener('input',ready)
    node('rename-name').addEventListener('input',ready)
    node('save').addEventListener('click',()=>run(async()=>{
      const name=node('name').value.trim(), taken=new Set(states().map(state=>state.id))
      let number=1
      while (taken.has(`state-${number}`)) number++
      const id=`state-${number}`
      await commit({action:'save',id,name},current(),'Current layers saved as a state.')
      if (selected()?.id===id) node('name').value=''
    }))
    node('rename').addEventListener('click',()=>run(()=>commit({
      action:'rename',id:names.value,name:node('rename-name').value.trim(),
    },current(),'Layer state renamed.')))
    node('replace').addEventListener('click',()=>run(()=>commit({
      action:'save',id:names.value,name:selected().name,replace:true,
    },current(),'Layer state replaced with the current layers.')))
    node('delete').addEventListener('click',()=>run(()=>commit({
      action:'delete',id:names.value,
    },current(),'Layer state deleted.')))
    node('preview').addEventListener('click',()=>run(async()=>{
      clearPlan()
      const edit={action:'restore',id:names.value}, revision=current()
      const response=await fetch(prefix+'/preview-edit',{
        method:'POST',headers:{'Content-Type':'application/json'},
        body:JSON.stringify({revision,change:{op:'edit_sketch',edit:{action:'layer_state',edit}}}),
      })
      const report=await response.json()
      if (!response.ok) throw Error(report.error || 'Could not preview the layer state.')
      if (!dialog.open || host.prefix()!==prefix) return
      if (revision!==current()) throw Error('The sketch changed. Preview the restore again.')
      plan={edit,revision,report}
      const rows=[
        ...report.changes.map(layer=>`${layer.name} [${layer.id}] · ${display(layer.before)} → ${display(layer.after)}`),
        ...report.missing.map(layer=>`Missing saved layer: ${layer.name} [${layer.id}]`),
        ...report.new.map(layer=>`New layer stays as it is: ${layer.name} [${layer.id}]`),
      ]
      result.replaceChildren(...rows.map(line=>{
        const li=document.createElement('li')
        li.textContent=line
        return li
      }))
      result.hidden=!rows.length
      message(report.changed ? `Reviewed ${report.changes.length} layer changes.` : 'The matching layers already use these settings.')
    }))
    node('restore').addEventListener('click',()=>run(async()=>{
      if (!plan || plan.revision!==current()) throw Error('Preview the current layers before restoring.')
      await commit(plan.edit,plan.revision,'Reviewed layer settings restored.')
    }))
    node('close').addEventListener('click',()=>dialog.close())
    dialog.addEventListener('cancel',event=>{if (busy) event.preventDefault()})
    dialog.addEventListener('close',()=>{
      clearPlan()
      const visible=[...document.querySelectorAll('[data-cad-action=layer-states]')].find(button=>button.getClientRects().length)
      const focus = opener?.isConnected ? opener : visible
      focus?.focus()
    })
  }

  return {markup,mount,open:control=>open?.(control),sync:()=>sync?.()}
})()
