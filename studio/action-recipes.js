/* global $, mode, doc, busy, drag, importing, request, projectPrefix, reloadState, say, focusControl, saveDownload */
const ActionRecipesStudio = (() => {
  const el = name => $('#action-recipe-'+name)
  const available = () => mode === 'draw' || mode === 'canvas'
  const limit = 256 * 1024
  let armed, captured, session

  function markup() {
    return `<dialog id="action-recipe-dialog" aria-labelledby="action-recipe-title">
      <header><h2 id="action-recipe-title" tabindex="-1">Editing actions</h2><button type="button" id="action-recipe-close">Close</button></header>
      <section>
        <label>Recipe name<input id="action-recipe-name" type="text" maxlength="100" value="Editing action"></label>
        <p>Capture a layer edit that creates a rectangle, ellipse or path, duplicates a layer, moves a layer or path point, changes appearance, or reorders a layer.</p>
        <p>Selection, deletion, imported assets and other workspace edits stay outside the recipe.</p>
        <div class="action-recipe-buttons">
          <button type="button" id="action-recipe-arm">Capture next edit</button>
          <button type="button" id="action-recipe-download" hidden>Download captured recipe</button>
        </div>
      </section>
      <section>
        <label>Recipe file<input id="action-recipe-file" type="file" accept=".json,application/json"></label>
        <div id="action-recipe-plan" hidden>
          <h3 id="action-recipe-plan-name"></h3>
          <ol id="action-recipe-steps"></ol>
          <div id="action-recipe-targets"></div>
          <p id="action-recipe-mapping"></p>
          <div class="action-recipe-buttons">
            <button type="button" id="action-recipe-preview">Preview</button>
            <button type="button" id="action-recipe-replay" class="cta">Replay action</button>
          </div>
        </div>
      </section>
      <p id="action-recipe-status" role="status"></p>
      <p id="action-recipe-error" role="alert"></p>
    </dialog>`
  }

  function sync() {
    const trigger = el('open')
    if (trigger) trigger.hidden = !available()
    if (!session) return
    const pending = session.pending
    el('arm').textContent = armed ? 'Cancel capture' : 'Capture next edit'
    el('download').hidden = !captured
    el('download').disabled = pending
    el('close').disabled = Boolean(session.mutating)
    el('file').disabled = Boolean(session.mutating)
    const selects = [...el('targets').querySelectorAll('select')]
    const values = selects.map(node=>node.value)
    const mapped = values.every(Boolean) && values.length === new Set(values).size
    for (const select of selects) select.disabled = pending
    el('preview').disabled = pending || !session.recipe || !mapped
    const current = session.preview?.revision === doc.revision
    el('replay').disabled = pending || !mapped || !current || busy || importing || Boolean(drag)
    el('mapping').textContent = !session.preview ? '' : current
      ? Object.entries(session.preview.mapping).map(([label,id])=>`${label} → ${id}`).join(' · ')
      : 'The project changed. Preview the recipe again.'
  }

  function captureName(action) {
    return action==='apply' && available() ? armed : undefined
  }

  function editSaved(result) {
    if (result.recipe) {
      captured = {recipe:result.recipe, revision:result.revision}
      armed = undefined
      say('Edit saved. Download the recipe from Editing actions.')
    } else if (result.capture_error) {
      say('Edit saved. '+result.capture_error, true)
    }
    sync()
  }

  function status(message='',error='') {
    el('status').textContent = message
    el('error').textContent = error
  }

  function renderPlan(info) {
    el('plan-name').textContent = info.name
    el('steps').replaceChildren(...info.operations.map(operation=>
      Object.assign(document.createElement('li'),{textContent:operation.replaceAll('_',' ')})))
    el('targets').replaceChildren(...info.targets.map(target=>{
      const label=document.createElement('label')
      label.textContent=target
      const select=document.createElement('select')
      select.dataset.target=target
      select.append(new Option('Choose a layer',''),...doc.layers.map(layer=>new Option(layer.name||layer.id,layer.id)))
      label.append(select)
      return label
    }))
    el('plan').hidden = false
  }

  async function inspect(file) {
    const current = session
    if (!current || current.mutating) return
    current.controller?.abort()
    current.controller = new AbortController()
    const controller = current.controller
    current.pending = true
    current.recipe = current.preview = null
    el('plan').hidden = true
    status()
    sync()
    try {
      if (!file) return
      if (!file.size || file.size>limit) throw Error('Choose a nonempty JSON recipe up to 256 KiB.')
      const data = await file.text()
      if (session!==current || controller.signal.aborted) return
      const info = await request('/inspect-action',{method:'POST',headers:{'Content-Type':'application/json'},body:data,signal:controller.signal})
      if (session!==current || controller.signal.aborted) return
      current.recipe = JSON.parse(data)
      renderPlan(info)
    } catch (error) {
      if (session===current && !controller.signal.aborted) status('',error.message)
    } finally {
      if (session===current && current.controller===controller) {
        current.pending = false
        sync()
      }
    }
  }

  async function useRecipe(replay) {
    sync()
    const current = session, button = el(replay?'replay':'preview')
    if (!current || button.disabled) return
    const revision = doc.revision
    const targets = Object.fromEntries([...el('targets').querySelectorAll('select')].map(node=>[node.dataset.target,node.value]))
    current.pending = true
    current.mutating = replay
    const controller = new AbortController()
    current.controller = controller
    status()
    sync()
    let saved = false
    try {
      const result = await request(projectPrefix+(replay?'/replay-action':'/preview-action'),{
        method:'POST',headers:{'Content-Type':'application/json'},signal:controller.signal,
        body:JSON.stringify({revision,targets,recipe:current.recipe}),
      })
      if (session!==current || controller.signal.aborted) return
      if (replay) {
        saved = true
        current.preview = null
        await reloadState()
        status('Action saved as one edit.')
      } else {
        current.preview = result
        status('Recipe validated for the current revision.')
      }
    } catch (error) {
      if (session===current && !controller.signal.aborted) {
        current.preview = null
        if (saved) status('Action saved. The editor could not refresh.',error.message)
        else status('',error.message)
      }
    } finally {
      if (session===current && current.controller===controller) {
        current.pending = current.mutating = false
        sync()
      }
    }
  }

  function mount() {
    const dialog = el('dialog')
    el('open').addEventListener('click',()=>{
      if (!available() || busy || importing || drag) return
      const menu = $('#project-menu')
      if (menu.matches(':popover-open')) menu.hidePopover()
      session = {}
      el('file').value = ''
      el('plan').hidden = true
      status(captured ? 'Captured at revision '+captured.revision+'.' : '')
      dialog.showModal()
      sync()
      focusControl(el('title'))
    })
    el('close').addEventListener('click',()=>dialog.close())
    dialog.addEventListener('cancel',event=>{if (session?.mutating) event.preventDefault()})
    dialog.addEventListener('close',()=>{
      session?.controller?.abort()
      session = null
      focusControl($('.project-name'))
    })
    el('arm').addEventListener('click',()=>{
      if (armed) {
        armed = undefined
        status('Capture canceled.')
        sync()
        return
      }
      const name = el('name').value.trim()
      if (!name) {
        status('','Enter a recipe name.')
        focusControl(el('name'))
        return
      }
      armed = name
      dialog.close()
      say('Capture is ready for the next supported layer edit.')
    })
    el('download').addEventListener('click',()=>{
      if (!captured) return
      try {
        const text = JSON.stringify(captured.recipe)
        const stem = captured.recipe.name.replace(/[^A-Za-z0-9._-]+/g,'-').replace(/^[-.]+|[-.]+$/g,'') || 'editing-action'
        saveDownload(new Blob([text],{type:'application/json'}),stem+'.liris-action.json')
        status('Recipe download started.')
      } catch (error) {
        status('The edit is saved. The recipe is ready to download again.',error.message)
      }
    })
    el('file').addEventListener('change',event=>inspect(event.currentTarget.files[0]))
    el('targets').addEventListener('change',()=>{
      session.preview = null
      status()
      sync()
    })
    el('preview').addEventListener('click',()=>useRecipe(false))
    el('replay').addEventListener('click',()=>useRecipe(true))
  }

  return {markup,mount,sync,captureName,editSaved}
})()
