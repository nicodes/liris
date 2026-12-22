const SheetSparklines = (() => {
  const field = id => document.querySelector('#sheet-sparkline-' + id)
  const names = {line:'Line',column:'Column',win_loss:'Win/loss'}
  let host, session

  function markup() {
    return `<dialog id="sheet-sparkline-dialog" aria-labelledby="sheet-sparkline-title">
      <form id="sheet-sparkline-form">
        <h2 id="sheet-sparkline-title">Cell sparklines</h2>
        <p>Link an empty cell to a row or column. The chart follows its calculated values. Blank, text and error cells leave gaps. Hidden rows are omitted. XLSX uses the receiving app’s default theme accent.</p>
        <fieldset id="sheet-sparkline-fields">
          <legend>Chart settings</legend>
          <label>Existing sparkline<select id="sheet-sparkline-existing"><option value="">New sparkline</option></select></label>
          <label>Destination cell<input id="sheet-sparkline-cell" type="text" maxlength="10" placeholder="E1" spellcheck="false" autocomplete="off"></label>
          <label>Source range<input id="sheet-sparkline-range" type="text" maxlength="22" placeholder="A1:D1" spellcheck="false" autocomplete="off"></label>
          <label>Chart type<select id="sheet-sparkline-kind"><option value="line">Line</option><option value="column">Column</option><option value="win_loss">Win/loss</option></select></label>
          <label class="sheet-sparkline-check"><input id="sheet-sparkline-markers" type="checkbox"> Show line markers</label>
        </fieldset>
        <div class="cluster">
          <button type="submit" id="sheet-sparkline-preview">Review sparkline</button>
          <button type="button" id="sheet-sparkline-remove">Review removal</button>
        </div>
        <p id="sheet-sparkline-status" role="status"></p>
        <section id="sheet-sparkline-proof" aria-label="Sparkline comparison" hidden>
          <div><h3>Before</h3><div id="sheet-sparkline-before"></div></div>
          <div><h3>After</h3><div id="sheet-sparkline-after"></div></div>
        </section>
        <details id="sheet-sparkline-samples" hidden>
          <summary>Calculated source samples</summary>
          <ol id="sheet-sparkline-values"></ol>
        </details>
        <div class="cluster">
          <button type="button" id="sheet-sparkline-apply" class="cta" disabled>Apply reviewed edit</button>
          <button type="button" id="sheet-sparkline-close">Close</button>
        </div>
      </form>
    </dialog>`
  }

  function graphic(chart) {
    if (!chart) return ''
    const {points,bars,baseline}=chart.geometry
    let path='', last=null
    const dots=[]
    for (const [index,point] of points.entries()) {
      if (!point) { last=null; continue }
      path+=`${last?'L':'M'}${point[0]} ${point[1]} `
      if (chart.definition.markers || (!last && !points[index+1])) {
        dots.push(`<circle cx="${point[0]}" cy="${point[1]}" r="18"/>`)
      }
      last=point
    }
    const axis=baseline===null ? '' : `<path d="M20 ${baseline}H980" class="sheet-sparkline-axis"/>`
    return `<svg class="sheet-sparkline" viewBox="0 0 1000 240" preserveAspectRatio="none" aria-hidden="true">${axis}${path ? `<path class="sheet-sparkline-line" d="${path}"/>` : ''}${dots.join('')}${bars.map(([x,y,w,h])=>`<rect x="${x}" y="${y}" width="${w}" height="${h}"/>`).join('')}</svg>`
  }

  function summary(chart) {
    if (!chart) return ''
    const count=chart.samples.filter(sample=>sample.value!==null && !sample.hidden).length
    return `${names[chart.definition.kind]} sparkline from ${chart.definition.range}, ${count} visible numbers`
  }

  function active() {
    return host.visible() ? host.snapshot() : null
  }

  function own(state, target) {
    return state?.sheet?.id===target.sheet && state.project===target.project
  }

  function refresh() {
    const state=active()
    field('open').disabled=!state?.sheet || host.working()
    if (!session) return
    if (!own(state,session)) {
      field('dialog').close()
      return
    }
    if (state.revision!==session.revision && !session.saving) session.stale=true
    const disabled=session.pending || session.stale || host.working()
    field('fields').disabled=disabled
    field('markers').disabled=field('kind').value!=='line'
    const cell=field('cell').value.trim().toUpperCase()
    field('preview').disabled=disabled || !cell || !field('range').value.trim()
    field('remove').disabled=disabled || !state.sheet.sparklines?.[cell]
    field('apply').disabled=disabled || !session.review
    if (session.stale) field('status').textContent='The worksheet changed. Close and reopen Cell sparklines to review the current revision.'
  }

  function populate(cell = '') {
    const {sheet,range,address}=active()
    const charts=sheet.sparklines ?? {}
    field('existing').replaceChildren(new Option('New sparkline',''),
      ...Object.keys(charts).map(key=>new Option(key,key)))
    field('existing').value=charts[cell]?cell:''
    load(charts[cell], cell || address, range)
  }

  function load(chart, cell, source) {
    field('cell').value=cell
    field('range').value=chart?.definition.range ?? (source.includes(':') ? source : '')
    field('kind').value=chart?.definition.kind ?? 'line'
    field('markers').checked=chart?.definition.markers ?? false
    invalidate()
  }

  function open() {
    const state=active()
    if (!state?.sheet || session) return
    session={project:state.project,sheet:state.sheet.id,revision:state.revision}
    populate(state.sheet.sparklines?.[state.address] ? state.address : '')
    if (state.range.includes(':') && !field('existing').value) field('cell').value=''
    refresh()
    field('dialog').showModal()
    field('cell').focus()
  }

  function invalidate() {
    if (!session) return
    session.review=null
    field('proof').hidden=field('samples').hidden=true
    field('status').textContent=''
    refresh()
  }

  function showProof(result) {
    const before=Object.values(result.before)[0]
    const after=Object.values(result.after)[0]
    for (const [id,chart] of [['before',before],['after',after]]) {
      const text=document.createElement('p')
      text.textContent=summary(chart) || 'No sparkline'
      field(id).innerHTML=graphic(chart)
      field(id).append(text)
    }
    const samples=(after ?? before)?.samples ?? []
    field('values').replaceChildren(...samples.map(sample=>{
      const li=document.createElement('li')
      li.textContent=`${sample.cell} · ${sample.error ?? sample.value ?? 'Gap'}${sample.hidden?' · Hidden row':''}`
      return li
    }))
    field('proof').hidden=false
    field('samples').hidden=!samples.length
  }

  async function review(remove = false) {
    const target=session, state=active()
    if (!target || !own(state,target) || field(remove?'remove':'preview').disabled) return
    invalidate()
    const cell=field('cell').value.trim(), kind=field('kind').value
    const edit=remove ? {action:'remove',cells:[cell]} : {
      action:'set',charts:[{cell,range:field('range').value.trim(),kind,markers:kind==='line' && field('markers').checked}],
    }
    const change={op:'sparkline',sheet:target.sheet,edit}
    target.pending=true
    field('status').textContent='Reviewing calculated samples…'
    refresh()
    try {
      const result=await host.preview(target.project,target.revision,change)
      const current=active()
      if (session!==target || !own(current,target) || current.revision!==target.revision || result.revision!==target.revision) return
      if (result.changed) {
        target.review=change
        showProof(result)
      }
      field('status').textContent=result.changed
        ? 'Review complete. Apply to save this edit.'
        : 'This sparkline already matches those settings.'
    } catch (error) {
      if (session===target) field('status').textContent=error.message
    } finally {
      target.pending=false
      if (session===target) refresh()
    }
  }

  async function applyReview() {
    const target=session
    if (!target || field('apply').disabled) return
    const change=target.review
    target.pending=target.saving=true
    field('status').textContent='Saving reviewed sparkline…'
    refresh()
    try {
      const saved=await host.commit(change,target.revision)
      const next=active()
      if (session!==target || !own(next,target)) return
      if (!saved) {
        field('status').textContent=host.error() || 'The reviewed edit could not be saved.'
        return
      }
      target.revision=next.revision
      const removed=change.edit.action==='remove'
      const cell=field('cell').value.trim().replaceAll('$','').toUpperCase()
      populate(removed?'':cell)
      field('status').textContent=removed?'Sparkline removed.':'Sparkline saved.'
    } finally {
      target.pending=target.saving=false
      if (session===target) refresh()
    }
  }

  function mount(context) {
    host=context
    field('open').addEventListener('click',open)
    field('form').addEventListener('submit',event=>{event.preventDefault(); review()})
    field('remove').addEventListener('click',()=>review(true))
    field('apply').addEventListener('click',applyReview)
    field('close').addEventListener('click',()=>field('dialog').close())
    field('dialog').addEventListener('close',()=>{
      session=null
      if (host.visible()) field('open').focus({preventScroll:true})
    })
    field('existing').addEventListener('change',()=>{
      const state=active(), cell=field('existing').value
      if (state && session && !session.stale) load(state.sheet.sparklines?.[cell],cell || state.address,state.range)
    })
    for (const id of ['cell','range','kind','markers']) field(id).addEventListener('input',invalidate)
  }

  return {markup,mount,refresh,graphic,summary}
})()
