/* global $, doc, mode, request, projectPrefix, activeBoard, videoPosition, reloadState, apply, edit, saveDownload, focusControl */
const VideoGuidesStudio = (() => {
  const get = name => $('#video-guides-' + name)
  const available = () => mode === 'video' && Boolean(doc?.timeline)
  const label = guide => `${guide.id} · ${guide.axis}`
  const stale = 'The composition changed. Review the latest revision before editing.'
  let session

  const markup = () => `
    <dialog id="video-guides-dialog" aria-labelledby="video-guides-title">
      <header class="line between"><h2 id="video-guides-title">Composition guides</h2>
        <button type="button" id="video-guides-close">Close</button></header>
      <form id="video-guides-frame-form">
        <label>Timeline frame <input id="video-guides-frame" type="number" min="0" step="1" required></label>
        <div class="publication-actions">
          <button type="submit" id="video-guides-render">Review frame</button>
          <label class="video-guides-check"><input id="video-guides-show" type="checkbox" checked> Show guides</label>
          <button type="button" id="video-guides-refresh" hidden>Review latest revision</button>
        </div>
      </form>
      <p id="video-guides-status" role="status"></p>
      <figure id="video-guides-proof" hidden>
        <div class="video-guides-stage">
          <img id="video-guides-image" alt="Rendered Video composition frame">
          <div id="video-guides-lines" aria-hidden="true"></div>
        </div>
        <figcaption id="video-guides-caption"></figcaption>
      </figure>
      <form id="video-guides-edit-form">
        <label>Guide <select id="video-guides-selection"></select></label>
        <div id="video-guides-new">
          <label>Guide ID <input id="video-guides-id" type="text" maxlength="64" pattern="[A-Za-z_][A-Za-z0-9_.\\-]*" required></label>
          <label>Orientation <select id="video-guides-axis"><option value="vertical">Vertical</option><option value="horizontal">Horizontal</option></select></label>
          <label>Position unit <select id="video-guides-unit"><option value="pixels">Pixels</option><option value="percent">Percent</option></select></label>
        </div>
        <label><span id="video-guides-position-label">Position</span><input id="video-guides-position" type="number" min="-1000000" max="1000000" step="any" required></label>
        <div class="publication-actions">
          <button type="submit" id="video-guides-review">Review new guide</button>
          <button type="button" id="video-guides-convert" hidden>Review unit conversion</button>
          <button type="button" id="video-guides-remove" hidden>Review removal</button>
          <button type="button" id="video-guides-clear">Review clear all</button>
          <button type="button" id="video-guides-lock">Review lock</button>
        </div>
      </form>
      <details>
        <summary>Guide settings file</summary>
        <label>Settings JSON <input type="file" id="video-guides-file" accept=".json,application/json"></label>
        <label class="video-guides-check"><input type="checkbox" id="video-guides-replace"> Replace existing guides</label>
        <div class="publication-actions">
          <button type="button" id="video-guides-import">Review imported guides</button>
          <button type="button" id="video-guides-export">Download guide settings</button>
        </div>
      </details>
      <div id="video-guides-review-result" hidden>
        <p id="video-guides-summary"></p>
        <button type="button" id="video-guides-apply">Apply reviewed guides</button>
      </div>
      <button type="button" id="video-guides-undo">Undo guide edit</button>
      <ul id="video-guides-positions" aria-label="Resolved guide positions"></ul>
    </dialog>`

  function visible(state) {
    return session === state && state?.prefix === projectPrefix && get('dialog').open
  }

  function fresh(state) {
    return visible(state) && state.revision === doc.revision
  }

  function selected() {
    return session?.view?.guides.find(item=>item.guide.id===get('selection').value)
  }

  function display(view, staged) {
    const rows = view?.guides || []
    get('lines').replaceChildren(...rows.filter(item=>item.in_view && get('show').checked).map(item=>{
      const line = document.createElement('span')
      line.className = item.guide.axis
      line.style.setProperty('--guide-position', `${item.position_percent}%`)
      return line
    }))
    const format = new Intl.NumberFormat(undefined,{maximumFractionDigits:6})
    get('positions').replaceChildren(...rows.map(item=>{
      const node = document.createElement('li')
      node.textContent = `${label(item.guide)} · ${format.format(item.position_px)} px (${format.format(item.position_percent)}%)${item.in_view?'':' · Outside image'}`
      return node
    }))
    if (!view || !session?.image) return
    get('caption').textContent = `Frame ${session.image.monitor.frame} · ${view.board} · Revision ${session.revision}${staged?' · Proposed guides':''}`
  }

  function sync() {
    const opener = get('open')
    if (opener) opener.hidden = !available()
    const state = session
    if (!state) return
    if (!available() || state.prefix !== projectPrefix) {
      get('dialog').close()
      return
    }
    const outdated = !fresh(state)
    if (outdated && !state.saving) {
      state.message = stale
      state.review = state.image = null
    }
    const busy = Boolean(state.pending || state.saving)
    const guide = selected(), view = state.view
    const locked = !view || view.locked
    get('status').textContent = state.message
    get('refresh').hidden = !outdated
    get('refresh').disabled = busy
    get('render').disabled = busy || outdated
    get('selection').disabled = busy || outdated || !view
    get('new').hidden = Boolean(guide)
    get('id').disabled = Boolean(guide) || locked || busy || outdated
    for (const field of ['axis','unit','position']) get(field).disabled = busy || outdated || locked
    get('position-label').textContent = guide ? 'Target position (pixels)' : 'Position'
    get('review').textContent = guide ? 'Review move' : 'Review new guide'
    get('review').disabled = busy || outdated || locked
    get('convert').textContent = guide?.guide.unit === 'pixels' ? 'Review conversion to percent' : 'Review conversion to pixels'
    for (const field of ['convert','remove']) {
      get(field).hidden = !guide
      get(field).disabled = busy || outdated || locked
    }
    get('clear').disabled = busy || outdated || locked || !view?.guides.length
    get('lock').disabled = busy || outdated || !view
    get('lock').textContent = view?.locked ? 'Review unlock' : 'Review lock'
    get('export').disabled = busy || outdated || !view
    get('file').disabled = busy || outdated || locked
    get('replace').disabled = busy || outdated || locked
    get('import').disabled = busy || outdated || locked || !get('file').files.length
    get('review-result').hidden = !state.review
    get('apply').disabled = busy || outdated || !state.review?.changed
    get('undo').disabled = busy || outdated || state.undoRevision !== state.revision
    get('proof').hidden = outdated || !state.image
    display(outdated ? null : (state.review?.after || view), Boolean(state.review))
  }

  function fillSelection(id='') {
    const select=get('selection')
    select.replaceChildren(new Option('New guide',''),...session.view.guides.map(({guide})=>new Option(label(guide),guide.id)))
    select.value = session.view.guides.some(item=>item.guide.id===id) ? id : ''
    get('position').value = selected()?.position_px ?? 50
    get('id').value = ''
  }

  async function read() {
    const state=session
    if (!fresh(state)) return
    state.pending?.abort()
    const controller=new AbortController()
    const selectedId=get('selection').value
    const frameNumber=get('frame').valueAsNumber
    const validFrame=Number.isInteger(frameNumber) && frameNumber>=0 && frameNumber<doc.timeline.frames
    state.pending=controller
    state.review=state.image=state.view=null
    state.message='Reading composition guides…'
    sync()
    const query={revision:state.revision,board:state.board}
    try {
      const data=await request(state.prefix+'/video-guides?'+new URLSearchParams(query),{signal:controller.signal})
      if (!fresh(state) || controller.signal.aborted) return
      state.view=data.view
      fillSelection(selectedId)
      if (!validFrame) {
        state.message=`Enter a timeline frame from 0 to ${doc.timeline.frames-1} to review the picture.`
        return
      }
      state.message='Rendering composition frame…'
      sync()
      const frame=await request(state.prefix+'/video-frame-monitor?'+new URLSearchParams({...query,frame:frameNumber}),{signal:controller.signal})
      if (!fresh(state) || controller.signal.aborted) return
      state.image=frame
      get('image').src='data:image/png;base64,'+frame.png
      state.message=state.view.locked ? 'Composition guides are locked.' : 'Review an edit to preview it over the frame.'
    } catch (error) {
      if (visible(state) && !controller.signal.aborted) state.message=error.message
    } finally {
      if (state.pending===controller) state.pending=null
      if (visible(state)) sync()
    }
  }

  async function preview(change) {
    const state=session
    if (!fresh(state) || state.pending || state.saving) return
    const controller = new AbortController()
    state.pending=controller
    state.review=null
    const proposal={op:'edit_video_guides',board:state.board,edit:change}
    state.message='Reviewing guide edit…'
    sync()
    try {
      const plan=await request(state.prefix+'/preview-edit',{
        method:'POST',headers:{'Content-Type':'application/json'},signal:controller.signal,
        body:JSON.stringify({revision:state.revision,change:proposal}),
      })
      if (!fresh(state) || controller.signal.aborted || plan.revision!==state.revision) return
      state.review={...plan,proposal}
      get('summary').textContent = `${plan.before.guides.length} → ${plan.after.guides.length} guides · ${plan.after.locked?'Locked':'Unlocked'}`
      state.message=plan.changed ? 'Review the proposed guide positions.' : 'The guide settings are already current.'
    } catch(error) {
      if (visible(state) && !controller.signal.aborted) state.message=error.message
    } finally {
      if (state.pending===controller) state.pending=null
      if (visible(state)) sync()
    }
  }

  function clearReview() {
    const state=session
    if (!state?.review) return
    state.review=null
    state.message='Review the revised guide edit.'
    sync()
  }

  async function save(undo) {
    const state=session
    if (!fresh(state) || state.pending || state.saving) return
    if (undo ? state.undoRevision!==state.revision : !state.review?.changed) return
    const prior=state.revision
    const proposal=state.review?.proposal
    state.saving=true
    state.review=null
    sync()
    const notify=message=>{ if (visible(state)) state.message=message }
    try {
      const saved=undo ? await edit('undo',undefined,prior,notify) : await apply([proposal],prior,notify)
      if (!visible(state) || !saved) return
      if (doc.revision !== prior+1) {
        state.message=stale
        return
      }
      state.revision=doc.revision
      state.undoRevision=undo ? null : doc.revision
      await read()
      if (fresh(state)) {
        const message=undo ? 'Guide edit undone.' : 'Composition guides saved.'
        state.message=state.image ? message : message+' '+state.message
      }
    } catch(error) {
      notify(error.message)
    } finally {
      state.saving=false
      if (visible(state)) sync()
    }
  }

  function mount() {
    get('open').addEventListener('click',()=>{
      if (!available()) return
      session={prefix:projectPrefix,revision:doc.revision,board:activeBoard().id,message:''}
      get('frame').max=doc.timeline.frames-1
      get('frame').value=Math.min(videoPosition(),doc.timeline.frames-1)
      get('selection').replaceChildren()
      get('file').value=''
      get('replace').checked=false
      get('dialog').showModal()
      get('frame').focus()
      void read()
    })
    get('close').addEventListener('click',()=>get('dialog').close())
    get('dialog').addEventListener('close',()=>{
      session?.pending?.abort()
      session=null
      get('image').removeAttribute('src')
      focusControl(get('open'))
    })
    get('refresh').addEventListener('click',async()=>{
      const state=session
      try {
        await reloadState()
        if (!visible(state)) return
        state.revision=doc.revision
        state.board=activeBoard().id
        get('frame').max=doc.timeline.frames-1
        get('frame').value=Math.min(get('frame').valueAsNumber||0,doc.timeline.frames-1)
        await read()
      } catch(error) {
        if (visible(state)) {state.message=error.message;sync()}
      }
    })
    get('frame-form').addEventListener('submit',event=>{event.preventDefault();void read()})
    get('show').addEventListener('change',sync)
    get('edit-form').addEventListener('input',clearReview)
    get('selection').addEventListener('change',()=>{
      const value=selected()?.position_px
      get('position').value=value ?? 50
      clearReview()
      sync()
    })
    get('edit-form').addEventListener('submit',event=>{
      event.preventDefault()
      const position=get('position').valueAsNumber
      const guide=selected()?.guide
      if (guide) void preview({action:'move',id:guide.id,position_px:position})
      else void preview({action:'add',guide:{id:get('id').value,axis:get('axis').value,unit:get('unit').value,position}})
    })
    get('convert').addEventListener('click',()=>{
      const guide=selected()?.guide
      if (guide) void preview({action:'convert',id:guide.id,unit:guide.unit==='pixels'?'percent':'pixels'})
    })
    get('remove').addEventListener('click',()=>{if(selected())void preview({action:'remove',id:selected().guide.id})})
    get('clear').addEventListener('click',()=>preview({action:'clear'}))
    get('lock').addEventListener('click',()=>preview({action:'lock',locked:!session.view.locked}))
    for (const field of ['file','replace']) get(field).addEventListener('change',()=>{clearReview();sync()})
    get('import').addEventListener('click',async()=>{
      const state=session,file=get('file').files[0],replace=get('replace').checked
      if (!fresh(state) || !file) return
      try {
        if (file.size > 16384) throw Error('Guide settings exceed 16 KiB.')
        const settings_json=await file.text()
        if (fresh(state) && file===get('file').files[0] && replace===get('replace').checked) {
          await preview({action:'import',settings_json,replace})
        }
      } catch(error) {
        if (visible(state)) {state.message=error.message;sync()}
      }
    })
    get('export').addEventListener('click',()=>{
      const state=session
      if (!fresh(state) || !state.view) return
      const settings={version:1,guides:state.view.guides.map(item=>item.guide)}
      saveDownload(new Blob([JSON.stringify(settings,null,2)+'\n'],{type:'application/json'}),'video-guide-settings.json')
    })
    get('apply').addEventListener('click',()=>save(false))
    get('undo').addEventListener('click',()=>save(true))
  }

  return {markup,mount,sync}
})()
