function symbolLibraryMarkup() {
  return `<dialog id="symbol-library" aria-labelledby="symbols-heading">
    <h2 id="symbols-heading">Symbols</h2>
    <p id="symbols-status" role="status"></p>
    <div class="symbol-actions" id="symbols-library-actions">
      <label>Definition<select id="symbols-select"></select></label>
      <button id="symbols-new" type="button">New symbol</button>
      <button id="symbols-delete" type="button">Delete unused symbol</button>
    </div>
    <form id="symbols-definition">
      <div class="symbol-fields">
        <label>Name<input name="name" required maxlength="80"></label>
        <label>Frames<input name="frames" type="number" min="1" max="10000" step="1" required></label>
        <label data-symbol-new>Width (px)<input name="width" type="number" min="1" step="any" required></label>
        <label data-symbol-new>Height (px)<input name="height" type="number" min="1" step="any" required></label>
      </div>
      <label class="symbol-check" data-symbol-new><input name="copy" type="checkbox">Copy selected stage vector</label>
      <button id="symbols-save" type="submit">Save definition</button>
    </form>
    <section id="symbols-scope" aria-label="Symbol timeline" hidden>
      <div class="symbol-preview">
        <img id="symbols-preview" alt="Sampled symbol artwork">
        <svg id="symbols-guide-preview" aria-hidden="true"></svg>
      </div>
      <label class="symbol-time">Symbol frame<input id="symbols-frame" type="range" min="0" max="0" step="1" value="0"><output id="symbols-frame-value">0</output></label>
      <details open>
        <summary>Artwork and keyframes</summary>
        <form id="symbols-artwork">
          <div class="symbol-fields">
            <label>Layer<select id="symbols-layer"></select></label>
            <label>Shape<select name="kind"><option value="rectangle">Rectangle</option><option value="ellipse">Ellipse</option></select></label>
            <label>X (px)<input name="x" type="number" step="any" required></label>
            <label>Y (px)<input name="y" type="number" step="any" required></label>
            <label>Width (px)<input name="width" type="number" min="0.001" step="any" required></label>
            <label>Height (px)<input name="height" type="number" min="0.001" step="any" required></label>
            <label>Fill<input name="fill" pattern="#[0-9A-Fa-f]{6}|none" required></label>
            <label>Opacity (%)<input name="opacity" type="number" min="0" max="100" step="any" required></label>
          </div>
          <details>
            <summary>Layer timing</summary>
            <div class="symbol-fields">
              <label>Start frame<input name="start" type="number" min="0" step="1"></label>
              <label>End frame (exclusive)<input name="end" type="number" min="1" step="1"></label>
              <label>Motion easing<select name="ease"><option value="linear">Linear</option><option value="hold">Hold</option><option value="ease-in">Ease in</option><option value="ease-out">Ease out</option><option value="ease-in-out">Ease in and out</option></select></label>
            </div>
          </details>
          <div class="symbol-actions">
            <button id="symbols-artwork-save" type="submit" class="cta">Save layer</button>
            <button id="symbols-key" type="button">Set motion key here</button>
            <button id="symbols-shift" type="button" hidden>Shift scene keys</button>
            <button id="symbols-layer-delete" type="button">Delete layer</button>
          </div>
        </form>
      </details>
      <details>
        <summary>Motion guides</summary>
        <form id="symbols-guide-form">
          <button id="symbols-guide-add" type="button">Add curved guide</button>
          <button id="symbols-guide-role" type="button">Use selected path as guide</button>
          <label id="symbols-guide-path-row" hidden>Guide path<input name="guide_d" maxlength="16384"></label>
          <button id="symbols-guide-save" type="button" hidden>Save guide path</button>
          <div class="symbol-fields">
            <label>Guide<select id="symbols-guide-target" name="guide"></select></label>
            <label>Start frame<input name="from" type="number" min="0" step="1" value="0"></label>
            <label>End frame<input name="to" type="number" min="1" step="1"></label>
          </div>
          <label class="symbol-check"><input name="orient" type="checkbox">Turn with the guide</label>
          <button id="symbols-guide-bind" type="submit">Link selected layer</button>
          <button id="symbols-guide-detach" type="button">Detach and keep path</button>
        </form>
      </details>
    </section>
    <details id="symbols-placement-details">
      <summary>Place or edit an instance</summary>
      <form id="symbols-placement">
        <div class="symbol-fields">
          <label>Symbol<select id="symbols-target" name="symbol"></select></label>
          <label>Playback<select name="playback"><option value="loop">Loop</option><option value="once">Play once</option><option value="hold">Hold a frame</option></select></label>
          <label>X (px)<input name="x" type="number" step="any" required></label>
          <label>Y (px)<input name="y" type="number" step="any" required></label>
          <label>Frame offset<input name="offset" type="number" min="0" max="9999" step="1" required></label>
          <label>Start frame<input name="start" type="number" min="0" step="1"></label>
          <label>End frame (exclusive)<input name="end" type="number" min="1" step="1"></label>
          <label id="symbols-destination-field">Destination<select name="destination"><option value="stage">Stage</option><option value="definition">Current symbol</option></select></label>
        </div>
        <div class="symbol-actions">
          <button id="symbols-place" type="submit" class="cta">Place instance</button>
          <button id="symbols-instance-save" type="button" hidden>Update selected instance</button>
        </div>
      </form>
      <form id="symbols-stage-preview">
        <label>Stage frame<input name="frame" type="number" min="0" step="1" value="0" required></label>
        <button type="submit">Preview stage frame</button>
      </form>
    </details>
    <div class="symbol-actions symbol-footer">
      <button id="symbols-reload" type="button" hidden>Load latest values</button>
      <button id="symbols-close" type="button">Close</button>
    </div>
  </dialog>`
}

function createSymbolStudio(hooks) {
  const node=key=>document.getElementById('symbols-'+key)
  const dialog=document.getElementById('symbol-library')
  const definition=node('definition'), artwork=node('artwork'), placement=node('placement'), stage=node('stage-preview')
  const picker=node('select'), layerPicker=node('layer'), target=node('target'), guideForm=node('guide-form')
  let id='', layerId='', scope=null, revision, project, sceneId, busy=false, loading=false, readFailed=false, creating=false, stageFrame=0, loadTicket=0
  const model=()=>Object.fromEntries(Object.entries(hooks.state().symbols?.definitions||{}).filter(([key,definition])=>sceneId ? key===sceneId : !definition.composition))
  const picked=()=>scope?.layers.find(layer=>layer.id===layerId)
  const placementLayer=()=>placement.elements.destination.value==='definition'?picked():hooks.selected()
  const boundGuide=()=>picked()?.keyframes?.find(key=>key.motion_path?.guide)
  const report=message=>{node('status').textContent=message}
  const nextId=(prefix, ids)=>{
    let n=1
    while (ids.includes(prefix+n)) n++
    return prefix+n
  }
  function set(form, fields) {
    for (const [name,value] of Object.entries(fields)) {
      const field=form.elements[name]
      if (field.type==='checkbox') field.checked=value
      else field.value=value
    }
  }
  function read(form, keys) {
    return Object.fromEntries(keys.map(key=>{
      const field=form.elements[key]
      return [key,field.type==='number'?field.valueAsNumber:field.type==='checkbox'?field.checked:field.value]
    }))
  }
  function spanFor(form, timeline) {
    if (!form.elements.start.value && !form.elements.end.value) return {}
    const {start,end}=read(form,['start','end'])
    if (timeline && Number.isInteger(start) && Number.isInteger(end) && start>=0 && start<end && end<=timeline.frames) return {start,end}
    report('Enter both start and exclusive end within the destination timeline.')
    return null
  }
  function paintFrame() {
    const frame=node('frame').valueAsNumber
    node('frame-value').value=frame
    if (scope) node('preview').src=hooks.url({revision,frame,symbol:id})
  }
  function paintGuides() {
    const preview=node('guide-preview')
    preview.replaceChildren()
    if (!scope) return
    preview.setAttribute('viewBox',`0 0 ${scope.width} ${scope.height}`)
    for (const layer of scope.layers.filter(item=>item.guide && item.visible)) {
      const transform=new DOMMatrix(layer.transform||undefined).translate(layer.x,layer.y)
        .scale(layer.width/layer.view_width,layer.height/layer.view_height)
      const path=document.createElementNS(preview.namespaceURI,'path')
      path.setAttribute('d', layer.d)
      path.setAttribute('transform', transform.toString())
      if (layer.id===layerId) path.classList.add('selected')
      preview.append(path)
    }
  }
  function paintLayer() {
    const layer=picked()
    const defaults={kind:'rectangle',x:0,y:0,width:Math.max(1,Math.round((scope?.width||100)*0.5)),
      height:Math.max(1,Math.round((scope?.height||100)*0.5)),fill:'#eea641',opacity:100,start:'',end:'',ease:'linear'}
    set(artwork,layer?{...defaults,x:layer.x,y:layer.y,width:layer.width,height:layer.height,
      fill:layer.fill,opacity:layer.opacity*100,kind:layer.kind==='ellipse'?'ellipse':'rectangle',
      start:layer.span?.start??'',end:layer.span?.end??''}:defaults)
    layerPicker.value=layer?.id || ''
    const bound=boundGuide()
    node('guide-target').replaceChildren(new Option('Select a guide',''),
      ...(scope?.layers||[]).filter(item=>item.guide).map(item=>new Option(item.name||item.id,item.id)))
    set(guideForm,{guide:bound?.motion_path.guide||'',from:bound?.frame??0,
      to:bound?bound.frame+bound.motion_path.duration:Math.max(0,(scope?.timeline.frames||1)-1),
      orient:bound?.motion_path.orient??false,guide_d:layer?.guide?layer.d:''})
    node('guide-path-row').hidden=!layer?.guide
    node('guide-save').hidden=!layer?.guide
    node('guide-role').textContent=layer?.guide?'Use path as artwork':'Use selected path as guide'
    paintGuides()
    sync()
  }
  function paintPlacement(destination=picked()?.instance?'definition':'stage') {
    const selected=destination==='definition'?picked():hooks.selected()
    const layer=selected?.instance?.source_origin!=null ? null : selected, instance=layer?.instance
    set(placement,{symbol:instance?.symbol || id || Object.keys(model())[0] || '',
      x:layer?.x ?? 12,y:layer?.y ?? 12,offset:instance?.offset||0,playback:instance?.playback||'loop',destination,
      start:layer?.span?.start??'',end:layer?.span?.end??''})
    node('instance-save').hidden=!instance
  }
  function paint() {
    picker.replaceChildren(new Option('Select a definition',''),...Object.entries(model()).map(([id,def])=>new Option(def.name,id)))
    picker.value=id
    target.replaceChildren(...Object.entries(model()).map(([id,def])=>new Option(def.name,id)))
    definition.hidden=Boolean(sceneId)||!creating&&!scope
    for (const element of definition.querySelectorAll('[data-symbol-new]')) element.hidden=!creating
    set(definition,scope && !creating ? {name:scope.name,frames:scope.timeline.frames,width:scope.width,height:scope.height,copy:false}
      : {name:'',frames:1,width:Math.min(256,hooks.board().width),height:Math.min(256,hooks.board().height),copy:false})
    const frames=scope?.timeline.frames||1
    node('scope').hidden=creating||!scope
    node('frame').max=frames-1
    if (node('frame').valueAsNumber>=frames) node('frame').value=frames-1
    layerPicker.replaceChildren(new Option('New vector layer',''),...(scope?.layers||[]).map(layer=>new Option(layer.name||layer.id,layer.id)))
    paintLayer()
    paintPlacement()
    paintFrame()
    sync()
  }
  async function load(preferred=id) {
    const ticket=++loadTicket, expected=hooks.state().revision, source=hooks.project()
    const next=Object.hasOwn(model(),preferred)?preferred:Object.keys(model())[0]||''
    loading=true
    report('')
    readFailed=false
    sync()
    let result
    if (next) {
      try {result=await hooks.read(next,expected)}
      catch(error){if (ticket===loadTicket){readFailed=true;report(error.message)}}
    }
    if (!dialog.open||ticket!==loadTicket||source!==hooks.project()) return
    loading=false
    project=source
    revision=expected
    id=next
    creating=!id
    scope=result
    paint()
  }
  function sync() {
    const available=hooks.active()
    node('open').hidden=!available
    if (dialog.open && (!available || project!==hooks.project())) dialog.close()
    if (!dialog.open) return
    const stale=!loading && revision!==hooks.state().revision
    const disabled=busy||stale||loading||readFailed
    dialog.setAttribute('aria-busy',String(loading||busy))
    if (stale && !busy) report('The project changed. Load the latest values before editing.')
    node('reload').hidden=loading||(!stale&&!readFailed)
    for (const key of ['new','save','place','instance-save','artwork-save','layer-delete','key','delete'])	node(key).disabled=disabled
    picker.disabled=disabled
    const layer=picked(), instance=placementLayer()
    node('guide-add').disabled=disabled||!scope
    node('guide-role').disabled=disabled||layer?.kind!=='path'||layer.locked
    node('guide-save').disabled=disabled||!layer?.guide||layer.locked
    node('guide-bind').disabled=disabled||!layer||layer.guide||layer.locked||!node('guide-target').value
    node('guide-detach').disabled=disabled||!boundGuide()||Boolean(layer?.locked)
    node('instance-save').hidden=!instance?.instance || instance.instance.source_origin!=null
    node('delete').disabled ||= !scope || creating
    node('artwork-save').disabled ||= Boolean(layer?.locked)
    node('layer-delete').disabled ||= !layer || layer.locked
    node('key').disabled ||= !layer || layer.locked
    node('shift').hidden=!sceneId
    node('shift').disabled=disabled || !layer?.keyframes?.length || Boolean(layer?.locked)
    node('place').disabled ||= !target.value
    node('instance-save').disabled ||= !target.value || Boolean(instance?.locked || instance?.track_locked)
    artwork.elements.kind.disabled=Boolean(layer)
    artwork.elements.fill.disabled=Boolean(layer?.instance)
    const before=hooks.selected()
    definition.elements.copy.disabled=!creating||!before||Boolean(before.instance||before.raster||before.typography)
    for (const field of [definition.elements.width,definition.elements.height]) field.disabled=!creating
    stage.hidden=!hooks.state().timeline
    stage.elements.frame.max=Math.max(0,(hooks.state().timeline?.frames||1)-1)
  }
  async function apply(changes, next=id) {
    if (busy||loading||readFailed || project!==hooks.project() || hooks.state().revision!==revision) {sync();return}
    busy=true
    sync()
    try {
      let problem
      const saved=await hooks.apply(changes,revision,error=>{problem=error})
      if (saved) {await load(next);if(!readFailed)report('Saved.')}
      else report(problem||'The symbol edit could not be saved.')
    } finally {busy=false;sync()}
  }
  const scoped = change=>{
    const changes=Array.isArray(change)?change:[change]
    return sceneId ? {op:'edit_draw_scene',edit:{action:'edit',id,changes}} : {op:'edit_symbol',id,changes}
  }
  function openScene(next) {
    show(next,next)
  }
  function show(preferred, scene) {
    sceneId=scene
    project=hooks.project()
    layerId=''
    scope=null
    creating=false
    readFailed=false
    node('heading').textContent=scene ? 'Scene artwork' : 'Symbols'
    node('library-actions').hidden=Boolean(scene)
    node('placement-details').hidden=Boolean(scene)
    node('scope').hidden=true
    definition.hidden=true
    node('frame').value=0
    dialog.showModal()
    report('')
    load(preferred)
  }
  node('open').addEventListener('click',()=>show(hooks.selected()?.instance?.symbol || id))

  node('close').addEventListener('click',()=>dialog.close())
  node('reload').addEventListener('click',()=>{report('');load()})
  picker.addEventListener('change',()=>{node('frame').value=0;layerId='';load(picker.value)})
  layerPicker.addEventListener('change',()=>{layerId=layerPicker.value;paintPlacement();paintLayer()})
  placement.elements.destination.addEventListener('change',()=>{paintPlacement(placement.elements.destination.value);sync()})
  node('frame').addEventListener('input',paintFrame)
  target.addEventListener('change',sync)
  node('new').addEventListener('click',()=>{loadTicket++;creating=true;scope=null;id='';paint();definition.elements.name.focus()})
  node('delete').addEventListener('click',()=>apply([{op:'remove_symbol',id}],''))
  definition.addEventListener('submit',event=>{
    event.preventDefault()
    const {name,frames,width,height,copy}=read(definition,['name','frames','width','height','copy'])
    if (creating) {
      const next=nextId('symbol-',Object.keys(hooks.state().symbols?.definitions||{}))
      apply([{op:'add_symbol',id:next,name,width,height,frames,...(copy&&hooks.selected()?{source:hooks.selected().id}:{})}],next)
    } else if (scope) apply([{op:'set_symbol',id,name,frames}])
  })
  artwork.addEventListener('submit',event=>{
    event.preventDefault()
    if (!scope) return
    const layer=picked(), {kind,x,y,width,height,fill,opacity}=read(artwork,['kind','x','y','width','height','fill','opacity'])
    layerId=layer?.id || nextId('shape-',[...scope.layers,...(scope.groups||[])].map(layer=>layer.id))
    const paint={width,height,opacity:opacity/100,...(layer?.instance?{}:{fill})}
    const span=spanFor(artwork,scope.timeline)
    if (!span) return
    const changes=layer?[{op:'move',id:layerId,x,y},{op:'set',id:layerId,...paint}]
      : [{op:'create',id:layerId,kind,x,y,...paint}]
    if (span.start!==undefined) changes.push({op:'set_span',id:layerId,...span})
    else if (layer?.span) changes.push({op:'clear_span',id:layerId})
    apply([scoped(changes)])
  })
  node('layer-delete').addEventListener('click',()=>{if(picked())apply([scoped({op:'delete',id:layerId})])})
  node('shift').addEventListener('click',()=>hooks.shiftKeys(sceneId,layerId))
  node('key').addEventListener('click',()=>{
    const {x,y,opacity,ease}=read(artwork,['x','y','opacity','ease'])
    if(picked()&&Number.isFinite(x)&&Number.isFinite(y)&&Number.isFinite(opacity))
      apply([scoped({op:'set_key',id:layerId,frame:node('frame').valueAsNumber,x,y,opacity:opacity/100,easing:{x:ease,y:ease,opacity:ease}})])
  })
  placement.addEventListener('submit',event=>{
    event.preventDefault()
    const {destination,symbol,x,y,offset,playback}=read(placement,['destination','symbol','x','y','offset','playback'])
    const local=destination==='definition'
    if (local&&!scope) {report('Choose the definition before placing a nested instance.');return}
    const destinationState=local?scope:hooks.state()
    const id=nextId('instance-',[...destinationState.layers,...(destinationState.groups||[])].map(layer=>layer.id))
    const span=spanFor(placement,local?scope.timeline:hooks.state().timeline)
    if (!span) return
    const change={op:'place_symbol',id,symbol,x,y,offset,playback,...span}
    apply([local?scoped(change):change])
  })
  node('instance-save').addEventListener('click',()=>{
    const layer=placementLayer()
    const local=placement.elements.destination.value==='definition'
    if (!layer?.instance || layer.instance.source_origin!=null || !placement.reportValidity()) return
    const {symbol,x,y,offset,playback}=read(placement,['symbol','x','y','offset','playback'])
    const span=spanFor(placement,local?scope.timeline:hooks.state().timeline)
    if (!span) return
    const changes=[{op:'set_symbol_instance',id:layer.id,symbol,offset,playback},{op:'move',id:layer.id,x,y}]
    if (span.start!==undefined) changes.push({op:'set_span',id:layer.id,...span})
    else if (layer.span) changes.push({op:'clear_span',id:layer.id})
    apply(local?[scoped(changes)]:changes)
  })
  node('guide-target').addEventListener('change',sync)
  node('guide-add').addEventListener('click',()=>{
    if(!scope) return
    const id=nextId('guide-',[...scope.layers,...(scope.groups||[])].map(item=>item.id))
    const {width,height}=scope
    const d=`M ${width*.15} ${height*.6} Q ${width*.5} ${height*.15} ${width*.85} ${height*.6}`
    layerId=id
    apply([scoped([{op:'create',kind:'path',id,x:0,y:0,width,height,d,fill:'none',stroke:'#ab8bff'},
      {op:'set_guide',id,guide:true}])])
  })
  node('guide-role').addEventListener('click',()=>{
    const layer=picked()
    if(layer?.kind==='path') apply([scoped({op:'set_guide',id:layer.id,guide:!layer.guide})])
  })
  node('guide-save').addEventListener('click',()=>{
    if(picked()?.guide) apply([scoped({op:'set',id:layerId,d:guideForm.elements.guide_d.value})])
  })
  guideForm.addEventListener('submit',event=>{
    event.preventDefault()
    const {guide,from,to,orient}=read(guideForm,['guide','from','to','orient'])
    if (!picked() || !guide || !Number.isInteger(from) || !Number.isInteger(to) || from>=to || to>=scope.timeline.frames) {
      report('Choose a guide and a valid start and end frame.');return
    }
    apply([scoped({op:'set_motion_path',id:layerId,guide,from,to,orient})])
  })
  node('guide-detach').addEventListener('click',()=>{
    const key=boundGuide()
    if(key) apply([scoped({op:'detach_motion_guide',id:layerId,from:key.frame})])
  })
  stage.addEventListener('submit',event=>{
    event.preventDefault()
    stageFrame=stage.elements.frame.valueAsNumber
    hooks.seek(stageFrame)
    dialog.close()
    hooks.redraw()
  })

  let pending, wanted, shown, stageKey
  const overlay=document.createElementNS('http://www.w3.org/2000/svg','image')
  overlay.id='symbols-stage-overlay'
  overlay.setAttribute('pointer-events','none')
  overlay.setAttribute('aria-hidden','true')
  overlay.setAttribute('visibility','hidden')
  function pull() {
    if (pending || !wanted || shown===wanted) return
    const url=wanted, image=new Image()
    pending=image
    image.onload=()=>{
      pending=null
      if (wanted) {
        shown=url
        overlay.setAttribute('href',url)
        overlay.removeAttribute('visibility')
        document.getElementById('sheet').toggleAttribute('data-symbol-overlay',true)
      }
      pull()
    }
    image.onerror=()=>{
      pending=null
      if (wanted===url) clear()
      else pull()
    }
    image.src=url
  }
  function clear() {
    if (pending) {
      pending.onload=pending.onerror=null
      pending.removeAttribute('src')
      pending=null
    }
    overlay.removeAttribute('href')
    wanted=shown=stageKey=null
    overlay.setAttribute('visibility','hidden')
    document.getElementById('sheet').toggleAttribute('data-symbol-overlay',false)
  }
  function draw(art,board) {
    const state=hooks.state()
    if (!hooks.active()||hooks.dragging()||!state?.layers.some(layer=>layer.instance&&layer.visible)) {clear();return}
    const key=JSON.stringify([hooks.project(),state.revision,board.id])
    if (key!==stageKey) {
      clear()
      stageKey=key
    }
    const frame=state.timeline ? Math.min(state.timeline.frames-1,hooks.frame()??stageFrame) : undefined
    for (const name of ['x','y','width','height']) overlay.setAttribute(name,board[name])
    for (const child of art.children) {
      if (child.tagName.toLowerCase()!=='defs') child.setAttribute('data-symbol-base','')
    }
    art.append(overlay)
    const fields={revision:state.revision,...(frame===undefined?{}:{frame}),...(state.artboards?{board:board.id}:{})}
    const raster=state.layers.some(layer=>layer.raster?.smart)
    const url=hooks.url(fields,raster)
    if (wanted!==url) {
      wanted=url
      pull()
    }
  }

  return {sync,draw,clear,openScene}
}

const DrawSymbolDetach = (() => {
  const markup = () => `<dialog id="draw-symbol-detach" aria-labelledby="draw-symbol-detach-title">
    <div class="between">
      <h2 id="draw-symbol-detach-title">Detach symbol</h2>
      <form method="dialog"><button type="submit" autofocus>Cancel</button></form>
    </div>
    <p id="draw-symbol-detach-status" role="status" aria-live="polite"></p>
    <figure id="draw-symbol-detach-figure" hidden>
      <img id="draw-symbol-detach-preview" alt="Matching drawing before and after detaching">
      <figcaption>Frame 0 matched before and after detaching.</figcaption>
    </figure>
    <details id="draw-symbol-detach-mapping" hidden>
      <summary>Editable child IDs</summary>
      <ul></ul>
    </details>
    <button type="button" id="draw-symbol-detach-apply" disabled>Detach instance</button>
  </dialog>`

  let api, dialog, status, preview, figure, mapping, applyButton, cancel, session

  function fresh(s) {
    if (!s || s!==session || !dialog.open) return false
    const current=api.context()
    return current.active && current.project===s.project && current.revision===s.revision && current.id===s.id
  }

  function clearImage(s) {
    if (s?.image) URL.revokeObjectURL(s.image)
    preview.removeAttribute('src')
    figure.hidden=true
  }

  async function open() {
    const current=api.context()
    if (!current.active || !current.ready || !current.id || dialog.open) return
    const s=session={...current,controller:new AbortController()}
    status.textContent='Checking the symbol and its saved placement…'
    applyButton.disabled=true
    mapping.hidden=true
    mapping.open=false
    dialog.showModal()
    try {
      const plan=await api.read(s,false)
      if (!fresh(s) || plan.revision!==s.revision) return
      if (plan.png_preview_available) {
        const blob=await api.read(s,true)
        if (!fresh(s)) return
        s.image=URL.createObjectURL(blob)
        preview.src=s.image
        await preview.decode()
        if (!fresh(s)) return
        figure.hidden=false
      }
      const entries=plan.children.map(child=>{
        const item=document.createElement('li')
        item.textContent=`${child.source} → ${child.id}${child.visible?'':' · Hidden'}`
        return item
      })
      mapping.querySelector('ul').replaceChildren(...entries)
      mapping.hidden=false
      s.plan=plan
      status.textContent=`${entries.length} editable layer${entries.length===1?'':'s'} in one group. ${plan.other_stage_instances} other stage instance${plan.other_stage_instances===1?'':'s'} remain linked.`
        + (plan.png_preview_available?'':' The stage exceeds the image preview limit. Review the group and its children here.')
      applyButton.disabled=false
    } catch(error) {
      if(fresh(s)) status.textContent=error.message
    }
  }

  function sync() {
    if (!session || !dialog.open || session.saving) return
    if (api.context().project!==session.project || !api.context().active) {
      dialog.close()
    } else if (!fresh(session)) {
      session.controller.abort()
      session.plan=null
      applyButton.disabled=true
      status.textContent='The project or selection changed. Reopen this preview to review the current instance.'
    }
  }

  function setup(hooks) {
    api=hooks
    const node=id=>document.getElementById('draw-symbol-detach'+id)
    dialog=node('')
    status=node('-status')
    preview=node('-preview')
    figure=node('-figure')
    mapping=node('-mapping')
    applyButton=node('-apply')
    cancel=dialog.querySelector('button[type=submit]')
    dialog.addEventListener('cancel',event=>{if(session?.saving) event.preventDefault()})
    dialog.addEventListener('close',()=>{
      session?.controller.abort()
      clearImage(session)
      session=undefined
      api.restoreFocus()
    })
    applyButton.addEventListener('click',async()=>{
      const s=session
      if (!fresh(s) || !s.plan || s.saving || !api.context().ready) return
      s.saving=true
      applyButton.disabled=cancel.disabled=true
      status.textContent='Detaching the instance…'
      let failure=''
      const saved=await api.apply(s.id,s.revision,error=>{failure=error})
      cancel.disabled=false
      if (s!==session) return
      s.saving=false
      if (saved && api.context().project===s.project) {
        dialog.close()
        api.focus(s.plan.group)
      } else {
        s.plan=null
        status.textContent=failure || 'Review the latest saved instance before applying.'
      }
    })
  }

  return {markup,setup,sync,open}
})()
