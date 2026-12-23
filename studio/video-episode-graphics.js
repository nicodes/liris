/* global $, doc, edit, jsonReply, projectPrefix, reloadState */
const EpisodeGraphicsStudio = (() => {
  const el = name => $('#episode-graphics-' + name)
  const defaults = {
    title: {title:'Episode title', subtitle:null},
    lower_third: {name:'Name', role:null},
    diagram: {nodes:[{id:'one',label:'First step',x:250,y:500,reveal:0},{id:'two',label:'Next step',x:750,y:500,reveal:500}],links:[{from:'one',to:'two'}]},
    callout: {label:'Point of interest', target_x:670, target_y:550},
  }
  const boxes = {title:[100,180,800,280],lower_third:[100,610,640,150],diagram:[120,130,760,600],callout:[140,180,440,130],scene:[0,0,1000,1000]}
  const colors = {foreground:'#ffffff',background:'#1c2434',accent:'#55ceb8'}
  const kinds = {title:'Title',lower_third:'Lower third',diagram:'Diagram',callout:'Callout',product:'Product insert',scene:'Liris scene'}
  let program, items = [], revision, owner, brand, pending = false, refresh = false
  let draft, dirty = false, advanced = false, blocked = false, selection = '', baseline, dragNode, undoRevision

  const input = (label, key, attrs = '') => `<label>${label}<input data-field="${key}" ${attrs}></label>`
  const numeric = (label, key, min, max, step = 1, scale = 1) =>
    input(label, key, `type="number" min="${min}" max="${max}" step="${step}" data-scale="${scale}" required`)
  const percent = (label, key, min = 0, max = 100) => numeric(label, key, min, max, .1, 10)
  const select = (label, key, options) => `<label>${label}<select data-field="${key}">${options}</select></label>`
  const opt = (key, label) => `<option value="${key}">${label}</option>`
  const group = (label, body) => `<fieldset class="episode-graphic-fields"><legend>${label}</legend>${body}</fieldset>`
  const section = (label, body) => `<details class="episode-graphic-section"><summary>${label}</summary>${body}</details>`
  const button = (label, action, extra = '') => `<button type="button" data-graphic-action="${action}" ${extra}>${label}</button>`

  function markup() {
    return `<details id="episode-graphics-panel" hidden>
      <summary>Graphics and diagrams</summary>
      <p id="episode-graphics-status" role="status"></p>
      <form id="episode-graphics-create" class="episode-actions">
        <label>Graphic type<select name="kind">${Object.entries(kinds).filter(([key])=>key!=='product' && key!=='scene').map(([key,label])=>opt(key,label)).join('')}</select></label>
        <label id="episode-graphics-brand-field" hidden><input type="checkbox" name="brand">Use channel style</label>
        <label id="episode-graphics-layout-field" hidden>Brand layout<select name="layout"></select></label>
        <button type="submit">Start new graphic</button>
      </form>
      <label for="episode-graphics-list">Saved graphic</label><select id="episode-graphics-list"><option value="">New graphic</option></select>
      <ul id="episode-graphics-diagnostics" aria-label="Placement diagnostics"></ul>
      <details id="episode-graphics-conflict" hidden>
        <summary>Latest saved graphic</summary>
        <pre id="episode-graphics-latest"></pre>
      </details>
      <form id="episode-graphics-edit" novalidate>
        <div id="episode-graphics-editor" hidden>
          <fieldset id="episode-graphics-visual"><legend id="episode-graphics-heading">Graphic</legend>
            <div id="episode-graphics-fields"></div>
          </fieldset>
          <details id="episode-graphics-advanced">
            <summary>Advanced JSON</summary>
            <p class="muted">Apply JSON to continue in the visual editor, or save it directly.</p>
            <label>Graphic settings (JSON)<textarea name="spec" rows="9" spellcheck="false"></textarea></label>
            ${button('Apply JSON to fields','apply-json')}
            ${button('Discard JSON changes','discard-json')}
          </details>
        </div>
        <div class="episode-actions">
          <button type="submit" id="episode-graphics-save" disabled>Save editable graphic</button>
          <button type="button" id="episode-graphics-discard" hidden>Discard draft</button>
          <button type="button" id="episode-graphics-rebase" hidden>Use draft on latest revision</button>
          <button type="button" id="episode-graphics-undo" hidden>Undo last graphic edit</button>
          <button type="button" id="episode-graphics-pin">Pin current time</button>
          <button type="button" id="episode-graphics-remove">Remove graphic</button>
        </div>
      </form>
      <section class="episode-graphic-preview" aria-label="Graphics preview">
        <form id="episode-graphics-preview" class="episode-actions">
          <label>Episode frame<input name="frame" type="number" min="0" step="1" value="0" required></label>
          <label><input type="checkbox" name="source"> Preview over footage</label>
          <button type="submit">Preview graphics frame</button>
          ${button('Use graphic start','first-frame')}
          ${button('Previous frame','previous-frame')}
          ${button('Next frame','next-frame')}
        </form>
        <p id="episode-graphics-preview-note" class="muted"></p>
        <img id="episode-graphics-picture" alt="Graphics at the chosen episode frame" hidden>
      </section>
      <datalist id="episode-graphics-clips"></datalist>
      <datalist id="episode-graphics-recordings"></datalist>
      <datalist id="episode-graphics-markers"></datalist>
    </details>`
  }

  const selected = () => items.find(row => row.item.spec.id === selection)
  const snapshot = row => JSON.stringify(row?.item)
  const transcription = 'list="episode-graphics-recordings" required'
  const clips = 'list="episode-graphics-clips" required'
  const status = text => { el('status').textContent = text }
  const display = (object, path) => path.split('.').reduce((value, key) => value?.[key], object)

  function anchorFields(anchor) {
    const type = select('Anchor','anchor.kind', Object.entries({output:'Episode frames',clip:'Source clip range',speech:'Transcript selection',marker:'Timeline marker'}).map(([key,label])=>opt(key,label)).join(''))
    const max = program.frame_count
    if (anchor.kind === 'output') return type+numeric('First episode frame','anchor.start_frame',0,max-1)+numeric('End frame (exclusive)','anchor.end_frame',1,max)
    if (anchor.kind === 'clip') return type+input('Clip','anchor.clip',clips)+
      numeric('Source start (seconds)','anchor.start_us',0,Number.MAX_SAFE_INTEGER/1e6,.000001,1e6)+
      numeric('Source end (seconds)','anchor.end_us',0,Number.MAX_SAFE_INTEGER/1e6,.000001,1e6)
    if (anchor.kind === 'marker') return type+input('Marker','anchor.marker','list="episode-graphics-markers" required')+numeric('Duration (frames)','anchor.frames',1,4294967295)
    const speech = anchor.selection
    const mode = `<label>Speech range<select data-speech-mode><option value="segment">Transcript segment</option><option value="words">Word range</option></select></label>`
    const range = speech.segment==null && speech.first_word!=null ?
      numeric('First word ID','anchor.selection.first_word',0,4294967295)+numeric('Last word ID','anchor.selection.last_word',0,4294967295) :
      numeric('Segment ID','anchor.selection.segment',0,4294967295)
    return type+input('Clip','anchor.clip',clips)+input('Recording','anchor.selection.recording',transcription)+mode+range
  }

  function diagramFields(content) {
    const nodes = content.nodes.map((_, i) => {
      const base = `content.nodes.${i}`
      return group(`Node ${i+1}`,input(`Node ${i+1} label`,base+'.label','maxlength="100" required')+
        percent('Node X (%)',base+'.x',13,87)+percent('Node Y (%)',base+'.y',10,90)+percent('Reveal (%)',base+'.reveal')+
        button('Remove node','remove-node',`data-index="${i}" title="Also removes connected arrows" ${content.nodes.length<=1?'disabled':''}`))
    }).join('')
    const arrows = content.links.map((_, i) => group(`Arrow ${i+1}`,
      select(`Arrow ${i+1} from`,`content.links.${i}.from`,'')+
      select(`Arrow ${i+1} to`,`content.links.${i}.to`,'')+
      button('Remove arrow','remove-arrow',`data-index="${i}"`))).join('')
    return `<div class="episode-graphic-board" id="episode-graphics-board" aria-hidden="true"></div>
      <p class="muted">Drag nodes in the layout or edit their positions. Reveal is a percentage of the graphic’s duration.</p>
      <div class="episode-graphic-rows">${nodes}</div>${button('Add node','add-node',content.nodes.length>=12?'disabled':'')}
      <div class="episode-graphic-rows">${arrows}</div>${button('Add arrow','add-arrow',content.nodes.length<2||content.links.length>=24?'disabled':'')}`
  }

  function contentFields(content) {
    if (content.kind === 'title') return group('Text',input('Title','content.title','maxlength="180" required')+input('Subtitle','content.subtitle','maxlength="240" data-optional'))
    if (content.kind === 'lower_third') return group('Text',input('Name','content.name','maxlength="180" required')+input('Role','content.role','maxlength="240" data-optional'))
    if (content.kind === 'callout') return group('Callout',input('Callout label','content.label','maxlength="160" required')+percent('Target X (%)','content.target_x')+percent('Target Y (%)','content.target_y'))
    if (content.kind === 'diagram') return diagramFields(content)
    if (content.kind === 'scene') return `<p class="muted">This is a Liris project. To place a scene or to read its file again, use <code>liris video edit-episode-graphics</code>.</p>`+
      group('Text',Object.keys(content.text||{}).filter(id=>!id.includes('.')).map(id=>input(id,'content.text.'+id)).join(''))
    return '<p class="muted">Manage the Sculpt source in Product inserts. Timing and placement can be edited here.</p>'
  }

  function animationFields() {
    return draft.keys.map((_,i) => {
      const base = `keys.${i}`
      return group(`Key ${i+1}`,percent(`Key ${i+1} time (%)`,base+'.at')+
        percent('Opacity (%)',base+'.opacity')+percent('Offset X (%)',base+'.x',-100,100)+percent('Offset Y (%)',base+'.y',-100,100)+
        button('Remove key','remove-key',`data-index="${i}"`))
    }).join('')+button('Add animation key','add-key',draft.keys.length>=32?'disabled':'')
  }

  function renderFields(focus) {
    el('editor').hidden = !draft
    if (!draft) return updateControls()
    const fields = el('fields')
    const open = [...fields.querySelectorAll('details')].map(item=>item.open)
    el('heading').textContent = kinds[draft.content.kind] || 'Graphic'
    const placement = `<label><input type="checkbox" data-placement ${draft.placement?'checked':''}> Set custom placement</label>`+
      (draft.placement ? group('Placement on frame',percent('Left (%)','placement.x')+percent('Top (%)','placement.y')+
        percent('Width (%)','placement.width',10)+percent('Height (%)','placement.height',7)) : '')
    const style = group('Local style',Object.keys(colors).map(key=>input(key[0].toUpperCase()+key.slice(1),'style.'+key,'type="color"')).join(''))+
      `<label><input type="checkbox" data-brand ${draft.brand?'checked':''} ${!brand&&!draft.brand?'disabled':''}> Use channel style</label>`+
      (draft.brand ? group('Channel style',select('Applied brand layout','brand.layout',opt('','Match graphic type'))+
        '<label><input type="checkbox" data-field="brand.inherit_font"> Use channel font</label>') : '')
    fields.innerHTML = group('Graphic',input('Graphic ID','id','maxlength="96" required'))+
      contentFields(draft.content)+section('Timing anchor',group('Anchor',anchorFields(draft.anchor)))+
      section('Placement',placement)+section('Animation keys',animationFields())+section('Style',style)
    fields.querySelectorAll('details').forEach((item,i)=>{item.open = Boolean(open[i])})
    const speech = fields.querySelector('[data-speech-mode]')
    if (speech && draft.anchor.selection.first_word!=null && draft.anchor.selection.segment==null) speech.value='words'
    const layout = fields.querySelector('[data-field="brand.layout"]')
    if (layout) {
      const choices = brand?.layouts?.map(item=>item.id) || []
      if (draft.brand.layout && !choices.includes(draft.brand.layout)) choices.push(draft.brand.layout)
      layout.append(...choices.map(id=>new Option(id,id)))
    }
    fields.querySelectorAll('select[data-field^="content.links."]').forEach(field=>{
      field.append(...draft.content.nodes.map(node=>new Option(node.label,node.id)))
    })
    fields.querySelectorAll('[data-field]').forEach(field=>{
      const path = field.dataset.field
      const fallback = /^keys\.\d+\.[xy]$/.test(path) || /\.reveal$/.test(path) ? 0 : undefined
      const value = display(draft,path) ?? fallback
      if (field.type==='checkbox') field.checked = value!==false
      else if (field.type==='color') field.value = value ?? colors[field.dataset.field.split('.').at(-1)]
      else field.value = value == null ? '' : field.type==='number' ? value / Number(field.dataset.scale) : value
    })
    paintDiagram()
    updateControls()
    if (focus) fields.querySelector(focus)?.focus()
  }

  function paintDiagram() {
    const board = el('board')
    if (!board) return
    const point = document.createDocumentFragment()
    const {nodes, links} = draft.content
    nodes.forEach((node,i)=>{
      const label = document.createElement('span')
      label.className = 'episode-graphic-node'
      label.dataset.node = i
      label.textContent = node.label
      Object.assign(label.style,{left:`${node.x/10}%`,top:`${node.y/10}%`})
      point.append(label)
    })
    board.replaceChildren(point)
    const scaleX = board.clientWidth/1000, scaleY = board.clientHeight/1000
    if (!scaleX || !scaleY) return
    const cards = new Map(nodes.map((node,i)=>[node.id, {node, label:board.children[i]}]))
    for (const arrow of links) {
      const from = cards.get(arrow.from), to = cards.get(arrow.to)
      if (!from || !to) continue
      const dx = (to.node.x-from.node.x)*scaleX, dy = (to.node.y-from.node.y)*scaleY
      const distance = Math.hypot(dx,dy)
      if (distance<1) continue
      const inset = label=>Math.min(label.offsetWidth/Math.abs(dx),label.offsetHeight/Math.abs(dy))/2
      const start = inset(from.label), span = 1-start-inset(to.label)
      if (span<=0) continue
      const line = document.createElement('span')
      line.className = 'episode-graphic-arrow'
      Object.assign(line.style,{
        left:(from.node.x*scaleX + start*dx)+'px',
        top:(from.node.y*scaleY + start*dy-1)+'px',
        width:(span*distance)+'px',
        transform:'rotate('+Math.atan2(dy,dx)+'rad)'
      })
      point.append(line)
    }
    board.prepend(point)
  }

  function updateControls() {
    const item = selected(), edit = el('edit'), busy = pending || revision===undefined
    el('visual').disabled = busy || advanced || !draft
    el('create').querySelector('button[type="submit"]').disabled = busy || dirty
    el('list').disabled = busy
    el('preview').querySelector('button[type="submit"]').disabled = busy
    edit.elements.spec.disabled = busy || !draft
    el('save').disabled = busy || !draft || blocked
    el('discard').hidden = !dirty && !blocked && (!draft || Boolean(item))
    el('discard').disabled = pending
    el('undo').hidden = undoRevision===undefined || undoRevision!==doc.revision
    el('undo').disabled = busy || dirty || blocked || revision!==undoRevision
    el('rebase').hidden = !blocked
    el('conflict').hidden = !blocked
    el('latest').textContent = blocked ? (item ? JSON.stringify(item.item.spec,null,2) : 'No saved graphic at this selection.') : ''
    el('rebase').disabled = busy
    el('pin').textContent = item?.item.pin ? 'Follow original anchor' : 'Pin current time'
    el('pin').disabled = busy || dirty || blocked || !item || (!item.range && !item.item.pin)
    el('remove').disabled = busy || dirty || blocked || !item
    el('preview-note').textContent = dirty ? 'Preview uses saved graphics. Save your draft to preview its changes.' : ''
    el('preview').querySelector('[data-graphic-action="first-frame"]').disabled = !item?.range
  }

  function inspect() {
    const item = selected(), diagnostics = el('diagnostics'), logo = item?.resolved_brand
    const messages = item?.range ? [`Frames ${item.range.start_frame}–${item.range.end_frame-1}`,...item.diagnostics] : [...(item?.diagnostics || [])]
    if (logo) messages.unshift(`${logo.kit_id} · v${logo.version}${logo.layout?' · '+logo.layout:''}`)
    diagnostics.replaceChildren(...messages.map(text=>{const li=document.createElement('li');li.textContent=text;return li}))
    updateControls()
  }

  function load(item) {
    baseline = snapshot(item)
    draft = item ? structuredClone(item.item.spec) : undefined
    advanced = dirty = blocked = false
    el('edit').elements.spec.value = draft ? JSON.stringify(draft,null,2) : ''
    if (item?.range) el('preview').elements.frame.value = item.range.start_frame
    renderFields()
    inspect()
  }

  function setBrand(value) {
    brand = value
    const fields = el('create').elements, wasHidden = el('brand-field').hidden, layout = fields.layout.value
    el('brand-field').hidden = !brand
    if (!brand) fields.brand.checked = false
    else if (wasHidden) fields.brand.checked = true
    fields.layout.replaceChildren(new Option('Match graphic type',''),...(brand?.layouts??[]).map(item=>new Option(item.id,item.id)))
    if ([...fields.layout.options].some(option=>option.value===layout)) fields.layout.value = layout
    el('layout-field').hidden = !brand || !fields.brand.checked
  }

  function draftChanged() {
    dirty = true
    el('edit').elements.spec.value = JSON.stringify(draft,null,2)
    updateControls()
  }

  function anchor(kind) {
    const row = (program.clips || [])[0], clip = row?.clip || row
    if (kind==='clip') return {kind,clip:clip?.id ?? '',start_us:clip?.source?.start_us ?? 0,end_us:clip?.source?.end_us ?? 1000000}
    if (kind==='speech') return {kind,clip:clip?.id ?? '',selection:{recording:clip?.source?.recording ?? '',segment:0}}
    if (kind==='marker') return {kind,marker:doc.timeline_markers?.[0]?.id ?? '',frames:Math.min(program.frame_count,90)}
    return {kind:'output',start_frame:0,end_frame:Math.min(program.frame_count,90)}
  }

  function setField(field) {
    const key = field.dataset.field
    if (key==='anchor.kind') {
      draft.anchor = anchor(field.value)
      renderFields('[data-field="anchor.kind"]')
    } else if (field.matches('[data-speech-mode]')) {
      const recording = draft.anchor.selection.recording
      draft.anchor.selection = field.value==='words' ? {recording,first_word:0,last_word:0} : {recording,segment:0}
      renderFields('[data-speech-mode]')
    } else if (field.matches('[data-placement]')) {
      const [x,y,width,height] = boxes[draft.content.kind] || [550,180,370,550]
      draft.placement = field.checked ? structuredClone(selected()?.placement || {x,y,width,height}) : null
      renderFields('[data-placement]')
    } else if (field.matches('[data-brand]')) {
      if (field.checked) draft.brand = {}
      else delete draft.brand
      renderFields('[data-brand]')
    } else if (key) {
      const parts = key.split('.'), property = parts.pop()
      let target = draft
      for (const part of parts) target = target[part] ??= {}
      target[property] = field.type==='number' ? (field.value===''?null:Math.round(field.valueAsNumber*Number(field.dataset.scale))) :
        field.type==='checkbox' ? field.checked : !field.value && ('optional' in field.dataset || key==='brand.layout') ? null : field.value
      if (key.startsWith('content.nodes.') || key.startsWith('content.links.')) paintDiagram()
    } else return
    draftChanged()
  }

  function jsonDraft() {
    const value = JSON.parse(el('edit').elements.spec.value)
    if (!value || typeof value!=='object' || Array.isArray(value)) throw Error('Use a JSON object for graphic settings.')
    return value
  }

  function applyJson() {
    const value = jsonDraft()
    const content = value.content, a = value.anchor
    if (!content || !Object.hasOwn(kinds,content.kind) || !a || !['output','clip','speech','marker'].includes(a.kind) ||
      (a.kind==='speech' && !a.selection) || (content.kind==='diagram' && (!Array.isArray(content.nodes) || !content.nodes.every(node=>node && typeof node==='object') ||
        (content.links!==undefined && (!Array.isArray(content.links) || !content.links.every(link=>link && typeof link==='object'))))) ||
      (value.keys!==undefined && (!Array.isArray(value.keys) || !value.keys.every(key=>key && typeof key==='object'))))
      throw Error('Check the graphic content, anchor and arrays before applying JSON to fields.')
    if (content.kind==='diagram') content.links ??= []
    value.keys ??= []
    draft = value
    advanced = false
    renderFields()
    draftChanged()
  }

  function changeRows(control) {
    const action = control.dataset.graphicAction, index = Number(control.dataset.index)
    if (action==='apply-json' || action==='discard-json') {
      try {
        if (action==='apply-json') applyJson()
        else { advanced=false; draftChanged(); renderFields() }
      } catch (error) { status(error.message) }
      return
    }
    if (!draft || advanced || pending) return
    const {content, keys} = draft
    let focus = `[data-graphic-action="${action}"]`
    if (action==='add-node') {
      let next = 1
      while (content.nodes.some(node=>node.id===`node-${next}`)) next++
      content.nodes.push({id:`node-${next}`,label:`Node ${content.nodes.length+1}`,x:500,y:500,reveal:0})
      focus = `[data-field="content.nodes.${content.nodes.length-1}.label"]`
    } else if (action==='remove-node') {
      const [{id}] = content.nodes.splice(index,1)
      content.links = content.links.filter(link=>link.from!==id && link.to!==id)
      focus = '[data-graphic-action="add-node"]'
    } else if (action==='add-arrow') {
      content.links.push({from:content.nodes[0].id,to:content.nodes[1].id})
      focus = `[data-field="content.links.${content.links.length-1}.from"]`
    } else if (action==='remove-arrow') {
      content.links.splice(index,1)
      focus = '[data-graphic-action="add-arrow"]'
    } else if (action==='add-key') {
      let at = 0
      while (keys.some(key=>key.at===at)) at+=25
      keys.push({at,opacity:1000,x:0,y:0})
      focus = `[data-field="keys.${keys.length-1}.at"]`
    } else if (action==='remove-key') {
      keys.splice(index,1)
      focus = '[data-graphic-action="add-key"]'
    } else return
    renderFields(focus)
    draftChanged()
  }

  function moveNode(event) {
    if (!dragNode || dragNode.pointer!==event.pointerId) return
    const board = el('board'), rect = board.getBoundingClientRect(), i = dragNode.index
    const node = draft.content.nodes[i]
    node.x = Math.round(Math.max(130,Math.min(870,(event.clientX-rect.x)/rect.width*1000)))
    node.y = Math.round(Math.max(100,Math.min(900,(event.clientY-rect.y)/rect.height*1000)))
    for (const axis of ['x','y']) el('fields').querySelector(`[data-field="content.nodes.${i}.${axis}"]`).value = node[axis]/10
    paintDiagram()
    draftChanged()
  }

  function syncChoices() {
    const opts = values=>values.map(([value,label])=>new Option(label,value))
    el('clips').replaceChildren(...opts((program.clips || []).map(row=>row.clip || row).map(clip=>[clip.id,clip.reason || clip.id])))
    el('recordings').replaceChildren(...opts((doc.recordings || []).map(recording=>[recording.id,recording.path])))
    el('markers').replaceChildren(...opts((doc.timeline_markers || []).map(marker=>[marker.id,marker.name || marker.id])))
  }

  async function request(body) {
    if (pending || !program || !el('panel').open) return
    const prefix = projectPrefix, expected = body.action==='edit' ? revision : doc.revision
    pending = true
    el('panel').setAttribute('aria-busy','true')
    updateControls()
    if (body.action!=='read') status('Working…')
    try {
      const response = await fetch(`${prefix}/episode-graphics?revision=${expected}`,{
        method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify(body),
      })
      if (response.status===409) {
        if (body.action==='edit' && dirty) blocked=true
        if (body.action!=='read' || expected!==doc.revision) refresh=true
        await reloadState()
        if (body.action==='read' && expected!==doc.revision) refresh=true
        throw Error(dirty ? 'Project changed. Your draft is kept. Review the latest saved graphic before retrying.' : 'Project changed. Review the latest episode graphics.')
      }
      const result = await jsonReply(response)
      if (prefix!==projectPrefix) return
      if (body.action==='preview') {
        const picture = el('picture')
        picture.src = `data:image/png;base64,${result.png}`
        picture.hidden = false
        picture.scrollIntoView({block:'nearest'})
        status(result.active.length ? `Graphics at frame ${result.frame}` : `No graphics at frame ${result.frame}.`)
      } else {
        revision = result.revision
        items = result.graphics
        setBrand(result.brand)
        const list = el('list'), id = body.edit?.spec?.id ?? selection
        list.replaceChildren(new Option('New graphic',''),...items.map(row=>new Option(row.item.spec.id,row.item.spec.id)))
        if (dirty && body.action==='read' && id && !items.some(row=>row.item.spec.id===id)) list.append(new Option(`${id} (removed)`,id))
        list.value = items.some(row=>row.item.spec.id===id) || dirty && body.action==='read' ? id : ''
        selection = list.value
        if (body.action==='edit' || !dirty && Boolean(selection)) load(selected())
        else {
          if (dirty && baseline!==snapshot(selected())) blocked=true
          inspect()
        }
        if (body.action==='edit') {
          undoRevision = revision!==expected ? revision : undefined
          el('picture').hidden = true
          status('Graphic edit saved.')
          await reloadState()
        } else if (blocked) status('Project changed. Your draft is kept. Review the latest saved graphic before retrying.')
      }
    } catch (error) { if (prefix===projectPrefix) status(error.message) }
    finally {
      pending = false
      el('panel').setAttribute('aria-busy','false')
      updateControls()
      if (refresh) { refresh=false; request({action:'read'}) }
    }
  }

  async function undoLastGraphic() {
    if (pending || dirty || undoRevision===undefined || undoRevision!==revision || revision!==doc.revision) return
    const prefix=projectPrefix, exact=undoRevision
    let error, undone
    pending=true
    updateControls()
    try {
      undone=await edit('undo',undefined,exact,message=>{error=message})
    } catch (failure) { error=failure.message }
    finally { pending=false }
    if (prefix!==projectPrefix) return
    undoRevision=undefined
    refresh=false
    el('picture').hidden=true
    await request({action:'read'})
    status(undone ? 'Graphic edit undone.' : error || 'No graphic edit to undo.')
  }

  function sync(value) {
    if (owner!==projectPrefix) {
      owner = projectPrefix
      items=[]; revision=undoRevision=undefined; selection=''
      el('list').replaceChildren(new Option('New graphic',''))
      el('picture').hidden=true
      load()
    }
    program = value
    el('panel').hidden = !program
    if (!program) {
      el('panel').open=false
      revision=undefined
      return
    }
    el('preview').elements.frame.max = program.frame_count-1
    if (el('panel').open && revision!==doc.revision) {
      syncChoices()
      el('picture').hidden=true
      if (pending) refresh=true
      else request({action:'read'})
    }
  }

  function mount() {
    el('panel').addEventListener('toggle',()=>{
      if (el('panel').open) {syncChoices();request({action:'read'})}
      else el('picture').hidden=true
    })
    new ResizeObserver(()=>paintDiagram()).observe(el('fields'))
    el('list').onchange = () => {
      if (dirty || pending) {
        el('list').value=selection
        if (dirty) status('Save or discard this draft before switching graphics.')
        return
      }
      selection=el('list').value
      load(selected())
    }
    el('create').elements.brand.onchange=event=>{el('layout-field').hidden=!event.currentTarget.checked}
    el('create').onsubmit=event=>{
      event.preventDefault()
      if (pending) return
      if (dirty) return status('Save or discard this draft before starting another graphic.')
      const fields=event.currentTarget.elements, kind=fields.kind.value
      let n=1
      while (items.some(item=>item.item.spec.id===`${kind}-${n}`)) n++
      draft={id:`${kind}-${n}`,content:{kind,...structuredClone(defaults[kind])},anchor:anchor('output'),
        keys:[{at:0,opacity:0},{at:150,opacity:1000},{at:850,opacity:1000},{at:1000,opacity:0}]}
      if (fields.brand.checked) draft.brand=fields.layout.value?{layout:fields.layout.value}:{}
      selection=el('list').value=''
      baseline=undefined
      advanced=blocked=false
      el('fields').replaceChildren()
      el('advanced').open=false
      el('edit').elements.spec.value=JSON.stringify(draft,null,2)
      renderFields('[data-field^="content."]')
      inspect()
      status('')
    }
    el('edit').elements.spec.oninput = () => { advanced = dirty = true; updateControls() }
    el('fields').addEventListener('input',event=>{
      if (!event.target.matches('select,input[type="checkbox"]')) setField(event.target)
    })
    el('fields').addEventListener('change',event=>{
      if (event.target.matches('select,input[type="checkbox"]')) setField(event.target)
      if (event.target.dataset.field?.endsWith('.label')) {
        const fields = el('fields').querySelectorAll('select[data-field^="content.links."]')
        for (const field of fields) for (const option of field.options)
          option.textContent = draft.content.nodes.find(node=>node.id===option.value)?.label || option.value
      }
    })
    el('fields').addEventListener('pointerdown',event=>{
      const node=event.target.closest('[data-node]')
      if (!node || advanced || pending || event.button!==0) return
      const board=el('board')
      if (!board) return
      dragNode={pointer:event.pointerId,index:Number(node.dataset.node)}
      board.setPointerCapture(event.pointerId)
    })
    el('fields').addEventListener('pointermove',moveNode)
    el('fields').addEventListener('lostpointercapture',()=>{dragNode=undefined})
    el('edit').onclick=event=>{
      const control=event.target.closest('[data-graphic-action]')
      if (control) changeRows(control)
    }
    el('edit').onsubmit=event=>{
      event.preventDefault()
      if (blocked || !draft) return
      try {
        let spec
        if (advanced || el('edit').elements.spec.value!==JSON.stringify(draft,null,2)) spec=jsonDraft()
        else {
          for (const field of el('fields').querySelectorAll('input,select')) {
            if (!field.checkValidity()) {
              const details=field.closest('details')
              if (details) details.open=true
              field.reportValidity()
              return
            }
          }
          spec=structuredClone(draft)
          spec.keys.sort((a,b)=>a.at-b.at)
        }
        request({action:'edit',edit:{action:'set',spec,replace:selected()?.item.spec.id===spec.id}})
      } catch (error) {status(error instanceof SyntaxError?'Enter valid JSON graphic settings.':error.message)}
    }
    el('discard').onclick=()=>{load(selected());status('Draft discarded.')}
    el('rebase').onclick=()=>{
      baseline=snapshot(selected())
      blocked=false
      updateControls()
      status('Draft kept on the latest revision. Review it before saving.')
    }
    el('undo').onclick=undoLastGraphic
    el('pin').onclick=()=>{const item=selected();if(item)request({action:'edit',edit:{action:'pin',id:item.item.spec.id,pinned:!item.item.pin}})}
    el('remove').onclick=()=>{const item=selected();if(item)request({action:'edit',edit:{action:'remove',id:item.item.spec.id}})}
    el('preview').onclick=event=>{
      const action=event.target.closest('[data-graphic-action]')?.dataset.graphicAction
      if (!action) return
      const frame=el('preview').elements.frame
      if (action==='first-frame' && selected()?.range) frame.value=selected().range.start_frame
      else if (action==='previous-frame') frame.value=Math.max(0,(frame.valueAsNumber||0)-1)
      else if (action==='next-frame') frame.value=Math.min(program.frame_count-1,(frame.valueAsNumber||0)+1)
    }
    el('preview').onsubmit=event=>{
      event.preventDefault()
      const fields=event.currentTarget.elements
      request({action:'preview',frame:fields.frame.valueAsNumber,width:640,height:360,source:fields.source.checked})
    }
  }

  return {markup,mount,sync}
})()
