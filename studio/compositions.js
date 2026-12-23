function videoCompositionDialog() {
  return `<dialog id="composition-dialog" aria-labelledby="composition-heading">
    <h2 id="composition-heading">Compositions</h2>
    <p id="composition-status" role="status"></p>
    <div class="symbol-actions">
      <label>Composition<select id="composition-select"></select></label>
      <button id="composition-precompose-open" type="button">Precompose layers</button>
      <button id="composition-new-open" type="button">New blank</button>
    </div>
    <form id="composition-precompose-form" hidden>
      <label>Name<input name="name" required maxlength="80"></label>
      <fieldset><legend>Contiguous picture layers</legend><div id="composition-stage-layers"></div></fieldset>
      <button id="composition-precompose" type="submit" class="cta">Create from layers</button>
    </form>
    <form id="composition-definition" hidden>
      <div class="symbol-fields">
        <label>Name<input name="name" required maxlength="80"></label>
        <label>Duration (frames)<input name="frames" type="number" min="1" max="10000" step="1" required></label>
        <label data-composition-new>Width (px)<input name="width" type="number" min="1" step="any" required></label>
        <label data-composition-new>Height (px)<input name="height" type="number" min="1" step="any" required></label>
      </div>
      <button id="composition-save-definition" type="submit">Save composition</button>
    </form>
    <section id="composition-timeline" aria-label="Composition timeline" hidden>
      <img id="composition-preview" alt="Sampled composition frame">
      <label class="symbol-time">Composition frame<input id="composition-frame" type="range" min="0" max="0" step="1" value="0"><output id="composition-frame-value">0</output></label>
      <form id="composition-layer-form">
        <label>Picture layer<select id="composition-layer"></select></label>
        <p id="composition-source-range"></p>
        <div class="symbol-fields">
          <label>Start frame<input name="start" type="number" min="0" step="1" required></label>
          <label>End frame (exclusive)<input name="end" type="number" min="1" step="1" required></label>
          <label>X (px)<input name="x" type="number" step="any" required></label>
          <label>Y (px)<input name="y" type="number" step="any" required></label>
        </div>
        <div class="symbol-actions">
          <button id="composition-save-layer" type="submit">Save timing and position</button>
          <button id="composition-layer-front" type="button">Bring forward</button>
          <button id="composition-layer-back" type="button">Send backward</button>
          <button id="composition-layer-move" type="button">Move to playhead</button>
        </div>
        <div id="composition-slip-field" class="symbol-actions" hidden>
          <label>Slip source by frames<input name="slip" type="number" step="1" value="1"></label>
          <button id="composition-slip" type="button">Slip footage</button>
        </div>
      </form>
    </section>
    <details id="composition-placement-pane">
      <summary>Place or trim an instance</summary>
      <form id="composition-placement">
        <div class="symbol-fields">
          <label>Source composition<select id="composition-target" name="source"></select></label>
          <label>Destination<select name="destination"><option value="stage">Stage</option><option value="scope">Current composition</option></select></label>
          <label>Start frame<input name="start" type="number" min="0" step="1" required></label>
          <label>End frame (exclusive)<input name="end" type="number" min="1" step="1" placeholder="Auto"></label>
          <label>Source in frame<input name="source_in" type="number" min="0" step="1" value="0" required></label>
          <label>X (px)<input name="x" type="number" step="any" value="0" required></label>
          <label>Y (px)<input name="y" type="number" step="any" value="0" required></label>
        </div>
        <div class="symbol-actions">
          <button id="composition-place" type="submit" class="cta">Place composition</button>
          <button id="composition-trim-instance" type="button" hidden>Update selected instance</button>
        </div>
      </form>
    </details>
    <section id="composition-unpack-pane" aria-labelledby="composition-unpack-heading" hidden>
      <h3 id="composition-unpack-heading">Unpack selected instance</h3>
      <div class="symbol-actions">
        <label>Stage frame<input id="composition-unpack-frame" type="number" min="0" step="1" required></label>
        <button id="composition-unpack-preview" type="button">Preview unpack</button>
        <button id="composition-unpack-apply" type="button" disabled>Unpack into editable group</button>
      </div>
      <figure id="composition-unpack-review" hidden>
        <img id="composition-unpack-image" alt="Stage frame after the proposed unpack">
        <figcaption id="composition-unpack-caption"></figcaption>
      </figure>
    </section>
    <div class="symbol-actions symbol-footer">
      <button id="composition-reload" type="button" hidden>Load latest values</button>
      <button id="composition-close" type="button">Close</button>
    </div>
  </dialog>`
}

function createCompositionEditor(hooks) {
  const node=key=>document.getElementById('composition-'+key)
  const dialog=node('dialog'), picker=node('select'), frame=node('frame')
  const definition=node('definition'), precompose=node('precompose-form'), layerForm=node('layer-form'), placement=node('placement')
  let revision, id='', scope, layerId='', creating=false, busy=false, loading=false, readFailed=false, ticket=0
  let unpackReview=null, unpackRequest=0, unpacking=false
  function clearUnpack() {
    unpackReview=null
    node('unpack-review').hidden=true
    node('unpack-image').removeAttribute('src')
  }
  const state=()=>hooks.state()
  const definitions=()=>Object.entries(state()?.symbols?.definitions||{}).filter(([,item])=>item.composition)
  const current=()=>scope?.layers.find(layer=>layer.id===layerId)
  const selected=()=>state()?.layers.find(layer=>layer.id===state().selection)
  const report=message=>{node('status').textContent=message}
  const nextId=(prefix,ids)=>{
    let count=1
    while(ids.includes(prefix+count))count++
    return prefix+count
  }
  const layersAndGroups=doc=>[...(doc?.layers||[]),...(doc?.groups||[])].map(item=>item.id)
  const set=(form,fields)=>{
    for (const [name,value] of Object.entries(fields)) form.elements[name].value=value
  }
  const read=(form,names)=>Object.fromEntries(names.map(name=>{
    const field=form.elements[name]
    return [name,field.type==='number'?field.valueAsNumber:field.value]
  }))
  const scoped=changes=>({op:'edit_composition',id,changes})
  const pose=()=>frame.valueAsNumber

  function drawPose() {
    node('frame-value').value=pose()
    if (scope) node('preview').src=hooks.preview(id,revision,pose())
  }
  function paintStageLayers() {
    const checked=new Set([...node('stage-layers').querySelectorAll(':checked')].map(input=>input.value))
    const excluded=new Set((state().groups||[]).flatMap(group=>group.members))
    node('stage-layers').replaceChildren(...state().layers.map(layer=>{
      const label=document.createElement('label'), input=document.createElement('input')
      input.type='checkbox'
      input.value=layer.id
      input.disabled=Boolean(layer.locked||layer.track_locked||layer.typography||layer.raster?.smart||excluded.has(layer.id))
      input.checked=!input.disabled&&(checked.has(layer.id)||state().selection===layer.id)
      label.append(input,document.createTextNode(hooks.label(layer)))
      return label
    }))
  }
  function paintLayer() {
    const layer=current(), projection=scope?.lanes.video.find(item=>item.id===layerId)
    if (layer) {
      set(layerForm,{x:layer.x,y:layer.y,start:layer.span?.start??0,end:layer.span?.end??scope.timeline.frames,slip:1})
      node('source-range').textContent=projection?.source_in!==undefined
        ? `Source frames ${projection.source_in}–${projection.source_out} (exclusive)` : 'Vector artwork'
    }
    layerForm.hidden=!layer||!scope
    node('slip-field').hidden=!layer?.raster?.sequence
    sync()
  }
  function paint() {
    picker.replaceChildren(new Option('Select a composition',''),...definitions().map(([id,item])=>new Option(item.name,id)))
    picker.value=id
    node('target').replaceChildren(...definitions().map(([id,item])=>new Option(item.name,id)))
    definition.hidden=!creating&&!scope
    for (const label of definition.querySelectorAll('[data-composition-new]')) label.hidden=!creating
    set(definition,scope&&!creating?{name:scope.name,frames:scope.timeline.frames,width:scope.width,height:scope.height}
      :{name:'',frames:state().timeline.frames,width:state().width,height:state().height})
    node('timeline').hidden=!scope||creating
    frame.max=(scope?.timeline.frames??1)-1
    if (pose()>Number(frame.max)) frame.value=frame.max
    const layers=scope?.layers||[]
    if (!layers.some(layer=>layer.id===layerId)) layerId=layers.at(-1)?.id||''
    node('layer').replaceChildren(...[...layers].reverse().map(layer=>new Option(hooks.label(layer),layer.id)))
    node('layer').value=layerId
    const active=selected(), instance=active?.instance
    const timed=Number.isInteger(instance?.source_origin)&&active.span
    set(placement,{source:timed?instance.symbol:id||definitions()[0]?.[0]||'',destination:'stage',
      start:timed?active.span.start:hooks.frame(),end:timed?active.span.end:'',
      source_in:timed?active.span.start-instance.source_origin:0,x:timed?active.x:0,y:timed?active.y:0})
    node('trim-instance').hidden=!timed
    node('unpack-pane').hidden=!timed
    clearUnpack()
    const field=node('unpack-frame')
    field.max=state().timeline.frames-1
    if (timed) field.value=active.span.start<=hooks.frame()&&hooks.frame()<active.span.end?hooks.frame():active.span.start

    paintStageLayers()
    paintLayer()
    drawPose()
  }

  async function load(preferred=id) {
    const expected=state().revision, request=++ticket
    const next=definitions().some(([id])=>id===preferred)?preferred:definitions()[0]?.[0]||''
    loading=true
    report('')
    readFailed=false
    sync()
    let result
    if (next) {
      try {result=await hooks.read(next,expected)}
      catch(error){if (request===ticket){readFailed=true;report(error.message)}}
    }
    if (ticket!==request||!dialog.open) return
    loading=false
    revision=expected
    id=next
    scope=result
    creating=!scope
    paint()
  }
  function sync() {
    const available=hooks.active()&&Boolean(state()?.timeline)
    node('open').hidden=!available
    if (!available&&dialog.open)dialog.close()
    if (!dialog.open)return
    const stale=!loading && revision!==state().revision
    if (stale&&!busy)report('The project changed. Load the latest values before editing.')
    node('reload').hidden=loading||(!stale&&!readFailed)
    const locked=busy||stale||loading||readFailed
    dialog.setAttribute('aria-busy',String(loading||busy))
    for(const key of ['select','precompose-open','new-open','precompose','save-definition','place','trim-instance','layer-front','layer-back','layer-move','save-layer','slip']) node(key).disabled=locked
    const layer=current()
    const index=scope?.layers.indexOf(layer)??-1
    node('layer-front').disabled ||= !layer||Boolean(layer.locked)||index>=scope.layers.length-1
    node('layer-back').disabled ||= !layer||Boolean(layer.locked)||index<=0
    for(const key of ['layer-move','save-layer','slip'])node(key).disabled ||= !layer||Boolean(layer.locked)
    node('place').disabled ||= !placement.elements.source.value
    node('trim-instance').disabled ||= Boolean(selected()?.locked||selected()?.track_locked)
    if (unpackReview&&(unpackReview.revision!==state().revision||unpackReview.id!==selected()?.id)) clearUnpack()
    node('unpack-preview').disabled=locked||unpacking||Boolean(selected()?.locked||selected()?.track_locked)
    node('unpack-apply').disabled=locked||unpacking||!unpackReview

    for (const field of [definition.elements.width,definition.elements.height])field.disabled=!creating
  }
  async function commit(changes,next=id) {
    if (busy||loading||readFailed||revision!==state().revision){sync();return}
    busy=true;sync()
    try {
      let error
      if (await hooks.apply(changes,revision,message=>{error=message})) {
        precompose.hidden=true
        await load(next)
        if (!readFailed) report('Saved.')
      } else report(error||'Composition edit could not be saved.')
    } finally {busy=false;sync()}
  }
  node('open').addEventListener('click',()=>{
    dialog.showModal()
    report('')
    precompose.hidden=true
    load(selected()?.instance?.symbol||id)
  })
  node('close').addEventListener('click',()=>dialog.close())
  dialog.addEventListener('close',()=>{unpackRequest++;unpacking=false;clearUnpack()})
  node('unpack-frame').addEventListener('input',()=>{unpackRequest++;unpacking=false;clearUnpack();sync()})
  node('unpack-preview').addEventListener('click',async()=>{
    const active=selected(), field=node('unpack-frame')
    if (busy||loading||unpacking||!active?.instance||revision!==state().revision||!field.reportValidity()) return
    clearUnpack()
    const request=++unpackRequest, expected=revision
    unpacking=true
    report('Checking the unpacked stage frame…')
    sync()
    try {
      const reviewed=await hooks.unpack(active.id,expected,field.valueAsNumber)
      if (unpackRequest!==request||!dialog.open||state().revision!==expected||selected()?.id!==active.id) return
      if (reviewed.revision!==expected||reviewed.plan?.instance!==active.id||!reviewed.png) throw Error('Studio did not return the requested unpack preview.')
      unpackReview={id:active.id,revision:expected}
      node('unpack-image').src='data:image/png;base64,'+reviewed.png
      const count=reviewed.plan.children.length, omitted=reviewed.plan.omitted_outside_span.length
      node('unpack-caption').textContent=`Frame ${reviewed.frame} is unchanged. ${count} editable ${count===1?'layer':'layers'} will keep the viewport clip.`+
        (omitted?` ${omitted} outside the selected time range will stay only in the source composition.`:'')
      node('unpack-review').hidden=false
      report('')
    } catch(error) {
      if (unpackRequest===request&&dialog.open) report(error.message || 'Could not preview unpacking.')
    } finally {
      if (unpackRequest===request) {unpacking=false;sync()}
    }
  })
  node('unpack-apply').addEventListener('click',()=>{
    if (!unpackReview||unpackReview.revision!==state().revision||unpackReview.id!==selected()?.id) return
    commit([{op:'unpack_composition',id:unpackReview.id}])
  })

  node('reload').addEventListener('click',()=>{report('');load()})
  picker.addEventListener('change',()=>{frame.value=0;layerId='';load(picker.value)})
  frame.addEventListener('input',drawPose)
  node('layer').addEventListener('change',()=>{layerId=node('layer').value;paintLayer()})
  node('precompose-open').addEventListener('click',()=>{
    precompose.hidden=!precompose.hidden
    if (!precompose.hidden)precompose.elements.name.focus()
  })
  node('new-open').addEventListener('click',()=>{ticket++;scope=null;id='';creating=true;precompose.hidden=true;paint();definition.elements.name.focus()})
  precompose.addEventListener('submit',event=>{
    event.preventDefault()
    const layers=[...node('stage-layers').querySelectorAll(':checked')].map(input=>input.value)
    if (!layers.length){report('Select one or more picture layers to precompose.');return}
    const next=nextId('composition-',Object.keys(state().symbols?.definitions||{}))
    const instance=nextId('comp-layer-',layersAndGroups(state()))
    commit([{op:'precompose',id:next,instance,layers,name:precompose.elements.name.value}],next)
  })
  definition.addEventListener('submit',event=>{
    event.preventDefault()
    const {name,frames,width,height}=read(definition,['name','frames','width','height'])
    const next=creating?nextId('composition-',Object.keys(state().symbols?.definitions||{})):id
    commit([creating?{op:'add_composition',id:next,name,frames,width,height}:{op:'set_composition',id:next,name,frames}],next)
  })
  layerForm.addEventListener('submit',event=>{
    event.preventDefault()
    const {start,end,x,y}=read(layerForm,['start','end','x','y'])
    commit([scoped([{op:'set_span',id:layerId,start,end},{op:'move',id:layerId,x,y}])])
  })
  for (const [key,delta] of [['layer-front',1],['layer-back',-1]]) node(key).addEventListener('click',()=>{
    const neighbor=scope.layers[scope.layers.indexOf(current())+delta]
    if (neighbor) commit([scoped([{op:'reorder',id:layerId,[delta>0?'above':'below']:neighbor.id}])])
  })
  node('layer-move').addEventListener('click',()=>commit([scoped([{op:'move_span',id:layerId,start:pose()}])]))
  node('slip').addEventListener('click',()=>{
    const frames=layerForm.elements.slip.valueAsNumber
    if(Number.isInteger(frames))commit([scoped([{op:'slip',id:layerId,frames}])])
  })
  placement.addEventListener('submit',event=>{
    event.preventDefault()
    const {source,destination,start,end,source_in,x,y}=read(placement,['source','destination','start','end','source_in','x','y'])
    const local=destination==='scope'
    if (local&&!scope){report('Choose a destination composition.');return}
    const instance=nextId('comp-layer-',layersAndGroups(local?scope:state()))
    const edit={op:'place_composition',id:instance,composition:source,start,source_in,x,y,...(Number.isInteger(end)?{end}:{})}
    commit([local?scoped([edit]):edit])
  })
  node('trim-instance').addEventListener('click',()=>{
    const layer=selected()
    if (!layer||!placement.reportValidity())return
    const {start,end,source_in,x,y}=read(placement,['start','end','source_in','x','y'])
    commit([{op:'set_composition_instance',id:layer.id,start,source_in,...(Number.isInteger(end)?{end}:{})},
      {op:'move',id:layer.id,x,y}])
  })
  return {sync}
}
