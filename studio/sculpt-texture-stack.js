const SculptTextureStack = (() => {
  const markup = () => `
  <dialog id="sculpt-stack-dialog" aria-labelledby="sculpt-stack-title">
    <header class="between">
      <h2 id="sculpt-stack-title">Selected texture layers</h2>
      <button id="sculpt-stack-close" type="button">Close</button>
    </header>
    <p id="sculpt-stack-slot"></p>
    <form id="sculpt-stack-form">
      <fieldset>
        <legend>Layers, top first</legend>
        <div id="sculpt-stack-layers"></div>
      </fieldset>
      <label>Action
        <select id="sculpt-stack-action">
          <option value="show">Show selected</option>
          <option value="hide">Hide selected</option>
          <option value="move">Move selected block</option>
          <option value="duplicate">Duplicate selected</option>
          <option value="remove">Remove selected</option>
        </select>
      </label>
      <label id="sculpt-stack-position" hidden>Final position from bottom
        <input id="sculpt-stack-index" type="number" min="1" step="1" value="1" required disabled>
      </label>
      <div class="stack-buttons">
        <button id="sculpt-stack-preview" type="submit">Preview layer changes</button>
        <button id="sculpt-stack-apply" type="button" class="cta" disabled>Apply layer changes</button>
      </div>
    </form>
    <p id="sculpt-stack-status" role="status"></p>
    <section id="sculpt-stack-review" hidden aria-labelledby="sculpt-stack-review-title">
      <h3 id="sculpt-stack-review-title">Resulting order, top first</h3>
      <ol id="sculpt-stack-result"></ol>
    </section>
  </dialog>`
  let stateSync

  function mount(api) {
    const get = id => document.getElementById('sculpt-stack-' + id)
    const dialog = get('dialog'), opener = get('open'), form = get('form')
    const layers = get('layers'), status = get('status'), preview = get('preview'), apply = get('apply')
    const action = get('action'), index = get('index'), review = get('review'), result = get('result')
    let scope, candidate, pending, saving = false

    function resetReview() {
      pending?.abort()
      pending = undefined
      candidate = undefined
      result.replaceChildren()
      review.hidden = true
      apply.disabled = true
    }

    function sync(editor, blocked) {
      opener.disabled = blocked
      if (!dialog.open || !scope || saving) return
      const current = scope.editor === editor && scope.prefix === api.prefix() &&
        scope.revision === api.revision()
      if (!current) {
        resetReview()
        scope = undefined
        preview.disabled = true
        status.textContent = 'The saved texture changed. Close and reopen to review the latest layers.'
      }
    }

    function selected() {
      return [...layers.querySelectorAll('input:checked')].map(input => input.value).reverse()
    }

    function syncForm() {
      const targets = selected()
      const moving = action.value === 'move'
      get('position').hidden = !moving
      index.disabled = !moving
      index.max = Math.max(1, scope.layers.length - targets.length + 1)
      preview.disabled = !targets.length || Boolean(pending)
    }

    opener.addEventListener('click', () => {
      const editor = api.current()
      if (!editor) return
      const stack = api.layers(editor)
      if (!stack.length) return
      resetReview()
      scope = {editor, prefix:api.prefix(), revision:api.revision(), layers:stack}
      get('slot').textContent = `${editor.material} · tile ${editor.tile}`
      action.value = 'show'
      index.value = '1'
      const active = editor.layer ?? stack.at(-1).id
      layers.replaceChildren(...[...stack].reverse().map(layer => {
        const label = document.createElement('label')
        const checkbox = document.createElement('input')
        checkbox.type = 'checkbox'
        checkbox.value = layer.id
        checkbox.checked = layer.id === active
        label.append(checkbox, ` ${layer.name} · ${layer.id}${layer.visible ? '' : ' · Hidden'}`)
        return label
      }))
      status.textContent = 'Choose layers and preview a change.'
      dialog.showModal()
      syncForm()
    })
    get('close').addEventListener('click', () => {
      if (!saving) dialog.close()
    })
    dialog.addEventListener('cancel', event => {
      if (saving) event.preventDefault()
    })
    dialog.addEventListener('close', () => {
      resetReview()
      scope = undefined
      opener.focus({preventScroll:true})
    })
    form.addEventListener('input', () => {
      if (!scope || saving) return
      resetReview()
      status.textContent = 'Preview to review these changes.'
      syncForm()
    })

    function specification() {
      const targets = selected()
      const slot = {material:scope.editor.material,tile:scope.editor.tile,layers:targets}
      if (action.value === 'show' || action.value === 'hide') {
        return {...slot,action:{kind:'visibility',visible:action.value === 'show'}}
      }
      if (action.value === 'move') {
        return {...slot,action:{kind:'move',index:index.valueAsNumber - 1}}
      }
      if (action.value === 'remove') return {...slot,action:{kind:'remove'}}
      const existing = new Set(scope.layers.map(layer => layer.id))
      let n = 1
      const new_ids = targets.map(() => {
        while (existing.has('layer-' + n)) n++
        return 'layer-' + n++
      })
      return {...slot,action:{kind:'duplicate',new_ids}}
    }

    form.addEventListener('submit', async event => {
      event.preventDefault()
      if (!scope || saving || pending || !selected().length) return
      const current = scope, spec = specification(), controller = new AbortController()
      pending = controller
      syncForm()
      status.textContent = 'Reviewing texture layers…'
      try {
        const plan = await api.request(current.prefix + '/preview-texture-stack',{
          method:'POST',headers:{'Content-Type':'application/json'},signal:controller.signal,
          body:JSON.stringify({revision:current.revision,spec}),
        })
        if (pending !== controller || scope !== current || !dialog.open) return
        if (plan.revision !== api.revision() || plan.revision !== current.revision) return
        candidate = {spec,plan}
        result.replaceChildren(...[...plan.layers].reverse().map(layer => {
          const row = document.createElement('li')
          row.textContent = `${layer.name} · ${layer.id} · ${layer.visible ? 'Visible' : 'Hidden'}`
          return row
        }))
        review.hidden = false
        apply.disabled = false
        status.textContent = `Revision ${plan.revision} · ${plan.before_ids.length} → ${plan.after_ids.length} layers. Apply to save as one edit.`
      } catch (error) {
        if (pending === controller && !controller.signal.aborted) status.textContent = error.message
      } finally {
        if (pending === controller) {
          pending = undefined
          syncForm()
        }
      }
    })

    apply.addEventListener('click', async () => {
      if (!candidate || !scope || saving) return
      if (scope.revision !== api.revision() || scope.prefix !== api.prefix() ||
          scope.editor !== api.current()) {
        sync(api.current(),false)
        return
      }
      const current = scope, {spec,plan} = candidate
      saving = true
      apply.disabled = preview.disabled = get('close').disabled = true
      form.inert = true
      status.textContent = 'Saving texture layer changes…'
      try {
        const saved = await api.save(current.editor,{op:'edit_texture_stack',edit:spec},current.revision,
          undefined, () => {
            const editor = current.editor
            editor.layer = plan.selected_after.includes(editor.layer) ? editor.layer : plan.selected_after.at(-1)
            editor.maskTarget = false
            editor.maskStatus = ''
            editor.composite = true
          })
        if (saved) dialog.close()
        else status.textContent = 'The edit could not be saved. Preview again against the current texture.'
      } catch (error) {
        status.textContent = error.message
      } finally {
        saving = false
        form.inert = false
        get('close').disabled = false
        if (dialog.open) {
          resetReview()
          sync(api.current(),false)
          if (scope) syncForm()
        }
      }
    })
    stateSync = sync
  }
  return {markup,mount,sync:(editor,blocked) => stateSync?.(editor,blocked)}
})()
