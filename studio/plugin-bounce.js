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
  let pin, working=false, stale=false, trackInfo, checked
  const packetLimit=8*1024*1024+128*1024, wavLimit=8*1024*1024

  function sync() {
    const blocked=working || stale || !trackInfo
    const start=get('start').valueAsNumber, end=get('end').valueAsNumber
    get('export').disabled=blocked || !get('track').value || !Number.isSafeInteger(start) || !Number.isSafeInteger(end)
      || start<0 || end<=start || end-start>(trackInfo?.max_frames || 0)
    get('preview').disabled=blocked || !get('packet').files.length || !get('wav').files.length
      || !get('id').value.trim() || !get('name').value.trim()
    get('import').disabled=blocked || !checked || !get('consent').checked
    get('consent').disabled=working || !checked
    get('latest').hidden=!stale
    get('close').disabled=working
    for (const id of ['track','start','end','packet','wav','id','name']) get(id).disabled=working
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

  get('export').addEventListener('click',()=>perform(async()=>{
    const response=await send('plugin-bounce.zip',undefined,{track:get('track').value,from:get('start').value,to:get('end').value})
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
  for (const id of ['track','start','end','consent']) get(id).addEventListener('input',sync)
  for (const id of ['vst3-manifest','vst3-binary']) get(id).addEventListener('change',inspectVst3)
  get('close').addEventListener('click',()=>dialog.close())
  dialog.addEventListener('cancel',event=>{if(working)event.preventDefault()})
  dialog.addEventListener('close',context.focus)
  dialog.querySelector('form').addEventListener('submit',event=>event.preventDefault())

  return ()=>{
    if (dialog.open) return
    pin=context.revision();trackInfo=null;stale=false
    dialog.querySelector('form').reset()
    get('vst3').open=false
    get('vst3-report').textContent=''
    clearReview()
    dialog.showModal()
    return perform(()=>readTracks(true))
  }
}
