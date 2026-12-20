/* global $, apply, doc, jsonReply, projectPrefix, reloadState, saveDownload, sculptCameraPose, SculptAnimationStudio, sculptView, syncSculptStage */
const SculptLightingStudio = (() => {
  const get = id => $('#sculpt-lighting-' + id)
  const rgb = linear => '#'+linear.map(value => {
    const srgb = value <= 0.0031308 ? value * 12.92 : 1.055 * value**(1/2.4) - 0.055
    return Math.round(srgb * 255).toString(16).padStart(2, '0')
  }).join('')
  const linear = color => color.slice(1).match(/../g).map(component => {
    const srgb = parseInt(component, 16) / 255
    return srgb <= 0.04045 ? srgb / 12.92 : ((srgb + 0.055) / 1.055)**2.4
  })
  const vector = (input, name, value = [0, 0, 0]) => `<div class="sculpt-scene-coordinates">${['x','y','z'].map((axis,i) =>
    `<label>${axis.toUpperCase()}<input name="${input}_${axis}" aria-label="${name} ${axis.toUpperCase()}" type="number" step="any" value="${value[i]}" required></label>`).join('')}</div>`
  const ambientChannels = ['red','green','blue']
  let preset = '', lamp = '', preview = '', revision, busy = false, finalRequest = null

  function markup() {
    return `<section id="sculpt-lighting-dialog" class="sculpt-camera-panel" popover role="dialog" aria-labelledby="sculpt-lighting-title">
      <header class="sculpt-scene-heading"><h2 id="sculpt-lighting-title">Lighting setups</h2>
      <button type="button" popovertarget="sculpt-lighting-dialog" popovertargetaction="hide">Close</button></header>
      <form id="sculpt-lighting-create">
        <label>Setup name<input name="title" maxlength="128" required></label>
        <button type="submit">Add lighting setup</button>
      </form>
      <label>Saved setup<select id="sculpt-lighting-setups"></select></label>
      <div class="sculpt-camera-actions">
        <button type="button" id="sculpt-lighting-preview">Preview setup</button>
        <button type="button" id="sculpt-lighting-default">Studio lighting</button>
        <button type="button" id="sculpt-lighting-remove-setup">Remove setup</button>
      </div>
      <section id="sculpt-lighting-details" hidden>
        <form id="sculpt-lighting-lamp">
          <label>Saved lamp<select name="lamp"></select></label>
          <label>Lamp name<input name="title" maxlength="128" required></label>
          <label>Lamp type<select name="kind"><option value="directional">Directional</option><option value="point">Point</option><option value="spot">Spot</option></select></label>
          <label>Color<input name="color" type="color" value="#ffffff"></label>
          <label>Intensity<input name="intensity" type="number" min="0" max="100000" step="any" required></label>
          <fieldset><legend>Lamp position (m)</legend>${vector('position','Lamp position',[-3,5,2])}</fieldset>
          <fieldset><legend>Lamp target (m)</legend>${vector('aim','Lamp target')}</fieldset>
          <label>Cone angle (degrees)<input name="cone_degrees" type="number" step="any" min="1" max="170" value="45" required></label>
          <label class="sculpt-scene-check"><input name="shadows" type="checkbox" checked> Cast shadows</label>
          <div class="sculpt-camera-actions">
            <button type="submit">Save lamp</button>
            <button type="button" id="sculpt-lighting-remove-lamp">Remove lamp</button>
          </div>
        </form>
        <form id="sculpt-lighting-environment">
          <h3>Environment</h3>
          <fieldset><legend>Ambient light (linear RGB)</legend>
            <div class="sculpt-scene-coordinates">${ambientChannels.map(channel =>
              `<label>Ambient ${channel}<input name="ambient_${channel}" type="number" step="any" min="0" max="32" required></label>`).join('')}</div>
          </fieldset>
          <label>Image intensity<input name="strength" type="number" step="any" min="0" max="32" required></label>
          <label>Image rotation (degrees)<input name="yaw" type="number" step="any" min="-36000" max="36000" required></label>
          <label class="sculpt-scene-check"><input name="background" type="checkbox"> Show image in background</label>
          <label>Environment PNG<input id="sculpt-lighting-file" type="file" accept="image/png"></label>
          <output id="sculpt-lighting-image"></output>
          <div class="sculpt-camera-actions">
            <button type="submit">Save environment settings</button>
            <button type="button" id="sculpt-lighting-clear">Clear image</button>
          </div>
        </form>
      </section>
      <p id="sculpt-lighting-status" role="status"></p>
      <details id="sculpt-lighting-final">
        <summary>Final render</summary>
        <form id="sculpt-lighting-render">
          <label>Camera<select name="camera"><option value="">Current viewport</option></select></label>
          <div class="sculpt-scene-coordinates">
            <label>Width<input name="width" type="number" min="1" max="4096" step="1" value="480" required></label>
            <label>Height<input name="height" type="number" min="1" max="4096" step="1" value="320" required></label>
            <label>Samples<input name="samples" type="number" min="1" max="64" step="1" value="4" required></label>
            <label>Bounces<input name="bounces" type="number" min="0" max="4" step="1" value="2" required></label>
            <label>Seed<input name="seed" type="number" min="0" max="4294967295" step="1" value="0" required></label>
            <label>Exposure<input name="exposure" type="number" min="-8" max="8" step="0.1" value="0" required></label>
          </div>
          <label>Tone mapping<select name="tone_mapping"><option value="reinhard">Reinhard</option><option value="filmic">Filmic</option></select></label>
          <label>Frame output<select name="output"><option value="still">PNG still</option><option value="sequence">PNG frame range</option></select></label>
          <label class="sculpt-scene-check"><input name="offline" type="checkbox"> Offline tiles</label>
          <div id="sculpt-lighting-tile-fields" hidden>
            <label>Tile checkpoint directory<input name="checkpoint" value="sculpt-tiles" maxlength="80"></label>
          </div>
          <div id="sculpt-lighting-frame-fields" hidden>
            <div class="sculpt-scene-coordinates">
              <label>First frame<input name="start" type="number" min="0" step="1" value="0" required></label>
              <label>End frame (exclusive)<input name="end" type="number" min="1" step="1" value="1" required></label>
            </div>
            <label>Output directory<input name="directory" value="sculpt-frames" maxlength="80" required></label>
          </div>
          <div class="sculpt-camera-actions">
            <button type="submit">Render final</button>
            <button type="button" id="sculpt-lighting-cancel" disabled>Cancel render</button>
          </div>
          <progress id="sculpt-lighting-progress" aria-label="Rendered frames" hidden></progress>
          <p id="sculpt-lighting-render-status" role="status"></p>
        </form>
      </details>
    </section>`
  }

  const setups = () => doc.sculpt_lighting?.setups || []
  const setup = () => setups().find(item => item.id === preset)
  const makeId = base => base + '-' + crypto.randomUUID()
  const notice = text => get('status').textContent = text || ''
  const fieldsVector = (fields, name) => ['x','y','z'].map(axis=>fields[name+'_'+axis].valueAsNumber)

  function syncKind() {
    const fields = get('lamp').elements
    const aimed = fields.kind.value !== 'point'
    fields.aim_x.closest('fieldset').hidden = !aimed
    fields.cone_degrees.closest('label').hidden = fields.kind.value !== 'spot'
  }

  function syncLamp() {
    const fields = get('lamp').elements
    const active = setup()?.lamps.find(item => item.id === lamp)
    if (!active) lamp = ''
    fields.lamp.value = lamp
    fields.title.value = active?.name || ''
    fields.kind.value = active?.source.kind || 'directional'
    fields.intensity.value = active?.intensity ?? 3
    fields.color.value = rgb(active?.color ?? [1,1,1])
    fields.cone_degrees.value = active?.source.cone_degrees ?? 45
    fields.shadows.checked = active?.shadows ?? true
    for (const [i,axis] of ['x','y','z'].entries()) {
      fields['position_'+axis].value = (active?.source.position || [-3,5,2])[i]
      fields['aim_'+axis].value = (active?.source.target || [0,0,0])[i]
    }
    get('remove-lamp').disabled = !lamp
    syncKind()
  }

  function refresh() {
    const saved = setups()
    if (!saved.some(item => item.id === preset)) preset = saved[0]?.id || ''
    if (!saved.some(item => item.id === preview)) preview = ''
    get('setups').replaceChildren(...saved.map(item => new Option(item.name,item.id)))
    get('setups').value = preset
    const entry = setup()
    get('details').hidden = !entry
    get('preview').disabled = !entry || !doc.sculpt
    get('remove-setup').disabled = !entry
    get('final').hidden = !doc.sculpt
    const cameras = get('render').elements.camera
    const previous = cameras.value
    cameras.replaceChildren(new Option('Current viewport',''), ...(doc.sculpt_cameras || []).map(item=>new Option(item.name,item.name)))
    cameras.value = Array.from(cameras.options).some(option=>option.value===previous) ? previous : ''
    if (!entry) return
    get('lamp').elements.lamp.replaceChildren(new Option('Add lamp', ''), ...entry.lamps.map(item => new Option(item.name,item.id)))
    syncLamp()
    const fields = get('environment').elements
    ambientChannels.forEach((channel,i) => { fields['ambient_'+channel].value = entry.ambient[i] })
    fields.strength.value = entry.environment_strength
    fields.yaw.value = entry.environment_yaw
    fields.background.checked = entry.environment_background
    get('image').textContent = entry.environment ? `${entry.environment.width} × ${entry.environment.height} PNG` : ''
    get('clear').disabled = !entry.environment
  }

  function sync() {
    if (revision === doc.revision) return
    revision = doc.revision
    refresh()
  }

  async function edit(operation) {
    if (busy) return false
    busy = true
    notice()
    try {
      const saved = await apply([{op:'sculpt_lighting',edit:{operations:[operation]}}], doc.revision, notice)
      if (saved) notice('Lighting setup saved.')
      return saved
    } finally {
      busy = false
      refresh()
    }
  }

  async function render(event) {
    event.preventDefault()
    event.stopPropagation()
    if(finalRequest || !doc.sculpt) return
    const controller = new AbortController()
    const {elements:fields} = event.target
    const camera = fields.camera.value ? {camera:fields.camera.value} : sculptCameraPose()
    camera.view = 'material'
    camera.width = fields.width.valueAsNumber
    camera.height = fields.height.valueAsNumber
    if(preset) camera.lighting = preset
    const settings={camera,samples:fields.samples.valueAsNumber,bounces:fields.bounces.valueAsNumber,
      seed:fields.seed.valueAsNumber,exposure:fields.exposure.valueAsNumber,tone_mapping:fields.tone_mapping.value}
    if(fields.offline.checked) settings.offline=true
    const action=fields.output.value
    if(action==='still') Object.assign(camera,SculptAnimationStudio.frameOptions())
    const range={start:fields.start.valueAsNumber,end:fields.end.valueAsNumber}
    const directory=fields.directory.value
    const tiledStill=action==='still' && settings.offline
    const request=action==='still'?{action,settings}:{action,settings,range,directory}
    if(tiledStill) request.checkpoint=fields.checkpoint.value
    const url=projectPrefix+'/sculpt-path?revision='+doc.revision
    const post=payload=>fetch(url,{method:'POST',headers:{'Content-Type':'application/json'},
      signal:controller.signal,body:JSON.stringify(payload)})
    const indicator=get('progress'), status=get('render-status'), cancel=get('cancel')
    indicator.hidden=false
    indicator.removeAttribute('value')
    status.textContent='Rendering…'
    cancel.disabled=false
    const submit=event.submitter
    if(submit) submit.disabled=true
    finalRequest=controller
    let timer
    let polling=false
    if(action==='sequence' || tiledStill) {
      const statusRequest=tiledStill?{action:'inspect_tiles',directory:request.checkpoint}:{action:'inspect',directory}
      const unit=tiledStill?'tiles':'frames'
      indicator.max=tiledStill?Math.ceil(camera.width/64)*Math.ceil(camera.height/32):Math.max(1,range.end-range.start)
      indicator.value=0
      timer=setInterval(async()=>{
        if(polling || controller.signal.aborted) return
        polling=true
        try {
          const {job}=await jsonReply(await post(statusRequest))
          if(job && finalRequest===controller) {
            indicator.value=job.completed
            status.textContent=`${job.completed} of ${indicator.max} ${unit} saved.`
          }
        } catch {} finally { polling=false }
      },800)
    }
    try {
      const response=await post(request)
      if(!response.ok) await jsonReply(response)
      if(action==='still') {
        if(response.headers.get('Content-Type')?.split(';')[0]!=='image/png') throw Error('Expected a rendered PNG.')
        saveDownload(await response.blob(),'sculpt-final.png')
        status.textContent='Final PNG downloaded.'
      } else {
        const report=await jsonReply(response)
        indicator.value=report.completed
        status.textContent=`Saved ${report.completed} frames in ${directory}.`
      }
    } catch(error) {
      status.textContent=controller.signal.aborted ? (action==='sequence' || tiledStill?'Cancelled. Saved work can be resumed.':'Render cancelled.') : error.message
    } finally {
      clearInterval(timer)
      if(action==='still') indicator.hidden=true
      cancel.disabled=true
      if(submit) submit.disabled=false
      finalRequest=null
    }
  }

  function setupControls() {
    get('render').addEventListener('submit',render)
    get('cancel').addEventListener('click',()=>finalRequest?.abort())
    const fields=get('render').elements
    const syncOutput=()=>{
      const sequence=fields.output.value==='sequence'
      const tiledStill=fields.offline.checked && !sequence
      get('frame-fields').hidden=!sequence
      get('tile-fields').hidden=!tiledStill
      fields.checkpoint.required=tiledStill
    }
    fields.output.addEventListener('change',syncOutput)
    fields.offline.addEventListener('change',syncOutput)
    get('dialog').addEventListener('toggle',event=>{ if(event.newState==='open') refresh() })
    get('setups').addEventListener('change',event=>{ preset=event.target.value; lamp=''; refresh() })
    get('create').addEventListener('submit',async event=>{
      event.preventDefault(); event.stopPropagation()
      const id = makeId('lighting')
      if (await edit({action:'create',id,name:event.target.elements.title.value.trim()})) {
        preset = id
        event.target.reset()
        refresh()
      }
    })
    get('remove-setup').addEventListener('click',()=>edit({action:'remove',id:preset}))
    get('preview').addEventListener('click',()=>{
      preview = preset
      sculptView = 'material'
      get('dialog').hidePopover()
      syncSculptStage()
    })
    get('default').addEventListener('click',()=>{
      preview = ''
      sculptView = 'material'
      get('dialog').hidePopover()
      syncSculptStage()
    })
    get('lamp').elements.lamp.addEventListener('change',event=>{ lamp=event.target.value; syncLamp() })
    get('lamp').elements.kind.addEventListener('change',syncKind)
    get('lamp').addEventListener('submit',async event=>{
      event.preventDefault(); event.stopPropagation()
      const {elements: fields}=event.target
      const kind = fields.kind.value
      const source = {kind,position:fieldsVector(fields,'position')}
      if (kind!=='point') source.target=fieldsVector(fields,'aim')
      if (kind==='spot') source.cone_degrees=fields.cone_degrees.valueAsNumber
      const id = lamp || makeId('lamp')
      const savedColor = setup()?.lamps.find(item => item.id === lamp)?.color
      const color = savedColor && fields.color.value === rgb(savedColor) ? savedColor : linear(fields.color.value)
      if(await edit({action:'set_lamp',setup:preset,lamp:{id,name:fields.title.value.trim(),
        color,intensity:fields.intensity.valueAsNumber,source,shadows:fields.shadows.checked}})){
        lamp = id
        refresh()
      }
    })
    get('remove-lamp').addEventListener('click',()=>edit({action:'remove_lamp',setup:preset,lamp}))
    get('environment').addEventListener('submit',event=>{
      event.preventDefault(); event.stopPropagation()
      const {elements: fields}=event.target
      const ambient = ambientChannels.map(channel => fields['ambient_'+channel].valueAsNumber)
      edit({action:'set_environment',setup:preset,ambient,
        strength:fields.strength.valueAsNumber,yaw:fields.yaw.valueAsNumber,background:fields.background.checked})
    })
    get('clear').addEventListener('click',()=>edit({action:'clear_environment',setup:preset}))
    get('file').addEventListener('change',async event=>{
      const [file] = event.target.files
      if (!file || !preset || busy) return
      busy = true
      notice('Loading environment…')
      try {
        const query=new URLSearchParams({revision:doc.revision,setup:preset})
        await jsonReply(await fetch(projectPrefix+'/sculpt-environment?'+query,{method:'POST',
          headers:{'Content-Type':'image/png'},body:file}))
        await reloadState()
        notice('Environment saved.')
      } catch (error) {
        notice(error.message)
      } finally {
        busy = false
        event.target.value = ''
        refresh()
      }
    })
  }
  return {markup,setup:setupControls,sync,preview:()=>preview,clearPreview:()=>{preview=''}}
})()
