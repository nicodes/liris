const FontLabelsStudio=(()=>{
  const node=id=>document.getElementById('font-labels-'+id)
  let hooks, session

  function markup() {
    return `<dialog id="font-labels-dialog" aria-labelledby="font-labels-title">
      <header class="font-collection-header"><h2 id="font-labels-title">Family tags and filters</h2><button type="button" id="font-labels-close">Close</button></header>
      <div class="font-labels-body">
        <form id="font-labels-family-form">
          <label>Font family<select id="font-labels-family"></select></label>
          <label>Family tags, one per line<textarea id="font-labels-tags" rows="2" maxlength="2400"></textarea></label>
          <label class="font-labels-check"><input id="font-labels-favorite" type="checkbox"> Favorite family</label>
          <button type="submit" id="font-labels-save-family">Save family labels</button>
        </form>
        <form id="font-labels-filter-form">
          <label>Smart filter to edit<select id="font-labels-filter"></select></label>
          <label>Filter name<input id="font-labels-name" type="text" maxlength="160"></label>
          <label>Filter tags, one per line<textarea id="font-labels-filter-tags" rows="2" maxlength="2400"></textarea></label>
          <div class="font-labels-match">
            <label>Match tags<select id="font-labels-match"><option value="all">All tags</option><option value="any">Any tag</option></select></label>
            <label>Favorite status<select id="font-labels-require"><option value="">Either</option><option value="true">Favorite</option><option value="false">Unstarred</option></select></label>
          </div>
          <div class="font-collection-actions"><button type="submit" id="font-labels-save-filter">Save smart filter</button>
            <button type="button" id="font-labels-remove-filter" hidden>Remove filter</button></div>
        </form>
        <label>Show families<select id="font-labels-view"></select></label>
        <ul id="font-labels-results" aria-label="Matching font families"></ul>
      </div>
      <p id="font-labels-status" role="status"></p>
      <button type="button" id="font-labels-review" hidden>Review latest fonts</button>
    </dialog>`
  }

  function options(element, entries, selected) {
    const key=JSON.stringify(entries)
    if (key!==element.dataset.options) {
      element.replaceChildren(...entries.map(([id,name])=>new Option(name,id)))
      element.dataset.options=key
    }
    element.value=selected
  }

  const familyKey=entry=>JSON.stringify([entry.family,entry.identity])
  const currentFamily=()=>session?.catalog?.families.find(row=>familyKey(row)===session.family)
  const currentFilter=()=>session?.catalog?.filters.find(row=>row.id===session.filter)

  function familyFields() {
    const row=currentFamily()
    node('tags').value=row?.tags.join('\n') ?? ''
    node('favorite').checked=row?.favorite ?? false
  }

  function filterFields() {
    const row=currentFilter()
    node('name').value=row?.name ?? ''
    node('filter-tags').value=row?.tags.join('\n') ?? ''
    node('match').value=row?.tag_match ?? 'all'
    node('require').value=row?.favorite===undefined?'':String(row.favorite)
  }

  function sync() {
    if (!hooks) return
    const {active,project,revision}=hooks.context()
    node('link').hidden=!active
    if (!session) return
    if (!active || project!==session.project) {
      node('dialog').close()
      return
    }
    const stale=session.revision!==revision
    const blocked=session.pending||stale||!session.catalog
    const rows=session.catalog?.families ?? [], filters=session.catalog?.filters ?? []
    const entries=rows.map(row=>[familyKey(row),row.family+(row.identity?' · '+row.identity.slice(0,8):'')])
    if (session.family && !currentFamily()) entries.push([session.family,'Unavailable family'])
    options(node('family'),entries,session.family)
    options(node('filter'),[['','New smart filter'],...filters.map(row=>[row.id,row.name])],session.filter)
    options(node('view'),[['','All project families'],['@favorites','Favorites'],...filters.map(row=>[row.id,row.name])],session.view)
    for (const id of ['family','filter','view','name','filter-tags','match','require']) node(id).disabled=blocked
    for (const id of ['tags','favorite','save-family']) node(id).disabled=blocked||!currentFamily()
    node('save-filter').disabled=blocked
    node('remove-filter').hidden=!currentFilter()
    node('remove-filter').disabled=blocked
    node('review').hidden=!stale
    node('review').disabled=Boolean(session.pending)
    node('close').disabled=session.pending==='save'
    node('status').textContent=stale?'The project changed. Review the latest fonts before saving.':session.message
  }

  function showRows(rows) {
    const labels=rows.map(row=>row.family+' · '+row.faces.map(face=>face.style).join(', ')+(row.favorite?' · Favorite':'')+(row.tags.length?' · '+row.tags.join(', '):''))
    node('results').replaceChildren(...(labels.length?labels:['No matching font families']).map(label=>{
      const item=document.createElement('li')
      item.textContent=label
      return item
    }))
  }

  async function load(preserve=false,refresh=false) {
    const state=session
    if (!state || state.pending) return
    state.pending='read'
    state.message='Reading project fonts…'
    sync()
    try {
      if (refresh) await hooks.refresh()
      const {revision,project}=hooks.context()
      const catalog=await hooks.read(state.project,revision,'')
      if (session!==state || project!==state.project || revision!==hooks.context().revision) return
      state.revision=revision
      state.catalog=catalog
      if (!preserve || !state.family) state.family=catalog.families.length?familyKey(catalog.families[0]):''
      if (!preserve || !catalog.filters.some(row=>state.filter===row.id)) {
        state.filter=''
        filterFields()
      }
      if (!preserve) familyFields()
      if (state.view!=='@favorites' && !catalog.filters.some(row=>row.id===state.view)) state.view=''
      const listing=state.view?await hooks.read(state.project,revision,state.view):catalog
      if (session!==state || revision!==hooks.context().revision) return
      showRows(listing.families)
      state.message=preserve?'Latest fonts reviewed. Check your draft before saving.':listing.families.length+' matching font families.'
    } catch(error) {
      if (session===state) {
        state.message=error.message
        await hooks.refresh().catch(()=>{})
      }
    } finally {
      state.pending=null
      sync()
    }
  }

  function tagLines(field) {
    return node(field).value.split(/\r?\n/).map(value=>value.trim()).filter(Boolean)
  }

  async function save(edit,section) {
    const state=session
    if (state.pending || state.revision!==hooks.context().revision) return
    state.pending='save'
    state.message='Saving project font labels…'
    sync()
    let issue, saved=false
    try {
      saved=await hooks.apply(edit,state.revision,error=>{issue=error})
      if (session!==state) return
      if (saved) {
        state.dirty.delete(section)
        if (section==='filter') {
          state.filter=edit.action==='save_filter'?edit.id:''
          if (edit.action==='save_filter') state.view=edit.id
          filterFields()
        }
      } else state.message=issue||'The font metadata could not be saved.'
    } finally {
      state.pending=null
      sync()
    }
    if (saved && session===state) {
      const familyDraft=state.dirty.has('family'), filterDraft=state.dirty.has('filter')
      await load(true)
      if (!familyDraft) familyFields()
      if (!filterDraft) filterFields()
      state.message='Project font changes saved.'
      sync()
    }
  }

  function setup(options) {
    hooks=options
    const dialog=node('dialog')
    node('open').onclick=()=>{
      if (session || !hooks.context().active) return
      const {project,revision}=hooks.context()
      session={project,revision,family:'',filter:'',view:'',message:'',dirty:new Set()}
      dialog.showModal()
      node('close').focus()
      load()
    }
    const close=()=>{if (session && !session.pending && (!session.dirty.size || window.confirm('Discard unsaved font label changes?'))) dialog.close()}
    node('close').onclick=close
    dialog.addEventListener('cancel',event=>{event.preventDefault();close()})
    dialog.addEventListener('close',()=>{session=undefined;node('open').focus()})
    node('review').onclick=()=>load(true,true)
    node('family').onchange=()=>{
      if (session.dirty.has('family') && !window.confirm('Discard unsaved family labels?')) {sync();return}
      session.family=node('family').value
      session.dirty.delete('family')
      familyFields()
      sync()
    }
    node('filter').onchange=()=>{
      if (session.dirty.has('filter') && !window.confirm('Discard the unsaved filter?')) {sync();return}
      session.filter=node('filter').value
      session.dirty.delete('filter')
      filterFields()
      sync()
    }
    for (const id of ['tags','favorite','name','filter-tags','match','require']) {
      node(id).addEventListener('input',()=>session?.dirty.add(['tags','favorite'].includes(id)?'family':'filter'))
    }
    node('view').onchange=()=>{session.view=node('view').value;load(true)}
    node('family-form').onsubmit=event=>{
      event.preventDefault()
      const font=currentFamily()?.faces[0]?.font
      if (font) save({action:'set_family',font,tags:tagLines('tags'),favorite:node('favorite').checked},'family')
    }
    node('filter-form').onsubmit=event=>{
      event.preventDefault()
      let id=session.filter, index=1
      while (!id) {
        const candidate='font-filter-'+index++
        if (!session.catalog.filters.some(row=>row.id===candidate)) id=candidate
      }
      const require=node('require').value
      save({action:'save_filter',id,name:node('name').value.trim(),tags:tagLines('filter-tags'),
        tag_match:node('match').value,...(require?{favorite:require==='true'}:{})},'filter')
    }
    node('remove-filter').onclick=()=>{if(currentFilter())save({action:'remove_filter',id:session.filter},'filter')}
  }

  return {markup,setup,sync,dirty:()=>Boolean(session?.dirty.size)}
})()
