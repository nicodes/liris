const BeatArrangements = (() => {
  const markup=()=>`
    <dialog id="beat-arrangements-dialog" aria-labelledby="beat-arrangements-title">
      <header class="between"><h2 id="beat-arrangements-title">Pattern arrangements</h2>
        <button type="button" id="beat-arrangements-close">Close</button></header>
      <p>Placements belong to each arrangement. Patterns, tempo, instruments, mixer and recorded audio are shared.</p>
      <ul id="beat-arrangements-list" aria-label="Saved pattern arrangements"></ul>
      <form id="beat-arrangements-form">
        <fieldset id="beat-arrangements-fields">
          <legend>Arrangement edit</legend>
          <label>Action<select id="beat-arrangements-action">
            <option value="select">Switch active</option><option value="add">Add empty</option>
            <option value="clone">Clone placements</option><option value="rename">Rename</option>
            <option value="move">Move in list</option><option value="remove">Remove</option>
          </select></label>
          <label id="beat-arrangements-target-row">Arrangement<select id="beat-arrangements-target"></select></label>
          <label id="beat-arrangements-id-row" hidden>New ID<input id="beat-arrangements-id" type="text" maxlength="64"></label>
          <label id="beat-arrangements-name-row" hidden>Name<input id="beat-arrangements-name" type="text" maxlength="96"></label>
          <label id="beat-arrangements-order-row" hidden>List position<select id="beat-arrangements-order"></select></label>
          <button type="submit">Preview arrangement edit</button>
        </fieldset>
      </form>
      <p id="beat-arrangements-review" hidden></p>
      <p id="beat-arrangements-status" role="status"></p>
      <button type="button" id="beat-arrangements-apply" class="cta" disabled>Apply arrangement edit</button>
    </dialog>`
  let controls

  function bind(api) {
    const el=name=>document.getElementById('beat-arrangements-'+name)
    const dialog=el('dialog'), action=el('action'), target=el('target'), id=el('id'), name=el('name'), order=el('order')
    const form=el('form'), apply=el('apply'), close=el('close')
    let session
    const status=message=>{el('status').textContent=message}
    const fresh=state=>state===session && dialog.open && api.current(state)

    function sync() {
      if (!dialog.open || !session) return
      const stale=!fresh(session)
      if (stale && !session.saving) {
        session.plan=null
        status('The project changed. Close and reopen the arrangements to review the latest layout.')
      }
      const pending=Boolean(session.pending || session.saving)
      el('fields').disabled=pending || stale || !session.loaded || api.dirty()
      close.disabled=Boolean(session.saving)
      apply.disabled=pending || stale || !session.plan || api.dirty()
      el('review').hidden=!session.plan
      const kind=action.value
      el('target-row').hidden=kind==='add'
      el('id-row').hidden=!['add','clone'].includes(kind)
      el('name-row').hidden=!['add','clone','rename'].includes(kind)
      el('order-row').hidden=kind!=='move'
    }

    async function open(opener) {
      if (dialog.open) return
      if (api.dirty()) {
        api.say('Save or discard Beats drafts before editing arrangements.')
        return
      }
      const state=session={...api.context(),pending:true,opener}
      action.value='select'
      target.replaceChildren()
      order.replaceChildren()
      id.value=name.value=''
      el('list').replaceChildren()
      status('Reading saved arrangements…')
      dialog.showModal()
      sync()
      close.focus()
      try {
        const result=await api.preview({op:'inspect_arrangements'},state)
        if (!fresh(state)) return
        const rows=result.arrangements
        target.replaceChildren(...rows.map(row=>new Option(row.name,row.id)))
        target.value=result.active
        order.replaceChildren(...rows.map(row=>new Option(String(row.index+1),String(row.index))))
        el('list').replaceChildren(...rows.map(row=>{
          const entry=document.createElement('li')
          const count=row.placements.length
          entry.textContent=row.name+(row.id===result.active?' (active)':'')+
            ' · '+count+' pattern placement'+(count===1?'':'s')
          return entry
        }))
        state.loaded=true
        status(result.implicit_pattern?'Main currently plays the first pattern by default. The first arrangement edit keeps that sound as a placement in Main.':'Choose an arrangement edit to preview.')
      } catch(error) {
        if (fresh(state)) status(error.message)
      } finally {
        if (session===state) {
          state.pending=false
          sync()
        }
      }
    }

    form.addEventListener('input',()=>{
      if (session) {
        session.plan=null
        status('Preview the edited settings before applying.')
        sync()
      }
    })
    form.addEventListener('submit',async event=>{
      event.preventDefault()
      const state=session
      if (!state || !fresh(state) || el('fields').disabled) return
      const kind=action.value
      const edit={action:kind,id:['add','clone'].includes(kind)?id.value.trim():target.value}
      if (kind==='clone') edit.source=target.value
      if (['add','clone','rename'].includes(kind)) edit.name=name.value.trim()
      if (kind==='move') edit.to=Number(order.value)
      const change={op:'edit_arrangements',edit}
      state.pending=true
      state.plan=null
      sync()
      try {
        const result=await api.preview(change,state)
        if (!fresh(state)) return
        const active=result.after.arrangements.find(row=>row.id===result.after.active)
        const removed=kind==='remove' ? result.before.arrangements.find(row=>row.id===edit.id) : null
        const count=active.placements.length
        const elapsed=(result.after.pattern_end_sample/result.after.sample_rate).toFixed(2)
        const rows=result.after.arrangements.map(row=>row.name).join(' → ')
        const deletion=removed?'Remove '+removed.name+' and its '+removed.placements.length+' placements. ':''
        el('review').textContent=deletion+'Order: '+rows+'. Active: '+active.name+
          ' · '+count+' placement'+(count===1?'':'s')+' · '+elapsed+' s of pattern time.'+(count?'':' The active arrangement contributes no notes.')
        state.plan=change
        status('Review the proposed layout, then apply the edit.')
      } catch(error) {
        if (fresh(state)) status(error.message)
      } finally {
        if (session===state) {
          state.pending=false
          sync()
        }
      }
    })

    apply.addEventListener('click',async()=>{
      const state=session
      if (!state || apply.disabled || !fresh(state)) return
      state.saving=true
      sync()
      try {
        if (await api.apply([state.plan],state.revision,status)) {
          dialog.close()
          api.say('Arrangement saved. Undo restores the previous layout.')
        } else state.plan=null
      } catch (error) {
        if (session===state) {state.plan=null;status(error.message)}
      } finally {
        if (session===state) {
          state.saving=false
          sync()
        }
      }
    })
    close.addEventListener('click',()=>dialog.close())
    dialog.addEventListener('cancel',event=>{if (session?.saving) event.preventDefault()})
    dialog.addEventListener('close',()=>{
      api.focus(session?.opener)
      session=undefined
    })
    controls={open,sync}
  }

  return {markup,bind,open:button=>controls?.open(button),sync:()=>controls?.sync()}
})()
