const SculptTextureMix = (() => {
  const channels = [['base-color','Base color'],['roughness','Roughness'],['metallic','Metallic']]
  const markup = () => `
    <dialog id="sculpt-mix-dialog" aria-labelledby="sculpt-mix-title">
      <header class="between">
        <h2 id="sculpt-mix-title">Channel blending</h2>
        <button id="sculpt-mix-close" type="button">Close</button>
      </header>
      <p id="sculpt-mix-target"></p>
      <p>Channel overrides replace the layer settings for that channel. The layer’s visibility and mask still apply.</p>
      <form id="sculpt-mix-form">
        ${channels.map(([key,label]) => `
          <fieldset id="sculpt-mix-${key}" disabled>
            <legend>${label}</legend>
            <p class="mix-current"></p>
            <label>Change
              <select class="mix-change">
                <option value="">Keep settings</option>
                <option value="set">Set overrides</option>
                <option value="clear">Use layer defaults</option>
                <option value="inherit_opacity">Inherit opacity</option>
                <option value="inherit_blend">Inherit blend</option>
              </select>
            </label>
            <div class="mix-fields" hidden>
              <label>Opacity (%)
                <input class="mix-opacity" type="number" min="0" max="100" step="any" placeholder="Unchanged">
              </label>
              <label>Blend
                <select class="mix-blend">
                  <option value="">Unchanged</option>
                  <option value="normal">Normal</option>
                  <option value="multiply">Multiply</option>
                  <option value="screen">Screen</option>
                  <option value="add">Add</option>
                </select>
              </label>
            </div>
          </fieldset>`).join('')}
        <div class="mix-buttons">
          <button id="sculpt-mix-preview" type="submit" disabled>Preview channel changes</button>
          <button id="sculpt-mix-apply" type="button" class="cta" disabled>Apply channel changes</button>
        </div>
      </form>
      <p id="sculpt-mix-status" role="status"></p>
      <section id="sculpt-mix-review" hidden aria-labelledby="sculpt-mix-review-title">
        <h3 id="sculpt-mix-review-title">Resulting channel settings</h3>
        <ul id="sculpt-mix-result"></ul>
      </section>
    </dialog>`
  let stateSync

  function mount(api) {
    const get = id => document.getElementById('sculpt-mix-' + id)
    const opener = get('open'), dialog = get('dialog'), form = get('form')
    const status = get('status'), preview = get('preview'), apply = get('apply'), review = get('review')
    const control = (key, name) => get(key).querySelector('.mix-' + name)
    let scope, controller, candidate, saving = false
    const percent = opacity => `${Number((opacity*100).toFixed(4))}%`
    const title = blend => blend[0].toUpperCase() + blend.slice(1)

    function summary(settings) {
      const {effective,override} = settings
      const rate = Object.hasOwn(override,'opacity') ? 'override' : 'layer default'
      const mode = Object.hasOwn(override,'blend') ? 'override' : 'layer default'
      return `${percent(effective.opacity)} (${rate}) · ${title(effective.blend)} (${mode})`
    }

    function resetReview() {
      controller?.abort()
      controller = undefined
      candidate = undefined
      apply.disabled = true
      review.hidden = true
      get('result').replaceChildren()
    }

    function sync(editor, layer, blocked) {
      opener.disabled = blocked || !layer
      if (!dialog.open || !scope || saving) return
      if (scope.editor === editor && scope.target.layer === layer?.id &&
          scope.prefix === api.prefix() && scope.revision === api.revision()) return
      resetReview()
      scope = undefined
      for (const [key] of channels) get(key).disabled = true
      preview.disabled = true
      status.textContent = 'The saved layer changed. Close and reopen to review the latest settings.'
    }

    function options(current, spec, request) {
      return {
        method:'POST', headers:{'Content-Type':'application/json'}, signal:request.signal,
        body:JSON.stringify({revision:current.revision,spec}),
      }
    }

    function formState() {
      let any = false
      for (const [key] of channels) {
        const select = control(key,'change')
        const visible = !get(key).disabled && select.value === 'set'
        control(key,'fields').hidden = !visible
        control(key,'opacity').disabled = control(key,'blend').disabled = !visible
        any ||= !get(key).disabled && Boolean(select.value)
      }
      preview.disabled = !any || Boolean(controller)
    }

    opener.addEventListener('click', async () => {
      const editor = api.current(), layer = api.layer(editor)
      if (!editor || !layer) return
      resetReview()
      const target = {material:editor.material,tile:editor.tile,layer:layer.id}
      const current = {editor,target,revision:api.revision(),prefix:api.prefix()}
      scope = current
      get('target').textContent = `${layer.name} · ${editor.material} · tile ${editor.tile}`
      for (const [key] of channels) {
        get(key).disabled = true
        control(key,'current').textContent = ''
        control(key,'change').value = control(key,'opacity').value = control(key,'blend').value = ''
      }
      formState()
      status.textContent = 'Reading saved channel settings…'
      dialog.showModal()
      const request = controller = new AbortController()
      try {
        const report = await api.request(current.prefix + '/read-texture-channel-mix',options(current,target,request))
        if (controller !== request || scope !== current || !dialog.open) return
        for (const [key] of channels) {
          const settings = report.channels[key]
          get(key).disabled = !settings.available
          control(key,'current').textContent = settings.available ? summary(settings) : 'This layer has no editable plane for this channel.'
        }
        status.textContent = 'Choose channel changes, then preview.'
      } catch (error) {
        if (controller === request && !request.signal.aborted) status.textContent = error.message
      } finally {
        if (controller === request) {
          controller = undefined
          formState()
        }
      }
    })

    get('close').addEventListener('click', () => { if (!saving) dialog.close() })
    dialog.addEventListener('cancel', event => { if (saving) event.preventDefault() })
    dialog.addEventListener('close', () => {
      resetReview()
      scope = undefined
      opener.focus({preventScroll:true})
    })
    form.addEventListener('input', () => {
      if (!scope || saving) return
      resetReview()
      formState()
      status.textContent = 'Preview to review the proposed settings.'
    })

    form.addEventListener('submit', async event => {
      event.preventDefault()
      if (!scope || controller || saving || preview.disabled) return
      const current = scope, changes = {}
      for (const [key] of channels) {
        const kind = control(key,'change').value
        if (get(key).disabled || !kind) continue
        const change = {kind}
        if (kind === 'set') {
          const opacity = control(key,'opacity').valueAsNumber
          const blend = control(key,'blend').value
          if (Number.isFinite(opacity)) change.opacity = opacity / 100
          if (blend) change.blend = blend
        }
        changes[key] = change
      }
      const spec = {...current.target,channels:changes}
      resetReview()
      const request = controller = new AbortController()
      formState()
      status.textContent = 'Reviewing channel changes…'
      try {
        const report = await api.request(current.prefix + '/preview-texture-channel-mix',options(current,spec,request))
        if (controller !== request || scope !== current || !dialog.open || report.revision !== api.revision()) return
        candidate = spec
        const rows = channels.filter(([key]) => report.channels[key].available).map(([key,label]) => {
          const row = document.createElement('li')
          row.textContent = `${label}: ${summary(report.channels[key])}`
          return row
        })
        get('result').replaceChildren(...rows)
        review.hidden = false
        apply.disabled = false
        status.textContent = `Revision ${report.revision}. Apply to save these settings as one edit.`
      } catch (error) {
        if (controller === request && !request.signal.aborted) status.textContent = error.message
      } finally {
        if (controller === request) {
          controller = undefined
          formState()
        }
      }
    })

    apply.addEventListener('click', async () => {
      if (!scope || !candidate || saving) return
      const current = scope, edit = candidate
      if (current.revision !== api.revision() || current.prefix !== api.prefix() ||
          current.editor !== api.current()) {
        sync(api.current(),api.layer(api.current()),false)
        return
      }
      saving = true
      apply.disabled = preview.disabled = get('close').disabled = true
      form.inert = true
      status.textContent = 'Saving channel settings…'
      try {
        const saved = await api.save(current.editor,{op:'edit_texture_channel_mix',edit},current.revision,
          undefined, () => { current.editor.composite = true; current.editor.maskTarget = false })
        if (saved) dialog.close()
        else status.textContent = 'The edit could not be saved. Preview again against the saved layer.'
      } catch (error) {
        status.textContent = error.message
      } finally {
        saving = false
        form.inert = false
        get('close').disabled = false
        if (dialog.open) {
          resetReview()
          const editor = api.current()
          sync(editor,api.layer(editor),false)
          if (scope) formState()
        }
      }
    })
    stateSync = sync
  }
  return {markup,mount,sync:(editor,layer,blocked) => stateSync?.(editor,layer,blocked)}
})()
