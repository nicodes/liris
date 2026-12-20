function preferencesMarkup() {
  return `<dialog id="preferences-dialog" aria-labelledby="preferences-title">
    <h2 id="preferences-title">Preferences</h2>
    <form id="preferences-host">
      <fieldset>
        <legend>This computer</legend>
        <label>Startup workspace
          <select name="startup_workspace">
            <option value="auto">Automatic</option><option value="canvas">Canvas</option><option value="draw">Draw</option>
            <option value="photo">Photo</option><option value="video">Video</option><option value="audio">Audio</option>
            <option value="docs">Docs</option><option value="sculpt">Sculpt</option>
          </select>
        </label>
        <label>Interface motion <select name="motion"><option value="system">Follow system</option><option value="reduce">Reduce</option></select></label>
        <div class="preferences-actions">
          <button type="submit">Save host preferences</button>
          <button type="button" name="reset">Reset host</button>
          <button type="button" name="review" hidden>Review latest host</button>
        </div>
        <p data-status role="status"></p><p data-error role="alert" hidden></p>
      </fieldset>
    </form>
    <details id="preferences-shortcut-options">
      <summary>Keyboard shortcuts</summary>
      <form id="preferences-shortcuts">
        <fieldset>
          <legend>Studio shortcuts</legend>
          <label>Action <select name="command"></select></label>
          <label>New shortcut <input name="key" type="text" autocomplete="off" spellcheck="false" maxlength="24" required></label>
          <p class="muted">Use a letter or Shift+letter. Video navigation also supports arrows, Home and End. Browser combinations stay available.</p>
          <div class="preferences-actions">
            <button type="submit">Save shortcut</button>
            <button type="button" name="reset">Reset selected shortcut</button>
            <button type="button" name="reset_all">Reset all shortcuts</button>
            <button type="button" name="review" hidden>Review latest shortcuts</button>
          </div>
          <p data-status role="status"></p><p data-error role="alert" hidden></p>
        </fieldset>
      </form>
    </details>
    <form id="preferences-project">
      <fieldset>
        <legend>This project</legend>
        <label><input type="checkbox" name="show_grid"> Show the grid when opening this project</label>
        <div class="preferences-actions">
          <button type="submit">Save project preferences</button>
          <button type="button" name="reset">Reset project</button>
          <button type="button" name="review" hidden>Review latest project</button>
        </div>
        <p data-status role="status"></p><p data-error role="alert" hidden></p>
      </fieldset>
    </form>
    <section aria-label="This view">
      <h3>This view</h3>
      <p id="preferences-session" role="status"></p>
      <div class="preferences-actions">
        <button type="button" id="preferences-toggle-grid">Toggle grid for this view</button>
        <button type="button" id="preferences-use-project-grid">Use project grid</button>
      </div>
    </section>
    <button type="button" id="preferences-close">Close</button>
  </dialog>`
}

function installPreferences(context) {
  const dialog = document.querySelector('#preferences-dialog')
  const get = key => document.querySelector('#preferences-'+key)
  const scopes = ['host','project','shortcuts']
  const profile = Object.fromEntries(scopes.map(scope => [scope, {form:get(scope), revision:null, working:false, stale:false}]))
  const action = (scope, selector) => profile[scope].form.querySelector(selector)
  const endpoint = scope => (scope === 'project' ? context.prefix : '') + '/preferences-' + scope
  const close = get('close')

  function error(scope, text = '') {
    const target = action(scope,'[data-error]')
    target.textContent = text
    target.hidden = !text
  }
  function sync(scope) {
    const item = profile[scope]
    const disabled = item.revision === null || item.working || item.stale
    const buttons = item.form.querySelectorAll('[type="submit"], [name="reset"], [name="reset_all"]')
    for (const button of buttons) button.disabled = disabled
    const review = action(scope,'[name="review"]')
    review.hidden = !item.stale
    review.disabled = item.working
    close.disabled = scopes.some(name=>profile[name].working)
  }
  function updateSession() {
    const {grid, overridden} = context.session()
    get('session').textContent = overridden ? `Temporary grid ${grid ? 'on' : 'off'}` : `Using project grid ${grid ? 'on' : 'off'}`
    get('use-project-grid').disabled = !overridden
  }
  function showShortcut(keepDraft) {
    const {form,bindings=[]} = profile.shortcuts
    const binding = bindings.find(entry=>entry.id===form.elements.command.value)
    if (!binding) return
    if (!keepDraft) form.elements.key.value = binding.key
    const display = key => key.split('+').map(part=>part.length===1?part.toUpperCase():part).join('+')
    action('shortcuts','[data-status]').textContent = `Saved ${display(binding.key)} · Default ${display(binding.default_key)}`
  }

  function show(scope, reply, keepDraft) {
    const {form} = profile[scope]
    profile[scope].stale = false
    profile[scope].revision = reply.revision
    const state = reply.settings
    if (scope === 'host') {
      context.applyHost(state)
      if (!keepDraft) {
        form.elements.startup_workspace.value = state.startup_workspace
        form.elements.motion.value = state.motion
      }
      const workspace = [...form.elements.startup_workspace.options].find(option=>option.value===state.startup_workspace)?.textContent
      const motion = [...form.elements.motion.options].find(option=>option.value===state.motion)?.textContent
      action(scope,'[data-status]').textContent = `Saved settings · ${workspace} · ${motion}`
    } else if (scope === 'shortcuts') {
      const current = form.elements.command.value
      const labels = {draw:'Draw',video:'Video'}
      profile.shortcuts.bindings = reply.bindings
      form.elements.command.replaceChildren(...reply.bindings.map(binding =>
        new Option(`${binding.workspaces.map(workspace=>labels[workspace]).join(' / ')} · ${binding.label}`,binding.id)))
      if (reply.bindings.some(binding=>binding.id===current)) form.elements.command.value = current
      context.applyShortcuts(reply.bindings)
      showShortcut(keepDraft)
    } else {
      if (!keepDraft) form.elements.show_grid.checked = state.show_grid
      action(scope,'[data-status]').textContent = `Saved grid ${state.show_grid ? 'on' : 'off'}`
    }
    updateSession()
  }
  async function process(scope, operation) {
    if (profile[scope].working) return
    profile[scope].working = true
    error(scope)
    sync(scope)
    try { await operation() }
    catch (failure) { error(scope, failure.message) }
    finally { profile[scope].working = false; sync(scope) }
  }
  async function read(scope, keepDraft = false) {
    await process(scope,async()=>{
      const reply = await context.reply(await fetch(endpoint(scope),{cache:'no-store'}))
      if (scope==='project' && keepDraft) await context.reload()
      show(scope,reply,keepDraft)
    })
  }
  async function save(scope, reset) {
    if (profile[scope].revision === null || profile[scope].stale) return
    await process(scope,async()=>{
      const {form,revision}=profile[scope]
      let changes
      if (scope==='host') changes = {startup_workspace:form.elements.startup_workspace.value,motion:form.elements.motion.value}
      else if (scope==='project') changes = {show_grid:form.elements.show_grid.checked}
      else if (reset==='selected') changes = {action:'reset',id:form.elements.command.value}
      else changes = {action:'set',id:form.elements.command.value,key:form.elements.key.value.trim()}
      const resetScope = reset===true || reset==='all'
      const response=await fetch(endpoint(scope),{method:'POST',headers:{'Content-Type':'application/json'},
        body:JSON.stringify(resetScope ? {revision,reset:true} : {revision,changes})})
      if (response.status===409) profile[scope].stale=true
      const reply=await context.reply(response)
      if (scope==='project') await context.reload()
      show(scope,reply,false)
      if (scope==='host') await read('shortcuts', !resetScope)
      if (scope==='shortcuts') await read('host', true)
    })
  }

  for (const scope of scopes) {
    profile[scope].form.addEventListener('submit',event=>{event.preventDefault();save(scope,false)})
    action(scope,'[name="reset"]').addEventListener('click',()=>save(scope,scope==='shortcuts'?'selected':true))
    action(scope,'[name="review"]').addEventListener('click',()=>read(scope,true))
  }
  action('shortcuts','[name="reset_all"]').addEventListener('click',()=>save('shortcuts','all'))
  profile.shortcuts.form.elements.command.addEventListener('change',()=>{
    error('shortcuts')
    showShortcut(false)
  })
  get('toggle-grid').addEventListener('click',()=>{context.sessionGrid(!context.session().grid);updateSession()})
  get('use-project-grid').addEventListener('click',()=>{context.sessionGrid(null);updateSession()})
  close.addEventListener('click',()=>dialog.close())
  dialog.addEventListener('cancel',event=>{if (close.disabled) event.preventDefault()})
  dialog.addEventListener('close',context.focus)
  return {
    open() {
      if (dialog.open) return
      for (const scope of scopes) {
        profile[scope].revision=null
        profile[scope].stale=false
        action(scope,'[data-status]').textContent=''
        sync(scope)
      }
      updateSession()
      dialog.showModal()
      for (const scope of scopes) read(scope)
    },
    sync() { if (dialog.open) updateSession() },
  }
}
