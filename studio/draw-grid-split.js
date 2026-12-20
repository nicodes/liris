/* global $, apply, busy, doc, displayedLayer, drag, focusControl, itemLocked, jsonReply, layers, mode, nodeTitle, pen, projectPrefix, reloadState, svgEl */
const DrawSplitGrid = (() => {
  const el = id => $('#split-grid-' + id)
  let session

  function markup() {
    return `<dialog id="split-grid-dialog" aria-labelledby="split-grid-title">
      <div class="between"><h2 id="split-grid-title">Split into grid</h2>
        <form method="dialog"><button type="submit">Close</button></form>
      </div>
      <p id="split-grid-source"></p>
      <form id="split-grid-form">
        <div class="pair">
          <label>Rows<input type="number" name="rows" min="1" max="64" step="1" value="2" autofocus required></label>
          <label>Columns<input type="number" name="columns" min="1" max="64" step="1" value="3" required></label>
          <label>Row gutter (px)<input type="number" name="row_gutter" min="0" step="any" value="0" required></label>
          <label>Column gutter (px)<input type="number" name="column_gutter" min="0" step="any" value="0" required></label>
        </div>
        <label>Cell ID prefix<input name="prefix" maxlength="64"></label>
        <small>The original rectangle is replaced by its cells. Their strokes may extend into the gutters.</small>
        <div class="cluster">
          <button type="submit">Preview grid</button>
          <button type="button" id="split-grid-apply" class="cta" disabled>Apply grid split</button>
          <button type="button" id="split-grid-reload" hidden>Review latest rectangle</button>
        </div>
      </form>
      <p id="split-grid-status" role="status"></p>
      <svg id="split-grid-preview" role="img" aria-label="Proposed grid geometry" hidden></svg>
    </dialog>`
  }

  function clear(message='') {
    if (session) {session.serial++;session.plan=null}
    el('apply').disabled=true
    el('preview').setAttribute('hidden','')
    el('status').textContent=message
  }

  function stale() {
    clear('The project changed. Review the latest rectangle before applying.')
    el('form').querySelector('[type=submit]').disabled=true
    el('reload').hidden=false
  }

  function sync() {
    if (!session || session.saving || !el('dialog').open) return
    if (session.prefix!==projectPrefix || mode!=='draw') el('dialog').close()
    else if (session.revision!==doc.revision) stale()
  }

  function open() {
    const layer=displayedLayer()
    if (busy || pen || drag || mode!=='draw' || layer?.kind!=='rectangle' || !layer.visible || itemLocked(layer)) return
    session={id:layer.id,prefix:projectPrefix,revision:doc.revision,serial:0,plan:null}
    const form=el('form')
    form.reset()
    form.elements.prefix.placeholder=layer.id+'-grid'
    el('source').textContent=nodeTitle(layer)
    el('reload').hidden=true
    form.querySelector('[type=submit]').disabled=false
    clear()
    el('dialog').showModal()
  }

  function show(grid) {
    const svg=el('preview'), [x,y,w,h]=grid.source_bounds
    const pad=Math.max(w,h,1)*.08
    svg.setAttribute('viewBox',[x-pad,y-pad,w+2*pad,h+2*pad].join(' '))
    const cells=grid.cells.map(({bounds:[x,y,width,height]})=>svgEl('rect',{
      x,y,width,height,fill:grid.paint.fill,stroke:grid.paint.stroke,'stroke-width':grid.paint.stroke_width,
      opacity:grid.paint.opacity,
    }))
    svg.replaceChildren(svgEl('rect',{x,y,width:w,height:h,fill:'none',stroke:'#b8a3cd',
      'stroke-dasharray':'4 3','vector-effect':'non-scaling-stroke'}),...cells)
    svg.removeAttribute('hidden')
    const [width,height]=grid.cell_size.map(value=>Number(value.toPrecision(7)))
    el('status').textContent=`Preview ready. Replace one rectangle with ${grid.cells.length} cells, ${width} × ${height} px each.`
  }

  function bind() {
    const dialog=el('dialog'), form=el('form'), preview=form.querySelector('[type=submit]')
    const save=el('apply'), reload=el('reload')
    dialog.addEventListener('close',()=>{
      session=null
      focusControl(el('open')) || focusControl($('#stage'))
    })
    form.addEventListener('input',()=>clear())
    form.addEventListener('submit',async event=>{
      event.preventDefault()
      const current=session
      if (!current || busy || current.saving || current.revision!==doc.revision) return
      const {rows,columns,row_gutter,column_gutter,prefix}=form.elements
      const fields={rows:rows.valueAsNumber,columns:columns.valueAsNumber,row_gutter:row_gutter.valueAsNumber,
        column_gutter:column_gutter.valueAsNumber,id:current.id}
      if (prefix.value) fields.prefix=prefix.value
      const change={op:'split_draw_grid',edit:fields}
      clear('Calculating cells…')
      const serial=current.serial
      try {
        const response=await fetch(current.prefix+'/preview-edit',{
          method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({revision:current.revision,change}),
        })
        if (session!==current || current.serial!==serial) return
        if (response.status===409) {stale();return}
        const grid=await jsonReply(response)
        if (session!==current || current.serial!==serial || current.revision!==doc.revision) return
        show(grid)
        current.plan=change
        save.disabled=false
      } catch (error) {
        if (session===current && current.serial===serial) clear(error.message)
      }
    })
    save.addEventListener('click',async()=>{
      const current=session
      if (!current?.plan || busy || current.saving || current.revision!==doc.revision) return
      current.saving=true
      save.disabled=preview.disabled=true
      const saved=await apply([current.plan],current.revision,message=>clear(message))
      if (session!==current) return
      current.saving=false
      if (saved) dialog.close()
      else {preview.disabled=false;sync()}
    })
    reload.addEventListener('click',async()=>{
      const current=session
      if (!current || busy || current.saving) return
      try {
        await reloadState()
        if (session!==current || current.prefix!==projectPrefix) return
        const layer=layers.get(current.id)
        if (!layer?.visible || layer.kind!=='rectangle' || itemLocked(layer)) {
          clear('The original rectangle is no longer editable.')
          return
        }
        current.revision=doc.revision
        el('source').textContent=nodeTitle(layer)
        clear('Latest rectangle loaded. Preview the split again.')
        reload.hidden=true
        preview.disabled=false
        focusControl(preview)
      } catch (error) {
        if (session===current) clear(error.message)
      }
    })
  }
  return {markup,bind,sync,open}
})()
