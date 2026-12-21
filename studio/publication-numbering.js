const PublicationNumberingStudio = (() => {
  const q = key => document.getElementById('publication-numbering-' + key)
  const markup = () => `
    <dialog id="publication-numbering-dialog" aria-labelledby="publication-numbering-title">
      <header class="line between"><h2 id="publication-numbering-title">Section labels</h2>
        <button type="button" id="publication-numbering-close">Close</button></header>
      <button type="button" id="publication-numbering-reload">Reload saved labels</button>
      <button type="button" id="publication-numbering-undo">Undo</button>
      <form id="publication-numbering-form">
        <label>Section starts at <select id="publication-numbering-page"></select></label>
        <label>Change <select id="publication-numbering-mode">
          <option value="set">Set section</option><option value="remove">Remove section</option>
        </select></label>
        <fieldset id="publication-numbering-values">
          <legend>Numbering</legend>
          <label>Start number <input id="publication-numbering-start" type="number" min="1" max="99999" placeholder="Continue"></label>
          <label>Number style <select id="publication-numbering-style">
            <option value="arabic">1, 2, 3</option><option value="lower-roman">i, ii, iii</option>
            <option value="upper-roman">I, II, III</option><option value="lower-letters">a, b, c</option>
            <option value="upper-letters">A, B, C</option><option value="arabic-leading-zero">01, 02, 03</option>
            <option value="arabic-three-digits">001, 002, 003</option><option value="arabic-four-digits">0001, 0002, 0003</option>
          </select></label>
          <label>Prefix <input id="publication-numbering-prefix" maxlength="8"></label>
          <label class="publication-numbering-check"><input id="publication-numbering-include" type="checkbox"> Show prefix in labels</label>
          <label>Section marker <input id="publication-numbering-marker" maxlength="128"></label>
        </fieldset>
        <p class="muted">Leave the start number empty to continue the preceding count.</p>
        <div class="line">
          <button type="submit" id="publication-numbering-preview">Review section change</button>
          <button type="button" class="cta" id="publication-numbering-apply" disabled>Apply section change</button>
        </div>
      </form>
      <p id="publication-numbering-status" role="status"></p>
      <ol id="publication-numbering-labels" aria-label="Publication page labels"></ol>
    </dialog>`
  let openDialog
  function mount({scope, request, reload, apply, undo}) {
    const dialog = q('dialog'), page = q('page'), mode = q('mode'), values = q('values')
    const form = q('form'), submit = q('preview'), save = q('apply'), status = q('status')
    let session, model, draft, operation, opener, preferred
    const current = active => active && session === active && dialog.open && scope()?.prefix === active.prefix
    const fresh = active => current(active) && scope()?.revision === active.revision
    const path = (active, edit) => active.prefix + '/publication-numbering?' +
      new URLSearchParams(edit ? {revision:active.revision,edit:JSON.stringify(edit)} : {revision:active.revision})
    function display(numbering, proposed = false) {
      q('labels').replaceChildren(...numbering.pages.map(item => {
        const row = document.createElement('li')
        const old = model?.pages.find(page => page.page === item.page)
        row.textContent = `${item.name} · ${proposed && old?.label !== item.label ? old?.label + ' → ' : ''}${item.label}` +
          (item.folio === item.label ? '' : ` · Folio: ${item.folio ?? 'Hidden'}`)
        return row
      }))
    }
    function fields() {
      const section = model?.sections[page.value]
      q('start').value = section?.start ?? ''
      q('style').value = section?.style ?? 'arabic'
      q('prefix').value = section?.prefix ?? ''
      q('include').checked = section?.include_prefix ?? false
      q('marker').value = section?.marker ?? ''
      mode.querySelector('[value="remove"]').disabled = !section
      mode.value = 'set'
      values.hidden = false
      values.disabled = false
    }
    function invalidate() {
      draft = undefined
      operation = undefined
      save.disabled = true
      submit.disabled = !model || !fresh(session)
      if (model) display(model)
      status.textContent = ''
    }
    async function load() {
      const active = scope()
      if (!active || !dialog.open) return
      session = active
      model = undefined
      q('labels').replaceChildren()
      invalidate()
      status.textContent = 'Loading saved labels…'
      try {
        const result = await request(path(active))
        if (!current(active)) return
        model = result.numbering
        page.replaceChildren(...model.pages.map(item => new Option(item.name + ' · ' + item.label, item.page)))
        if ([...page.options].some(option => option.value === preferred)) page.value = preferred
        fields()
        display(model)
        submit.disabled = false
        status.textContent = `${model.pages.length} saved page labels · Revision ${active.revision}`
      } catch (error) {
        if (current(active)) status.textContent = error.message
      }
    }
    openDialog = control => {
      const active = scope()
      if (!active) return
      preferred = active.selected
      opener = control
      dialog.showModal()
      load()
    }
    q('close').addEventListener('click', () => dialog.close())
    dialog.addEventListener('close', () => {
      session = model = draft = operation = undefined
      if (opener?.isConnected) opener.focus()
      else document.querySelector('[data-action="publication-numbering"]')?.focus()
    })
    q('reload').addEventListener('click', async () => {
      preferred = page.value
      await reload()
      await load()
    })
    q('undo').addEventListener('click', async () => {
      if (!fresh(session)) return
      preferred = page.value
      const saved = await undo(session.revision, message => {status.textContent = message})
      if (saved) await load()
    })
    page.addEventListener('change', () => { fields(); invalidate() })
    mode.addEventListener('change', () => { values.hidden = values.disabled = mode.value === 'remove'; invalidate() })
    for (const field of values.elements) field.addEventListener('input', invalidate)
    form.addEventListener('submit', async event => {
      event.preventDefault()
      const active = session
      if (!fresh(active)) { status.textContent = 'Reload saved labels before reviewing changes.'; return }
      const edit = {kind:mode.value,page:page.value}
      if (edit.kind === 'set') edit.section = {
        start:q('start').value ? q('start').valueAsNumber : null,
        style:q('style').value,prefix:q('prefix').value,include_prefix:q('include').checked,marker:q('marker').value
      }
      operation = edit
      draft = undefined
      save.disabled = true
      try {
        const {numbering} = await request(path(active, edit))
        if (!current(active) || operation !== edit) return
        if (!fresh(active)) { status.textContent = 'Reload saved labels before reviewing changes.'; return }
        draft = edit
        display(numbering, true)
        save.disabled = false
        status.textContent = 'Review proposed page labels.'
      } catch (error) {
        if (current(active) && operation === edit) status.textContent = error.message
      }
    })
    save.addEventListener('click', async () => {
      const active = session, edit = draft
      if (!edit || !fresh(active)) {
        save.disabled = true
        status.textContent = 'The publication changed. Reload saved labels and review again.'
        return
      }
      preferred = edit.page
      save.disabled = true
      draft = undefined
      const saved = await apply([{op:'edit_publication_numbering',edit}],active.revision,message => {
        if (current(active)) status.textContent = message
      })
      if (saved && current(active)) await load()
    })
  }
  return {markup,mount,open: control => openDialog?.(control)}
})()
