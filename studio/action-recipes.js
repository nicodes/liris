/* global $, mode, doc, busy, drag, importing, request, projectPrefix, reloadState, say, focusControl, saveDownload, artboards, activeBoard */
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
        <button type="button" id="action-recipe-new">New artwork recipe</button>
        <fieldset id="action-recipe-editor" hidden>
          <legend>Artwork recipe steps</legend>
          <p>Give each step a target role. Choose its actual layer when you review the recipe. Disabled steps stay in the file and are skipped.</p>
          <label>Artwork recipe name<input type="text" id="action-recipe-artwork-name" maxlength="100"></label>
          <ol id="action-recipe-draft"></ol>
          <div class="action-recipe-buttons">
            <button type="button" id="action-recipe-add-step">Add step</button>
            <button type="button" id="action-recipe-check-draft">Review step targets</button>
            <button type="button" id="action-recipe-export-draft" disabled>Download artwork recipe</button>
          </div>
        </fieldset>
      </section>
      <section>
        <label>Recipe file<input id="action-recipe-file" type="file" accept=".json,application/json"></label>
        <div id="action-recipe-plan" hidden>
          <h3 id="action-recipe-plan-name"></h3>
          <ol id="action-recipe-steps"></ol>
          <div id="action-recipe-targets"></div>
          <label id="action-recipe-board-field" hidden>Proof artboard<select id="action-recipe-board"></select></label>
          <p id="action-recipe-mapping"></p>
          <div id="action-recipe-proof" hidden>
            <figure><img id="action-recipe-before" alt="Artwork before the action"><figcaption>Before</figcaption></figure>
            <figure><img id="action-recipe-after" alt="Artwork after the action"><figcaption>After</figcaption></figure>
          </div>
          <ul id="action-recipe-proof-detail"></ul>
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
    if (session.prefix !== projectPrefix && !session.mutating) {
      el('dialog').close()
      return
    }
    const pending = session.pending
    el('editor').disabled = Boolean(pending)
    el('new').disabled = Boolean(pending)
    el('add-step').disabled = el('draft').children.length >= 64
    el('export-draft').disabled = !session.recipe || session.recipe.version !== 2
    el('board').disabled = Boolean(pending)
    el('arm').textContent = armed ? 'Cancel capture' : 'Capture next edit'
    el('download').hidden = !captured
    el('download').disabled = pending
    el('close').disabled = Boolean(session.mutating)
    el('file').disabled = Boolean(session.mutating)
    const selects = [...el('targets').querySelectorAll('select')]
    const values = selects.map(node=>node.value)
    const mapped = values.every(Boolean) && values.length === new Set(values).size
      && (session.recipe?.version !== 2 || values.length > 0)
    for (const select of selects) select.disabled = pending
    el('preview').disabled = pending || !session.recipe || !mapped
    const current = session.preview?.revision === doc.revision
    if (!current) clearProof()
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

  function clearProof() {
    el('proof').hidden = true
    el('before').removeAttribute('src')
    el('after').removeAttribute('src')
    el('proof-detail').replaceChildren()
  }

  function invalidateDraft() {
    session.recipe = session.preview = null
    el('plan').hidden = true
    clearProof()
    status()
    sync()
  }

  const newStep = () => ({target:'subject',enabled:true,edit:{kind:'move',dx:8,dy:0}})

  function editFields(row, edit) {
    const config = {
      move:[['dx','Horizontal shift','number',8],['dy','Vertical shift','number',0]],
      opacity:[['value','Opacity','number',1]],
      fill:[['color','Fill color or none','text','#206a8f']],
      stroke:[['color','Stroke color or none','text','#172f40']],
    }
    row.querySelector('.action-recipe-values').replaceChildren(...config[edit.kind].map(([name,title,type,start])=>{
      const label = Object.assign(document.createElement('label'),{textContent:title})
      const input = Object.assign(document.createElement('input'),{type,value:edit[name]??start})
      if (type === 'number') input.step = 'any'
      input.dataset.parameter = name
      label.append(input)
      return label
    }))
  }

  function draftRecipe() {
    const steps = [...el('draft').children].map(row=>{
      const edit = {kind:row.querySelector('select').value}
      for (const input of row.querySelectorAll('[data-parameter]')) {
        edit[input.dataset.parameter] = input.type === 'number' ? input.valueAsNumber : input.value.trim()
      }
      return {target:row.querySelector('[data-role]').value.trim(),enabled:row.querySelector('[type=checkbox]').checked,edit}
    })
    return {version:2,name:el('artwork-name').value.trim(),steps}
  }

  function renderDraft(steps) {
    el('draft').replaceChildren(...steps.map((step,index)=>{
      const row=document.createElement('li')
      row.className='action-recipe-step'
      const enabled=document.createElement('label'), target=document.createElement('label'), kind=document.createElement('label')
      const check=Object.assign(document.createElement('input'),{type:'checkbox',checked:step.enabled})
      enabled.append(check,document.createTextNode(' Enabled'))
      target.textContent='Target role'
      const role=Object.assign(document.createElement('input'),{type:'text',value:step.target,maxLength:64})
      role.dataset.role=''
      target.append(role)
      kind.textContent='Operation'
      const select=document.createElement('select')
      select.append(...[['move','Relative move'],['opacity','Opacity'],['fill','Solid fill'],['stroke','Solid stroke']].map(([value,name])=>new Option(name,value)))
      select.value=step.edit.kind
      kind.append(select)
      const fields=Object.assign(document.createElement('div'),{className:'action-recipe-values'})
      const buttons=Object.assign(document.createElement('div'),{className:'action-recipe-buttons'})
      for (const [action,name,disabled] of [['up','Move up',index===0],['down','Move down',index===steps.length-1],['remove','Remove',steps.length===1]]) {
        const button=Object.assign(document.createElement('button'),{type:'button',textContent:name,disabled})
        button.dataset.stepAction=action
        button.setAttribute('aria-label',`${name} step ${index+1}`)
        buttons.append(button)
      }
      row.append(enabled,target,kind,fields,buttons)
      editFields(row,step.edit)
      return row
    }))
  }

  function startEditor(recipe) {
    el('editor').hidden=false
    el('artwork-name').value=recipe.name
    renderDraft(recipe.steps)
  }

  async function checkDraft() {
    const current=session
    if (!current || current.pending) return
    const recipe=draftRecipe()
    current.controller?.abort()
    const controller=new AbortController()
    current.controller=controller
    current.pending=true
    const ownsRequest=()=>session===current && current.prefix===projectPrefix && current.controller===controller
    status('Checking recipe steps…')
    sync()
    try {
      const info=await request('/inspect-action',{method:'POST',headers:{'Content-Type':'application/json'},
        body:JSON.stringify(recipe),signal:controller.signal})
      if (!ownsRequest() || controller.signal.aborted) return
      current.recipe=recipe
      current.preview=null
      renderPlan(info)
      status(info.targets.length ? 'Recipe ready. Map each target role, then preview the result.' : 'Recipe ready to download. Enable a step to preview or replay.')
    } catch (error) {
      if (ownsRequest() && !controller.signal.aborted) status('',error.message)
    } finally {
      if (ownsRequest()) {
        current.pending=false
        sync()
        if (current.recipe) focusControl(el('targets').querySelector('select')||el('export-draft'))
      }
    }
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
    const authored=info.version===2
    el('board-field').hidden=!authored
    if (authored) {
      el('board').replaceChildren(...artboards().map(board=>new Option(board.name,board.id)))
      el('board').value=activeBoard().id
    }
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
    el('editor').hidden = true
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
      if (info.version===2) startEditor(current.recipe)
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
    const proof = !replay && current.recipe.version===2
    const body = {revision,recipe:current.recipe,...(proof ? {proof:true,board:el('board').value} : {})}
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
        body:JSON.stringify({...body,targets}),
      })
      if (session!==current || controller.signal.aborted || current.prefix!==projectPrefix) return
      if (replay) {
        saved = true
        current.preview = null
        await reloadState()
        status('Action saved as one edit.')
      } else {
        current.preview = proof ? result.review : result
        if (proof) {
          el('before').src='data:image/png;base64,'+result.before_png
          el('after').src='data:image/png;base64,'+result.after_png
          el('proof').hidden=false
          el('proof-detail').replaceChildren(...result.review.layers.map(layer=>
            Object.assign(document.createElement('li'),{textContent:`${layer.name||layer.id} · Position ${layer.x}, ${layer.y} · Fill ${layer.fill} · Stroke ${layer.stroke} · Opacity ${layer.opacity}`})
          ))
        }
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
      session = {prefix:projectPrefix}
      el('file').value = ''
      el('editor').hidden = true
      clearProof()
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
    el('new').addEventListener('click',()=>{
      startEditor({name:'Artwork recipe',steps:[newStep()]})
      invalidateDraft()
      focusControl(el('artwork-name'))
    })
    el('add-step').addEventListener('click',()=>{
      const draft=draftRecipe()
      renderDraft([...draft.steps,newStep()])
      invalidateDraft()
      focusControl(el('draft').lastElementChild.querySelector('[data-role]'))
    })
    el('editor').addEventListener('input',event=>{
      if (event.target.matches('#action-recipe-draft select')) {
        editFields(event.target.closest('li'),{kind:event.target.value})
      }
      invalidateDraft()
    })
    el('draft').addEventListener('click',event=>{
      const button=event.target.closest('[data-step-action]')
      if (!button) return
      const row=button.closest('li')
      const steps=draftRecipe().steps
      const from=[...el('draft').children].indexOf(row)
      const [step]=steps.splice(from,1)
      const action=button.dataset.stepAction
      const to=action==='up'?from-1:action==='down'?from+1:Math.min(from,steps.length-1)
      if (action!=='remove') steps.splice(to,0,step)
      renderDraft(steps)
      invalidateDraft()
      const selected=el('draft').children[to]
      focusControl(selected.querySelector(`[data-step-action="${action}"]:not([disabled])`)||selected.querySelector('[data-role]'))
    })
    el('check-draft').addEventListener('click',checkDraft)
    el('export-draft').addEventListener('click',()=>{
      if (!session?.recipe || session.recipe.version!==2) return
      saveDownload(new Blob([JSON.stringify(session.recipe,null,2)],{type:'application/json'}),'artwork-recipe.json')
      status('Artwork recipe download started.')
    })
    el('board').addEventListener('change',()=>{
      session.preview=null
      status()
      sync()
    })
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
