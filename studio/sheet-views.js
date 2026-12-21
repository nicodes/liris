const SheetViews = (() => {
  const field = id => document.querySelector('#sheet-views-' + id)
  let host, draft

  function markup() {
    return `<dialog id="sheet-views-dialog" aria-labelledby="sheet-views-title">
      <form id="sheet-views-form">
        <h2 id="sheet-views-title">Saved sheet views</h2>
        <p>Save frozen panes and filter criteria for this worksheet. Names stay in the Liris project. XLSX carries the active supported panes and filter.</p>
        <fieldset id="sheet-views-fields">
          <legend>View details</legend>
          <label>Saved view<select id="sheet-views-pick"></select></label>
          <label>View name<input id="sheet-views-name" type="text" maxlength="96" autocomplete="off"></label>
          <p id="sheet-views-summary"></p>
        </fieldset>
        <div class="cluster" id="sheet-views-management">
          <button type="button" id="sheet-views-save">Save current view</button>
          <button type="button" id="sheet-views-replace">Replace settings</button>
          <button type="button" id="sheet-views-rename">Rename view</button>
          <button type="button" id="sheet-views-delete">Delete view</button>
        </div>
        <p id="sheet-views-status" role="status"></p>
        <div class="cluster">
          <button type="submit" id="sheet-views-review">Review restore</button>
          <button type="button" class="cta" id="sheet-views-restore" disabled>Restore reviewed view</button>
          <button type="button" id="sheet-views-close">Close</button>
        </div>
      </form>
    </dialog>`
  }

  function active() {
    return host.visible() ? host.snapshot() : null
  }

  function own(session, state) {
    return state?.sheet?.id === session.sheet && state.project === session.project
  }

  function setSummary(view) {
    const pane = view?.panes
    const filter = view?.filter
    const layout = pane?.rows || pane?.columns ? `${pane.rows} frozen rows, ${pane.columns} frozen columns` : 'No frozen panes'
    field('summary').textContent = view ? `${layout}. ${filter ? `Filter ${filter.range} with ${filter.criteria.length} criteria.` : 'No filter.'}` : ''
  }

  function sync() {
    if (!host) return
    const state = active()
    field('open').disabled = !state?.sheet || host.working()
    if (!draft) return
    if (!own(draft,state)) {
      field('dialog').close()
      return
    }
    if (state.revision !== draft.revision && !draft.saving) draft.stale = true
    const locked = draft.pending || draft.stale
    const current = state.sheet.views?.find(view => view.id === field('pick').value)
    const name = field('name').value.trim()
    field('fields').disabled = locked
    field('save').disabled = locked || !name || (state.sheet.views?.length ?? 0) >= 16
    for (const id of ['replace','rename','delete','review']) field(id).disabled = locked || !current
    field('rename').disabled ||= !name || current?.name === name
    field('restore').disabled = locked || !draft.reviewed?.changed
    if (draft.stale) field('status').textContent = 'The worksheet changed. Reopen Saved views to review the current revision.'
  }

  function refreshOptions(selected = '') {
    const {sheet} = active()
    const views = sheet.views ?? []
    const first = new Option('Choose a saved view', '')
    field('pick').replaceChildren(first, ...views.map(view => new Option(view.name, view.id)))
    field('pick').value = views.some(view => view.id === selected) ? selected : ''
    resetSelection()
  }

  function resetSelection() {
    const view = active()?.sheet?.views?.find(view => view.id === field('pick').value)
    field('name').value = view?.name ?? ''
    draft.reviewed = null
    draft.confirm = null
    field('delete').textContent = 'Delete view'
    field('status').textContent = ''
    setSummary(view)
    sync()
  }

  function open() {
    const state = active()
    if (!state?.sheet || draft) return
    draft = {project:state.project,sheet:state.sheet.id,revision:state.revision}
    refreshOptions()
    field('dialog').showModal()
    field('name').focus()
  }

  function rowInfo(report) {
    const filter=report.filter
    const visible=report.visible_data_rows
    if (visible === null) return 'No range filter'
    const criteria=filter.criteria.map(item=>item.column).join(', ')
    const first=visible.slice(0,10).join(', ')
    const rows=first ? ` Rows ${first}${visible.length>10?'…':''}.` : ''
    return `${visible.length} visible data rows in ${filter.range}${criteria? ` using ${criteria}`:''}.${rows}`
  }

  async function review(event) {
    event.preventDefault()
    if (!draft || field('review').disabled) return
    const session=draft
    const id=field('pick').value
    const change={op:'sheet_view',sheet:session.sheet,edit:{action:'restore',id}}
    session.reviewed=null
    session.confirm=null
    field('delete').textContent='Delete view'
    session.pending=true
    sync()
    try {
      const result=await host.preview(session.project,session.revision,change)
      if (draft!==session || !own(session,active()) || result.revision!==session.revision) return
      if (result.changed) session.reviewed={change,changed:true}
      field('status').textContent=result.changed
        ? `First scrolling cell ${result.before.panes.anchor} → ${result.after.panes.anchor}. ${rowInfo(result.after.rows)}`
        : 'This view already matches the active settings.'
    } catch (error) {
      if (draft===session) field('status').textContent=error.message
    } finally {
      session.pending=false
      if (draft===session) sync()
    }
  }

  async function commit(action) {
    const session=draft
    if (!session || session.pending || session.stale) return
    const state=active()
    if (!own(session,state)) return
    let id=field('pick').value
    const name=field('name').value.trim()
    if (action==='save') {
      let count=1
      while (state.sheet.views?.some(view=>view.id==='view-'+count)) count++
      id='view-'+count
    }
    if (action==='delete' && session.confirm!==id) {
      session.confirm=id
      field('delete').textContent='Confirm deletion'
      field('status').textContent='Confirm deletion to remove this saved name. The active worksheet view stays as it is.'
      return
    }
    const edit={action,id}
    if (action==='save' || action==='rename') edit.name=name
    const change=action==='restore' ? session.reviewed?.change : {op:'sheet_view',sheet:session.sheet,edit}
    if (!change) return
    session.pending=session.saving=true
    sync()
    try {
      const saved=await host.commit(change,session.revision)
      const next=active()
      if (draft!==session || !own(session,next)) return
      if (!saved) {
        field('status').textContent=host.error() || 'The worksheet view could not be saved.'
        return
      }
      session.revision=next.revision
      refreshOptions(action==='delete'?'':id)
      field('status').textContent=action==='restore'?'Worksheet view restored.':action==='delete'?'Saved view removed.':'Saved view updated.'
    } finally {
      session.pending=session.saving=false
      if (draft===session) sync()
    }
  }

  function mount(context) {
    host=context
    field('open').addEventListener('click',open)
    field('close').addEventListener('click',()=>field('dialog').close())
    field('dialog').addEventListener('close',()=>{draft=null;field('open').focus({preventScroll:true})})
    field('pick').addEventListener('change',resetSelection)
    field('name').addEventListener('input',sync)
    field('form').addEventListener('submit',review)
    for (const action of ['save','replace','rename','delete','restore']) {
      field(action).addEventListener('click',()=>commit(action))
    }
  }

  return {markup,mount,sync}
})()
