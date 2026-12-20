'use strict'

const DrawSelectionSets = (() => {
  const markup = () => `<dialog id="draw-sets-dialog" aria-labelledby="draw-sets-title">
    <div class="between">
      <h2 id="draw-sets-title">Saved selections</h2>
      <form method="dialog"><button type="submit">Close</button></form>
    </div>
    <form id="draw-set-save">
      <label>New selection name <input name="name" autocomplete="off" maxlength="80" required autofocus></label>
      <button type="submit">Save current selection</button>
      <p id="draw-set-current" class="muted"></p>
    </form>
    <form id="draw-set-manage">
      <label>Saved selection <select name="saved"></select></label>
      <div class="group-tools">
        <button type="button" id="draw-set-review">Review recall</button>
        <button type="button" id="draw-set-recall" disabled>Recall selection</button>
      </div>
      <details>
        <summary>Rename or delete a set</summary>
        <label>New name <input name="newName" maxlength="80" autocomplete="off"></label>
        <div class="group-tools">
          <button type="submit">Rename set</button>
          <button type="button" id="draw-set-delete">Delete set</button>
        </div>
      </details>
    </form>
    <p id="draw-set-status" role="status" aria-live="polite"></p>
    <ul id="draw-set-result"></ul>
  </dialog>`

  const reasons = {missing:'Missing original object',hidden:'Hidden',hidden_ancestor:'Inside a hidden group',
    locked:'Locked',guide:'Guide',instance:'Instance',compound:'Compound member',clip_mask:'Clipping mask',
    blend_member:'Blend member'}
  let session, api, dialog, saveForm, manageForm, status, current, rows, recall, review, remove

  function canUse(s) {
    const context = api.context()
    return s && s===session && context.allowed && context.project===s.project && context.revision===s.revision
  }

  function controls() {
    const ready = canUse(session) && !session.working && session.loaded
    saveForm.querySelector('button').disabled = !ready || !session.ids.length
    manageForm.elements.saved.disabled = !ready || !manageForm.elements.saved.options.length
    const existing = ready && !!manageForm.elements.saved.value
    review.disabled = remove.disabled = manageForm.querySelector('button[type=submit]').disabled = !existing
    recall.disabled = !existing || !session.preview?.ids.length
  }

  function invalidate() {
    session.preview = null
    rows.replaceChildren()
    controls()
  }

  async function load(s, selected='', message='') {
    s.working = true
    invalidate()
    try {
      const data = await api.read(s.project,s.revision)
      if (!canUse(s) || data.revision!==s.revision) return
      const options = data.sets.map(set=>new Option(set.name,set.name))
      const list = manageForm.elements.saved
      list.replaceChildren(...options)
      if (options.some(option=>option.value===selected)) list.value=selected
      s.loaded = true
      status.textContent = message || (data.sets.length ? `${data.sets.length} saved selection sets.` : 'No saved selection sets.')
    } catch(error) {
      if (session===s) status.textContent = error.message
    } finally {
      s.working = false
      if (session===s) controls()
    }
  }

  async function inspect() {
    const s = session
    const name = manageForm.elements.saved.value
    if (!canUse(s) || s.working || !name) return
    s.working = true
    invalidate()
    try {
      const result = await api.read(s.project,s.revision,name)
      if (!canUse(s) || result.revision!==s.revision) return
      s.preview = result
      status.textContent = `${result.count} available · ${result.skipped.length} skipped.`
      const entries = [...result.ids.map(id=>`${id} · Available`),
        ...result.skipped.map(item=>`${item.id} · ${reasons[item.reason] || item.reason}`)]
      rows.replaceChildren(...entries.map(text=>{
        const li = document.createElement('li')
        li.textContent = text
        return li
      }))
    } catch(error) {
      if (session===s) status.textContent = error.message
    } finally {
      s.working = false
      if (session===s) controls()
    }
  }

  async function change(edit) {
    const s = session
    if (!canUse(s) || s.working || !s.loaded) return
    s.working = true
    invalidate()
    try {
      const saved = await api.apply(edit,s.revision,error=>{
        if (session===s) status.textContent = error
      })
      if (!saved || session!==s || api.context().project!==s.project) return
      s.revision = api.context().revision
      if (edit.action==='save') saveForm.elements.name.value=''
      if (edit.action==='rename') manageForm.elements.newName.value=''
      const message = edit.action==='delete' ? 'Selection set deleted. Undo restores it.'
        : edit.action==='rename' ? 'Selection set renamed.' : 'Selection set saved.'
      await load(s,edit.to || edit.name,message)
    } finally {
      s.working = false
      if (session===s) controls()
    }
  }

  function setup(callbacks) {
    api = callbacks
    const find = id=>document.getElementById(id)
    dialog = find('draw-sets-dialog')
    saveForm = find('draw-set-save')
    manageForm = find('draw-set-manage')
    current = find('draw-set-current')
    status = find('draw-set-status')
    rows = find('draw-set-result')
    recall = find('draw-set-recall')
    review = find('draw-set-review')
    remove = find('draw-set-delete')
    dialog.addEventListener('close',()=>{
      const anchor = session?.anchor
      session = undefined
      if (anchor) api.focus(anchor)
    })
    saveForm.addEventListener('submit',event=>{
      event.preventDefault()
      if (session?.ids.length) void change({action:'save',name:saveForm.elements.name.value,ids:session.ids})
    })
    manageForm.addEventListener('submit',event=>{
      event.preventDefault()
      const to = manageForm.elements.newName.value
      if (to && manageForm.elements.saved.value) void change({action:'rename',name:manageForm.elements.saved.value,to})
      else status.textContent = 'Enter a new name to rename this set.'
    })
    manageForm.elements.saved.addEventListener('change',()=>{
      invalidate()
      status.textContent = 'Review the selected set before recalling it.'
    })
    review.addEventListener('click',inspect)
    remove.addEventListener('click',()=>{
      const name = manageForm.elements.saved.value
      if (name) void change({action:'delete',name})
    })
    recall.addEventListener('click',()=>{
      const s = session
      if (!canUse(s) || s.working || !s.preview?.ids.length || !api.context().ready) return
      dialog.close()
      api.use(s.preview.ids,s.revision,s.anchor)
    })
  }

  function open(anchor) {
    const context = api.context()
    if (!context.allowed || !context.ready || dialog.open) return
    session = {...context,anchor,working:false,loaded:false,preview:null}
    saveForm.reset()
    manageForm.reset()
    manageForm.elements.saved.replaceChildren()
    current.textContent = context.ids.length ? `${context.ids.length} selected object${context.ids.length === 1 ? '' : 's'}.`
      : 'Select one or more objects to save a set.'
    status.textContent = 'Reading saved selections…'
    dialog.showModal()
    void load(session)
  }

  function sync() {
    if (!session || !dialog.open) return
    const context = api.context()
    if (!context.allowed || context.project!==session.project) {
      dialog.close()
    } else if (!session.working && context.revision!==session.revision) {
      invalidate()
      status.textContent = 'The saved project changed. Close and reopen to review the current selections.'
    }
  }

  return {markup,setup,open,sync}
})()
