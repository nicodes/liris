const VideoPasteKeys = (() => {
  const q = part => document.getElementById('video-paste-keys-' + part)
  const properties = {x:'X position',y:'Y position',opacity:'Opacity',rotation:'Rotation',
    scale_x:'Scale X',scale_y:'Scale Y',anchor_x:'Anchor X',anchor_y:'Anchor Y'}
  const markup = () => `
    <dialog id="video-paste-keys-dialog" aria-labelledby="video-paste-keys-title">
      <header class="video-cut-header">
        <h2 id="video-paste-keys-title">Paste animation keys</h2>
        <button type="button" id="video-paste-keys-close">Close</button>
      </header>
      <form>
        <fieldset id="video-paste-keys-fields">
          <legend>Source and destination</legend>
          <label>Source layer<select id="video-paste-keys-source"></select></label>
          <label>Destination layer<select id="video-paste-keys-destination"></select></label>
          <label>Paste at frame<input id="video-paste-keys-at" type="number" min="0" step="1" required></label>
          <div class="reverse-key-limits">
            <label>First shown frame<input id="video-paste-keys-start" type="number" min="0" step="1" required></label>
            <label>Last shown frame<input id="video-paste-keys-end" type="number" min="0" step="1" required></label>
          </div>
          <div class="video-cut-actions">
            <button type="button" id="video-paste-keys-all">Select shown keys</button>
            <button type="button" id="video-paste-keys-none">Clear key selection</button>
          </div>
          <div id="video-paste-keys-options" role="group" aria-label="Source keys"></div>
          <label class="paste-allow-replace"><input type="checkbox" id="video-paste-keys-replace"> Replace keys at matching destination frames and properties</label>
        </fieldset>
        <div class="video-cut-actions">
          <button type="submit" id="video-paste-keys-preview">Preview paste</button>
          <button type="button" id="video-paste-keys-apply" class="cta" disabled>Paste reviewed keys</button>
          <button type="button" id="video-paste-keys-reload">Review latest keys</button>
        </div>
      </form>
      <p id="video-paste-keys-status" role="status"></p>
      <ul id="video-paste-keys-result" aria-label="Planned destination keys" hidden></ul>
    </dialog>`

  function mount(hooks) {
    const dialog=q('dialog'), form=dialog.querySelector('form')
    let session
    const status = message => { q('status').textContent=message }
    const live = entry => Boolean(entry && session===entry && dialog.open && hooks.scope()?.prefix===entry.prefix)
    const stale = entry => entry.conflict || hooks.scope()?.revision!==entry.revision
    const options = () => [...q('options').querySelectorAll('input')]
    const checked = () => options().filter(field=>field.checked)
      .map(field=>({frame:Number(field.dataset.frame),property:field.value}))
    const change = () => ({op:'paste_video_keys',source:q('source').value,destination:q('destination').value,
      at:q('at').valueAsNumber,keys:checked(),replace:q('replace').checked})
    function sync(entry) {
      if (!live(entry)) return
      const draft = [q('source').value,q('destination').value].some(hooks.draft)
      const disabled = Boolean(entry.working || stale(entry) || draft)
      q('fields').disabled=disabled
      q('reload').disabled=Boolean(entry.working)
      q('close').disabled=entry.working==='apply'
      q('preview').disabled=disabled || !q('source').value || !q('destination').value || !options().some(item=>item.checked)
      q('apply').disabled=disabled || !entry.review?.can_apply
      if (draft) status('Save or discard timing and keyframe drafts for both layers before pasting.')
    }
    function reset(entry) {
      entry.review=undefined
      q('result').replaceChildren()
      q('result').hidden=true
      status('')
      sync(entry)
    }
    function draw(entry, preserve) {
      const chosen=new Set(preserve.map(key=>key.frame+':'+key.property))
      const keys=hooks.items().find(layer=>layer.id===q('source').value)?.keyframes ?? []
      const start=q('start').valueAsNumber, end=q('end').valueAsNumber
      const rows=[]
      if (Number.isInteger(start) && Number.isInteger(end) && start<=end) {
        for (const key of keys) {
          if (key.frame<start || key.frame>end) continue
          for (const [property,label] of Object.entries(properties)) {
            if (key[property]===undefined) continue
            const row=document.createElement('label'), input=document.createElement('input')
            input.type='checkbox'
            input.value=property
            input.dataset.frame=key.frame
            input.checked=chosen.has(key.frame+':'+property)
            row.append(input,`Frame ${key.frame} · ${label}`)
            rows.push(row)
            if (rows.length>512) break
          }
          if (rows.length>512) break
        }
      }
      q('options').replaceChildren(...(rows.length>512 ? [] : rows))
      reset(entry)
      if (rows.length>512) status('Narrow the frame range to show at most 512 keys.')
      else if (rows.length===0) status('Choose an ordered range with saved scalar keys.')
    }
    function range() {
      const keys=hooks.items().find(layer=>layer.id===q('source').value)?.keyframes ?? []
      q('start').value=keys[0]?.frame ?? 0
      q('end').value=keys.at(-1)?.frame ?? 0
    }
    function load(entry,source,destination,preserve) {
      const layers=hooks.items()
      for (const name of ['at','start','end']) q(name).max=hooks.scope().frames-1
      q('source').replaceChildren(...layers.filter(layer=>layer.keyframes?.some(key=>
        Object.keys(properties).some(property=>key[property]!==undefined)))
        .map(layer=>new Option(hooks.label(layer),layer.id)))
      q('destination').replaceChildren(...layers.filter(layer=>!hooks.locked(layer))
        .map(layer=>new Option(hooks.label(layer),layer.id)))
      for (const [name,id] of [['source',source],['destination',destination]]) {
        if ([...q(name).options].some(option=>option.value===id)) q(name).value=id
      }
      if (!preserve.length) range()
      draw(entry,preserve)
    }
    function display(plan) {
      const curve = value => value.easing===null ? 'linear' :
        typeof value.easing==='string' ? value.easing : JSON.stringify(value.easing)
      const format = value => `${value.value} · ${curve(value)}`
      q('result').replaceChildren(...plan.keys.map(key=>{
        const row=document.createElement('li')
        row.textContent=`${properties[key.property]} · ${key.from} → ${key.to} · ${key.action}` +
          (key.before ? ` · ${format(key.before)} → ${format(key.after)}` : ` · ${format(key.after)}`)
        return row
      }))
      q('result').hidden=false
      status(plan.reason || `${plan.added} added · ${plan.overwritten} replaced · ${plan.unchanged} unchanged.`)
    }
    async function work(apply) {
      const entry=session
      if (!live(entry) || entry.working) return
      if (stale(entry)) {
        reset(entry)
        status('The project changed. Review the latest keys before pasting.')
        return
      }
      sync(entry)
      if ((apply ? q('apply').disabled : q('preview').disabled) || !form.reportValidity()) return
      const edit=change(), controller=new AbortController()
      entry.controller=controller
      if (!apply) reset(entry)
      entry.working=apply ? 'apply' : 'preview'
      sync(entry)
      try {
        if (apply) {
          let failure
          const saved=await hooks.apply([edit],entry.revision,message=>{failure=message})
          if (live(entry) && saved) dialog.close()
          else if (failure) throw Error(failure)
        } else {
          const result=await hooks.preview(edit,entry.revision,controller.signal)
          if (!live(entry) || controller.signal.aborted) return
          if (result.revision!==entry.revision || stale(entry)) throw Error('Revision conflict. Review the latest keys.')
          entry.review=result
          display(result)
        }
      } catch (error) {
        if (live(entry) && !controller.signal.aborted) {
          entry.conflict=/revision conflict/i.test(error.message)
          reset(entry)
          status(error.message)
        }
      } finally {
        if (live(entry)) {
          entry.working=undefined
          sync(entry)
        }
      }
    }
    q('source').addEventListener('change',()=>{range();draw(session,[])})
    for (const part of ['start','end']) q(part).addEventListener('input',()=>draw(session,checked()))
    for (const part of ['at','destination','replace','options']) q(part).addEventListener('input',()=>reset(session))
    for (const [part,value] of [['all',true],['none',false]]) q(part).addEventListener('click',()=>{
      for (const option of options()) option.checked=value
      reset(session)
    })
    q('reload').addEventListener('click',async()=>{
      const entry=session
      if (!live(entry) || entry.working) return
      const edit=change()
      entry.working='reload'
      reset(entry)
      try {
        await hooks.reload()
        if (!live(entry)) return
        entry.revision=hooks.scope().revision
        entry.conflict=false
        load(entry, edit.source, edit.destination, edit.keys)
      } catch (error) {
        if (live(entry)) status(error.message)
      } finally {
        if (live(entry)) {
          entry.working=undefined
          sync(entry)
        }
      }
    })
    form.addEventListener('submit',event=>{event.preventDefault();void work(false)})
    q('apply').addEventListener('click',()=>void work(true))
    q('close').addEventListener('click',()=>dialog.close())
    dialog.addEventListener('cancel',event=>{if(session?.working==='apply')event.preventDefault()})
    dialog.addEventListener('close',()=>{
      session?.controller?.abort()
      session=undefined
      document.getElementById('video-paste-keys-open')?.focus({preventScroll:true})
    })
    document.addEventListener('click',event=>{
      if (!event.target.closest('#video-paste-keys-open') || dialog.open) return
      const active=hooks.scope()
      if (!active) return
      session={...active}
      form.reset()
      q('at').value=active.frame
      dialog.showModal()
      load(session,active.selected,active.selected,[])
    })
  }
  return {markup,mount}
})()
