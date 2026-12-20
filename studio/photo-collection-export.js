'use strict'

const PhotoCollectionExport = (() => {
  const markup = () => `<dialog id="photo-collection-export" aria-labelledby="photo-collection-title">
    <header class="between">
      <h2 id="photo-collection-title">Export photo collection</h2>
      <form method="dialog"><button type="submit">Close</button></form>
    </header>
    <form id="photo-collection-form">
      <fieldset>
        <legend>Photos in export order</legend>
        <div class="photo-collection-add">
          <label>Catalog photo<select name="candidate" autofocus></select></label>
          <button id="photo-collection-add" type="button">Add photo</button>
        </div>
        <ol id="photo-collection-picks"></ol>
      </fieldset>
      <details id="photo-collection-presets">
        <summary>Export presets</summary>
        <div class="photo-collection-add">
          <label>Saved preset<select name="preset"></select></label>
          <button id="photo-collection-preset-use" type="button">Use preset settings</button>
        </div>
        <label>Preset name<input name="presetName" maxlength="80" autocomplete="off"></label>
        <div class="group-tools">
          <button id="photo-collection-preset-save" type="button">Save new preset</button>
          <button id="photo-collection-preset-rename" type="button">Rename preset</button>
          <button id="photo-collection-preset-delete" type="button">Delete preset</button>
        </div>
      </details>
      <fieldset class="photo-collection-options">
        <legend>File settings</legend>
        <label>Filename prefix<input name="prefix" required maxlength="64" pattern="[A-Za-z0-9][A-Za-z0-9_\\-]*" value="proof"></label>
        <label>First number<input name="start" required type="number" min="0" max="999999" step="1" value="1"></label>
        <label>Minimum digits<input name="padding" required type="number" min="1" max="6" step="1" value="2"></label>
        <label>Maximum side (px)<input name="max_edge" required type="number" min="1" max="8192" step="1" value="3000"></label>
        <label>Format<select name="format"><option value="png">PNG</option><option value="jpeg">JPEG</option></select></label>
        <label id="photo-collection-quality" hidden>JPEG quality<input name="quality" required type="number" min="1" max="100" step="1" value="90" disabled></label>
      </fieldset>
      <div class="group-tools">
        <button type="submit">Preview export</button>
        <button id="photo-collection-download" type="button" disabled>Download ZIP</button>
      </div>
    </form>
    <p id="photo-collection-status" role="status" aria-live="polite"></p>
    <ol id="photo-collection-review" aria-label="Reviewed output files"></ol>
  </dialog>`

  const limit = 32
  let api, dialog, form, status, add, picks, review, download, session, presetButtons

  function controls() {
    const disabled = !session || !!session.work || session.presetSaving || api.context().busy
    add.disabled = disabled || session.ids.length>=limit || !form.elements.candidate.value
    form.querySelector('button[type=submit]').disabled = disabled || !session.ids.length
    download.disabled = disabled || !session.review
    const chosen=!!form.elements.preset.value
    const named=!!form.elements.presetName.value.trim()
    form.elements.preset.disabled=disabled || !chosen
    presetButtons.use.disabled=presetButtons.delete.disabled=disabled || !chosen
    presetButtons.save.disabled=disabled || !named
    presetButtons.rename.disabled=disabled || !chosen || !named
  }

  function invalidate(message='') {
    if (!session) return
    session.review=null
    review.replaceChildren()
    status.textContent=message
    controls()
  }

  function paintPicks(focus) {
    const s=session
    const photos=api.context().photos
    const byId=new Map(photos.map(photo=>[photo.id,photo]))
    const select=form.elements.candidate
    const previous=select.value
    const choices=photos.filter(photo=>!s.ids.includes(photo.id))
    select.replaceChildren(...choices.map(photo=>new Option(`${photo.name} (${photo.id})`,photo.id)))
    if (choices.some(photo=>photo.id===previous)) select.value=previous
    const labels=[['earlier','Move earlier'],['later','Move later'],['remove','Remove photo']]
    picks.replaceChildren(...s.ids.map((id,index)=>{
      const li=document.createElement('li')
      const line=document.createElement('div')
      line.className='photo-collection-pick'
      const name=document.createElement('span')
      name.textContent=byId.get(id)?.name || `Unavailable: ${id}`
      line.append(name)
      for(const [action,label] of labels) {
        const button=document.createElement('button')
        button.type='button'
        button.dataset.action=action
        button.dataset.pos=index
        button.textContent=label
        button.setAttribute('aria-label',`${label}: ${name.textContent}`)
        button.disabled=action==='earlier' ? index===0 : action==='later' && index+1===s.ids.length
        line.append(button)
      }
      li.append(line)
      return li
    }))
    controls()
    if(focus) {
      const target=picks.querySelector(`[data-pos="${focus.index}"][data-action="${focus.action}"]:enabled`)
        || picks.querySelector(`[data-pos="${focus.index}"][data-action="remove"]`) || add
      target.focus({preventScroll:true})
    }
  }

  function fileSettings() {
    const fields=form.elements, format=fields.format.value
    return {prefix:fields.prefix.value,start:fields.start.valueAsNumber,
      padding:fields.padding.valueAsNumber,max_edge:fields.max_edge.valueAsNumber,format,
      ...(format==='jpeg'?{quality:fields.quality.valueAsNumber}:{})}
  }

  function payload(s) {
    return {revision:api.context().revision,spec:{ids:[...s.ids],...fileSettings()}}
  }

  function repaintPresets(id=form.elements.preset.value) {
    const presets=api.context().presets
    form.elements.preset.replaceChildren(...presets.map(preset=>new Option(preset.name,preset.id)))
    if (presets.some(preset=>preset.id===id)) form.elements.preset.value=id
    controls()
  }

  async function editPreset(action) {
    const s=session, current=api.context()
    if (!s || s.work || s.presetSaving || current.busy || !stillHere(s,s.observedRevision)) return
    const presets=current.presets, name=form.elements.presetName.value.trim()
    let id=form.elements.preset.value
    const edit={action}
    if (action==='save') {
      for (const key of ['prefix','start','padding','max_edge','quality']) {
        if (!form.elements[key].reportValidity()) return
      }
      const ids=new Set(presets.map(preset=>preset.id))
      let serial=1
      while(ids.has('export-preset-'+serial)) serial++
      id='export-preset-'+serial
      edit.settings=fileSettings()
    }
    if (!id || (action!=='delete' && !name)) return
    edit.id=id
    if(action!=='delete') edit.name=name
    s.presetSaving=true
    for(const field of form.querySelectorAll('fieldset')) field.disabled=true
    invalidate('Saving export presets…')
    let failure=''
    const saved=await api.apply({op:'edit_photo_export_preset',edit},s.observedRevision,error=>{failure=error})
    if(s!==session) return
    s.presetSaving=false
    for(const field of form.querySelectorAll('fieldset')) field.disabled=false
    s.observedRevision=api.context().revision
    if(saved) form.elements.presetName.value=''
    repaintPresets(id)
    const past={save:'saved',rename:'renamed',delete:'deleted'}
    invalidate(saved ? `Export preset ${past[action]}.` : failure || 'Review the current export presets to try again.')
  }

  function work(s,label,clear=true) {
    s.work=new AbortController()
    for(const field of form.querySelectorAll('fieldset')) field.disabled=true
    if(clear) invalidate(label)
    else {status.textContent=label;controls()}
    return s.work
  }

  function done(s) {
    if (s!==session) return
    s.work=null
    for(const field of form.querySelectorAll('fieldset')) field.disabled=false
    controls()
  }

  function stillHere(s,revision) {
    const now=api.context()
    return s===session && s.project===now.project && now.allowed && revision===now.revision
  }

  async function preview(event) {
    event.preventDefault()
    const s=session
    if(!s || s.work || !s.ids.length) return
    const request=payload(s)
    const abort=work(s,'Checking filenames and image dimensions…')
    try {
      const plan=await api.request(s.project,'preview-collection-export',request,abort.signal,false)
      if (!stillHere(s,plan.revision)) throw new Error('The project changed. Preview these selections again.')
      s.review=request
      review.replaceChildren(...plan.entries.map(row=>{
        const item=document.createElement('li')
        const name=document.createElement('strong')
        name.textContent=row.filename
        const size=document.createElement('span')
        size.textContent=`${row.name} · ${row.source.join(' × ')} → ${row.output.join(' × ')} px`
        item.append(name,size)
        return item
      }))
      status.textContent=`${plan.entries.length} file${plan.entries.length===1?'':'s'} ready to download.`
    } catch(error) {
      if (s===session && !abort.signal.aborted) invalidate(error.message)
    } finally {
      done(s)
    }
  }

  async function exportZip() {
    const s=session, request=s?.review
    if (!request || s.work) return
    if (!stillHere(s,request.revision)) return invalidate('The project changed. Preview these selections again.')
    const abort=work(s,'Preparing the ZIP…',false)
    try {
      const data=await api.request(s.project,'export-collection',request,abort.signal,true)
      if (!stillHere(s,request.revision)) throw new Error('The project changed. Preview these selections again.')
      const url=URL.createObjectURL(data)
      const link=document.createElement('a')
      link.href=url
      link.download=request.spec.prefix+'.zip'
      link.click()
      setTimeout(()=>URL.revokeObjectURL(url),1500)
      s.review=request
      status.textContent='Collection ZIP ready.'
    } catch(error) {
      if (s===session && !abort.signal.aborted) invalidate(error.message)
    } finally {
      done(s)
    }
  }

  function sync() {
    const s=session, now=api.context()
    if (!s || !dialog.open) return
    if (!now.allowed || s.project!==now.project) {
      dialog.close()
    } else if (!s.presetSaving && s.observedRevision!==now.revision) {
      s.observedRevision=now.revision
      s.work?.abort()
      invalidate('The project changed. Preview these selections again.')
      paintPicks()
      repaintPresets()
    }
  }

  function setup(callbacks) {
    api=callbacks
    const node=id=>document.getElementById('photo-collection-'+id)
    dialog=document.getElementById('photo-collection-export')
    form=node('form')
    status=node('status')
    add=node('add')
    picks=node('picks')
    review=node('review')
    download=node('download')
    presetButtons=Object.fromEntries(['use','save','rename','delete'].map(key=>[key,node('preset-'+key)]))
    const format=()=>{
      const jpeg=form.elements.format.value==='jpeg'
      node('quality').hidden=!jpeg
      form.elements.quality.disabled=!jpeg
    }
    form.addEventListener('input',event=>{
      if(['candidate','preset','presetName'].includes(event.target.name)) {
        controls()
      } else {
        if(event.target.name==='format') format()
        invalidate('Preview the updated file settings.')
      }
    })
    form.addEventListener('submit',preview)
    presetButtons.use.addEventListener('click',()=>{
      const preset=api.context().presets.find(item=>item.id===form.elements.preset.value)
      if(!preset) return
      for (const key of ['prefix','start','padding','max_edge','format']) form.elements[key].value=preset.settings[key]
      form.elements.quality.value=preset.settings.quality??90
      format()
      invalidate('Preset settings loaded. Preview the current photo selection.')
    })
    for(const action of ['save','rename','delete']) presetButtons[action].addEventListener('click',()=>{void editPreset(action)})
    add.addEventListener('click',()=>{
      const id=form.elements.candidate.value
      if(!session || session.work || !id || session.ids.length>=limit || session.ids.includes(id)) return
      session.ids.push(id)
      invalidate()
      paintPicks()
      if(add.disabled) picks.querySelector('li:last-child [data-action="remove"]')?.focus()
    })
    picks.addEventListener('click',event=>{
      const button=event.target.closest('button[data-action]')
      const s=session
      if(!button || !s || s.work) return
      const index=Number(button.dataset.pos), action=button.dataset.action
      const [id]=s.ids.splice(index,1)
      const next=action==='earlier'?index-1:action==='later'?index+1:Math.min(index,s.ids.length-1)
      if(action!=='remove') s.ids.splice(next,0,id)
      invalidate()
      paintPicks({index:next,action})
    })
    download.addEventListener('click',exportZip)
    dialog.addEventListener('close',()=>{
      session?.work?.abort()
      session=undefined
      for(const field of form.querySelectorAll('fieldset')) field.disabled=false
      api.focus()
    })
    api.opener.addEventListener('click',()=>{
      const context=api.context()
      if(!context.allowed || dialog.open) return
      form.reset()
      format()
      session={project:context.project,observedRevision:context.revision,ids:context.selected?[context.selected]:[]}
      invalidate()
      paintPicks()
      repaintPresets('')
      node('presets').open=false
      dialog.showModal()
    })
  }

  return {markup,setup,sync}
})()
