const DocsReportStructure = (() => {
  const markup = () => `
    <details id="report-structure-panel">
      <summary>Structure</summary>
      <label>Heading <select id="report-structure-heading"></select></label>
      <p id="report-structure-selection" class="muted"></p>
      <details id="report-structure-subtree">
        <summary>Heading and its blocks</summary>
        <ol id="report-structure-blocks"></ol>
      </details>
      <label>Change <select id="report-structure-action">
        <option value="move-up">Move up with children</option>
        <option value="move-down">Move down with children</option>
        <option value="promote">Promote headings</option>
        <option value="demote">Demote headings</option>
      </select></label>
      <div class="report-actions">
        <button type="button" id="report-structure-review">Review structure change</button>
        <button type="button" id="report-structure-apply" disabled>Apply structure change</button>
      </div>
      <p id="report-structure-status" role="status"></p>
      <ol id="report-structure-preview" aria-label="Proposed changes"></ol>
    </details>`

  function mount({el, api, url, current, mutate}) {
    const panel = el('structure-panel'), heading = el('structure-heading')
    const action = el('structure-action'), review = el('structure-review'), apply = el('structure-apply')
    const status = el('structure-status'), preview = el('structure-preview')
    let active, blocks = [], plan, generation = 0, pending = false
    let loaded = false, preferred = ''

    const fresh = () => current(active) && active.revision === api.snapshot()?.revision
    const line = text => {
      const row = document.createElement('li')
      row.textContent = text
      return row
    }
    const display = block => block ? (block.text.trim() || block.id) : 'Top level'
    function invalidate(message = '') {
      generation++
      pending = false
      plan = undefined
      apply.disabled = true
      status.textContent = message
      preview.replaceChildren()
    }

    function renderSelection() {
      const item = blocks.find(block => block.id === heading.value)
      const list = el('structure-blocks')
      const subtree = item ? blocks.slice(item.index, item.end) : []
      el('structure-subtree').hidden = !item
      el('structure-selection').textContent = item
        ? `${subtree.length} blocks · Parent: ${display(blocks.find(block => block.id === item.parent))}` : ''
      list.replaceChildren(...subtree.map(block => line(
        `${block.level ? 'Heading ' + block.level : 'Body'} · ${display(block)}`)))
      review.disabled = !fresh() || !item || pending
    }

    async function load() {
      if (!panel.open || !active || loaded || pending) return
      const session = active
      const ticket = ++generation
      pending = true
      renderSelection()
      status.textContent = 'Loading headings…'
      try {
        const result = await api.request(url(session, 'report-structure'))
        if (ticket !== generation || !current(session)) return
        blocks = result.blocks
        heading.replaceChildren(...blocks.filter(block => block.level).map(block =>
          new Option(`H${block.level} · ${display(block)} [${block.id}]`, block.id)))
        if ([...heading.options].some(option => option.value === preferred)) heading.value = preferred
        status.textContent = heading.options.length ? '' : 'No headings in this document.'
        loaded = true
      } catch (error) {
        if (ticket === generation && current(session)) status.textContent = error.message
      } finally {
        if (ticket === generation) {
          pending = false
          renderSelection()
        }
      }
    }

    panel.addEventListener('toggle', () => { if (panel.open) load() })
    for (const control of [heading, action]) control.addEventListener('change', () => {
      preferred = heading.value
      invalidate()
      renderSelection()
    })
    review.addEventListener('click', async () => {
      if (!fresh() || !heading.value || pending) return
      invalidate('Reviewing…')
      pending = true
      renderSelection()
      const session = active, ticket = generation
      const field = {heading: heading.value, action: action.value}
      try {
        const result = await api.request(url(session, 'report-structure', field))
        if (ticket !== generation || !current(session)) return
        if (!fresh()) return invalidate('Reload the saved report to review changes at its current revision.')
        const change = result.plan
        const label = id => display(blocks.find(block => block.id === id))
        const rows = change.levels.length ? change.levels.map(item =>
          line(`${label(item.id)} · H${item.before} → H${item.after}`)) : change.after.map(id => line(label(id)))
        preview.replaceChildren(...rows)
        status.textContent = change.levels.length
          ? `Proposed parent: ${label(change.parent_after)}` : 'Proposed order of the affected blocks.'
        plan = field
        apply.disabled = false
      } catch (error) {
        if (ticket === generation && current(session)) status.textContent = error.message
      } finally {
        if (ticket === generation) {
          pending = false
          renderSelection()
        }
      }
    })
    apply.addEventListener('click', async () => {
      if (!plan || !fresh()) {
        invalidate('Reload the saved report and review this change again.')
        return
      }
      const change = plan
      preferred = change.heading
      invalidate('Saving…')
      await mutate((revision, report) => api.commit(
        [{op: 'edit_report_structure', ...change}], revision, message => {
          report(message)
          status.textContent = message
        }))
    })
    return {
      refresh(session) {
        active = session
        blocks = []
        loaded = false
        heading.replaceChildren()
        invalidate()
        renderSelection()
        if (session) load()
      }
    }
  }

  return {markup, mount}
})()
