const DrawColorEdits=(()=>{
  const q=name=>document.getElementById('draw-colors-'+name)
  const markup=()=>`
    <dialog id="draw-colors-dialog" aria-labelledby="draw-colors-title">
      <header class="line between"><h2 id="draw-colors-title">Edit colors</h2>
        <button id="draw-colors-close" type="button">Close</button></header>
      <p id="draw-colors-targets"></p>
      <form id="draw-colors-form">
        <label>Operation<select id="draw-colors-operation">
          <option value="invert">Invert</option>
          <option value="grayscale">Grayscale</option>
          <option value="saturate">Change saturation</option>
          <option value="balance">Adjust RGB balance</option>
          <option value="blend">Blend fills</option>
        </select></label>
        <fieldset id="draw-colors-balance" hidden>
          <legend>Channel adjustment (%)</legend>
          <div class="draw-colors-channels">
            ${['Red','Green','Blue'].map(name=>`<label>${name}<input id="draw-colors-${name.toLowerCase()}" type="number" min="-100" max="100" step="any" value="0" required></label>`).join('')}
          </div>
        </fieldset>
        <label id="draw-colors-intensity-label" hidden>Saturation adjustment (%)
          <input id="draw-colors-intensity" type="number" min="-100" max="100" step="any" value="0" required>
        </label>
        <div id="draw-colors-blend-options" hidden>
          <label>Blend direction<select id="draw-colors-direction">
            <option value="front-to-back">Front to back</option>
            <option value="horizontal">Left to right</option>
            <option value="vertical">Top to bottom</option>
          </select></label>
          <label><input id="draw-colors-expand-groups" type="checkbox"> Include group contents</label>
          <p>Choose at least three solid-filled objects. The endpoint fills stay in place and intermediate colors follow the order, regardless of spacing.</p>
        </div>
        <div id="draw-colors-paints" class="cluster">
          <label><input id="draw-colors-fill" type="checkbox" checked> Fill</label>
          <label><input id="draw-colors-stroke" type="checkbox" checked> Stroke</label>
        </div>
        <div class="cluster">
          <button id="draw-colors-preview" type="submit">Preview colors</button>
          <button id="draw-colors-apply" type="button" class="cta" disabled>Apply reviewed colors</button>
          <button id="draw-colors-reload" type="button">Reload saved revision</button>
        </div>
      </form>
      <p id="draw-colors-status" role="status"></p>
      <ul id="draw-colors-review" aria-label="Paint changes and exclusions" hidden></ul>
    </dialog>`
  const reasons={
    'empty-paint':'No visible paint','linked-color':'Linked color','unsupported-object':'Unsupported object',
    'special-appearance':'Special appearance','unsupported-paint':'Unsupported paint','live-blend':'Live blend',
    'hidden_ancestor':'Hidden group','clip_mask':'Clipping path','hidden-group':'Hidden group',
    'clip-group':'Clipped group','layout-frame':'Layout frame','component':'Linked component',
    'compound':'Live compound','group':'Select Include group contents to expand',
  }
  let openDialog
  function mount({scope,request,reload,apply}) {
    const dialog=q('dialog'), form=q('form'), save=q('apply')
    let session, review, generation=0, opener
    const status=text=>{q('status').textContent=text}
    const live=active=>active && session===active && dialog.open && scope()?.prefix===active.prefix
    const fresh=active=>live(active) && scope()?.revision===active.revision
    function invalidate() {
      ++generation
      save.disabled=true
      review=undefined
      q('review').hidden=true
      q('review').replaceChildren()
    }
    const adjust=['red','green','blue']
    function fields() {
      const mode=q('operation').value
      q('balance').hidden=q('balance').disabled=mode!=='balance'
      q('blend-options').hidden=q('direction').disabled=q('expand-groups').disabled=mode!=='blend'
      q('paints').hidden=mode==='blend'
      q('intensity-label').hidden=q('intensity').disabled=mode!=='saturate'
    }
    function swatch(value) {
      const chip=document.createElement('span')
      if (/^#[0-9a-f]{3}([0-9a-f]{3})?$/i.test(value)) {
        const paint=document.createElement('i')
        paint.style.backgroundColor=value
        paint.setAttribute('aria-hidden','true')
        chip.append(paint)
      }
      chip.append(value)
      return chip
    }
    function present(rows, blend, groups) {
      const list=q('review')
      const positions=new Map((blend?.ordered ?? []).map((row,index)=>[row.id,index+1]))
      const ordered=blend ? [...rows].sort((a,b)=>(positions.get(a.id)??Number.MAX_SAFE_INTEGER)-(positions.get(b.id)??Number.MAX_SAFE_INTEGER)) : rows
      list.replaceChildren(...ordered.map(row=>{
        const item=document.createElement('li')
        const name=document.createElement('strong')
        const rank=positions.get(row.id)
        const endpoint=rank===1 || rank===positions.size
        name.textContent=rank ? `${rank}. ${row.id} · ${endpoint?'endpoint fill':row.paint}` : `${row.id} · ${row.paint}`
        item.append(name)
        if (row.before && row.after) {
          const colors=document.createElement('div')
          colors.className='cluster'
          colors.append(swatch(row.before), '→', swatch(row.after))
          item.append(colors)
        } else item.append(document.createTextNode(reasons[row.status] || row.status))
        return item
      }))
      for (const group of groups ?? []) {
        const row=document.createElement('li')
        const name=document.createElement('strong')
        name.textContent=`${group.id} · ${group.requested?'selected group':'nested group'}`
        row.append(name)
        row.append(group.status==='expanded'?'Contents included in review':reasons[group.status] || group.status)
        list.append(row)
      }
      list.hidden=false
    }
    openDialog=control=>{
      const active=scope()
      if (!active?.ids.length || dialog.open) return
      opener=control
      session={...active,ids:[...active.ids]}
      form.reset()
      fields()
      invalidate()
      status('')
      q('targets').textContent=active.ids.join(', ')
      dialog.showModal()
      q('operation').focus()
    }
    q('close').onclick=()=>dialog.close()
    dialog.addEventListener('close',()=>{
      session=undefined
      invalidate()
      if (opener?.isConnected) opener.focus()
      else document.querySelector('[data-action="draw-color-edits"]')?.focus()
    })
    form.addEventListener('input',()=>{
      fields()
      invalidate()
      status('')
    })
    q('reload').onclick=async()=>{
      const active=session
      if (!live(active) || active.busy) return
      invalidate()
      try {
        await reload()
        if (live(active)) {
          active.revision=scope().revision
          status(`Loaded revision ${active.revision}. Preview again.`)
        }
      } catch(error) {if (live(active)) status(error.message)}
    }
    form.onsubmit=async event=>{
      event.preventDefault()
      const active=session
      invalidate()
      if (!fresh(active) || active.busy) {status('Reload the saved revision to preview.');return}
      const operation={kind:q('operation').value}
      if (operation.kind==='balance') for (const key of adjust) operation[key]=q(key).valueAsNumber
      if (operation.kind==='saturate') operation.intensity=q('intensity').valueAsNumber
      const blend=operation.kind==='blend'
      if (blend) {
        operation.direction=q('direction').value
        if (q('expand-groups').checked) operation.expand_groups=true
      }
      const change={op:'edit_draw_colors',edit:{ids:active.ids,fill:blend||q('fill').checked,
        stroke:!blend&&q('stroke').checked,operation}}
      const ticket=generation
      status('Reviewing saved colors…')
      try {
        const result=await request(active.prefix+'/preview-edit',{
          method:'POST',headers:{'Content-Type':'application/json'},
          body:JSON.stringify({revision:active.revision,change}),
        })
        if (!live(active) || ticket!==generation) return
        if (!fresh(active) || result.revision!==active.revision) {status('The project changed. Reload the saved revision.');return}
        present(result.rows,result.blend,result.expanded_groups)
        status(result.changed_paints ? `${result.changed_paints} paint changes ready to apply.` :
          result.blend?.reason || 'No eligible paints would change.')
        if (result.changed_paints) {
          review=change
          save.disabled=false
        }
      } catch(error) {if (live(active) && ticket===generation) status(error.message)}
    }
    save.onclick=async()=>{
      const active=session, change=review
      invalidate()
      if (!fresh(active) || !change || active.busy) {status('The project changed. Reload and preview again.');return}
      active.busy=true
      try {
        const saved=await apply([change],active.revision,message=>{if (live(active)) status(message)})
        if (saved && live(active)) {
          active.revision=scope().revision
          status('Colors applied. Undo restores the previous paints.')
        }
      } catch(error) {if (live(active)) status(error.message)}
      finally {active.busy=false}
    }
  }
  return {markup,mount,open:control=>openDialog?.(control)}
})()
