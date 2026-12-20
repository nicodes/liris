/* global $, doc, mode, layers, busy, playback, projectPrefix, videoFrame, itemLocked, escape, focusControl, pngAssetPath, apply, stopVideo, seekVideo, toggleVideo, reloadState, say, jsonReply */
const MulticamStudio = (() => {
  let session
  const el = name => $('#multicam-' + name)
  const neutral = {exposure:0,contrast:0,saturation:100}
  const graded = grade => grade && (grade.exposure !== 0 || grade.contrast !== 0 || grade.saturation !== 100)
  const stale = () => session?.revision !== doc.revision
  const opts = (items, select) => items.map(([id,name]) => `<option value="${escape(id)}" ${id===select?'selected':''}>${escape(name)}</option>`).join('')
  const previewPath = (frame, angle) => projectPrefix + '/multicam.png?' + new URLSearchParams({
    revision:doc.revision,frame,...(angle ? {angle} : {}),
  })
  const currentCut = (program, frame) => program?.cuts.findLast(cut => cut.frame <= frame)
  const enabled = () => mode === 'video' && Boolean(doc?.timeline)

  function frameAsset(frame, id) {
    const program = doc.multicam
    if (!program || frame < program.span.start || frame >= program.span.end) return ''
    const cut = currentCut(program,frame)
    const angle = program.angles.find(camera => camera.id === (id || cut?.angle))
    if (!angle) return ''
    const index = angle.offset + frame - program.span.start
    const asset = layers.get(angle.id)?.raster?.sequence?.frames[index]
    if (!asset) return ''
    return graded(angle.grade) || !id && graded(cut.grade) ? previewPath(frame,id) : asset
  }

  function sourceOptions() {
    const linked = new Set((doc.audio?.clips || []).map(clip => clip.linked_layer).filter(Boolean))
    const grouped = new Set((doc.groups || []).flatMap(group => [...group.members, group.clip].filter(Boolean)))
    return doc.layers.filter(layer => layer.raster?.sequence && !layer.raster.mask && !itemLocked(layer)
      && !linked.has(layer.id) && !grouped.has(layer.id)).map(layer => [layer.id,layer.name || layer.id])
  }

  function audioOptions(selected) {
    const clips = (doc.audio?.clips || []).filter(clip => !clip.linked_layer)
    return opts([['','No nominated recorder'], ...clips.map(clip=>[clip.id,clip.name||clip.id])],selected || '')
  }

  function programId() {
    const used = new Set([...doc.layers,...(doc.groups || [])].map(item=>item.id))
    let id='multicam-program', suffix=2
    while (used.has(id)) id='multicam-program-'+suffix++
    return id
  }

  function addCamera(value, offset=0) {
    const target = el('create-angles')
    if (target.children.length >= 8) return
    const row = document.createElement('div')
    row.className = 'multicam-source'
    row.innerHTML = `<label>Source layer<select name="source" required>${opts([['','Choose camera'],...sourceOptions()],value)}</select></label>
      <label>Source offset<input name="offset" type="number" step="1" value="${offset}" required></label>
      <button type="button" data-multicam-action="remove-camera" aria-label="Remove camera">Remove</button>`
    target.append(row)
    sync()
  }

  function settingsForm(program) {
    const range = program.span
    const cut = currentCut(program,videoFrame)
    const selected = program.angles.find(camera=>camera.id===cut?.angle) || program.angles[0]
    return `<section aria-label="Camera monitor">
      <div class="multicam-monitor-tools">
        <label>Timeline frame<input id="multicam-frame" type="number" min="0" max="${doc.timeline.frames-1}" value="${videoFrame}"></label>
        <button type="button" data-multicam-action="play" id="multicam-play">Play</button>
      </div>
      <p id="multicam-now" aria-live="off"></p>
      <div class="multicam-grid" id="multicam-grid">${program.angles.map(angle=>`<button type="button" class="multicam-camera" data-multicam-action="switch" data-angle="${escape(angle.id)}">
        <img alt="" width="160" height="90" hidden><span>${escape(angle.name)}</span><small></small></button>`).join('')}</div>
    </section>
    <details open>
      <summary>Picture cuts</summary>
      <ol id="multicam-cut-list">${program.cuts.map((cut,index)=>`<li>
        <button type="button" data-multicam-action="seek" data-frame="${cut.frame}">Frame ${cut.frame}</button>
        <span>${escape(program.angles.find(angle=>angle.id===cut.angle)?.name || cut.angle)}</span>
        ${index?`<button type="button" data-multicam-action="remove-cut" data-frame="${cut.frame}" aria-label="Remove cut at frame ${cut.frame}">Remove</button>`:''}</li>`).join('')}</ol>
    </details>
    <details open>
      <summary>Color grade</summary>
      <form id="multicam-grade-form" data-multicam-form="grade">
        <label>Grade target<select id="multicam-grade-target" name="target">
          <optgroup label="Camera angles">${opts(program.angles.map(angle=>[`angle:${angle.id}`,angle.name]),'angle:'+selected.id)}</optgroup>
          <optgroup label="Picture cuts">${opts(program.cuts.map(cut=>[`frame:${cut.frame}`,`Cut at frame ${cut.frame}`]))}</optgroup>
        </select></label>
        <div class="multicam-fields">
          <label>Exposure (stops)<input name="exposure" type="number" min="-4" max="4" step="any" required></label>
          <label>Contrast<input name="contrast" type="number" min="-100" max="100" step="any" required></label>
          <label>Saturation<input name="saturation" type="number" min="0" max="200" step="any" required></label>
        </div>
        <div class="multicam-actions"><button type="submit" class="cta">Save grade</button>
          <button type="button" data-multicam-action="reset-grade">Reset controls</button></div>
      </form>
    </details>
    <details>
      <summary>Sync and audio</summary>
      <form id="multicam-angle-form" data-multicam-form="angle">
        <label>Camera<select name="angle">${opts(program.angles.map(angle=>[angle.id,angle.name]),selected.id)}</select></label>
        <label>Source layer<select name="source"></select></label>
        <div class="multicam-fields">
          <label>Camera name<input name="name" maxlength="128" required></label>
          <label>Source offset<input name="offset" type="number" step="1" required></label>
        </div>
        <button type="submit">Save camera</button>
      </form>
      <form id="multicam-audio-form" data-multicam-form="audio">
        <label>Continuous audio clip<select name="audio">${audioOptions(program.audio)}</select></label>
        <button type="submit">Save audio choice</button>
        <small>The recorder plays once through the existing mixer. Camera switches change picture.</small>
      </form>
    </details>
    <details>
      <summary>Program range</summary>
      <form id="multicam-range-form" data-multicam-form="range">
        <div class="multicam-fields">
          <label>First frame<input name="start" type="number" min="0" value="${range.start}" required></label>
          <label>End (exclusive)<input name="end" type="number" min="1" max="${doc.timeline.frames}" value="${range.end}" required></label>
        </div>
        <button type="submit">Save program range</button>
      </form>
      <button type="button" data-multicam-action="remove-program">Remove program and restore sources</button>
    </details>
    <details>
      <summary>Flatten multicam</summary>
      <button type="button" data-multicam-action="plan-flatten">Preview flatten</button>
      <section id="multicam-flatten-plan" hidden>
        <p id="multicam-flatten-summary" role="status"></p>
        <ol id="multicam-flatten-clips"></ol>
        <button type="button" data-multicam-action="flatten">Flatten to editable clips</button>
      </section>
    </details>`
  }

  function creationForm() {
    const first = sourceOptions()[0]?.[0]
    const length = layers.get(first)?.raster?.sequence?.frames.length
    const end = Math.min(doc.timeline.frames,videoFrame+(length || doc.timeline.frames))
    return `<form id="multicam-create-form" data-multicam-form="create">
      <label>Program name<input name="name" value="Multicam program" maxlength="128" required></label>
      <div class="multicam-fields">
        <label>First frame<input name="start" type="number" min="0" max="${doc.timeline.frames-1}" value="${videoFrame}" required></label>
        <label>End (exclusive)<input name="end" type="number" min="1" max="${doc.timeline.frames}" value="${end}" required></label>
      </div>
      <fieldset><legend>Camera sources</legend><div id="multicam-create-angles"></div>
        <button type="button" data-multicam-action="add-camera" id="multicam-add-camera">Add camera</button>
        <small>Choose two timed picture layers. Source offsets are frame indices at the program start. Original picture layers are hidden until you remove the program.</small>
      </fieldset>
      <label>Continuous audio clip<select name="audio">${audioOptions()}</select></label>
      <button type="submit" id="multicam-create-save" class="cta">Create program</button>
    </form>`
  }

  function render(preserve = false) {
    if (!session) return
    const opened = [...el('content').querySelectorAll('details')].map(item=>item.open)
    const values = preserve ? [...el('content').querySelectorAll('form')].map(form=>[form.id,
      [...form.elements].filter(item=>item.dataset.multicamDirty==='true' ||
        item.matches('#multicam-grade-target, #multicam-angle-form select[name=angle]')).map(item=>[item.name,item.value]),
    ]) : []
    const cameras = preserve && el('create-angles') ? [...el('create-angles').children].map(row=>[
      row.querySelector('select').value,row.querySelector('input').valueAsNumber,
    ]) : null
    el('content').innerHTML = doc.multicam ? settingsForm(doc.multicam) : creationForm()
    if (doc.multicam) {
      for (const [id, entries] of values) {
        for (const [key, value] of entries) {
          const input = $('#' + id)?.elements[key]
          if (input?.tagName==='SELECT' && [...input.options].some(option=>option.value===value)) input.value=value
        }
      }
      updateGradeFields()
      updateAngleFields()
    } else {
      const options = sourceOptions()
      if (cameras?.length) for (const [id,offset] of cameras) addCamera(id,Number.isFinite(offset)?offset:0)
      else {
        addCamera(options[0]?.[0])
        addCamera(options[1]?.[0])
      }
      if (options.length < 2) report('Place two same-size Motion JPEG MOV clips or PNG sequences at the timeline rate. Keep their audio separate.')
    }
    for (const [id, entries] of values) {
      for (const [key, value] of entries) {
        const input = $('#' + id)?.elements[key]
        if (!(input instanceof HTMLElement)) continue
        if (input.tagName==='SELECT' && ![...input.options].some(option=>option.value===value)) continue
        input.value=value
        input.dataset.multicamDirty='true'
      }
    }
    el('content').querySelectorAll('details').forEach((item,index)=>{
      if (opened[index]!==undefined) item.open=opened[index]
    })
    sync()
  }

  function updateGradeFields(grade) {
    const form = el('grade-form')
    if (!form) return
    const [type, id] = form.elements.target.value.split(':')
    const program = doc.multicam
    const saved = grade || (type === 'angle' ? program.angles.find(angle=>angle.id===id)?.grade
      : program.cuts.find(cut=>cut.frame===Number(id))?.grade) || neutral
    for (const key of Object.keys(neutral)) form.elements[key].value = saved[key]
  }

  function updateAngleFields() {
    const form = el('angle-form')
    if (!form) return
    const angle = doc.multicam.angles.find(item=>item.id===form.elements.angle.value)
    const current = new Set(doc.multicam.angles.map(angle=>angle.id))
    form.elements.source.innerHTML = opts([
      [angle.id,layers.get(angle.id)?.name || angle.id],
      ...sourceOptions().filter(([id])=>!current.has(id)),
    ],angle.id)
    form.elements.name.value = angle.name
    form.elements.offset.value = angle.offset
  }

  function report(message) {el('error').textContent=message || ''}

  function transport() {
    if (!session || !el('dialog').open || !doc.multicam || !el('grid')) return
    const program = doc.multicam
    const inRange = videoFrame >= program.span.start && videoFrame < program.span.end
    const cut = inRange && currentCut(program, videoFrame)
    el('now').textContent = cut ? `Frame ${videoFrame} · ${program.angles.find(angle=>angle.id===cut.angle)?.name}`
      : 'The playhead is outside the multicam program.'
    if (document.activeElement !== el('frame')) el('frame').value = videoFrame
    el('play').textContent = playback ? 'Pause' : 'Play'
    for (const tile of el('grid').querySelectorAll('[data-angle]')) {
      const angle = program.angles.find(item=>item.id===tile.dataset.angle)
      const asset = angle && frameAsset(videoFrame, angle.id)
      const image = tile.querySelector('img')
      const path = asset?.startsWith('/') ? asset : pngAssetPath(asset)
      if (path && image.getAttribute('src') !== path) image.src = path
      if (!path) image.removeAttribute('src')
      image.hidden = !path
      tile.querySelector('small').textContent = asset ? `Source frame ${angle.offset+videoFrame-program.span.start}` : 'No source frame'
      tile.setAttribute('aria-pressed', String(cut?.angle === angle?.id))
      tile.disabled = !asset
    }
  }

  function sync() {
    const button = el('open')
    if (button) button.hidden = !enabled()
    if (!session || !el('dialog').open) return
    if (!enabled()) {el('dialog').close(); return}
    const conflict = stale()
    el('review').hidden = !conflict
    el('review').disabled = Boolean(session.working)
    el('controls').disabled = conflict || session.working || busy
    el('status').textContent = conflict ? `Project changed to revision ${doc.revision}. Review before applying edits.` : session.message || ''
    if (el('create-save')) {
      const sources = [...el('create-angles').querySelectorAll('select')].filter(item=>item.value)
      const choices = sources.map(item=>item.value)
      el('create-save').disabled = choices.length < 2 || choices.length !== new Set(choices).size
      el('add-camera').disabled = el('create-angles').children.length >= Math.min(8,sourceOptions().length)
    }
    transport()
  }

  async function save(change) {
    if (!session || session.working || busy || stale()) return
    stopVideo()
    const current = session
    current.working = true
    current.message = ''
    report('')
    sync()
    try {
      const saved = await apply([{op:'edit_multicam',edit:change}],current.revision,report)
      if (saved && session === current) {
        current.flattenPlan = null
        current.revision = doc.revision
        current.programId = doc.multicam?.id
        current.message = 'Multicam project saved.'
        render()
        if (change.kind === 'create') seekVideo(doc.multicam.span.start)
        if (change.kind === 'set_grade') {
          el('grade-target').value = change.angle ? `angle:${change.angle}` : `frame:${change.frame}`
          updateGradeFields()
        }
      }
    } finally {
      current.working = false
      sync()
    }
  }

  async function flatten(preview) {
    const current = session
    if (!current || current.working || busy || stale() || !doc.multicam || (!preview && !current.flattenPlan)) return
    const prefix = projectPrefix
    const valid = () => session === current && projectPrefix === prefix
    stopVideo()
    current.working = true
    report('')
    sync()
    try {
      const response = await (preview
        ? fetch(prefix+'/preview-flatten-multicam?'+new URLSearchParams({revision:current.revision}))
        : fetch(prefix+'/flatten-multicam',{method:'POST',headers:{'Content-Type':'application/json'},
            body:JSON.stringify({revision:current.revision})}))
      if (!valid()) return
      if (response.status===409) {
        current.flattenPlan = null
        if (el('flatten-plan')) el('flatten-plan').hidden = true
        await reloadState()
      }
      const data = await jsonReply(response)
      if (!valid()) return
      if (preview) {
        if (data.revision!==doc.revision || stale()) return
        current.flattenPlan = data.plan
        const plan = data.plan
        const footage = plan.baked_frames
          ? `Grades bake ${plan.baked_frames} source frames, including ${plan.baked_handle_frames} trim-handle frames. `
          : ''
        const audio = plan.audio ? `Recorder ${plan.audio} stays in the mix. ` : ''
        el('flatten-summary').textContent = `${plan.clips.length} editable picture clips. ${footage}${audio}Original camera layers remain hidden.`
        el('flatten-clips').replaceChildren(...plan.clips.map(clip=>{
          const row = document.createElement('li')
          row.textContent = `${clip.name} · Timeline ${clip.start}–${clip.end} · Source ${clip.source_in}–${clip.source_out}`
          return row
        }))
        el('flatten-plan').hidden = false
        return
      }
      await reloadState()
      if (valid()) {
        el('dialog').close()
        say('Multicam flattened to editable timeline clips.')
      }
    } catch (error) {
      if (valid()) report(error.message)
    } finally {
      current.working = false
      sync()
    }
  }

  async function review() {
    const previousId = session?.programId
    try {
      await reloadState()
      if (!session) return
      session.flattenPlan = null
      session.revision = doc.revision
      session.programId = doc.multicam?.id
      render(previousId === session.programId)
      session.message = `Reviewed revision ${doc.revision}. Check the saved program range before applying.`
      report('')
    } catch (error) {
      report(error.message)
    }
    sync()
  }

  function submit(event) {
    const kind = event.target.dataset.multicamForm
    if (!kind) return
    event.preventDefault()
    if (!event.target.reportValidity()) return
    const fields = event.target.elements
    const range = () => ({start:fields.start.valueAsNumber,end:fields.end.valueAsNumber})
    switch (kind) {
      case 'create':
        return save({kind,id:programId(),name:fields.name.value.trim(),...range(),audio:fields.audio.value || null,
          angles:[...el('create-angles').children].filter(row=>row.querySelector('select').value).map(row=>({
            layer:row.querySelector('select').value,offset:row.querySelector('input').valueAsNumber,
          }))})
      case 'range': return save({kind:'set_range',...range()})
      case 'angle': return save({kind:'set_angle',angle:fields.angle.value,layer:fields.source.value,
        offset:fields.offset.valueAsNumber,name:fields.name.value.trim()})
      case 'audio': return save({kind:'set_audio',audio:fields.audio.value || null})
      case 'grade': {
        const [type,id] = fields.target.value.split(':')
        const grade = Object.fromEntries(Object.keys(neutral).map(key=>[key,fields[key].valueAsNumber]))
        return save({kind:'set_grade',grade,...(type==='angle'?{angle:id}:{frame:Number(id)})})
      }
    }
  }

  function open() {
    if (!enabled() || busy || el('dialog').open) return
    stopVideo()
    session = {revision:doc.revision,programId:doc.multicam?.id,working:false,message:''}
    report('')
    el('dialog').showModal()
    render()
  }

  function bind() {
    document.body.insertAdjacentHTML('beforeend',`<dialog id="multicam-dialog" aria-labelledby="multicam-title">
      <header><h2 id="multicam-title">Multicam</h2><button type="button" id="multicam-close">Close</button></header>
      <p id="multicam-status" role="status"></p>
      <button type="button" id="multicam-review" hidden>Review latest</button>
      <p id="multicam-error" role="alert"></p>
      <fieldset id="multicam-controls"><div id="multicam-content"></div></fieldset>
    </dialog>`)
    el('open').addEventListener('click', open)
    el('close').addEventListener('click', () => {if (!session?.working) el('dialog').close()})
    el('review').addEventListener('click', review)
    el('dialog').addEventListener('close', () => {session=null; stopVideo(); focusControl(el('open'))})
    el('dialog').addEventListener('cancel', event => {if (session?.working) event.preventDefault()})
    el('content').addEventListener('change', event => {
      const item = event.target
      if (item.id==='multicam-frame') seekVideo(item.valueAsNumber)
      if (item.id==='multicam-grade-target') updateGradeFields()
      if (item.matches('#multicam-angle-form select[name=angle]')) updateAngleFields()
      if (item.closest('#multicam-create-form')) sync()
    })
    el('content').addEventListener('input', event => {
      if (event.target.name) event.target.dataset.multicamDirty='true'
    })
    el('content').addEventListener('submit', submit)
    el('content').addEventListener('click', event => {
      const button = event.target.closest('[data-multicam-action]')
      if (!button) return
      const action = button.dataset.multicamAction
      if (action==='add-camera') addCamera('')
      else if (action==='remove-camera') {button.closest('.multicam-source').remove(); sync()}
      else if (action==='switch') save({kind:'switch',frame:videoFrame,angle:button.dataset.angle})
      else if (action==='remove-cut') save({kind:'remove_cut',frame:Number(button.dataset.frame)})
      else if (action==='plan-flatten') flatten(true)
      else if (action==='flatten') flatten(false)
      else if (action==='remove-program') save({kind:'remove'})
      else if (action==='reset-grade') updateGradeFields(neutral)
      else if (action==='seek') seekVideo(Number(button.dataset.frame))
      else if (action==='play') toggleVideo()
    })
  }

  return {bind,sync,transport,frameAsset}
})()
