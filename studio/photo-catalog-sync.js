const PhotoCatalogSync=(()=>{
  const field=id=>document.querySelector('#photo-sync-'+id)
  const names={'exposure':'Exposure','white-balance':'White balance','masks':'Local masks'}
  const maxTargets=32
  let hooks, session

  function markup() {
    return `<dialog id="photo-sync-dialog" aria-labelledby="photo-sync-heading">
      <h2 id="photo-sync-heading">Transfer development settings</h2>
      <p id="photo-sync-source"></p>
      <fieldset id="photo-sync-groups">
        <legend>Settings to transfer</legend>
        ${Object.entries(names).map(([id,label])=>`<label><input type="checkbox" value="${id}"> ${label}</label>`).join('')}
        <p class="muted">Local masks replace the destination’s entire mask list. Review their placement if photo dimensions differ.</p>
      </fieldset>
      <fieldset id="photo-sync-destinations">
        <legend id="photo-sync-count">Destination photos</legend>
        <div id="photo-sync-targets"></div>
      </fieldset>
      <div id="photo-sync-result" tabindex="-1" aria-labelledby="photo-sync-review-heading" hidden>
        <h3 id="photo-sync-review-heading">Settings changes</h3>
        <ul id="photo-sync-rows"></ul>
      </div>
      <p id="photo-sync-status" role="status" aria-live="polite"></p>
      <div class="photo-library-actions">
        <button type="button" id="photo-sync-refresh" hidden>Review latest photos</button>
        <button type="button" id="photo-sync-preview">Preview changes</button>
        <button type="button" id="photo-sync-apply" class="cta" disabled>Apply settings</button>
        <button type="button" id="photo-sync-close">Close</button>
      </div>
    </dialog>`
  }

  function element(tag,text) {
    const node=document.createElement(tag)
    if (text!==undefined) node.textContent=text
    return node
  }

  function targets(photos,blocked) {
    const items=photos.filter(photo=>photo.id!==session.source)
    const known=new Set(items.map(photo=>photo.id))
    for (const id of session.targets) {
      if (!known.has(id)) items.push({id,name:'Unavailable photo'})
    }
    const list=field('targets')
    const signature=JSON.stringify(items.map(({id,name})=>[id,name]))
    const focus=document.activeElement?.dataset.syncTarget
    if (signature!==session.targetSignature) {
      session.targetSignature=signature
      list.replaceChildren(...items.map(photo=>{
        const input=element('input')
        input.type='checkbox'
        input.dataset.syncTarget=photo.id
        const label=element('label'), text=element('span',photo.name)
        text.append(element('small',photo.id))
        label.append(input,text)
        return label
      }))
    }
    for (const input of list.querySelectorAll('input')) {
      input.checked=session.targets.has(input.dataset.syncTarget)
      input.disabled=blocked || (!input.checked && session.targets.size>=maxTargets)
    }
    if (focus && !list.contains(document.activeElement))
      list.querySelector(`[data-sync-target="${CSS.escape(focus)}"]:enabled`)?.focus()
    return [...session.targets].some(id=>!known.has(id))
  }

  function sync() {
    if (!session) return
    const {photos,revision,project,allowed}=hooks.context()
    if (session.project!==project) {
      field('dialog').close()
      return
    }
    const source=photos.find(photo=>photo.id===session.source)
    const stale=revision!==session.revision
    if (stale) clearPreview()
    const blocked=stale || !allowed || session.saving || Boolean(session.read)
    const missing=targets(photos,blocked)
    field('source').textContent=source?`From ${source.name} (${source.id})`:'The source photo was removed.'
    field('count').textContent=`Destination photos · ${session.targets.size} of ${maxTargets} selected`
    for (const input of field('groups').querySelectorAll('input')) {
      input.disabled=blocked
      input.checked=session.groups.has(input.value)
    }
    field('refresh').hidden=!stale
    field('refresh').disabled=session.saving || !allowed
    field('close').disabled=session.saving
    field('preview').disabled=blocked || !source || missing || !session.groups.size || !session.targets.size
    field('apply').disabled=blocked || !session.preview?.changed_targets
    const status=stale?'The project changed. Review the latest photos before previewing again.'
      :missing?'Uncheck unavailable destinations before previewing.':session.message
    field('status').textContent=status
    field('result').hidden=!session.preview
  }

  function clearPreview() {
    session.read?.abort()
    session.read=session.preview=undefined
    field('rows').replaceChildren()
  }

  function describe(group,value) {
    if (group==='exposure') return `${value} EV`
    if (group==='white-balance') return `${value.temperature} K, tint ${value.tint}`
    return value.length?`${value.length} ${value.length===1?'mask':'masks'} (${value.map(mask=>mask.name).join(', ')})`:'No masks'
  }

  function showChanges(result) {
    const rows=result.targets.map(row=>{
      const item=element('li')
      item.append(element('strong',`${row.name} (${row.id})`))
      if (!row.differences.length) {
        item.append(element('p','Already matches'))
        return item
      }
      const changes=element('ul')
      for (const {group,before,after,before_enabled,after_enabled} of row.differences) {
        const status=enabled=>enabled===false?' (bypassed)':''
        const change=element('li',`${names[group]} · ${describe(group,before)}${status(before_enabled)} → ${describe(group,after)}${status(after_enabled)}`)
        if (group==='masks') {
          const details=element('details')
          details.append(element('summary','Mask settings before and after'),element('pre',JSON.stringify({before,after},null,2)))
          change.append(details)
        }
        changes.append(change)
      }
      item.append(changes)
      return item
    })
    field('rows').replaceChildren(...rows)
  }

  async function preview() {
    if (field('preview').disabled || session.project!==hooks.context().project) return
    const current=session
    clearPreview()
    const controller=current.read=new AbortController()
    const payload={revision:current.revision,source:current.source,targets:[...current.targets],groups:[...current.groups]}
    current.message='Reviewing saved settings…'
    sync()
    try {
      const result=await hooks.request({method:'POST',signal:controller.signal,
        headers:{'Content-Type':'application/json'},body:JSON.stringify(payload)})
      if (session!==current || controller.signal.aborted) return
      if (result.revision!==payload.revision || result.source.id!==payload.source
        || JSON.stringify(result.groups)!==JSON.stringify(payload.groups)
        || JSON.stringify(result.targets.map(row=>row.id))!==JSON.stringify(payload.targets))
        throw Error('The preview did not match the selected photos and groups.')
      current.preview={...result,payload}
      current.message=result.changed_targets?`${result.changed_targets} ${result.changed_targets===1?'destination':'destinations'} will change.`
        :'These destinations already match the selected settings.'
      showChanges(result)
    } catch (error) {
      if (session===current && !controller.signal.aborted) current.message=error.message
    } finally {
      if (session===current && current.read===controller) {
        current.read=undefined
        sync()
        if (current.preview) field('result').focus()
      }
    }
  }

  async function apply() {
    if (field('apply').disabled || session.project!==hooks.context().project) return
    const current=session
    const {payload,changed_targets}=current.preview
    const {revision,...selection}=payload
    current.saving=true
    current.message='Applying settings…'
    sync()
    try {
      if (await hooks.apply(selection,revision,error=>{current.message=error;sync()})) {
        hooks.notify(changed_targets)
        field('dialog').close()
      } else if (current.message==='Applying settings…') current.message='Studio is busy. Try again.'
    } finally {
      current.saving=false
      sync()
    }
  }

  function setup(options) {
    hooks=options
    const open=document.querySelector('#photo-library-sync-open'), dialog=field('dialog')
    open.addEventListener('click',()=>{
      const {revision,source,project,allowed}=hooks.context()
      if (!allowed || !source || session) return
      session={revision,source,project,targets:new Set(),groups:new Set(['exposure']),message:''}
      sync()
      dialog.showModal()
      field('targets').querySelector('input:enabled')?.focus()
    })
    for (const [id,key] of [['groups','groups'],['targets','targets']]) {
      field(id).addEventListener('change',event=>{
        if (!session || event.target.disabled || event.target.tagName!=='INPUT') return
        const item=event.target.dataset.syncTarget ?? event.target.value
        if (event.target.checked) session[key].add(item)
        else session[key].delete(item)
        clearPreview()
        session.message=''
        sync()
      })
    }
    field('preview').addEventListener('click',preview)
    field('apply').addEventListener('click',apply)
    field('refresh').addEventListener('click',()=>{
      session.revision=hooks.context().revision
      session.message='Preview the selected settings again.'
      sync()
      field('preview').focus()
    })
    field('close').addEventListener('click',()=>dialog.close())
    dialog.addEventListener('cancel',event=>{if (session?.saving) event.preventDefault()})
    dialog.addEventListener('close',()=>{
      if (session) clearPreview()
      session=undefined
      open.focus()
    })
  }

  return {markup,setup,sync}
})()
