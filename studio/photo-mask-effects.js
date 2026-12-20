'use strict'

const PhotoMaskEffects = (() => {
  const fields={exposure:'Exposure (EV)',saturation:'Saturation',shadows:'Shadows'}
  const choices=(type)=>Object.entries(fields).map(([value,title])=>
    `<label><input type="checkbox" name="${type}" value="${value}" ${value==='exposure'&&type==='capture'?'checked':''}> ${title}</label>`).join('')
  const markup=()=>`<dialog id="photo-mask-effects" aria-labelledby="photo-mask-effect-title">
    <header class="between">
      <h2 id="photo-mask-effect-title">Local mask effects</h2>
      <form method="dialog"><button type="submit">Close</button></form>
    </header>
    <form id="photo-mask-effect-form">
      <details id="photo-mask-effect-capture">
        <summary>Save a new effect</summary>
        <div class="photo-mask-effect-grid">
          <label>Source photo<select name="source"></select></label>
          <label>Source mask<select name="sourceMask"></select></label>
          <label>Effect name<input name="name" maxlength="80" autocomplete="off"></label>
        </div>
        <fieldset><legend>Capture only these settings</legend><div class="group-tools">${choices('capture')}</div></fieldset>
        <button type="button" id="photo-mask-effect-save">Save effect</button>
      </details>
      <label>Saved effect<select name="effect"></select></label>
      <dl id="photo-mask-effect-settings"></dl>
      <details>
        <summary>Rename or delete effect</summary>
        <label>New effect name<input name="newName" maxlength="80" autocomplete="off"></label>
        <div class="group-tools">
          <button type="button" id="photo-mask-effect-rename">Rename effect</button>
          <button type="button" id="photo-mask-effect-delete">Delete effect</button>
        </div>
      </details>
      <fieldset>
        <legend>Existing target masks</legend>
        <div class="photo-mask-effect-grid">
          <label>Target photo<select name="target"></select></label>
          <label>Target mask<select name="targetMask"></select></label>
        </div>
        <button type="button" id="photo-mask-effect-add">Add target mask</button>
        <ul id="photo-mask-effect-targets"></ul>
      </fieldset>
      <fieldset>
        <legend>Apply only these settings</legend>
        <div class="group-tools">${choices('use')}</div>
      </fieldset>
      <div class="group-tools">
        <button type="submit">Preview effect</button>
        <button type="button" id="photo-mask-effect-apply">Apply effect</button>
      </div>
    </form>
    <p id="photo-mask-effect-status" role="status" aria-live="polite"></p>
    <ul id="photo-mask-effect-review"></ul>
    <details id="photo-mask-effect-images" hidden>
      <summary>Compare first changed photo</summary>
      <div class="photo-mask-effect-grid">
        <figure><img alt="Saved photo before the effect"><figcaption>Before</figcaption></figure>
        <figure><img alt="Proposed photo after the effect"><figcaption>After</figcaption></figure>
      </div>
    </details>
  </dialog>`

  let api,dialog,form,status,selected,settings,review,images,session
  const node=key=>document.getElementById('photo-mask-effect-'+key)
  const values=name=>[...form.querySelectorAll(`input[name="${name}"]:checked`)].map(input=>input.value)
  const targetAt=(p,m)=>({photo:form.elements[p].value,mask:form.elements[m].value})
  const same=(a,b)=>a.photo===b.photo&&a.mask===b.mask
  const report=message=>{status.textContent=message}

  function currentEffect() {
    return api.context().effects.find(effect=>effect.id===form.elements.effect.value)
  }

  function buttons() {
    const s=session
    const ready=!!s && !s.work && !api.context().busy
    const effect=currentEffect()
    const source=targetAt('source','sourceMask')
    const target=targetAt('target','targetMask')
    node('save').disabled=!ready || !form.elements.name.value.trim() || !source.mask || !values('capture').length
    node('rename').disabled=!ready || !effect || !form.elements.newName.value.trim()
    node('delete').disabled=!ready || !effect
    node('add').disabled=!ready || !target.mask || s.targets.length>=32 || s.targets.some(item=>same(item,target))
    form.querySelector('button[type=submit]').disabled=!ready || !effect || !s.targets.length || !values('use').length
    node('apply').disabled=!ready || !s.preview?.canApply
  }

  function releaseImage() {
    for(const img of images.querySelectorAll('img')) {
      const src=img.getAttribute('src')
      if(src) URL.revokeObjectURL(src)
      img.removeAttribute('src')
    }
    images.hidden=true
    images.open=false
  }

  function clear(message='') {
    if(!session) return
    session.preview=null
    review.replaceChildren()
    releaseImage()
    report(message)
    buttons()
  }

  function options(control,items,value) {
    control.replaceChildren(...items.map(({id,name})=>new Option(name,id)))
    if (items.some(item=>item.id===value)) control.value=value
  }

  function maskOptions(which) {
    const picker=form.elements[which+'Mask']
    const photo=api.context().photos.find(item=>item.id===form.elements[which].value)
    options(picker,photo?.local_masks||[],picker.value)
  }

  function paintEffect(reset=false) {
    const effect=currentEffect()
    settings.replaceChildren()
    for(const input of form.querySelectorAll('input[name="use"]')) {
      const value=effect?.settings[input.value]
      input.disabled=value===undefined
      if(reset || input.disabled) input.checked=!input.disabled
      if(value!==undefined) {
        const label=document.createElement('dt')
        const number=document.createElement('dd')
        label.textContent=fields[input.value]
        number.textContent=String(value)
        settings.append(label,number)
      }
    }
    buttons()
  }

  function paintTargets() {
    const photos=api.context().photos
    selected.replaceChildren(...session.targets.map((target,index)=>{
      const photo=photos.find(item=>item.id===target.photo)
      const mask=photo?.local_masks?.find(item=>item.id===target.mask)
      const label=`${photo?.name||target.photo} · ${mask?.name||target.mask}`
      const li=document.createElement('li')
      const text=document.createElement('span')
      text.textContent=label
      const button=document.createElement('button')
      button.type='button'
      button.textContent='Remove'
      button.dataset.target=String(index)
      button.setAttribute('aria-label',`Remove ${label}`)
      li.append(text,button)
      return li
    }))
  }

  function refresh(effectId=form.elements.effect.value, reset=false) {
    const context=api.context()
    const photoOptions=context.photos.filter(photo=>photo.local_masks?.length)
    for(const which of ['source','target']) {
      options(form.elements[which],photoOptions,form.elements[which].value || context.selected)
      maskOptions(which)
    }
    options(form.elements.effect,context.effects,effectId)
    paintEffect(reset)
    paintTargets()
  }

  function current(s,revision) {
    const context=api.context()
    return s===session && context.project===s.project && context.revision===revision && context.allowed
  }

  async function preview(event) {
    event.preventDefault()
    const s=session
    if (!s || form.querySelector('button[type=submit]').disabled) return
    const revision=api.context().revision
    const request={effect:form.elements.effect.value,targets:s.targets.map(target=>({...target})),fields:values('use')}
    const controller=s.work=new AbortController()
    clear('Reviewing saved mask fields…')
    try {
      const plan=await api.request(s.project,{revision,request},controller.signal)
      if (controller.signal.aborted) return
      if (!current(s,revision) || plan.revision!==revision) throw new Error("The project changed. Preview these masks again.")
      const changed=plan.targets.find(row=>Object.keys(row.differences).length)
      review.replaceChildren(...plan.targets.map(row=>{
        const li=document.createElement('li')
        const changes=Object.entries(row.differences)
        li.textContent=`${row.photo_name} · ${row.mask_name}. `+(changes.length
          ? changes.map(([field,delta])=>`${fields[field]} ${delta.before} → ${delta.after}`).join(', ')
          : 'Already matches.')
        return li
      }))
      if (changed) {
        report('Rendering the first changed photo…')
        const payload={revision,request,image:changed.photo}
        const before=await api.request(s.project,{...payload,before:true},controller.signal)
        const after=await api.request(s.project,payload,controller.signal)
        if (controller.signal.aborted) return
        if (!current(s,revision)) throw new Error("The project changed. Preview these masks again.")
        for (const [img,blob] of [...images.querySelectorAll('img')].map((img,i)=>[img,[before,after][i]])) {
          img.src=URL.createObjectURL(blob)
        }
        images.hidden=false
      }
      s.preview={revision,request,canApply:plan.can_apply}
      report(plan.can_apply ? `${plan.changed_masks} masks across ${plan.changed_photos} photos will change.` : 'The selected masks already match.')
    } catch(error) {
      if (!controller.signal.aborted && s===session) clear(error.message)
    } finally {
      if(s===session && s.work===controller) {s.work=null;buttons()}
    }
  }

  async function commit(change, revision, message, effectId) {
    const s=session
    if(!s || s.work || !current(s,revision)) {
      clear('The project changed. Review the current mask settings again.')
      return
    }
    s.saving=true
    s.work=new AbortController()
    report('Saving mask effects…')
    buttons()
    let failure=''
    const success=await api.apply(change,revision,error=>{failure=error})
    if(session!==s) return
    s.work=null
    s.saving=false
    s.revision=api.context().revision
    if(success) {
      form.elements.name.value=form.elements.newName.value=''
      refresh(effectId,true)
    }
    clear(success?message:failure||'The edit could not be saved. Review the current settings.')
  }

  function setup(hooks) {
    api=hooks
    dialog=document.getElementById('photo-mask-effects')
    form=node('form')
    status=node('status')
    selected=node('targets')
    settings=node('settings')
    review=node('review')
    images=node('images')
    api.opener.addEventListener('click',()=>{
      const context=api.context()
      if(!context.allowed||context.busy||dialog.open) return
      form.reset()
      form.elements.source.replaceChildren()
      form.elements.target.replaceChildren()
      session={project:context.project,revision:context.revision,targets:[]}
      refresh('',true)
      clear()
      node('capture').open=!context.effects.length
      dialog.showModal()
    })
    dialog.addEventListener('close',()=>{
      session?.work?.abort()
      session=undefined
      releaseImage()
      api.focus()
    })
    form.addEventListener('input',event=>{
      const name=event.target.name
      if (session?.work && !session.saving) {
        session.work.abort()
        session.work=null
      }
      if(name==='source'||name==='target') maskOptions(name)
      if(name==='effect') paintEffect(true)
      clear()
    })
    node('add').addEventListener('click',()=>{
      session.targets.push(targetAt('target','targetMask'))
      clear()
      paintTargets()
      buttons()
    })
    selected.addEventListener('click',event=>{
      const button=event.target.closest('button[data-target]')
      if(!button||session.work) return
      session.targets.splice(Number(button.dataset.target),1)
      clear()
      paintTargets()
      node('add').focus({preventScroll:true})
    })
    form.addEventListener('submit',preview)
    node('apply').addEventListener('click',()=>{
      const preview=session?.preview
      if(preview?.canApply) void commit({op:'apply_photo_mask_effect',request:preview.request},preview.revision,'Mask effect applied.',preview.request.effect)
    })
    node('save').addEventListener('click',()=>{
      const name=form.elements.name.value.trim()
      const ids=new Set(api.context().effects.map(effect=>effect.id))
      let count=1
      while(ids.has('mask-effect-'+count)) count++
      const id='mask-effect-'+count
      void commit({op:'edit_photo_mask_effect',edit:{action:'save',id,name,source:targetAt('source','sourceMask'),fields:values('capture')}},
        session.revision,'Mask effect saved.',id)
    })
    for(const action of ['rename','delete']) {
      node(action).addEventListener('click',()=>{
        const id=form.elements.effect.value
        const edit={action,id,...(action==='rename'?{name:form.elements.newName.value.trim()}:{})}
        void commit({op:'edit_photo_mask_effect',edit},session.revision,action==='rename'?'Mask effect renamed.':'Mask effect deleted.',id)
      })
    }
  }

  function sync() {
    const s=session,now=api.context()
    if(!s||!dialog.open) return
    if(!now.allowed||s.project!==now.project) return dialog.close()
    if(!s.saving && s.revision!==now.revision) {
      s.work?.abort()
      s.work=null
      s.revision=now.revision
      refresh()
      clear('The project changed. Review the current mask settings again.')
    }
  }

  return {markup,setup,sync}
})()
