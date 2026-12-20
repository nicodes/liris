const SlideArrange = (() => {
  const q = key => document.getElementById('slide-arrange-' + key)
  const markup = () => `
    <details id="slide-arrange-panel">
      <summary>Arrange objects</summary>
      <fieldset>
        <legend>Objects to arrange</legend>
        <div id="slide-arrange-objects"></div>
      </fieldset>
      <label>Layout change <select id="slide-arrange-operation">
        <optgroup label="Align"><option value="left">Left</option><option value="right">Right</option>
          <option value="center">Horizontal center</option><option value="top">Top</option>
          <option value="middle">Vertical middle</option><option value="bottom">Bottom</option></optgroup>
        <optgroup label="Distribute"><option value="horizontal">Horizontal gaps</option>
          <option value="vertical">Vertical gaps</option></optgroup>
      </select></label>
      <label>Reference bounds <select id="slide-arrange-target"><option value="selection">Selection</option><option value="slide">Slide</option></select></label>
      <div class="master-editor-toolbar">
        <button type="button" id="slide-arrange-review">Review arrangement</button>
        <button type="button" id="slide-arrange-apply">Apply arrangement</button>
      </div>
      <p id="slide-arrange-status" role="status"></p>
      <ol id="slide-arrange-changes" aria-label="Before and after bounds in points"></ol>
    </details>`

  function mount({api, current, reload}) {
    const objects = q('objects'), operation = q('operation'), target = q('target')
    const review = q('review'), apply = q('apply'), status = q('status'), changes = q('changes')
    let active, plan, ticket = 0, handling = false
    let selected = new Set()
    const fresh = () => active?.ready && current(active) && api.slide() === active.slide &&
      api.snapshot().revision === active.revision
    function buttons() {
      review.disabled = !fresh() || !selected.size || handling || active?.busy
      apply.disabled = review.disabled || !plan?.changed
    }
    function invalidate(message = '') {
      ticket++
      plan = undefined
      changes.replaceChildren()
      status.textContent = message
      buttons()
    }
    function selectObjects() {
      objects.replaceChildren(...(active?.objects ?? []).map(item => {
        const label = document.createElement('label'), input = document.createElement('input')
        input.type = 'checkbox'
        input.value = item.id
        input.checked = selected.has(item.id)
        label.append(input, document.createTextNode(' ' + (item.name || item.id) + ' [' + item.id + ']'))
        return label
      }))
    }
    objects.addEventListener('change', event => {
      const input = event.target
      if (input.type !== 'checkbox') return
      if (input.checked) selected.add(input.value)
      else selected.delete(input.value)
      invalidate()
    })
    for (const field of [operation, target]) field.addEventListener('change', () => invalidate())
    review.addEventListener('click', async () => {
      if (review.disabled) return
      const state = active, token = ++ticket
      const kind = ['horizontal','vertical'].includes(operation.value) ? 'distribute' : 'align'
      const query = new URLSearchParams({revision:state.revision, slide:state.slide,
        objects:[...selected].join(','), to:target.value, [kind]:operation.value})
      try {
        status.textContent = 'Reviewing arrangement…'
        const result = await api.request(state.prefix + '/slide-arrangement?' + query)
        if (token !== ticket || state !== active || !current(state)) return
        if (!fresh()) return invalidate('The saved slide changed. Reload before reviewing again.')
        plan = result.plan
        status.textContent = plan.changed
          ? `${plan.changed} objects move · Reference: ${plan.effective_target}${plan.gap == null ? '' : ' · Gap: '+plan.gap+' pt'}`
          : 'The selected objects already match the proposed layout.'
        changes.replaceChildren(...plan.objects.map(item => {
          const row = document.createElement('li')
          row.textContent = `${item.id}: [${item.before.join(', ')}] → [${item.after.join(', ')}] pt`
          return row
        }))
        buttons()
      } catch (error) {
        if (token === ticket && state === active && current(state)) invalidate(error.message)
      }
    })
    apply.addEventListener('click', async () => {
      if (apply.disabled || !plan?.changed || !fresh()) return
      const state = active
      const change = {op:'arrange_slide_objects',slide:state.slide,objects:[...selected],
        operation:plan.operation,target:plan.requested_target}
      handling = true
      invalidate('Saving arrangement…')
      try {
        const saved = await api.apply([change],state.revision,message => {
          if (current(state)) invalidate(message)
        })
        if (saved && current(state)) {
          await reload()
          status.textContent = 'Arrangement saved.'
        }
      } catch (error) {
        if (current(state)) invalidate(error.message)
      } finally {
        handling = false
        buttons()
      }
    })
    return {
      sync(state) {
        if (state !== active) {
          if (!state || !active || state.slide !== active.slide || state.prefix !== active.prefix) selected = new Set()
          active = state
          invalidate()
        }
        if (state?.ready) {
          const present = new Set(state.objects.map(item => item.id))
          selected = new Set([...selected].filter(id => present.has(id)))
        }
        if (!fresh() && plan) invalidate('The saved slide changed. Reload before reviewing again.')
        selectObjects()
        buttons()
      },
      invalidate() {
        invalidate('The saved slide changed. Reload before reviewing again.')
      },
    }
  }
  return {markup,mount}
})()
