function videoCaptionControls() {
  return `<section id="video-caption-tools" aria-label="Captions and titles">
    <div class="caption-actions">
      <button type="button" id="video-caption-open">Captions</button>
      <button type="button" id="video-title-open">Add title</button>
      <button type="button" id="video-title-edit" hidden>Edit title</button>
      <label id="video-caption-preview-field" hidden>Preview captions<select id="video-caption-preview"></select></label>
    </div>
    <p id="video-caption-preview-status" role="status" hidden></p>
    <div id="video-caption-lane" aria-label="Caption timeline" hidden>
      <span id="video-caption-lane-label"></span>
      <div id="video-caption-cues"></div>
    </div>
    <dialog id="video-caption-dialog" aria-labelledby="video-caption-heading">
      <h2 id="video-caption-heading">Captions</h2>
      <p id="video-caption-status" role="status"></p>
      <div class="caption-actions">
        <label>Track<select id="video-caption-track"></select></label>
        <button type="button" id="video-caption-new-track">New track</button>
        <button type="button" id="video-caption-import-open">Import SRT or WebVTT</button>
      </div>
      <form id="video-caption-track-form" hidden>
        <h3 id="video-caption-track-heading">Track settings</h3>
        <div class="caption-fields">
          <label>Name<input name="name" maxlength="128" required></label>
          <label>Language tag<input name="language" maxlength="35" placeholder="en" required></label>
          <label class="caption-check"><input name="enabled" type="checkbox">Enabled for preview and burn-in</label>
          <label class="caption-check"><input name="locked" type="checkbox">Lock track</label>
        </div>
        <details>
          <summary>Style</summary>
          <div class="caption-fields">
            <label>Text size (% of board)<input name="size" type="number" min="1.5" max="15" step="any"></label>
            <label>Safe margin (%)<input name="margin" type="number" min="0" max="40" step="any"></label>
            <label>Font<select name="font"></select></label>
            <label>Text color<input name="fill" pattern="#[a-fA-F0-9]{6}([a-fA-F0-9]{2})?"></label>
            <label>Background color<input name="background" pattern="#[a-fA-F0-9]{6}([a-fA-F0-9]{2})?"></label>
            <label>Alignment<select name="align"><option value="left">Left</option><option value="center">Center</option><option value="right">Right</option></select></label>
            <label>Placement<select name="anchor"><option value="top">Top</option><option value="middle">Middle</option><option value="bottom">Bottom</option></select></label>
          </div>
        </details>
        <div class="caption-actions">
          <button id="video-caption-track-save" type="submit">Save track</button>
          <button id="video-caption-track-remove" type="button">Remove empty track</button>
          <button type="button" id="video-caption-export-srt">Download SRT</button>
          <button type="button" id="video-caption-export-vtt">Download WebVTT</button>
        </div>
      </form>
      <form id="video-caption-import-form" hidden>
        <h3>Import as new caption track</h3>
        <div class="caption-fields">
          <label>Name<input name="name" maxlength="128" required></label>
          <label>Language tag<input name="language" value="und" maxlength="35" required></label>
          <label>Sidecar<input name="sidecar" type="file" accept=".srt,.vtt,text/vtt,application/x-subrip" required></label>
        </div>
        <button id="video-caption-import" type="submit">Import sidecar</button>
      </form>
      <section id="video-caption-cue-editor" hidden aria-labelledby="video-caption-cue-heading">
        <h3 id="video-caption-cue-heading">Cues</h3>
        <div class="caption-actions">
          <label>Cue<select id="video-caption-cue"></select></label>
          <button id="video-caption-seek" type="button">Go to cue</button>
        </div>
        <div id="video-caption-cue-operations">
          <div class="caption-actions">
            <button id="video-caption-merge" type="button" aria-describedby="video-caption-merge-gap">Merge with next</button>
          </div>
          <p id="video-caption-merge-gap" class="caption-operation-note" hidden></p>
          <details id="video-caption-copy-details">
            <summary>Duplicate cue</summary>
            <div class="caption-actions">
              <label>Duplicate start frame<input id="video-caption-copy-start" name="copy_start" type="number" min="0" step="1"></label>
              <button id="video-caption-copy" type="button">Place duplicate</button>
            </div>
            <p id="video-caption-copy-note" class="caption-operation-note" hidden></p>
          </details>
          <p id="video-caption-unsaved-note" class="caption-operation-note" hidden>Save the cue changes before merging or duplicating.</p>
        </div>
        ${VideoCaptionGestures.markup()}
        <form id="video-caption-cue-form">
          <div class="caption-fields">
            <label>Start frame<input name="start" type="number" min="0" step="1" required></label>
            <label>End frame (exclusive)<input name="end" type="number" min="1" step="1" required></label>
          </div>
          <div class="caption-actions">
            <button id="video-caption-start-here" type="button">Start at playhead</button>
            <button id="video-caption-end-here" type="button">End at playhead</button>
          </div>
          <label>Caption text<textarea name="text" rows="3" required></textarea></label>
          <div class="caption-actions">
            <button id="video-caption-cue-save" type="submit" class="cta">Save cue</button>
            <button id="video-caption-split" type="button">Split at playhead</button>
            <button id="video-caption-cue-remove" type="button">Remove cue</button>
          </div>
        </form>
      </section>
      <div class="caption-actions caption-footer">
        <button type="button" id="video-caption-reload" hidden>Load latest values</button>
        <button type="button" id="video-caption-close">Close</button>
      </div>
    </dialog>
    <dialog id="video-title-dialog" aria-labelledby="video-title-heading">
      <h2 id="video-title-heading">Timed title</h2>
      <p id="video-title-status" role="status"></p>
      <form id="video-title-form">
        <label>Title text<textarea name="text" rows="3" required></textarea></label>
        <div class="caption-fields">
          <label>Start frame<input name="start" type="number" min="0" step="1" required></label>
          <label>End frame (exclusive)<input name="end" type="number" min="1" step="1" required></label>
          <label>X (px)<input name="x" type="number" step="any" required></label>
          <label>Y (px)<input name="y" type="number" step="any" required></label>
          <label>Text size (px)<input name="size" type="number" min="1" step="any" required></label>
          <label>Text color<input name="fill" pattern="#[a-fA-F0-9]{6}" required></label>
          <label>Text alignment<select name="align"><option value="left">Left</option><option value="center">Center</option><option value="right">Right</option></select></label>
        </div>
        <div class="caption-actions caption-footer">
          <button id="video-title-save" type="submit" class="cta">Save title</button>
          <button id="video-title-reload" type="button" hidden>Load latest values</button>
          <button id="video-title-close" type="button">Close</button>
        </div>
      </form>
    </dialog>
  </section>`
}

function createVideoCaptions(hooks) {
  const node = key => document.getElementById('video-caption-' + key)
  const titleNode = key => document.getElementById('video-title-' + key)
  const dialog = node('dialog'), titleDialog = titleNode('dialog')
  const trackForm = node('track-form'), cueForm = node('cue-form'), importForm = node('import-form'), titleForm = titleNode('form')
  const trackSelect = node('track'), cueSelect = node('cue'), previewSelect = node('preview')
  const initialStyle = {size:0.05, margin:0.08, fill:'#ffffff', background:'#000000bf', font:'', align:'center', anchor:'bottom'}
  let sidecarDownload
  let trackId = '', cueId = '', preview = '', revision, titleRevision, titleId, busy = false, creatingTrack = false
  let panelKey = '', previewKey = '', latestOverlay, pendingOverlay
  const tracks = () => hooks.state()?.captions?.tracks || []
  const timeline = () => hooks.state()?.timeline
  const chosen = () => tracks().find(track => track.id === trackId)
  const cue = () => chosen()?.cues.find(cue => cue.id === cueId)
  const followingCue = () => {
    const cues = chosen()?.cues ?? []
    const index = cues.findIndex(item=>item.id===cueId)
    return index < 0 ? undefined : cues[index+1]
  }
  function firstFreeCaptionStart(cues, frames, length, from) {
    let start = from
    for (const item of cues) {
      if (item.end <= start) continue
      if (start+length <= item.start) return start
      start = item.end
    }
    return start+length <= frames ? start : null
  }
  const copyStart = node('copy-start')
  const report = message => { node('status').textContent = message }
  const overlayStatus = message => {
    node('preview-status').textContent = message
    node('preview-status').hidden = !message
  }
  const makeId = (prefix, ids) => {
    let n = 1
    while (ids.has(prefix + n)) n++
    return prefix + n
  }
  const newTrackId = () => makeId('caption-track-',new Set(tracks().map(track=>track.id)))
  const newCueId = () => makeId('cue-',new Set(chosen().cues.map(cue=>cue.id)))
  const markFields = (form, values) => {
    for (const [name,value] of Object.entries(values)) {
      const field = form.elements[name]
      if (field.type === 'checkbox') field.checked = value
      else field.value = value
    }
  }
  const values = (form, names) => Object.fromEntries(names.map(name=>{
    const field=form.elements[name]
    return [name, field.type==='number' ? field.valueAsNumber : field.type==='checkbox' ? field.checked : field.value]
  }))

  function sync() {
    const available = hooks.active() && Boolean(timeline())
    node('tools').hidden = !available
    if (!available) {
      if (dialog.open) dialog.close()
      if (titleDialog.open) titleDialog.close()
      return
    }
    const layer = hooks.selected()
    titleNode('edit').hidden = !layer?.typography || !layer.span || layer.locked || layer.track_locked
    const enabled = tracks().filter(track=>track.enabled)
    if (!enabled.some(track=>track.id===preview)) preview = ''
    const key = JSON.stringify([enabled.map(track=>[track.id,track.name]),preview])
    if (previewKey !== key) {
      previewSelect.replaceChildren(new Option('Off',''),...enabled.map(track=>new Option(track.name,track.id)))
      previewSelect.value = preview
      node('preview-field').hidden = !enabled.length
      previewKey = key
    }
    const laneTrack = enabled.find(track=>track.id===preview) || chosen() || tracks()[0]
    const next = JSON.stringify([hooks.state().revision,laneTrack?.id,timeline().frames])
    if (next !== panelKey) {
      node('lane').hidden = !laneTrack
      if (laneTrack) {
        node('lane-label').textContent = laneTrack.name
        node('cues').replaceChildren(...laneTrack.cues.map(cue=>{
          const button=document.createElement('button')
          button.type='button'
          button.dataset.captionCue=cue.id
          button.style.left=(cue.start*100/timeline().frames)+'%'
          button.style.width=((cue.end-cue.start)*100/timeline().frames)+'%'
          button.title=cue.text
          button.setAttribute('aria-label',`Edit caption from frame ${cue.start} to ${cue.end}: ${cue.text}`)
          button.textContent=cue.text.replaceAll('\n',' ')
          button.addEventListener('click',()=>{
            hooks.seek(cue.start)
            open(laneTrack.id,cue.id)
          })
          return button
        }))
      }
      panelKey=next
    }
    node('cues').style.setProperty('--caption-playhead',(hooks.frame()*100/timeline().frames)+'%')
    if (dialog.open || titleDialog.open) syncForms()
  }

  function syncForms() {
    const track=chosen()
    const stale=revision!==hooks.state().revision
    const staleTitle=titleRevision!==hooks.state().revision
    if (dialog.open && stale && !busy) report('The project changed. Load the latest values before editing.')
    if (titleDialog.open && staleTitle && !busy) titleNode('status').textContent='The project changed. Load the latest values before editing.'
    node('reload').hidden=!stale
    titleNode('reload').hidden=!staleTitle
    titleNode('save').disabled=busy || staleTitle
    for (const field of [...titleForm.elements].filter(field=>field.matches('input, textarea, select'))) {
      field.disabled=staleTitle || busy
    }
    for (const field of [...trackForm.elements].filter(field=>field.matches('input, select'))) {
      field.disabled=stale || busy || Boolean(track?.locked && !creatingTrack && field.name!=='locked')
    }
    node('track-save').disabled=stale || busy
    node('track-remove').disabled=stale || busy || !track || track.locked || track.cues.length>0 || creatingTrack
    for (const ext of ['srt','vtt']) node('export-'+ext).disabled=stale || busy || creatingTrack || !track || Boolean(sidecarDownload)
    node('import').disabled=stale || busy
    node('new-track').disabled=stale || busy
    node('import-open').disabled=stale || busy
    const locked=stale || busy || !track || track.locked
    for (const field of [...cueForm.elements].filter(field=>field.matches('input, textarea'))) {
      field.disabled=locked
    }
    for (const key of ['cue-save','start-here','end-here']) node(key).disabled=locked
    node('cue-remove').disabled=locked || !cue()
    node('seek').disabled=!cue()
    const current = cue()
    node('split').disabled=locked || !current || hooks.frame()<=current.start || hooks.frame()>=current.end
    const next = followingCue()
    const dirty = current && (cueForm.elements.start.valueAsNumber !== current.start ||
      cueForm.elements.end.valueAsNumber !== current.end || cueForm.elements.text.value !== current.text)
    const available = current && firstFreeCaptionStart(track.cues,timeline().frames,current.end-current.start,0)!==null
    node('cue-operations').hidden = !current
    node('merge').disabled = locked || !next || Boolean(dirty)
    node('copy').disabled = locked || !available || Boolean(dirty)
    copyStart.disabled = node('copy').disabled
    node('unsaved-note').hidden = !dirty || locked
    const gap = next && current ? next.start-current.end : 0
    node('merge-gap').hidden = gap===0
    node('merge-gap').textContent = gap===1 ? 'The merged cue also covers one empty frame.'
      : gap>0 ? `The merged cue also covers ${gap} empty frames.` : ''
    node('copy-note').hidden = available || !current
    node('copy-note').textContent = 'There is no free interval long enough for this cue.'
    gestures.sync()
  }

  function paintCue() {
    const current=cue(), start=hooks.frame()
    markFields(cueForm,current ? {start:current.start,end:current.end,text:current.text}
      : {start,end:Math.min(timeline().frames,start+Math.round(timeline().fps*2)),text:''})
    cueForm.elements.start.max=timeline().frames-1
    cueForm.elements.end.max=timeline().frames
    cueSelect.value=current?.id || ''
    if (current) {
      const length = current.end-current.start
      const find = from=>firstFreeCaptionStart(chosen().cues,timeline().frames,length,from)
      copyStart.max = timeline().frames-length
      copyStart.value = find(Math.max(current.end,start)) ?? find(0) ?? ''
    } else copyStart.value = ''
    syncForms()
  }

  function paint() {
    const track=chosen()
    trackSelect.replaceChildren(new Option('Select a track',''),...tracks().map(track=>new Option(track.name,track.id)))
    trackSelect.value=track?.id || ''
    trackForm.hidden=!creatingTrack && !track
    node('track-heading').textContent=creatingTrack ? 'New caption track' : 'Track settings'
    node('cue-editor').hidden=!track || creatingTrack
    const style=creatingTrack ? initialStyle : track?.style || initialStyle
    const fonts=new Map()
    for (const layer of hooks.state().layers) {
      const face=layer.typography
      if (face) fonts.set(face.font,[face.family,face.style].filter(Boolean).join(' '))
    }
    for (const collection of hooks.state().font_collections||[]) {
      for (const face of collection.fonts) fonts.set(face.font,[face.family,face.style].filter(Boolean).join(' '))
    }
    if (style.font && !fonts.has(style.font)) fonts.set(style.font,'Current embedded font')
    trackForm.elements.font.replaceChildren(new Option('DejaVu Sans (bundled)',''),...[...fonts].map(([id,name])=>new Option(name,id)))
    markFields(trackForm,{name:creatingTrack?'':track?.name||'',language:creatingTrack?'und':track?.language||'und',
      enabled:creatingTrack||Boolean(track?.enabled),locked:creatingTrack?false:Boolean(track?.locked),
      ...style,font:style.font||'',size:style.size*100,margin:style.margin*100})
    paintCueChoices()
    panelKey=''
    sync()
  }

  function paintCueChoices() {
    cueSelect.replaceChildren(new Option('New cue at playhead',''),...(chosen()?.cues||[]).map(cue=>new Option(`${cue.start}–${cue.end}  ${cue.text.split('\n')[0]}`,cue.id)))
    paintCue()
  }

  function open(track, id='') {
    revision=hooks.state().revision
    trackId=track || trackId || tracks()[0]?.id || ''
    cueId=id
    creatingTrack=!tracks().length
    importForm.hidden=true
    node('copy-details').open=false
    document.getElementById('caption-gesture-panel').open=false
    gestures.reset()
    dialog.showModal()
    report('')
    paint()
  }

  async function mutate(run, before, onSaved, saveStatus=report) {
    if (busy || before!==hooks.state().revision) {syncForms();return}
    busy=true
    syncForms()
    try {
      let error
      const saved=await run(before,message=>{error=message})
      if (saved) {
        onSaved()
        saveStatus('Saved.')
      } else {
        saveStatus(error || 'Could not save this edit.')
      }
    } finally {
      busy=false
      sync()
    }
  }

  const commit=(changes,before,onSaved,saveStatus=report)=>mutate(
    (revision,error)=>hooks.apply(changes,revision,error),before,onSaved,saveStatus)
  const timingSaved=onSaved=>{
    revision=hooks.state().revision
    paintCueChoices()
    onSaved(revision)
  }
  const gestures=VideoCaptionGestures.mount({
    context:()=>{
      const current=cue()
      return {open:dialog.open, project:hooks.project(), revision, latest:hooks.state()?.revision,
        track:chosen(), cue:cueId, busy,
        dirty:current ? cueForm.elements.start.valueAsNumber!==current.start ||
          cueForm.elements.end.valueAsNumber!==current.end || cueForm.elements.text.value!==current.text :
          Boolean(cueForm.elements.text.value)}
    },
    preview:hooks.previewTiming,
    refresh:hooks.refreshTiming,
    apply:(change,revision,onSaved,error)=>commit([change],revision,()=>timingSaved(onSaved),error),
    undo:(revision,onSaved,error)=>mutate(hooks.undoTiming,revision,()=>timingSaved(onSaved),error),
  })
  dialog.addEventListener('close',()=>gestures.reset())

  node('open').addEventListener('click',()=>open())
  node('close').addEventListener('click',()=>dialog.close())
  node('reload').addEventListener('click',()=>{
    revision=hooks.state().revision
    creatingTrack=!tracks().length
    if (!chosen()) trackId=tracks()[0]?.id || ''
    report('Loaded the latest saved values.')
    paint()
  })
  node('new-track').addEventListener('click',()=>{
    creatingTrack=true
    importForm.hidden=true
    paint()
    trackForm.elements.name.focus()
  })
  node('import-open').addEventListener('click',()=>{
    importForm.hidden=!importForm.hidden
    if (!importForm.hidden) importForm.elements.sidecar.focus()
  })
  importForm.elements.sidecar.addEventListener('change',()=>{
    const file=importForm.elements.sidecar.files[0]
    if (file) importForm.elements.name.value=file.name.replace(/\.[^.]+$/,'').slice(0,100)
  })
  importForm.addEventListener('submit',async event=>{
    event.preventDefault()
    const before=revision, file=importForm.elements.sidecar.files[0]
    if (!file || file.size>512*1024) {report('Choose an SRT or WebVTT file up to 512 KiB.');return}
    const format=file.name.split('.').at(-1)?.toLowerCase()
    if (!['srt','vtt'].includes(format)) {report('Use an .srt or .vtt sidecar.');return}
    const {name,language}=values(importForm,['name','language'])
    let source
    try {source=new TextDecoder('utf-8',{fatal:true}).decode(await file.arrayBuffer())}
    catch {report('The sidecar must be valid UTF-8.');return}
    if (!dialog.open || before!==revision) return
    const track=newTrackId()
    commit([{op:'import_captions',track,format,name,language,source}],before,()=>{
      revision=hooks.state().revision
      trackId=track;cueId='';creatingTrack=false
      importForm.reset();importForm.hidden=true
      paint()
    })
  })
  trackSelect.addEventListener('change',()=>{
    trackId=trackSelect.value;cueId='';creatingTrack=false;paint()
  })
  trackForm.addEventListener('submit',event=>{
    event.preventDefault()
    const {name,language,enabled,locked,size,margin,font,fill,background,align,anchor}=values(trackForm,
      ['name','language','enabled','locked','size','margin','font','fill','background','align','anchor'])
    const style={size:size/100,margin:margin/100,fill,background,align,anchor,...(font || chosen()?.style.font ? {font} : {})}
    const id=creatingTrack?newTrackId():trackId
    const edit=chosen()?.locked && !creatingTrack ? {op:'set_caption_track',id,locked}
      : {op:'set_caption_track',id,name,language,enabled,locked,style}
    const edits=creatingTrack?[{op:'add_caption_track',id,name,language},edit]:[edit]
    commit(edits,revision,()=>{
      revision=hooks.state().revision
      trackId=id;creatingTrack=false;paint()
    })
  })
  node('track-remove').addEventListener('click',()=>commit([{op:'remove_caption_track',id:trackId}],revision,()=>{
    revision=hooks.state().revision;trackId=tracks()[0]?.id||'';cueId='';creatingTrack=!tracks().length;paint()
  }))
  dialog.addEventListener('close',()=>sidecarDownload?.abort())
  for (const ext of ['srt','vtt']) node('export-'+ext).addEventListener('click',async()=>{
    if (sidecarDownload) return
    const id=trackId, before=revision
    const controller=new AbortController()
    sidecarDownload=controller
    const active=()=>dialog.open && !creatingTrack && trackId===id && before===revision
    syncForms()
    try {
      if (await hooks.download(ext,id,before,controller.signal,active)) report('Sidecar downloaded.')
    } catch(error) {
      if (!controller.signal.aborted && active()) report(error.message)
    } finally {
      sidecarDownload=undefined
      if (dialog.open) syncForms()
    }
  })
  cueSelect.addEventListener('change',()=>{cueId=cueSelect.value;paintCue()})
  node('seek').addEventListener('click',()=>{if(cue())hooks.seek(cue().start)})
  node('start-here').addEventListener('click',()=>{cueForm.elements.start.value=hooks.frame();syncForms()})
  node('end-here').addEventListener('click',()=>{cueForm.elements.end.value=hooks.frame();syncForms()})
  cueForm.addEventListener('input',syncForms)
  node('merge').addEventListener('click',()=>commit(
    [{op:'merge_caption_with_next',track:trackId,id:cueId}],revision,()=>{
      revision=hooks.state().revision;paint()
      cueSelect.focus({preventScroll:true})
    }
  ))
  copyStart.addEventListener('keydown',event=>{
    if (event.key==='Enter' && !node('copy').disabled) {
      event.preventDefault()
      node('copy').click()
    }
  })
  node('copy').addEventListener('click',()=>{
    if (!copyStart.reportValidity() || !Number.isInteger(copyStart.valueAsNumber)) {
      report('Enter a start frame for the duplicate.')
      return
    }
    const id = newCueId()
    const change = {op:'duplicate_caption',track:trackId,id:cueId,new_id:id,start:copyStart.valueAsNumber}
    commit([change],revision,()=>{
      revision=hooks.state().revision
      cueId=id
      node('copy-details').open=false
      paint()
      cueSelect.focus({preventScroll:true})
    })
  })
  cueForm.addEventListener('submit',event=>{
    event.preventDefault()
    const id=cue()?.id || newCueId()
    const fields=values(cueForm,['start','end','text'])
    commit([{op:cue()?'set_caption':'add_caption',track:trackId,id,...fields}],revision,()=>{
      revision=hooks.state().revision;cueId=id;paint()
    })
  })
  node('cue-remove').addEventListener('click',()=>commit([{op:'remove_caption',track:trackId,id:cueId}],revision,()=>{
    revision=hooks.state().revision;cueId='';paint()
  }))
  node('split').addEventListener('click',()=>{
    const id=newCueId()
    commit([{op:'split_caption',track:trackId,id:cueId,frame:hooks.frame(),new_id:id}],revision,()=>{
      revision=hooks.state().revision;cueId=id;paint()
    })
  })
  previewSelect.addEventListener('change',()=>{
    preview=previewSelect.value;overlayStatus('');hooks.redraw();sync()
  })

  function paintTitle(layer) {
    const board=hooks.board(), start=hooks.frame()
    const existing=layer && layer.typography && layer.span
    titleId=existing?layer.id:null
    titleRevision=hooks.state().revision
    markFields(titleForm,existing?{...layer.span,x:layer.x,y:layer.y,fill:layer.fill,text:layer.typography.text,
      size:layer.typography.size,align:layer.typography.align}
      : {start,end:Math.min(timeline().frames,start+Math.round(timeline().fps*3)),
        x:board.x+board.width*0.08,y:board.y+board.height*0.12,
        fill:'#ffffff',size:Math.max(1,board.height*0.085),align:'left',text:''})
    titleForm.elements.start.max=timeline().frames-1
    titleForm.elements.end.max=timeline().frames
    syncForms()
  }
  for (const mode of ['open','edit']) titleNode(mode).addEventListener('click',()=>{
    titleDialog.showModal()
    titleNode('status').textContent=''
    paintTitle(mode==='edit'?hooks.selected():null)
  })
  titleNode('close').addEventListener('click',()=>titleDialog.close())
  titleNode('reload').addEventListener('click',()=>{
    const target=titleId&&hooks.state().layers.find(layer=>layer.id===titleId)
    titleNode('status').textContent='Loaded the latest saved values.'
    paintTitle(target)
  })
  titleForm.addEventListener('submit',event=>{
    event.preventDefault()
    const {text,start,end,x,y,size,fill,align}=values(titleForm,['text','start','end','x','y','size','fill','align'])
    const id=titleId || makeId('title-',new Set(hooks.state().layers.map(layer=>layer.id)))
    const edits=titleId ? [{op:'set_text',id,text,size,align},{op:'move',id,x,y},{op:'set',id,fill},{op:'set_span',id,start,end}]
      : [{op:'add_title',id,text,start,end,x,y,size,fill,align}]
    commit(edits,titleRevision,()=>{titleDialog.close();hooks.seek(start)},message=>{titleNode('status').textContent=message})
  })

  function draw(art,board) {
    const track=tracks().find(track=>track.id===preview&&track.enabled)
    const frame=hooks.frame()
    const active=track?.cues.find(cue=>frame>=cue.start&&frame<cue.end)
    if (!active) {
      pendingOverlay?.controller.abort()
      pendingOverlay=null
      overlayStatus('')
      return
    }
    const revision=hooks.state().revision
    const key=JSON.stringify([revision,board.id,preview,active.id])
    if (latestOverlay?.key===key) {
      if (latestOverlay.layers) {
        if (!node('preview-status').hidden) overlayStatus('')
        hooks.paint(art,latestOverlay.layers)
      }
      else overlayStatus(latestOverlay.error)
      return
    }
    if (pendingOverlay?.key===key) return
    pendingOverlay?.controller.abort()
    overlayStatus('')
    const controller=new AbortController()
    pendingOverlay={key,controller}
    hooks.overlay({revision,track:preview,frame:active.start},board,controller.signal).then(({layers})=>{
      if (controller.signal.aborted) return
      latestOverlay={key,layers}
      hooks.redraw()
    }).catch(error=>{
      if (controller.signal.aborted) return
      latestOverlay={key,error:error.message}
      hooks.redraw()
    }).finally(()=>{
      if (pendingOverlay?.key===key) pendingOverlay=null
    })
  }

  return {sync, draw, reset(){
    pendingOverlay?.controller.abort()
    pendingOverlay=latestOverlay=null
    preview=trackId=cueId=panelKey=previewKey=''
    overlayStatus('')
    if(dialog.open)dialog.close()
    if(titleDialog.open)titleDialog.close()
  }}
}
