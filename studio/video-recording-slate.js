/* global doc, projectPrefix, reloadState, jsonReply */
const RecordingSlate = (() => {
  const fields = [
    ['scene','Scene'], ['take','Take'], ['shot','Shot'], ['camera_angle','Camera angle'],
    ['description','Description'], ['log_note','Log note'],
  ]
  const el = name => document.getElementById('recording-slate-' + name)
  const value = (slate,key) => slate?.[key] ?? ''
  const identity = item => item && [item.id,item.sha256,item.byte_length].join('/')
  const recordings = () => doc?.recordings ?? []
  const source = id => recordings().find(item=>item.id===id)
  let project, active, blocked, searchPending, choose, searchGeneration=0
  const drafts = new Map()

  function markup() {
    return `<details id="recording-slate-panel" class="recording-slate">
      <summary>Source slate</summary>
      <p>Logging follows the linked recording across its uses. Clip names and trims stay separate.</p>
      <form id="recording-slate-search-form" class="recording-slate-search">
        <label>Find recording logs<input id="recording-slate-query" type="search" maxlength="256" autocomplete="off"></label>
        <button type="submit">Find sources</button>
      </form>
      <p id="recording-slate-search-status" role="status"></p>
      <ul id="recording-slate-results" aria-label="Matching sources" hidden></ul>
      <form id="recording-slate-form">
        <p id="recording-slate-source" aria-live="polite"></p>
        <fieldset id="recording-slate-fields" class="recording-slate-fields">
          <legend>Selected recording log</legend>
          ${fields.map(([key,title],index)=>index<4
            ? `<label>${title}<input name="${key}" type="text" maxlength="128" autocomplete="off"></label>`
            : `<label>${title}<textarea name="${key}" maxlength="1024" rows="2"></textarea></label>`).join('')}
        </fieldset>
        <div class="video-recordings-actions">
          <button type="submit" id="recording-slate-preview">Review slate change</button>
          <button type="button" id="recording-slate-latest" hidden>Review latest saved fields</button>
          <button type="button" id="recording-slate-discard">Discard draft</button>
        </div>
      </form>
      <p id="recording-slate-status" role="status"></p>
      <section id="recording-slate-review" aria-labelledby="recording-slate-heading" hidden>
        <h3 id="recording-slate-heading" tabindex="-1">Review source slate</h3>
        <div id="recording-slate-diff"></div>
        <p id="recording-slate-uses"></p>
        <button type="button" id="recording-slate-apply">Apply reviewed slate</button>
      </section>
    </details>`
  }

  function label(id) {
    const slate = source(id)?.slate
    return [slate?.scene && `Scene ${slate.scene}`, slate?.shot && `Shot ${slate.shot}`,
      slate?.take && `Take ${slate.take}`, slate?.camera_angle].filter(Boolean).join(' · ')
  }

  function searchText(id) {
    const slate = source(id)?.slate
    return fields.map(([key])=>value(slate,key)).join(' ')
  }

  function fresh(item) {
    return {id:item.id, identity:identity(item), revision:doc.revision, before:item.slate ?? {},
      patch:{}, review:null, status:''}
  }

  function populate(session) {
    const form = el('form')
    for (const [key] of fields) form.elements[key].value =
      session?.patch[key] ?? value(session?.before,key)
  }

  function sync(item, busy) {
    blocked = busy
    if (project !== projectPrefix) {
      drafts.clear()
      active = null
      project = projectPrefix
      ++searchGeneration
      searchPending = false
      el('query').value = ''
      el('results').replaceChildren()
      el('results').hidden = true
      el('search-status').textContent = ''
    }
    let session = drafts.get(item?.id)
    if (item && (!session || session.identity !== identity(item)
        || session.revision !== doc.revision && !session.working && !Object.keys(session.patch).length)) {
      session = fresh(item)
      drafts.set(item.id,session)
    }
    if (active !== session) {
      if (active) active.review = null
      active = session
      if (active) active.review = null
      populate(session)
    }
    el('source').textContent = item ? `Recording ${item.id}` : 'Choose a linked recording to edit its log.'
    paint()
  }

  function paint() {
    const session = active
    const busy = blocked || Boolean(session?.working)
    const dirty = Boolean(Object.keys(session?.patch ?? {}).length)
    const stale = Boolean(session && session.revision !== doc.revision || session?.conflict)
    if (stale && session) session.review = null
    el('fields').disabled = !session || busy
    el('preview').disabled = !dirty || busy || stale
    el('latest').hidden = !stale || !dirty
    el('latest').disabled = busy
    el('discard').disabled = !dirty || busy
    el('review').hidden = !session?.review
    el('apply').disabled = !session?.review || busy || stale
    el('status').textContent = stale && dirty
      ? 'The project changed. Review the latest saved fields before applying your draft.'
      : (session?.status ?? '')
  }

  async function ask(prefix, revision, operation) {
    const response = await fetch(prefix + '/recording-slate?' + new URLSearchParams({revision}), {
      method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify(operation),
    })
    if (response.status===409) {
      const error = Error('The project changed during review.')
      error.stale = true
      throw error
    }
    return jsonReply(response)
  }

  function showReview(preview) {
    const rows = fields.flatMap(([key,title])=>{
      const before=value(preview.before,key), after=value(preview.after,key)
      if (before===after) return []
      const card=document.createElement('section')
      const heading=document.createElement('h4')
      heading.textContent=title
      card.append(heading)
      for (const [label,text] of [['Before',before],['After',after]]) {
        const row=document.createElement('p')
        const name=document.createElement('strong')
        const body=document.createElement('span')
        name.textContent=label
        body.textContent=text || 'Empty'
        row.append(name,body)
        card.append(row)
      }
      return [card]
    })
    el('diff').replaceChildren(...rows)
    const counts = new Map()
    for (const use of preview.uses) counts.set(use.scope,(counts.get(use.scope) ?? 0)+1)
    const uses = [
      ['draft_choice','draft choices'],['program_shot','program shots'],
      ['draft_protected_moment','draft protected moments'],['program_protected_moment','program protected moments'],
    ].flatMap(([scope,title])=>counts.has(scope) ? [`${counts.get(scope)} ${title}`] : [])
    el('uses').textContent = uses.length ? uses.join(' · ') : 'No saved Episode references.'
  }

  async function submit(action) {
    const session = active
    if (!session || session.working || blocked || session.revision !== doc.revision || session.conflict) return
    if (action==='apply' && !session.review) return
    const prefix = project
    const operation = {action,id:session.id,patch:{...session.patch}}
    if (action==='apply') operation.plan = session.review.plan
    session.working = true
    session.status = action==='preview' ? 'Reviewing source fields…' : 'Saving source fields…'
    paint()
    try {
      const result = await ask(prefix,session.revision,operation)
      if (prefix!==projectPrefix || drafts.get(session.id)!==session) return
      if (action==='preview') {
        if (session.revision!==doc.revision || session!==active) return
        session.review = result
        session.status = 'Review the saved and proposed values before applying.'
        if (session===active) showReview(result)
      } else {
        session.before = result.slate
        session.patch = {}
        session.review = null
        session.revision = result.revision
        session.status = 'Source slate saved. Undo restores the previous fields.'
        await reloadState()
      }
    } catch (error) {
      session.review = null
      session.conflict = Boolean(error.stale)
      session.status = error.message
      if (error.stale && prefix===projectPrefix) {
        try { await reloadState() } catch { /* Keep the draft available for another review. */ }
      }
    } finally {
      session.working = false
      if (session===active) {
        paint()
        if (action==='preview' && session.review) el('heading').focus()
      }
    }
  }

  async function reviewLatest() {
    const session = active
    if (!session || session.working || blocked) return
    session.working = true
    paint()
    try {
      await reloadState()
      if (session!==active || project!==projectPrefix) return
      const item = source(session.id)
      if (identity(item)!==session.identity) return
      const changed = fields.filter(([key])=>key in session.patch
        && value(item.slate,key)!==value(session.before,key)).map(([,title])=>title)
      session.before = item.slate ?? {}
      session.revision = doc.revision
      session.conflict = false
      session.review = null
      for (const key of Object.keys(session.patch)) {
        if (session.patch[key]===value(session.before,key)) delete session.patch[key]
      }
      session.status = changed.length
        ? `Saved value changed for ${changed.join(', ')}. Review your draft against the latest values.`
        : 'Draft kept. Review the change against the latest saved fields.'
      populate(session)
    } catch (error) {
      session.status = error.message
    } finally {
      session.working = false
      if (session===active) {
        paint()
        if (!el('preview').disabled) el('preview').focus()
      }
    }
  }

  async function search() {
    if (searchPending) return
    const query = el('query').value.trim()
    const prefix = project
    const ticket = ++searchGeneration
    searchPending = true
    el('search-status').textContent = 'Finding sources…'
    try {
      const found = await ask(prefix,doc.revision,{action:'read',query:query || null})
      if (ticket!==searchGeneration || prefix!==projectPrefix) return
      const results = found.sources
      const items = results.slice(0,24).map(item=>{
        const row = document.createElement('li')
        const control = document.createElement('button')
        control.type = 'button'
        control.textContent = [item.id,label(item.id)].filter(Boolean).join(' · ')
        control.addEventListener('click',()=>choose(item.id))
        row.append(control)
        return row
      })
      el('results').replaceChildren(...items)
      el('results').hidden = !items.length
      el('search-status').textContent = results.length > items.length
        ? `Showing ${items.length} of ${results.length} sources. Refine the search for more specific results.`
        : `${results.length} matching ${results.length===1?'source':'sources'}.`
    } catch (error) {
      if (ticket===searchGeneration) el('search-status').textContent = error.message
    } finally {
      if (ticket===searchGeneration) searchPending = false
    }
  }

  function mount(select) {
    choose = select
    el('search-form').addEventListener('submit',event=>{event.preventDefault();search()})
    el('form').addEventListener('submit',event=>{event.preventDefault();submit('preview')})
    el('form').addEventListener('input',event=>{
      if (!active || !event.target.name) return
      const key = event.target.name
      if (event.target.value===value(active.before,key)) delete active.patch[key]
      else active.patch[key] = event.target.value
      active.review=null
      active.status=''
      paint()
    })
    el('apply').addEventListener('click',()=>submit('apply'))
    el('latest').addEventListener('click',reviewLatest)
    el('discard').addEventListener('click',()=>{
      const item=source(active?.id)
      if (!item) return
      drafts.set(item.id,fresh(item))
      sync(item,blocked)
      active.status='Draft discarded.'
      paint()
    })
  }

  function close() {
    ++searchGeneration
    searchPending = false
    for (const draft of drafts.values()) draft.review = null
    active = null
  }

  return {markup,mount,sync,close,label,searchText}
})()
