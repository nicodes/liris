const DraftArcs = (() => {
  const methods = {
    three_points:['Three points','start','through','end'],
    end_radius:['Start, end and radius','start','end','radius','center_side','direction'],
    center_endpoints:['Center, start and end','center','start','end','direction'],
    center_angles:['Center, radius and angles','center','radius','start_angle','sweep'],
    center_sweep:['Center, start and sweep','center','start','sweep'],
    center_chord:['Center, start and chord','center','start','chord','direction'],
    ends_sweep:['Start, end and sweep','start','end','sweep'],
    ends_tangent:['Start, end and tangent','start','end','tangent'],
  }
  const fields = {
    start:['Start',[8,0]],through:['Through',[0,8]],end:['End',[-8,0]],center:['Center',[0,0]],
    radius:['Radius',10],start_angle:['Start angle (°)',0],sweep:['Signed sweep (°)',90],
    chord:['Chord length',8],tangent:['Start tangent (°)',90],
    center_side:['Center side',{left:'Left of start → end',right:'Right of start → end'}],
    direction:['Direction',{counterclockwise:'Counterclockwise',clockwise:'Clockwise'}],
  }
  const options = items => Object.entries(items).map(([id,text])=>`<option value="${id}">${text}</option>`).join('')
  const markup = () => `<dialog id="cad-arc-dialog" aria-labelledby="cad-arc-title">
    <header class="cad-panel-title"><h2 id="cad-arc-title">Construct arc</h2><button type="button" data-arc-close>Close</button></header>
    <p data-arc-unit></p>
    <form>
      <fieldset data-arc-fields>
        <legend>Arc inputs</legend>
        <label>Construction method <select name="method">${options(Object.fromEntries(Object.entries(methods).map(([id,[label]])=>[id,label])))}</select></label>
        <div class="cad-pair">
          <label>New entity ID <input name="id" maxlength="48" required></label>
          <label>Target layer <select name="layer" required></select></label>
        </div>
        <div data-arc-method-fields></div>
      </fieldset>
      <div class="cad-form-actions">
        <button type="submit" data-arc-preview>Preview arc</button>
        <button type="button" data-arc-apply disabled>Create reviewed arc</button>
      </div>
    </form>
    <svg role="img" aria-label="Arc geometry preview" data-arc-picture hidden></svg>
    <p data-arc-report hidden></p><p data-arc-status role="status"></p>
  </dialog>`
  let open, sync

  function mount(api) {
    const dialog = document.getElementById('cad-arc-dialog')
    const el = id => dialog.querySelector('[data-arc-' + id + ']')
    const form = dialog.querySelector('form')
    const controls = form.elements
    let session
    const note = text => { el('status').textContent = text }
    const current = s => session === s && dialog.open && api.visible() && api.prefix() === s.prefix
    function invalidate() {
      session.review = null
      el('picture').setAttribute('hidden','')
      el('report').hidden = true
    }
    sync = () => {
      if (!session || !dialog.open) return
      if (!current(session)) { dialog.close(); return }
      if (!session.saving && api.snapshot().revision !== session.revision) session.stale = true
      if (session.stale) {
        invalidate()
        note('The sketch revision changed. Reopen Construct arc for a fresh preview.')
      }
      el('fields').disabled = session.pending || session.stale
      el('close').disabled = session.pending
      el('preview').disabled = session.pending || session.stale
      el('apply').disabled = session.pending || session.stale || !session.review
    }
    function renderMethod() {
      const [, ...names] = methods[controls.method.value]
      const input = (name,label,value) => `<label>${label}<input name="${name}" type="number" step="any" value="${value}" required></label>`
      el('method-fields').innerHTML = names.map(name=>{
        const [label,value] = fields[name]
        if (Array.isArray(value)) return `<div class="cad-pair">${input(name+'X',label+' X',value[0])}${input(name+'Y',label+' Y',value[1])}</div>`
        if (typeof value === 'object') return `<label>${label}<select name="${name}">${options(value)}</select></label>`
        return input(name,label,value)
      }).join('')
    }
    function request() {
      const kind = controls.method.value
      const [, ...names] = methods[kind]
      const construction = {kind}
      for (const name of names) {
        const [,value] = fields[name]
        construction[name] = Array.isArray(value) ? [controls[name+'X'].valueAsNumber,controls[name+'Y'].valueAsNumber]
          : typeof value === 'number' ? controls[name].valueAsNumber : controls[name].value
      }
      return {action:'construct_arc',request:{id:controls.id.value.trim(),layer:controls.layer.value,construction}}
    }
    open = (trigger, layer, id) => {
      const state = api.snapshot()
      if (dialog.open || !state?.sketch) return
      const layers = state.sketch.layers.filter(layer=>layer.visible && !layer.locked)
      if (!layers.length) return
      session = {prefix:api.prefix(),revision:state.revision,trigger}
      controls.method.value = 'three_points'
      controls.layer.replaceChildren(...layers.map(layer=>new Option(layer.name,layer.id)))
      if (layers.some(candidate=>candidate.id === layer)) controls.layer.value = layer
      controls.id.value = id
      el('unit').textContent = `Distances use ${state.sketch.unit}. Angles use degrees from the positive X axis. Positive sweeps turn counterclockwise.`
      renderMethod()
      invalidate()
      note('')
      dialog.showModal()
      sync()
      controls.method.focus()
    }
    form.addEventListener('input',()=>{
      invalidate()
      note('')
      sync()
    })
    controls.method.addEventListener('change',renderMethod)
    form.addEventListener('submit',async event=>{
      event.preventDefault()
      if (el('preview').disabled) return
      const s = session, edit = request()
      invalidate()
      s.pending = true
      sync()
      try {
        const reply = await fetch(s.prefix + '/preview-edit',{method:'POST',headers:{'Content-Type':'application/json'},
          body:JSON.stringify({revision:s.revision,change:{op:'edit_sketch',edit}})})
        if (reply.status === 409) s.stale = true
        const report = await reply.json()
        if (!reply.ok) throw Error(report.error || 'Arc review failed.')
        if (!current(s) || api.snapshot().revision !== s.revision) return
        const [[left,bottom],[right,top]] = report.bounds_mm
        const pad = Math.max(right-left,top-bottom)*0.1
        const svg = el('picture')
        svg.setAttribute('viewBox',`${left-pad} ${-top-pad} ${right-left+2*pad} ${top-bottom+2*pad}`)
        svg.innerHTML = `<g transform="scale(1 -1)">${api.shape(report.geometry,'stroke="currentColor" vector-effect="non-scaling-stroke" stroke-width="2"')}</g>`
        svg.removeAttribute('hidden')
        const point = p=>`(${p.map(n=>Number(n.toPrecision(8))).join(', ')})`
        const direction = report.direction === 'clockwise' ? 'Clockwise' : 'Counterclockwise'
        el('report').textContent = `${direction} arc ${point(report.endpoints[0])} to ${point(report.endpoints[1])}. Radius ${Number(report.radius.toPrecision(8))} ${report.input_unit}.`
        el('report').hidden = false
        s.review = edit
        note('Arc preview ready.')
      } catch(error) {
        if (current(s)) note(error.message)
      } finally {
        s.pending = false
        if (current(s)) sync()
      }
    })
    el('apply').addEventListener('click',async()=>{
      if (el('apply').disabled) return
      const s = session, edit = s.review
      s.pending = s.saving = true
      sync()
      try {
        if (await api.commit(edit,s.revision,message=>{if (current(s)) note(message)})) {
          if (!current(s)) return
          dialog.close()
          api.created(edit.request.id)
        } else if (current(s)) invalidate()
      } finally {
        s.pending = s.saving = false
        if (current(s)) sync()
      }
    })
    el('close').addEventListener('click',()=>dialog.close())
    dialog.addEventListener('cancel',event=>{if (session?.pending) event.preventDefault()})
    dialog.addEventListener('close',()=>{
      session?.trigger.focus()
      session = undefined
    })
  }
  return {markup,mount,open:(...args)=>open(...args),sync:()=>sync?.()}
})()
