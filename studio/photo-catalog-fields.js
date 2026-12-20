const PhotoCatalogFields=(()=>{
  const field=id=>document.querySelector('#photo-fields-'+id)
  const names={title:'Title',caption:'Caption',creator:'Creator',copyright:'Copyright',keywords:'Keywords'}
  const maxTargets=32
  let hooks,session

  function markup() {
    return `<dialog id="photo-fields-dialog" aria-labelledby="photo-fields-heading">
      <h2 id="photo-fields-heading">Catalog editorial fields</h2>
      <p id="photo-fields-source"></p>
      <p class="muted">These fields are saved in the project and stay out of image exports.</p>
      <label for="photo-fields-mode">Action</label>
      <select id="photo-fields-mode">
        <option value="set">Edit this photo</option><option value="copy">Copy saved fields to other photos</option>
      </select>
      <fieldset id="photo-fields-editor">
        <legend>Editorial fields</legend>
        <label>Title<input data-editorial="title" type="text"></label>
        <label>Caption<textarea data-editorial="caption" rows="3"></textarea></label>
        <label>Creator<input data-editorial="creator" type="text"></label>
        <label>Copyright<input data-editorial="copyright" type="text"></label>
        <label>Keywords, one per line<textarea data-editorial="keywords" rows="3"></textarea></label>
        <p class="muted">Clear the text or keyword list to remove that value.</p>
      </fieldset>
      <div id="photo-fields-copy" hidden>
        <fieldset id="photo-fields-groups">
          <legend>Fields to copy</legend>
          ${Object.entries(names).map(([key,label])=>`<label><input type="checkbox" value="${key}"> ${label}</label>`).join('')}
          <p class="muted">An empty source field clears that destination field.</p>
        </fieldset>
        <fieldset><legend id="photo-fields-count">Destination photos</legend><div id="photo-fields-targets"></div></fieldset>
      </div>
      <section id="photo-fields-result" tabindex="-1" aria-labelledby="photo-fields-review-heading" hidden>
        <h3 id="photo-fields-review-heading">Changes to editorial fields</h3>
        <ul id="photo-fields-rows"></ul>
      </section>
      <p id="photo-fields-status" role="status" aria-live="polite"></p>
      <div class="photo-library-actions">
        <button type="button" id="photo-fields-refresh" hidden>Review latest photos</button>
        <button type="button" id="photo-fields-preview">Preview changes</button>
        <button type="button" id="photo-fields-apply" class="cta" disabled>Apply changes</button>
        <button type="button" id="photo-fields-close">Close</button>
      </div>
    </dialog>`
  }

  function node(tag,text) {
    const result=document.createElement(tag)
    if (text!==undefined) result.textContent=text
    return result
  }

  function stored(photo,key) {
    return photo?.editorial?.[key] ?? (key==='keywords'?[]:null)
  }

  function selection() {
    if (session.mode==='copy') {
      if (!session.targets.size || !session.groups.size) return
      return {action:'copy',source:session.id,targets:[...session.targets],fields:[...session.groups]}
    }
    if (Object.keys(session.draft).length) return {action:'set',id:session.id,fields:{...session.draft}}
  }

  function clearReview() {
    session.controller?.abort()
    session.controller=session.review=undefined
    field('rows').replaceChildren()
  }

  function showTargets(photos,blocked) {
    const candidates=photos.filter(photo=>photo.id!==session.id)
    const ids=new Set(candidates.map(photo=>photo.id))
    for (const id of session.targets) {
      if (!ids.has(id)) candidates.push({id,name:'Unavailable photo'})
    }
    const container=field('targets')
    const active=document.activeElement?.dataset.fieldsTarget
    const key=JSON.stringify(candidates.map(({id,name})=>[id,name]))
    if (session.targetKey!==key) {
      session.targetKey=key
      container.replaceChildren(...candidates.map(photo=>{
        const label=node('label'), input=node('input'), name=node('span',photo.name)
        input.type='checkbox'
        input.dataset.fieldsTarget=photo.id
        name.append(node('small',photo.id))
        label.append(input,name)
        return label
      }))
    }
    for (const input of container.querySelectorAll('input')) {
      input.checked=session.targets.has(input.dataset.fieldsTarget)
      input.disabled=blocked || (!input.checked && session.targets.size>=maxTargets)
    }
    if (active && !container.contains(document.activeElement))
      container.querySelector(`[data-fields-target="${CSS.escape(active)}"]:enabled`)?.focus()
    return [...session.targets].some(id=>!ids.has(id))
  }

  function sync() {
    if (!session) return
    const state=hooks.context()
    if (state.project!==session.project) {
      field('dialog').close()
      return
    }
    const photo=state.photos.find(item=>item.id===session.id)
    const stale=state.revision!==session.revision
    if (stale) clearReview()
    const blocked=!state.allowed || stale || session.saving || Boolean(session.controller)
    const copying=session.mode==='copy'
    field('source').textContent=photo?`${photo.name} (${photo.id})`:'This photo was removed.'
    field('mode').disabled=blocked
    field('mode').value=session.mode
    field('editor').hidden=copying
    field('copy').hidden=!copying
    for (const input of field('editor').querySelectorAll('[data-editorial]')) {
      const key=input.dataset.editorial
      const value=Object.hasOwn(session.draft,key)?session.draft[key]:stored(photo,key)
      const text=key==='keywords'?value.join('\n'):value ?? ''
      if (input!==document.activeElement && input.value!==text) input.value=text
      input.disabled=blocked || !photo
    }
    for (const input of field('groups').querySelectorAll('input')) {
      input.checked=session.groups.has(input.value)
      input.disabled=blocked
    }
    const missing=showTargets(state.photos,blocked)
    field('count').textContent=`Destination photos · ${session.targets.size} of ${maxTargets} selected`
    field('refresh').hidden=!stale
    field('refresh').disabled=session.saving || !state.allowed
    field('preview').disabled=blocked || !photo || (copying && missing) || !selection()
    field('apply').disabled=blocked || !session.review?.changed_targets
    field('close').disabled=session.saving
    field('status').textContent=stale?'The project changed. Review the latest photos and preview again.'
      :copying && missing?'Uncheck unavailable destination photos.':session.message
    field('result').hidden=!session.review
  }

  function display(value) {
    if (Array.isArray(value)) return value.length?value.join(' · '):'Empty'
    return value ?? 'Empty'
  }

  function show(review) {
    field('rows').replaceChildren(...review.targets.map(target=>{
      const row=node('li')
      row.append(node('strong',`${target.name} (${target.id})`))
      if (!target.differences.length) row.append(node('p','Already matches'))
      const list=node('dl')
      for (const diff of target.differences) {
        const detail=node('dd')
        detail.append(node('p','Before · '+display(diff.before)),node('p','After · '+display(diff.after)))
        list.append(node('dt',names[diff.field]),detail)
      }
      row.append(list)
      return row
    }))
  }

  async function preview() {
    const current=session,state=hooks.context()
    if (field('preview').disabled || state.project!==current.project || state.revision!==current.revision) return
    clearReview()
    const controller=current.controller=new AbortController()
    const edit=selection()
    current.message='Reviewing catalog fields…'
    sync()
    try {
      const result=await hooks.request({method:'POST',signal:controller.signal,
        headers:{'Content-Type':'application/json'},body:JSON.stringify({revision:current.revision,edit})})
      if (session!==current || controller.signal.aborted) return
      const ids=edit.action==='copy'?edit.targets:[edit.id]
      if (result.revision!==current.revision || result.action!==edit.action
        || JSON.stringify(result.targets.map(row=>row.id))!==JSON.stringify(ids)
        || (edit.action==='copy' && (result.source?.id!==edit.source || JSON.stringify(result.fields)!==JSON.stringify(edit.fields))))
        throw Error('The preview did not match the selected photos and fields.')
      current.review={...result,edit}
      current.message=result.changed_targets
        ?`${result.changed_targets} ${result.changed_targets===1?'photo':'photos'} will change.`
        :'The selected fields already match.'
      show(result)
    } catch(error) {
      if (session===current && !controller.signal.aborted) current.message=error.message
    } finally {
      if (session===current && current.controller===controller) {
        current.controller=undefined
        sync()
        if (current.review) field('result').focus()
      }
    }
  }

  async function apply() {
    const current=session,state=hooks.context()
    if (field('apply').disabled || state.project!==current.project || state.revision!==current.revision) return
    const {edit,changed_targets}=current.review
    current.saving=true
    current.message='Saving catalog fields…'
    sync()
    try {
      if (await hooks.apply(edit,current.revision,error=>{current.message=error;sync()})) {
        hooks.notify(changed_targets)
        field('dialog').close()
      } else if (current.message==='Saving catalog fields…') current.message='Studio is busy. Try again.'
    } finally {
      current.saving=false
      sync()
    }
  }

  function changed() {
    clearReview()
    session.message=''
    sync()
  }

  function setup(options) {
    hooks=options
    const opener=document.querySelector('#photo-library-fields-open'), dialog=field('dialog')
    opener.addEventListener('click',()=>{
      const {project,revision,source,allowed}=hooks.context()
      if (!allowed || !source || session) return
      session={project,revision,id:source,mode:'set',draft:{},groups:new Set(),targets:new Set(),message:''}
      sync()
      dialog.showModal()
      field('editor').querySelector('[data-editorial="title"]').focus()
    })
    field('mode').addEventListener('change',event=>{session.mode=event.target.value;changed()})
    field('editor').addEventListener('input',event=>{
      const key=event.target.dataset.editorial
      if (!key || event.target.disabled) return
      const text=event.target.value
      const value=key==='keywords'?text.split('\n').filter(line=>line.length):text||null
      const photo=hooks.context().photos.find(item=>item.id===session.id)
      if (JSON.stringify(value)===JSON.stringify(stored(photo,key))) delete session.draft[key]
      else session.draft[key]=value
      changed()
    })
    for (const [id,key] of [['groups','groups'],['targets','targets']]) {
      field(id).addEventListener('change',event=>{
        if (!session || event.target.disabled || event.target.tagName!=='INPUT') return
        const value=event.target.dataset.fieldsTarget ?? event.target.value
        if (event.target.checked) session[key].add(value)
        else session[key].delete(value)
        changed()
      })
    }
    field('preview').addEventListener('click',preview)
    field('apply').addEventListener('click',apply)
    field('refresh').addEventListener('click',()=>{
      session.revision=hooks.context().revision
      session.message='Preview the selected fields again.'
      sync()
      field('preview').focus()
    })
    field('close').addEventListener('click',()=>dialog.close())
    dialog.addEventListener('cancel',event=>{if (session?.saving) event.preventDefault()})
    dialog.addEventListener('close',()=>{
      if (session) clearReview()
      session=undefined
      opener.focus()
    })
  }

  return {markup,setup,sync}
})()
