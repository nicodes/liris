function pluginBounceMarkup() {
  return `<dialog id="plugin-bounce-dialog" aria-labelledby="plugin-bounce-title">
    <form>
      <h2 id="plugin-bounce-title">External plug-in bounce</h2>
      <p>Process the request’s input.wav in a trusted external plug-in host you run offline. Return a stereo WAV with the same sample rate and frame count.</p>
      <details id="plugin-bounce-vst3">
        <summary>Inspect VST3 identity</summary>
        <label>Bundle moduleinfo.json <input id="plugin-bounce-vst3-manifest" type="file" accept=".json,application/json"></label>
        <label>Module binary <input id="plugin-bounce-vst3-binary" type="file"></label>
        <p>Files stay in this browser. Class IDs come from the manifest.</p>
        <output id="plugin-bounce-vst3-report"></output>
      </details>
      <fieldset>
        <legend>Prepare request</legend>
        <label>Audio track <select id="plugin-bounce-track"></select></label>
        <div class="plugin-bounce-actions">
          <label>Start sample <input id="plugin-bounce-start" type="number" min="0" step="1"></label>
          <label>End sample, exclusive <input id="plugin-bounce-end" type="number" min="1" step="1"></label>
        </div>
        <details id="plugin-bounce-automation-details">
          <summary>Plug-in automation</summary>
          <label>Existing request ZIP <input id="plugin-bounce-automation-packet" type="file" accept=".zip,application/zip"></label>
          <button type="button" id="plugin-bounce-automation-load">Load automation</button>
          <label>Parameter catalog JSON <input id="plugin-bounce-catalog" type="file" accept=".json,application/json"></label>
          <p>Discover parameters with <code>liris audio discover-plugin-parameters</code> and load its JSON output here.</p>
          <output id="plugin-bounce-catalog-status" role="status"></output>
          <div id="plugin-bounce-point-editor" hidden>
            <label>Parameter <select id="plugin-bounce-parameter"></select></label>
            <p id="plugin-bounce-parameter-info"></p>
            <div class="plugin-bounce-actions">
              <label>Sample offset <input id="plugin-bounce-point-sample" type="number" min="0" step="1" value="0"></label>
              <label>Value <input id="plugin-bounce-point-value" type="number" step="any"></label>
            </div>
            <button type="button" id="plugin-bounce-point-set">Set point</button>
            <button type="button" id="plugin-bounce-point-remove" disabled>Remove point</button>
            <label>Saved points <select id="plugin-bounce-points"></select></label>
          </div>
          <details id="plugin-bounce-advanced">
            <summary>Automation JSON</summary>
            <label>Automation JSON <textarea id="plugin-bounce-automation" rows="8" maxlength="65536" spellcheck="false"></textarea></label>
            <p>Use version 1, a format, an effect ID, the module SHA-256, and points sorted by sample and parameter. Samples start at zero within this range. CLAP uses plain values. VST3 uses normalized values.</p>
            <button type="button" id="plugin-bounce-automation-template">Insert JSON template</button>
          </details>
        </details>
        <button type="button" id="plugin-bounce-export">Download request ZIP</button>
      </fieldset>
      <fieldset>
        <legend>Return a processed take</legend>
        <label>Request ZIP <input id="plugin-bounce-packet" type="file" accept=".zip,application/zip"></label>
        <label>Returned WAV <input id="plugin-bounce-wav" type="file" accept=".wav,audio/wav,audio/x-wav"></label>
        <label>Clip ID <input id="plugin-bounce-id" value="plugin-take" maxlength="64"></label>
        <label>Plug-in name <input id="plugin-bounce-name" maxlength="120"></label>
        <button type="button" id="plugin-bounce-preview">Review take</button>
        <output id="plugin-bounce-report"></output>
        <label><input id="plugin-bounce-consent" type="checkbox"> I approve importing this external take</label>
        <button type="button" id="plugin-bounce-import">Import muted alternate</button>
      </fieldset>
      <p id="plugin-bounce-status" role="status"></p><p id="plugin-bounce-error" role="alert" hidden></p>
      <div class="plugin-bounce-actions">
        <button id="plugin-bounce-latest" type="button" hidden>Review latest project</button>
        <button id="plugin-bounce-close" type="button">Close</button>
      </div>
    </form>
  </dialog>`
}

function setupPluginBounce(context) {
  const get = id => document.querySelector('#plugin-bounce-'+id)
  const dialog=get('dialog')
  let pin, working=false, stale=false, trackInfo, checked, catalog, editableParameters=new Map()
  const packetLimit=8*1024*1024+128*1024, wavLimit=8*1024*1024

  function sync() {
    const blocked=working || stale || !trackInfo
    const start=get('start').valueAsNumber, end=get('end').valueAsNumber
    get('export').disabled=blocked || !get('track').value || !Number.isSafeInteger(start) || !Number.isSafeInteger(end)
      || start<0 || end<=start || end-start>(trackInfo?.max_frames || 0)
    get('automation-load').disabled=blocked || !get('automation-packet').files.length
    get('automation-template').disabled=working || !!get('automation').value.trim()
    get('preview').disabled=blocked || !get('packet').files.length || !get('wav').files.length
      || !get('id').value.trim() || !get('name').value.trim()
    get('import').disabled=blocked || !checked || !get('consent').checked
    get('consent').disabled=working || !checked
    get('latest').hidden=!stale
    get('close').disabled=working
    for (const id of ['track','start','end','packet','wav','id','name','automation','automation-packet','catalog','parameter','point-sample','point-value','points']) get(id).disabled=working
    get('point-set').disabled=blocked || !get('parameter').value
    get('point-remove').disabled=blocked || !get('points').value
  }

  function clearReview() {
    checked=null
    get('report').textContent=''
    get('consent').checked=false
    sync()
  }

  function error(message='') {
    get('error').textContent=message
    get('error').hidden=!message
  }

  async function perform(fn) {
    if (working) return
    working=true
    error()
    get('status').textContent=''
    sync()
    try { await fn() }
    catch (failure) { error(failure.message) }
    finally { working=false;sync() }
  }

  async function send(route, options, fields={}) {
    const query=options ? '' : '?'+new URLSearchParams({revision:pin,...fields})
    const response=await fetch(`${context.prefix}/${route}${query}`,options)
    if (response.status===409) stale=true
    return response
  }

  async function readTracks(resetRange) {
    pin=context.revision()
    const previous=get('track').value
    trackInfo=await context.reply(await send('plugin-bounce-tracks'))
    stale=false
    const choices=trackInfo.tracks.map(track=>new Option(track.name,track.id))
    get('track').replaceChildren(...choices)
    if (trackInfo.tracks.some(track=>track.id===previous)) get('track').value=previous
    if (resetRange) {
      get('start').value='0';get('end').value=String(Math.min(trackInfo.max_frames,trackInfo.end))
    }
    if (!choices.length) get('status').textContent='Add an audio clip to prepare a request.'
  }

  function encoded(file, maximum) {
    if (!file || !file.size || file.size>maximum) throw Error('Choose a request ZIP and returned WAV within their size limits.')
    return new Promise((resolve,reject)=>{
      const reader=new FileReader()
      reader.onerror=()=>reject(Error('Could not read the selected file.'))
      reader.onload=()=>resolve(String(reader.result).split(',')[1])
      reader.readAsDataURL(file)
    })
  }
  function upload(value) {
    return {method:'POST', headers:{'Content-Type':'application/json'},body:JSON.stringify(value)}
  }

  async function inspectVst3() {
    const manifest = get('vst3-manifest').files[0]
    const binary = get('vst3-binary').files[0]
    const report = get('vst3-report')
    const current = () => dialog.open && get('vst3-manifest').files[0]===manifest
      && get('vst3-binary').files[0]===binary
    report.textContent = manifest || binary ? 'Reading selected files…' : ''
    try {
      const lines = []
      const sha256 = async bytes => Array.from(new Uint8Array(await crypto.subtle.digest('SHA-256',bytes)),
        byte => byte.toString(16).padStart(2,'0')).join('')
      if (manifest) {
        if (manifest.size>256*1024) throw Error('moduleinfo.json exceeds 256 KiB.')
        const bytes = await manifest.arrayBuffer()
        let info
        try { info=JSON.parse(new TextDecoder('utf-8',{fatal:true,ignoreBOM:true}).decode(bytes)) }
        catch { throw Error('moduleinfo.json must be valid UTF-8 JSON.') }
        if (!Array.isArray(info?.Classes) || info.Classes.length>256) throw Error('Invalid VST3 class declaration.')
        const text = value => typeof value==='string' && !/\p{Surrogate}/u.test(value)
        if (['Name','Version'].some(key=>info[key]!=null&&!text(info[key]))) {
          throw Error('Invalid VST3 module metadata.')
        }
        const ids = new Set(), classes = []
        for (const item of info.Classes) {
          if (!item || ['Category','CID','Name'].some(key=>!text(item[key]))
            || ['Vendor','Version','SDKVersion'].some(key=>Object.hasOwn(item,key)&&!text(item[key]))
            || Object.hasOwn(item,'Sub Categories') && (!Array.isArray(item['Sub Categories'])
              || item['Sub Categories'].some(value=>!text(value)))) {
            throw Error('Invalid VST3 class declaration.')
          }
          if (item.Category!=='Audio Module Class') continue
          if (!/^[0-9a-fA-F]{32}$/.test(item.CID) || !item.Name.trim()) {
            throw Error('Invalid VST3 audio class declaration.')
          }
          const id = item.CID.toUpperCase()
          if (ids.has(id)) throw Error('Duplicate VST3 audio class ID.')
          ids.add(id)
          classes.push(item.Name+' · '+id)
        }
        lines.push('Manifest SHA-256 '+await sha256(bytes), ...classes)
        if (!classes.length) lines.push('No audio classes declared.')
      }
      if (binary) {
        if (binary.size>128*1024*1024) throw Error('Module exceeds 128 MiB.')
        lines.push('Module SHA-256 '+await sha256(await binary.arrayBuffer()))
      }
      if (current()) report.textContent=lines.join('\n')
    } catch (error) {
      if (current()) report.textContent=error.message
    }
  }

  function automationDocument() {
    const input=get('automation').value.trim()
    if (!input) return null
    let value
    try { value=JSON.parse(input) }
    catch { throw Error('Enter valid automation JSON.') }
    if (!value || typeof value!=='object' || Array.isArray(value)) {
      throw Error('Enter a version 1 automation JSON object.')
    }
    return value
  }
  const sameEffect=(a,b)=>a?.format===b?.format && a?.effect===b?.effect && a?.plugin_sha256===b?.plugin_sha256

  function refreshPoints(selection='') {
    let document
    try { document=automationDocument() } catch { /* The JSON editor permits partially typed documents. */ }
    const points=Array.isArray(document?.points) ? document.points : []
    const choices=[]
    for (const point of points) {
      if (!point || typeof point!=='object' || !Number.isInteger(point.sample)
        || !Number.isInteger(point.parameter) || !Number.isFinite(point.value)) continue
      const metadata=catalog && sameEffect(catalog,document) && editableParameters.get(point.parameter)
      const label=metadata?.name || 'Parameter '+point.parameter
      choices.push(new Option(`Sample ${point.sample} · ${label} · ${point.value}`, `${point.sample}:${point.parameter}`))
    }
    get('points').replaceChildren(new Option(choices.length ? 'Select a point' : 'No points', ''), ...choices)
    get('points').value=selection
    sync()
  }

  function selectParameter(value) {
    get('parameter').value=value
    const parameter=editableParameters.get(Number(value))
    if (!parameter || !value) return
    get('point-value').value=String(parameter.default)
    get('point-value').min=String(parameter.minimum)
    get('point-value').max=String(parameter.maximum)
    const scale=catalog.format==='vst3' ? ' · normalized' : ''
    const unit=parameter.unit ? ` · ${parameter.unit}` : ''
    get('parameter-info').textContent=`${parameter.minimum}–${parameter.maximum}${scale} · Default ${parameter.default}${unit}`
  }

  function clearCatalog() {
    catalog=null
    editableParameters=new Map()
    get('catalog-status').textContent=''
    get('parameter').replaceChildren()
    get('point-editor').hidden=true
  }

  function changePoint(remove) {
    error()
    try {
      const existing=automationDocument()
      if (!catalog || existing && !sameEffect(existing,catalog)) {
        throw Error('Load the parameter catalog for this automation’s plug-in.')
      }
      if (existing && (existing.version!==1 || !Array.isArray(existing.points))) {
        throw Error('Use a version 1 automation document with a points array.')
      }
      const [sample,parameter]=remove
        ? get('points').value.split(':').map(Number)
        : [get('point-sample').valueAsNumber,Number(get('parameter').value)]
      const {version,format,effect,plugin_sha256}=catalog
      const points=(existing?.points || []).filter(point=>point?.sample!==sample || point?.parameter!==parameter)
      if (!remove) {
        const length=get('end').valueAsNumber-get('start').valueAsNumber
        const value=get('point-value').valueAsNumber
        const metadata=editableParameters.get(parameter)
        if (!Number.isSafeInteger(sample) || sample<0 || sample>=length) {
          throw Error('Enter a sample offset within the bounce range.')
        }
        if (!metadata || !Number.isFinite(value) || value<metadata.minimum || value>metadata.maximum) {
          throw Error('Enter a value inside the parameter range.')
        }
        if (metadata.step) {
          const steps=format==='clap' ? value : value/metadata.step
          if (Math.abs(steps-Math.round(steps))>1e-9) throw Error('Enter a value on a parameter step.')
        }
        if (points.length>=512) throw Error('A request can contain at most 512 automation points.')
        points.push({sample,parameter,value})
        points.sort((a,b)=>a?.sample-b?.sample || a?.parameter-b?.parameter)
      }
      get('automation').value=points.length ? JSON.stringify({version,format,effect,plugin_sha256,points},null,2) : ''
      refreshPoints(remove ? '' : `${sample}:${parameter}`)
    } catch (failure) { error(failure.message) }
  }

  get('catalog').addEventListener('change',()=>perform(async()=>{
    const file=get('catalog').files[0]
    if (!file) { clearCatalog();return }
    if (file.size>2*1024*1024) throw Error('Parameter catalog exceeds 2 MiB.')
    let data
    try { data=JSON.parse(await file.text()) }
    catch { throw Error('Parameter catalog must be valid JSON.') }
    const identity=(data?.format==='clap' && /^[!-~]{1,128}$/.test(data.effect))
      || (data?.format==='vst3' && /^[0-9A-F]{32}$/.test(data.effect))
    if (!identity || typeof data.effect!=='string' || typeof data.plugin_sha256!=='string'
      || !/^[0-9a-f]{64}$/.test(data.plugin_sha256) || data.version!==1
      || !Array.isArray(data.parameters) || data.parameters.length>4096) {
      throw Error('Choose a version 1 plug-in parameter catalog.')
    }
    const parameters=new Map()
    let last=-1
    for (const parameter of data.parameters) {
      if (!parameter || !Number.isInteger(parameter.id) || parameter.id<=last || parameter.id>=4294967295
        || !['name','module','unit'].every(key=>typeof parameter[key]==='string' && parameter[key].length<=320)
        || !['automatable','read_only','hidden'].every(key=>typeof parameter[key]==='boolean')
        || ![parameter.minimum,parameter.maximum,parameter.default].every(Number.isFinite)
        || parameter.default<parameter.minimum || parameter.default>parameter.maximum
        || parameter.step!==null && (!Number.isFinite(parameter.step) || parameter.step<=0)) {
        throw Error('Invalid plug-in parameter metadata.')
      }
      last=parameter.id
      if (parameter.automatable && !parameter.read_only && !parameter.hidden) parameters.set(parameter.id,parameter)
    }
    const existing=automationDocument()
    if (existing && !sameEffect(existing,data)) throw Error('Catalog and automation identify different plug-ins.')
    catalog=data
    editableParameters=parameters
    const choices=[...parameters.values()].map(parameter=>{
      const name=parameter.name || 'Parameter '+parameter.id
      return new Option(parameter.module ? parameter.module+' · '+name : name,String(parameter.id))
    })
    get('parameter').replaceChildren(...choices)
    get('point-editor').hidden=!choices.length
    get('catalog-status').textContent=choices.length
      ? `${data.effect} · ${choices.length} editable ${choices.length===1 ? 'parameter' : 'parameters'}`
      : 'This plug-in reported no editable parameters.'
    if (choices.length) selectParameter(choices[0].value)
    refreshPoints()
  }))
  get('parameter').addEventListener('change',()=>selectParameter(get('parameter').value))
  get('point-set').addEventListener('click',()=>changePoint(false))
  get('point-remove').addEventListener('click',()=>changePoint(true))
  get('points').addEventListener('change',()=>{
    const key=get('points').value
    const [sample,parameter]=key.split(':').map(Number)
    const automation=automationDocument()
    const point=Array.isArray(automation?.points)
      ? automation.points.find(item=>item?.sample===sample && item?.parameter===parameter) : null
    if (point && editableParameters.has(parameter)) {
      selectParameter(String(parameter))
      get('point-sample').value=String(sample)
      get('point-value').value=String(point.value)
    }
    sync()
  })
  get('automation').addEventListener('input',()=>refreshPoints())

  get('automation-template').addEventListener('click',()=>{
    get('automation').value=JSON.stringify({
      version:1,format:'clap',effect:'org.example.gain',plugin_sha256:'',
      points:[{sample:0,parameter:1,value:0.5}]
    },null,2)
    sync()
  })
  get('automation-load').addEventListener('click',()=>perform(async()=>{
    const file=get('automation-packet').files[0]
    if (!file?.size || file.size>packetLimit) throw Error('Choose a request ZIP within its size limit.')
    const packet_base64=await encoded(file,packetLimit)
    const report=await context.reply(await send('plugin-automation-read',upload({revision:pin,packet_base64})))
    get('track').value=report.track
    get('start').value=String(report.start)
    get('end').value=String(report.end)
    if (catalog && report.automation && !sameEffect(catalog,report.automation)) {
      clearCatalog()
      get('catalog').value=''
    }
    get('automation').value=report.automation ? JSON.stringify(report.automation,null,2) : ''
    refreshPoints()
    get('status').textContent=report.automation ? 'Loaded request automation.' : 'Loaded a request with no automation.'
  }))
  get('export').addEventListener('click',()=>perform(async()=>{
    const track=get('track').value, start=get('start').valueAsNumber, end=get('end').valueAsNumber
    const input=get('automation').value.trim()
    let response
    if (input) {
      automationDocument()
      // Preserve JSON key validation, including duplicates, in the shared Rust decoder.
      const fields=JSON.stringify({revision:pin,track,start,end})
      const body=fields.slice(0,-1)+',"automation":'+input+'}'
      response=await send('plugin-automation-export',{...upload(null),body})
    } else {
      response=await send('plugin-bounce.zip',undefined,{track,from:start,to:end})
    }
    if (!response.ok) await context.reply(response)
    const blob=await response.blob()
    if (await context.current(pin,()=>dialog.open)) {
      context.download(blob,'external-plugin-request.zip')
      get('status').textContent='Request ZIP downloaded.'
    }
  }))
  get('preview').addEventListener('click',()=>perform(async()=>{
    clearReview()
    const [packet,take]=await Promise.all([encoded(get('packet').files[0],packetLimit),encoded(get('wav').files[0],wavLimit)])
    const payload={revision:pin,id:get('id').value.trim(),plugin:get('name').value.trim(),packet_base64:packet,take_base64:take}
    const report=await context.reply(await send('plugin-bounce-preview',upload(payload)))
    get('report').textContent=`${report.take.frames} stereo frames at ${report.take.sample_rate} Hz · samples ${report.source.start}–${report.source.end} · muted on import`
    checked=payload
  }))
  get('import').addEventListener('click',()=>perform(async()=>{
    if (!checked || !get('consent').checked) return
    await context.reply(await send('plugin-bounce-import',upload({...checked,approved:true})))
    await context.reload()
    clearReview()
    get('packet').value=get('wav').value=''
    await readTracks(false)
    get('status').textContent='Imported a muted alternate take.'
  }))
  get('latest').addEventListener('click',()=>perform(async()=>{
    await context.reload()
    clearReview()
    await readTracks(false)
    get('status').textContent='Prepare a new request for this revision.'
  }))
  for (const id of ['packet','wav','id','name']) get(id).addEventListener('input',clearReview)
  for (const id of ['track','start','end','consent','automation','automation-packet']) get(id).addEventListener('input',sync)
  for (const id of ['vst3-manifest','vst3-binary']) get(id).addEventListener('change',inspectVst3)
  get('close').addEventListener('click',()=>dialog.close())
  dialog.addEventListener('cancel',event=>{if(working)event.preventDefault()})
  dialog.addEventListener('close',context.focus)
  dialog.querySelector('form').addEventListener('submit',event=>event.preventDefault())

  return ()=>{
    if (dialog.open) return
    pin=context.revision();trackInfo=null;stale=false
    dialog.querySelector('form').reset()
    clearCatalog()
    refreshPoints()
    get('automation-details').open=false
    get('advanced').open=false
    get('vst3').open=false
    get('vst3-report').textContent=''
    clearReview()
    dialog.showModal()
    return perform(()=>readTracks(true))
  }
}
