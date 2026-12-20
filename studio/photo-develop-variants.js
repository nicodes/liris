function photoDevelopVariantsMarkup() {
  return `<details id="photo-develop-variants">
    <summary>Develop variants</summary>
    <p class="muted">Save the current adjustments under a name or review a saved variant for this photo.</p>
    <label for="photo-develop-variant-name">Variant name</label>
    <input id="photo-develop-variant-name" maxlength="160" autocomplete="off">
    <div class="photo-library-actions">
      <button type="button" id="photo-develop-variant-save">Save current development</button>
      <button type="button" id="photo-develop-variant-rename">Rename selected</button>
    </div>
    <label for="photo-develop-variant-choice">Saved variant</label>
    <select id="photo-develop-variant-choice"></select>
    <div class="photo-library-actions">
      <button type="button" id="photo-develop-variant-review">Review restore</button>
      <button type="button" id="photo-develop-variant-remove">Remove selected</button>
    </div>
    <p id="photo-develop-variant-status" role="status" hidden></p>
    <section id="photo-develop-variant-report" aria-label="Restore review" hidden>
      <p id="photo-develop-variant-dimensions"></p>
      <dl id="photo-develop-variant-changes"></dl>
      <button type="button" id="photo-develop-variant-restore" class="cta">Restore variant</button>
    </section>
  </details>`
}

function setupPhotoDevelopVariants(context) {
  const panel=document.querySelector('#photo-develop-variants')
  const get=key=>panel.querySelector('#photo-develop-variant-'+key)
  const name=get('name'), choice=get('choice'), status=get('status'), report=get('report')
  let owner, pending, previewRevision, plan, message='', waiting=false, optionKey

  const names={global:'Exposure and white balance',curve:'Master tone curve',masks:'Local masks',optics:'Manual optics',crop:'Crop'}
  const describe={
    global:value=>`${value.exposure} EV${value.light_enabled===false?' (bypassed)':''} · ${value.temperature} K · tint ${value.tint}${value.white_balance_enabled===false?' (bypassed)':''}`,
    curve:value=>value?.map(point=>point.join(' → ')).join(', ') || 'Neutral',
    masks:value=>!value.length?'None':value.map(mask=>mask.name).join(', '),
    optics:value=>`Distortion ${value.distortion ?? 0} · vignetting ${value.vignetting ?? 0}`,
    crop:value=>value?`${value.rect.width} × ${value.rect.height} at ${value.rect.x}, ${value.rect.y}`:'Full original',
  }

  function clearReview() {
    pending?.abort()
    pending=undefined
    plan=undefined
  }

  function sync() {
    const current=context.current()
    if(current?.session!==owner) {
      owner=current?.session
      clearReview()
      optionKey=undefined
      message=''
      name.value=''
      panel.open=false
    }
    if(!current)return
    const expired=(plan&&plan.revision!==current.revision)||(pending&&previewRevision!==current.revision)
    if(expired||(plan&&(current.dirty||choice.value!==plan.id))||(pending&&(current.blocked||current.dirty))) {
      clearReview()
      message=expired?'The project changed. Review the saved variant again.':''
    }
    const variants=current.photo?.develop_variants ?? []
    const key=JSON.stringify(variants.map(item=>[item.id,item.name]))
    if(optionKey!==key) {
      const selected=choice.value
      choice.replaceChildren(...(variants.length?variants.map(item=>new Option(item.name,item.id)):[new Option('No saved variants','')]))
      if(variants.some(item=>item.id===selected))choice.value=selected
      optionKey=key
    }
    const disabled=current.blocked||current.dirty||waiting||Boolean(pending)
    name.disabled=disabled
    choice.disabled=disabled||!variants.length
    get('save').disabled=disabled||!name.value.trim()||variants.length>=16
    get('rename').disabled=disabled||!name.value.trim()||!choice.value
    get('remove').disabled=get('review').disabled=disabled||!choice.value
    get('restore').disabled=disabled||!plan?.changes_settings
    status.textContent=message||(current.dirty?'Apply or discard draft adjustments before using saved variants.':'')
    status.hidden=!status.textContent
    report.hidden=!plan
  }

  function showPlan(next) {
    get('dimensions').textContent=`${next.before_size.join(' × ')} → ${next.after_size.join(' × ')} px`
    const list=get('changes')
    list.replaceChildren()
    for(const [field,label] of Object.entries(names)) {
      if(JSON.stringify(next.before[field])===JSON.stringify(next.after[field]))continue
      const title=document.createElement('dt'), values=document.createElement('dd')
      title.textContent=label
      values.textContent=`${describe[field](next.before[field])} → ${describe[field](next.after[field])}`
      if(field==='masks'&&describe.masks(next.before.masks)===describe.masks(next.after.masks)) {
        values.textContent=`Settings changed for ${describe.masks(next.after.masks)}.`
      }
      list.append(title,values)
    }
  }

  async function review() {
    const current=context.current()
    if(!current||get('review').disabled)return
    clearReview()
    const id=choice.value, controller=new AbortController()
    pending=controller
    previewRevision=current.revision
    message='Reviewing saved development…'
    sync()
    try {
      const next=await context.preview({op:'photo_develop_variant',action:'restore',photo:current.photo.id,id},current.revision,controller.signal)
      const latest=context.current()
      if(!controller.signal.aborted&&latest?.session===current.session&&latest.revision===current.revision&&!latest.dirty) {
        plan=next
        showPlan(next)
        message=next.changes_settings?'Review the saved adjustments below.':'The current adjustments already match this variant.'
      }
    } catch(error) {
      if(!controller.signal.aborted)message=error.message
    } finally {
      if(pending===controller)pending=undefined
      if(context.current()?.session===current.session) {
        sync()
        if(plan?.changes_settings)get('restore').focus()
      }
    }
  }

  async function change(action) {
    const current=context.current()
    if(!current||get(action).disabled)return
    if(action==='restore'&&(!plan||plan.revision!==current.revision||plan.id!==choice.value))return
    const id=action==='save'?`variant-${crypto.randomUUID()}`:choice.value
    const edit={op:'photo_develop_variant',action,photo:current.photo.id,id}
    if(action==='save'||action==='rename')edit.name=name.value.trim()
    waiting=true
    clearReview()
    message=''
    sync()
    try {
      if(await context.apply(edit,current.revision,error=>{message=error})) {
        message={save:'Development variant saved.',rename:'Variant renamed.',remove:'Variant removed.',restore:'Development variant restored.'}[action]
        if(action==='save'||action==='rename')name.value=''
        sync()
        if(['save','rename'].includes(action))choice.value=id
      }
    } catch(error) {
      message=error.message
    } finally {
      waiting=false
      sync()
      const target=action==='save'?name:get('review')
      if(!target.disabled)target.focus()
      else panel.querySelector('summary').focus()
    }
  }

  name.addEventListener('input',sync)
  name.addEventListener('keydown',event=>{
    if(event.key==='Enter'&&!event.isComposing) {
      event.preventDefault()
      change('save')
    }
  })
  choice.addEventListener('change',()=>{clearReview();message='';sync()})
  get('review').addEventListener('click',review)
  for(const action of ['save','rename','remove','restore'])get(action).addEventListener('click',()=>change(action))
  return {sync}
}
