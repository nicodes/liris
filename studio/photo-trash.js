const PhotoTrash=(()=>{
  const field=id=>document.querySelector('#photo-recovery-'+id)
  let hooks,session

  function markup() {
    return `<dialog id="photo-recovery-dialog" aria-labelledby="photo-recovery-heading">
      <h2 id="photo-recovery-heading">Recently deleted</h2>
      <p id="photo-recovery-photo"></p>
      <label id="photo-recovery-selection">Recently deleted photo<select id="photo-recovery-select"></select></label>
      <section id="photo-recovery-review" aria-label="Review photo and album memberships" hidden>
        <p id="photo-recovery-summary"></p>
        <ul id="photo-recovery-albums" aria-label="Album memberships"></ul>
      </section>
      <p id="photo-recovery-status" role="status"></p>
      <div class="photo-library-actions">
        <button type="button" id="photo-recovery-refresh" hidden>Review latest catalog</button>
        <button type="button" id="photo-recovery-preview">Preview restore</button>
        <button type="button" class="cta" id="photo-recovery-save" disabled>Restore photo</button>
        <button type="button" id="photo-recovery-close">Close</button>
      </div>
    </dialog>`
  }

  function clearReview() {
    session.review=undefined
    field('status').textContent=''
    sync()
  }

  function sync() {
    if (!session) return
    const state=hooks.context()
    if (!state.allowed || state.project!==session.project) {
      field('dialog').close()
      return
    }
    if (state.revision!==session.revision) session.stale=true
    const moving=session.action==='trash'
    const photos=moving?state.photos:state.trash
    const photo=photos.find(item=>item.id===session.id)
    const selection=field('select')
    const choices=state.trash.map(item=>[item.id,`${item.name} (${item.id})`])
    if (!moving && session.id && !photo) choices.push([session.id,'Photo no longer in Recently deleted'])
    const key=JSON.stringify(choices)
    if (selection.dataset.options!==key) {
      selection.dataset.options=key
      selection.replaceChildren(...choices.map(([id,name])=>new Option(name,id)))
    }
    selection.value=session.id
    field('heading').textContent=moving?'Move to trash':'Recently deleted'
    field('selection').hidden=moving || !choices.length
    field('photo').textContent=moving?(photo?`${photo.name} (${photo.id})`:'Photo no longer in the library.'):
      choices.length?'Restore the photo and any remaining album memberships.':'There are no recently deleted photos.'
    if (session.stale) session.review=undefined
    field('review').hidden=!session.review
    selection.disabled=session.busy || session.stale
    field('preview').textContent=moving?'Preview move to trash':'Preview restore'
    field('preview').disabled=!photo || session.busy || session.stale
    field('save').textContent=moving?'Move to trash':'Restore photo'
    field('save').disabled=!session.review || session.busy || session.stale
    field('refresh').hidden=!session.stale
    field('refresh').disabled=session.busy
    if (session.stale && !session.busy)
      field('status').textContent='The catalog changed. Review latest catalog before applying this edit.'
  }

  async function preview() {
    const draft=session
    const edit={action:draft.action,id:draft.id}
    clearReview()
    draft.busy=true
    sync()
    try {
      const response=await fetch(draft.project+'/preview-edit',{method:'POST',headers:{'Content-Type':'application/json'},
        body:JSON.stringify({revision:draft.revision,change:{op:'edit_photo_trash',edit}})})
      if (response.status===409) draft.stale=true
      const result=await response.json()
      if (!response.ok) throw new Error(result.error || 'Could not preview photo recovery.')
      if (session!==draft || draft.stale || hooks.context().revision!==result.revision) return
      draft.review={edit,revision:result.revision}
      const moving=edit.action==='trash'
      field('summary').textContent=moving?
        `Move ${result.photo.name} to Recently deleted with its source, edits and metadata.`:
        `Restore ${result.photo.name} with its source, edits and metadata.`
      field('albums').replaceChildren(...result.albums.map(album=>{
        const row=document.createElement('li')
        row.textContent=album.available?`${album.name} · ${moving?'Membership retained':'Membership restored'}`:
          `${album.name} · Album removed, membership skipped`
        return row
      }))
      field('status').textContent=moving?'Ready to move to trash.':'Ready to restore.'
    } catch (error) {
      if (session===draft) field('status').textContent=error.message
    } finally {
      draft.busy=false
      if (session===draft) sync()
    }
  }

  async function save() {
    const draft=session
    if (!draft.review || draft.busy || draft.stale) return
    const {edit,revision}=draft.review
    draft.busy=true
    sync()
    try {
      const saved=await hooks.apply(edit,revision,message=>{
        if (session===draft) field('status').textContent=message
      })
      if (saved && session===draft) {
        field('dialog').close()
        hooks.notify(edit)
      }
    } finally {
      draft.busy=false
      if (session===draft) sync()
    }
  }

  function open(action) {
    const state=hooks.context()
    if (!state.allowed || session) return
    session={action,project:state.project,revision:state.revision,
      id:action==='trash'?state.selected:state.trash.at(-1)?.id ?? ''}
    clearReview()
    field('dialog').showModal()
    const target=action==='restore' && state.trash.length?field('select'):
      field('preview').disabled?field('close'):field('preview')
    target.focus()
  }

  function setup(api) {
    hooks=api
    document.body.insertAdjacentHTML('beforeend',markup())
    field('open').addEventListener('click',()=>open('restore'))
    field('move').addEventListener('click',()=>open('trash'))
    field('select').addEventListener('change',event=>{session.id=event.target.value;clearReview()})
    field('preview').addEventListener('click',preview)
    field('save').addEventListener('click',save)
    field('close').addEventListener('click',()=>field('dialog').close())
    field('dialog').addEventListener('close',()=>{session=undefined})
    field('refresh').addEventListener('click',async()=>{
      const draft=session
      draft.busy=true
      sync()
      try {
        await hooks.refresh()
        if (session===draft) {
          draft.revision=hooks.context().revision
          draft.stale=false
          clearReview()
        }
      } catch (error) {
        if (session===draft) field('status').textContent=error.message
      } finally {
        draft.busy=false
        if (session===draft) {
          sync()
          if (!field('preview').disabled) field('preview').focus()
        }
      }
    })
  }

  return {setup,sync}
})()
