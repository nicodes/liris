const VideoLabelPresets = (() => {
  const q=part=>document.getElementById('video-label-presets-'+part)
  const markup=()=>`
    <dialog id="video-label-presets-dialog" aria-labelledby="video-label-presets-title">
      <div class="between"><h2 id="video-label-presets-title">Clip label presets</h2>
        <button type="button" id="video-label-presets-close">Close</button></div>
      <p id="video-label-presets-active"></p>
      <label>Saved preset<select id="video-label-presets-choice"></select></label>
      <div class="video-label-actions">
        <button type="button" id="video-label-presets-new">New preset</button>
        <button type="button" id="video-label-presets-activate">Review activation</button>
        <button type="button" id="video-label-presets-delete">Review deletion</button>
        <button type="button" id="video-label-presets-export">Download preset JSON</button>
      </div>
      <form id="video-label-presets-form" hidden>
        <label>Preset ID<input id="video-label-presets-id" maxlength="64" required></label>
        <label>Preset name<input id="video-label-presets-name" maxlength="120" required></label>
        <label>Swatch slot<select id="video-label-presets-slot"></select></label>
        <label>Swatch name<input id="video-label-presets-swatch" maxlength="120" required></label>
        <label>Swatch color<input id="video-label-presets-color" type="color"></label>
        <button type="submit" id="video-label-presets-save">Review preset save</button>
      </form>
      <label>Import preset JSON<input type="file" id="video-label-presets-file" accept=".json,application/json"></label>
      <div class="video-label-actions">
        <button type="button" id="video-label-presets-import">Review import</button>
        <button type="button" id="video-label-presets-apply" class="cta">Apply reviewed preset change</button>
        <button type="button" id="video-label-presets-latest">Review latest presets</button>
      </div>
      <p id="video-label-presets-status" role="status"></p>
      <ul id="video-label-presets-changes" aria-label="Affected editorial swatches"></ul>
    </dialog>`

  let open
  function mount(hooks) {
    const dialog=q('dialog'), form=q('form')
    let session, library, draft, review, work, opener
    const current=()=>dialog.open && session && hooks.scope()?.prefix===session.prefix
    const stale=()=>session && (session.conflict || session.revision!==hooks.scope()?.revision)
    const status=message=>{q('status').textContent=message}
    const selected=()=>library?.presets.find(preset=>preset.id===q('choice').value)
    function sync() {
      const blocked=!library || stale() || Boolean(work)
      for (const name of ['choice','new','file','id','name','slot','swatch','color','save']) q(name).disabled=blocked
      q('activate').disabled=blocked || q('choice').value===library?.active
      q('delete').disabled=blocked || !selected() || q('choice').value===library?.active
      q('export').disabled=blocked || !selected()
      q('import').disabled=blocked || !q('file').files.length
      q('apply').disabled=blocked || !review
      q('latest').disabled=Boolean(work)
      q('close').disabled=Boolean(work)
    }
    function invalidate() {
      review=undefined
      status('')
      q('changes').replaceChildren()
      sync()
    }
    function swatchFields() {
      const slot=q('slot').value
      const swatch=draft.swatches.get(slot) ?? library.default_palette.find(color=>color.id===slot)
      q('swatch').value=swatch.name
      q('color').value=swatch.color
    }
    function startDraft(preset,creating=false) {
      invalidate()
      draft=undefined
      form.hidden=!preset && !creating
      if (form.hidden) return
      draft={replace:Boolean(preset),swatches:new Map((preset?.swatches ?? []).map(color=>[color.id,color]))}
      q('id').value=preset?.id ?? ''
      q('id').readOnly=Boolean(preset)
      q('name').value=preset?.name ?? ''
      q('slot').replaceChildren(...library.default_palette.map(color=>new Option(color.id,color.id)))
      swatchFields()
    }
    function updateSwatch() {
      const id=q('slot').value
      const original=library.default_palette.find(color=>color.id===id)
      const color={id,name:q('swatch').value,color:q('color').value}
      if (color.name===original.name && color.color===original.color) draft.swatches.delete(id)
      else draft.swatches.set(id,color)
      invalidate()
    }
    async function load(pick) {
      const result=await hooks.request(session.prefix+'/video-label-presets?revision='+session.revision)
      if (!current()) return
      library=result.library
      q('choice').replaceChildren(new Option('Default','default'),...library.presets.map(preset=>new Option(preset.name,preset.id)))
      q('choice').value=[...q('choice').options].some(option=>option.value===pick)?pick:library.active
      const active=library.presets.find(preset=>preset.id===library.active)
      q('active').textContent=`Active palette · ${active?.name ?? 'Default'}`
      startDraft(selected())
      sync()
    }
    async function preview(edit) {
      if (!current() || !library || work) return
      if (stale()) {invalidate();status('The timeline changed. Review the latest presets.');return}
      invalidate()
      work='preview'
      sync()
      try {
        const change={op:'edit_label_preset',edit}
        const plan=await hooks.request(session.prefix+'/preview-edit',{
          method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({revision:session.revision,change}),
        })
        if (!current()) return
        if (plan.revision!==session.revision || stale()) throw Error('Revision conflict. Review the latest presets.')
        q('changes').replaceChildren(...plan.changed_slots.map(slot=>{
          const li=document.createElement('li'), color=document.createElement('span')
          color.className='editorial-swatch'
          if (/^#[0-9a-f]{6}$/i.test(slot.after.color)) color.style.backgroundColor=slot.after.color
          li.append(color,` ${slot.id} · ${slot.before.name} ${slot.before.color} → ${slot.after.name} ${slot.after.color} · ${slot.clips} clips`)
          return li
        }))
        review={change,pick:edit.preset?.id ?? edit.id}
        const count=plan.changed_slots.length
        status(count ? `Review ${count} display ${count===1?'swatch':'swatches'} before applying.` :
          'Review the saved preset change. The active swatches stay as they are.')
      } catch(error) {
        if (current()) {session.conflict=/revision conflict/i.test(error.message);status(error.message)}
      } finally {
        work=undefined
        sync()
      }
    }
    open=async control=>{
      if (dialog.open || !hooks.scope()) return
      session={...hooks.scope()}
      opener=control
      library=undefined
      q('file').value=''
      startDraft()
      dialog.showModal()
      try { await load() } catch(error) { if(current()) status(error.message) }
    }
    q('choice').addEventListener('change',()=>startDraft(selected()))
    q('new').addEventListener('click',()=>{startDraft(undefined,true);q('id').focus()})
    q('slot').addEventListener('change',swatchFields)
    for (const name of ['id','name','file']) q(name).addEventListener('input',invalidate)
    for (const name of ['swatch','color']) q(name).addEventListener('input',updateSwatch)
    form.addEventListener('submit',event=>{
      event.preventDefault()
      void preview({kind:'save',replace:draft.replace,preset:{version:1,id:q('id').value,name:q('name').value,
        swatches:[...draft.swatches.values()]}})
    })
    q('activate').addEventListener('click',()=>void preview({kind:'activate',id:q('choice').value}))
    q('delete').addEventListener('click',()=>void preview({kind:'delete',id:q('choice').value}))
    q('import').addEventListener('click',async()=>{
      const file=q('file').files[0]
      if (!file || file.size>16384) {status('Choose a preset JSON file of at most 16 KiB.');return}
      const entry=session
      try {
        const preset=JSON.parse(await file.text())
        if (session===entry && current()) await preview({kind:'save',preset})
      } catch(error) {
        if (session===entry && current()) status(error.message)
      }
    })
    q('export').addEventListener('click',async()=>{
      const preset=selected()
      if (!preset || !current() || stale()) return
      if (await hooks.downloadCurrent(session.revision,current)) {
        hooks.download(new Blob([JSON.stringify(preset)+'\n'],{type:'application/json'}),'clip-label-preset.json')
      } else if (current()) {session.conflict=true;invalidate();status('Review the latest presets before exporting.')}
    })
    q('apply').addEventListener('click',async()=>{
      if (!current() || !review || work) return
      if (stale()) {invalidate();status('The timeline changed. Review the latest presets.');return}
      const {change,pick}=review
      work='apply'
      sync()
      let failure
      try {
        const accepted=await hooks.apply([change],session.revision,message=>{failure=message})
        if (!current()) return
        if (!accepted) throw Error(failure || 'Unable to save the preset')
        session.revision=hooks.scope().revision
        await load(pick)
        status('Preset change saved.')
      } catch(error) {
        if (current()) {session.conflict=/revision conflict/i.test(error.message);invalidate();status(error.message)}
      } finally {work=undefined;sync()}
    })
    q('latest').addEventListener('click',async()=>{
      if (!current() || work) return
      const pick=q('choice').value
      work='reload'
      invalidate()
      try {
        await hooks.reload()
        if (!current()) return
        session.revision=hooks.scope().revision
        session.conflict=false
        await load(pick)
        status('Latest presets loaded.')
      } catch(error) {if(current())status(error.message)}
      finally {work=undefined;sync()}
    })
    q('close').addEventListener('click',()=>dialog.close())
    dialog.addEventListener('cancel',event=>{if(work)event.preventDefault()})
    dialog.addEventListener('close',()=>{
      session=library=review=undefined
      hooks.refreshLabels()
      if (opener?.isConnected) opener.focus()
    })
  }
  return {markup,mount,open:control=>open?.(control)}
})()
