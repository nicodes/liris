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
          <details id="plugin-bounce-transfer" hidden>
            <summary>Transfer approved automation</summary>
            <p>Use the request ZIP above. Offsets start at the first sample of its WAV. The preview and download leave the draft and project alone. They do not run the effect.</p>
            <div class="plugin-bounce-actions">
              <label>Transfer action <select id="plugin-bounce-transfer-action">
                <option value="copy">Copy range</option><option value="move">Move range</option>
              </select></label>
              <label>Native parameter ID <input id="plugin-bounce-transfer-parameter" type="number" min="0" max="4294967294" step="1" required></label>
              <label>Source offset <input id="plugin-bounce-transfer-from" type="number" min="0" max="999999" step="1" required></label>
              <label>Source end offset, exclusive <input id="plugin-bounce-transfer-to" type="number" min="1" max="1000000" step="1" required></label>
              <label>Destination offset <input id="plugin-bounce-transfer-at" type="number" min="0" max="999999" step="1" required></label>
            </div>
            <label><input id="plugin-bounce-transfer-replace" type="checkbox"> Replace destination events</label>
            <div class="plugin-bounce-actions">
              <button type="button" id="plugin-bounce-transfer-preview">Preview parameter transfer</button>
              <button type="button" id="plugin-bounce-transfer-apply">Download transferred request</button>
            </div>
            <p id="plugin-bounce-transfer-status" role="status"></p>
            <details id="plugin-bounce-transfer-review" hidden>
              <summary>Reviewed parameter events</summary>
              <ul id="plugin-bounce-transfer-events"></ul>
            </details>
          </details>
          <label>Parameter catalog JSON <input id="plugin-bounce-catalog" type="file" accept=".json,application/json"></label>
          <div id="plugin-bounce-parameters-approved" hidden>
            <p id="plugin-bounce-parameters-label"></p>
            <label><input id="plugin-bounce-parameters-consent" type="checkbox"> Approve one isolated parameter read</label>
            <div class="plugin-bounce-actions">
              <button type="button" id="plugin-bounce-parameters-read" disabled>Read approved parameters</button>
              <button type="button" id="plugin-bounce-parameters-cancel" hidden>Cancel parameter read</button>
            </div>
          </div>
          <p id="plugin-bounce-parameters-status" role="status"></p>
          <details id="plugin-bounce-catalog-inspection" hidden>
            <summary>Discovered parameter metadata</summary>
            <p id="plugin-bounce-catalog-identity"></p>
            <label>Inspect parameter <select id="plugin-bounce-catalog-parameter"></select></label>
            <p id="plugin-bounce-catalog-info"></p>
            <button type="button" id="plugin-bounce-catalog-use" hidden>Use this catalog in automation</button>
          </details>
          <p>Load a catalog here from <code>liris audio discover-plugin-parameters</code>, or read it from the approved effect when Studio was started with an approval manifest.</p>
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
        <details id="plugin-bounce-audition">
          <summary>Compare dry and processed audio</summary>
          <p>Compare up to four seconds from a completed offline return saved as stereo 32-bit float WAV.</p>
          <div class="plugin-bounce-actions">
            <label>From sample in request <input id="plugin-bounce-audition-from" type="number" min="0" step="1" value="0"></label>
            <label>To sample, exclusive <input id="plugin-bounce-audition-to" type="number" min="1" step="1" placeholder="Automatic"></label>
          </div>
          <button type="button" id="plugin-bounce-audition-load">Load audition</button>
          <div id="plugin-bounce-approved" hidden>
            <p id="plugin-bounce-approved-label"></p>
            <label><input id="plugin-bounce-approved-consent" type="checkbox"> Approve one isolated offline render</label>
            <button type="button" id="plugin-bounce-approved-render">Render and load audition</button>
            <button type="button" id="plugin-bounce-approved-cancel" hidden>Cancel render</button>
          </div>
          <p id="plugin-bounce-audition-info" role="status"></p>
          <div id="plugin-bounce-audition-controls" hidden>
            <fieldset>
              <legend>Offline playback</legend>
              <div class="plugin-bounce-actions">
                <button type="button" id="plugin-bounce-audition-play">Play</button>
                <label><input name="plugin-bounce-audition-side" id="plugin-bounce-audition-dry" type="radio" checked> Dry</label>
                <label><input name="plugin-bounce-audition-side" id="plugin-bounce-audition-processed" type="radio"> Processed</label>
                <label><input id="plugin-bounce-audition-loop" type="checkbox"> Loop</label>
              </div>
              <label>Sample offset within window <input id="plugin-bounce-audition-head" type="range" min="0" max="0" step="1" value="0"></label>
              <output id="plugin-bounce-audition-position" aria-live="off"></output>
            </fieldset>
          </div>
        </details>
        <label>Clip ID <input id="plugin-bounce-id" value="plugin-take" maxlength="64"></label>
        <label>Plug-in name <input id="plugin-bounce-name" maxlength="120"></label>
        <button type="button" id="plugin-bounce-preview">Review take</button>
        <output id="plugin-bounce-report"></output>
        <label><input id="plugin-bounce-consent" type="checkbox"> I approve importing this external take</label>
        <button type="button" id="plugin-bounce-import">Import muted alternate</button>
      </fieldset>
      <details id="plugin-bounce-stream-guide">
        <summary>Monitor an approved effect from a terminal</summary>
        <p>Use local raw stereo f32le input at the declared rate and frame count. Replace the effect path, ID and SHA-256 with those you verified. This command writes PCM and meters to files you choose.</p>
        <pre tabindex="0" style="overflow:auto">liris audio stream-approved-effect --clap ./effect.clap --effect EFFECT_ID --sha256 MODULE_SHA256 --execute true --sample-rate 48000 --frames 1024 --monitor-wet 0.5 --monitor-gain-db -18 &lt; authored.pcm &gt; monitor.pcm 2&gt; status.ndjson</pre>
        <p>For VST3, use the bundle and its class ID in place of the CLAP file and effect ID. Run <code>liris audio describe stream-approved-effect</code> for the pipe protocol.</p>
      </details>
      <p id="plugin-bounce-status" role="status"></p><p id="plugin-bounce-error" role="alert" hidden></p>
      <div class="plugin-bounce-actions">
        <button id="plugin-bounce-latest" type="button" hidden>Review latest project</button>
        <button id="plugin-bounce-close" type="button">Close</button>
      </div>
    </form>
  </dialog>`
}

function createPluginAuditionTransport(audio, buffers, level) {
  const {length:frames, sampleRate:rate}=buffers[0]
  let active=null, offset=0, anchor=0, looping=false, side=0

  function position() {
    if (!active) return offset
    const elapsed=Math.max(0,Math.floor((audio.currentTime-anchor)*rate))
    return looping ? (offset+elapsed)%frames : Math.min(frames,offset+elapsed)
  }

  function stop() {
    offset=position()
    if (!active) return
    for (const {source,gain} of active) {
      source.stop()
      source.disconnect()
      gain.disconnect()
    }
    active=null
  }

  function play() {
    if (active) return
    if (offset>=frames) offset=0
    anchor=audio.currentTime+0.015
    active=buffers.map((buffer,index)=>{
      const source=audio.createBufferSource(), gain=audio.createGain()
      source.buffer=buffer
      source.loop=looping
      gain.gain.value=index===side ? level : 0
      source.connect(gain)
      gain.connect(audio.destination)
      source.start(anchor,offset/rate)
      return {source,gain}
    })
  }

  function seek(frame) {
    const wasPlaying=!!active
    stop()
    offset=Math.max(0,Math.min(frames,frame))
    if (wasPlaying && (offset<frames || looping)) play()
  }

  return {
    position, play, stop, seek, playing:()=>!!active,
    loop(value) {
      if (looping===value) return
      const wasPlaying=!!active
      stop()
      looping=value
      if (wasPlaying) play()
    },
    select(index) {
      if (side===index) return
      side=index
      active?.forEach(({gain},i)=>{
        gain.gain.setTargetAtTime(i===side ? level : 0,audio.currentTime,0.004)
      })
    },
  }
}

function setupPluginBounce(context) {
  const get = id => document.querySelector('#plugin-bounce-'+id)
  const dialog=get('dialog')
  let pin, sourceTag, working=false, stale=false, trackInfo, checked, catalog, editableParameters=new Map()
  let transferPlan=null
  const transferFields=['action','parameter','from','to','at','replace']
  const transfer = id=>get('transfer-'+id)
  let audition=null, animationFrame=0, approvedEffect=null, offlineJob=null, inspectedCatalog=null
  const listen = suffix => get('audition-'+suffix)
  const packetLimit=8*1024*1024+128*1024, wavLimit=8*1024*1024

  function sync() {
    const blocked=working || stale || !trackInfo
    const start=get('start').valueAsNumber, end=get('end').valueAsNumber
    get('export').disabled=blocked || !get('track').value || !Number.isSafeInteger(start) || !Number.isSafeInteger(end)
      || start<0 || end<=start || end-start>(trackInfo?.max_frames || 0)
    get('automation-load').disabled=blocked || !get('automation-packet').files.length
    get('transfer').hidden=!approvedEffect
    transfer('preview').disabled=blocked || !approvedEffect || !get('automation-packet').files.length
    transfer('apply').disabled=transfer('preview').disabled || !transferPlan?.changed || Boolean(transferPlan?.blocked)
    for (const id of transferFields) transfer(id).disabled=working || stale
    get('automation-template').disabled=working || !!get('automation').value.trim()
    get('preview').disabled=blocked || !get('packet').files.length || !get('wav').files.length
      || !get('id').value.trim() || !get('name').value.trim()
    listen('load').disabled=blocked || !get('packet').files.length || !get('wav').files.length
    listen('from').disabled=listen('to').disabled=working || stale
    listen('play').disabled=blocked || !!audition?.starting
    get('approved').hidden=!approvedEffect
    get('approved-consent').disabled=blocked
    get('approved-render').disabled=blocked || !get('packet').files.length || !get('approved-consent').checked
    get('approved-cancel').hidden=offlineJob?.kind!=='audition'
    get('approved-cancel').disabled=!!offlineJob?.cancelled
    get('parameters-approved').hidden=!approvedEffect
    get('parameters-consent').disabled=working || stale
    get('parameters-read').disabled=working || stale || !approvedEffect || !get('parameters-consent').checked
    get('parameters-cancel').hidden=offlineJob?.kind!=='parameters'
    get('parameters-cancel').disabled=!!offlineJob?.cancelled
    get('catalog-use').disabled=working || stale
    get('import').disabled=blocked || !checked || !get('consent').checked
    get('consent').disabled=working || !checked
    get('latest').hidden=!stale
    get('close').disabled=working
    for (const id of ['track','start','end','packet','wav','id','name','automation','automation-packet','catalog','parameter','point-sample','point-value','points']) get(id).disabled=working
    get('point-set').disabled=blocked || !get('parameter').value
    get('point-remove').disabled=blocked || !get('points').value
  }

  function clearTransfer(message='') {
    transferPlan=null
    transfer('status').textContent=message
    transfer('review').hidden=true
    transfer('events').replaceChildren()
    sync()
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
    if (response.status===409) invalidateSource()
    return response
  }

  function clearAudition() {
    audition?.transport?.stop()
    audition=null
    cancelAnimationFrame(animationFrame)
    listen('controls').hidden=true
    listen('info').textContent=''
    listen('head').value='0'
    listen('dry').checked=true
    listen('loop').checked=false
  }

  function sourceStillCurrent() {
    return pin===context.revision() && sourceTag===context.sourceTag()
  }

  function invalidateSource() {
    clearTransfer('Review again after preparing a request for the current revision.')
    stale=true
    const loaded=!!audition || offlineJob?.kind==='audition'
    const reading=offlineJob?.kind==='parameters'
    get('parameters-consent').checked=false
    if (reading) get('parameters-status').textContent='The project changed. Review the latest project before reading parameters.'
    cancelOfflineJob()
    clearAudition()
    clearReview()
    if (loaded) listen('info').textContent='The project changed. Load a request for the current revision.'
  }

  function showHead() {
    if (!audition) return
    const {transport,report}=audition
    const head=transport?.position() ?? Number(listen('head').value)
    if (transport?.playing() && head>=report.frames) transport.stop()
    listen('head').value=String(head)
    listen('position').textContent=`Sample ${head} / ${report.frames}`
    listen('play').textContent=transport?.playing() ? 'Pause' : 'Play'
    cancelAnimationFrame(animationFrame)
    if (transport?.playing()) animationFrame=requestAnimationFrame(showHead)
  }

  function parseAuditionWav(base64, report) {
    const binary=atob(base64), bytes=new Uint8Array(binary.length)
    for (let i=0;i<bytes.length;i++) bytes[i]=binary.charCodeAt(i)
    const wav=context.wavSamples(bytes.buffer)
    if (wav.channels!==report.channels || wav.frames!==report.frames || wav.sampleRate!==report.sample_rate) {
      throw Error('Audition audio does not match the reported format.')
    }
    return wav
  }

  function auditionWindow() {
    const from=listen('from').valueAsNumber
    const to=listen('to').valueAsNumber
    if (!listen('from').validity.valid || !Number.isInteger(from)
      || !listen('to').validity.valid
      || (listen('to').value && (!Number.isInteger(to) || to<=from))) {
      throw Error('Enter whole sample offsets with an end after the start.')
    }
    return {from,to:Number.isNaN(to) ? null : to}
  }

  function showAudition(report,revision) {
    if (!dialog.open || stale || !sourceStillCurrent() || report.revision!==revision) return
    if (report.kind!=='offline-plugin-bounce-audition' || report.channels!==2
      || ![44100,48000].includes(report.sample_rate) || !Number.isInteger(report.frames)
      || report.frames<1 || report.frames>report.sample_rate*4) {
      throw Error('Unexpected offline audition format.')
    }
    const waves=[parseAuditionWav(report.dry_base64,report),parseAuditionWav(report.processed_base64,report)]
    let peak=0
    for (const wave of waves) for (let frame=0;frame<wave.frames;frame++) {
      peak=Math.max(peak,Math.abs(wave.sample(frame,0)),Math.abs(wave.sample(frame,1)))
    }
    const level=peak>0.9 ? 0.9/peak : 1
    audition={report,waves,level,transport:null,starting:false}
    listen('info').textContent=`Stereo · ${report.sample_rate} Hz · request samples ${report.from}–${report.to} (end exclusive)`
      +(level<1 ? ` · playback reduced by ${(-20*Math.log10(level)).toFixed(1)} dB for both versions` : '')
    listen('head').max=String(report.frames)
    listen('controls').hidden=false
    showHead()
  }

  listen('load').addEventListener('click',()=>perform(async()=>{
    clearAudition()
    const {from,to}=auditionWindow()
    const revision=pin
    const [packet_base64,take_base64]=await Promise.all([
      encoded(get('packet').files[0],packetLimit),encoded(get('wav').files[0],wavLimit),
    ])
    const report=await context.reply(await send('plugin-bounce-audition',
      upload({revision,packet_base64,take_base64,from,to})))
    showAudition(report,revision)
  }))

  async function readApprovedEffect() {
    try {
      const effect=(await context.reply(await fetch('/approved-plugin-audition',{cache:'no-store'}))).effect
      approvedEffect=effect
      get('approved-label').textContent=effect ? `Approved local effect: ${effect.label} (${effect.format}). Renders offline before playback.` : ''
      get('parameters-label').textContent=effect ? `Approved local effect: ${effect.label} (${effect.format}). A parameter read runs the isolated effect without rendering audio.` : ''
    } catch {
      approvedEffect=null
    }
    sync()
  }

  function sendCancellation(job) {
    if (!job.id) return
    job.cancellation ||= (async()=>{
      try {
        const route=job.kind==='parameters' ? 'cancel-plugin-parameters' : 'cancel-plugin-audition'
        const response=await fetch(`${job.prefix}/${route}`,upload({revision:job.revision,job:job.id}))
        if (response.status===404) return
        const reply=await context.reply(response)
        if (reply.job!==job.id || reply.revision!==job.revision || reply.cancelled!==true) throw Error()
      } catch {
        if (dialog.open && !stale) error('Studio could not confirm cancellation. The offline worker has a 12-second limit.')
      }
    })()
    return job.cancellation
  }

  function cancelOfflineJob() {
    const job=offlineJob
    if (!job || job.cancelled) return
    job.cancelled=true
    job.controller.abort()
    void sendCancellation(job)
    sync()
  }

  get('approved-consent').addEventListener('input',sync)
  get('approved-cancel').addEventListener('click',cancelOfflineJob)
  get('approved-render').addEventListener('click',()=>perform(async()=>{
    if (!approvedEffect || !get('approved-consent').checked || stale || !sourceStillCurrent()) return
    clearAudition()
    const window=auditionWindow()
    const job={kind:'audition',prefix:context.prefix,revision:pin,id:null,cancelled:false,cancellation:null,controller:new AbortController()}
    offlineJob=job
    let complete=false
    get('approved-consent').checked=false
    get('status').textContent='Preparing the approved offline render…'
    sync()
    try {
      const packet_base64=await encoded(get('packet').files[0],packetLimit)
      if (job.cancelled) return
      const reserved=await context.reply(await send('reserve-plugin-audition',
        upload({revision:job.revision,execute:true})))
      if (!/^[0-9a-f]{32}$/.test(reserved.job) || reserved.revision!==job.revision) {
        throw Error('Studio returned an invalid offline job.')
      }
      job.id=reserved.job
      if (job.cancelled || stale || !sourceStillCurrent()) return
      const report=await context.reply(await send('render-plugin-audition',
        {...upload({revision:job.revision,job:job.id,packet_base64,...window}),signal:job.controller.signal}))
      if (job.cancelled || stale) return
      if (report.job!==job.id || report.revision!==job.revision) {
        throw Error('Studio returned a result for a different offline job or revision.')
      }
      showAudition(report,job.revision)
      complete=true
      get('status').textContent='Offline render ready to audition.'
    } catch (failure) {
      if (!job.cancelled) throw failure
    } finally {
      if (!complete) await sendCancellation(job)
      if (job.cancelled && !stale && dialog.open) get('status').textContent='Offline render cancelled.'
      offlineJob=null
    }
  }))

  listen('play').addEventListener('click',async()=>{
    const current=audition
    if (!current || current.starting || stale || !sourceStillCurrent()) return
    if (current.transport?.playing()) {
      current.transport.stop()
      showHead()
      return
    }
    current.starting=true
    sync()
    try {
      error()
      const audio=context.auditionAudio()
      await audio.resume()
      if (!await context.auditionCurrent(sourceTag,()=>!document.hidden && dialog.open && get('audition').open
        && audition===current && !stale && sourceStillCurrent())) return
      context.stopAudio()
      if (!current.transport) {
        const buffers=current.waves.map(wave=>{
          const buffer=audio.createBuffer(wave.channels,wave.frames,wave.sampleRate)
          for (let channel=0;channel<wave.channels;channel++) {
            const output=buffer.getChannelData(channel)
            for (let frame=0;frame<wave.frames;frame++) output[frame]=wave.sample(frame,channel)
          }
          return buffer
        })
        current.transport=createPluginAuditionTransport(audio,buffers,current.level)
      }
      current.transport.seek(Number(listen('head').value))
      current.transport.select(Number(listen('processed').checked))
      current.transport.loop(listen('loop').checked)
      current.transport.play()
      showHead()
    } catch (failure) { if (audition===current) error(failure.message) }
    finally { current.starting=false;sync() }
  })
  for (const side of ['dry','processed']) {
    listen(side).addEventListener('change',()=>audition?.transport?.select(Number(side==='processed')))
  }
  listen('loop').addEventListener('change',event=>audition?.transport?.loop(event.target.checked))
  listen('head').addEventListener('input',event=>{
    audition?.transport?.seek(Number(event.target.value))
    showHead()
  })
  for (const id of ['packet','wav','audition-from','audition-to']) get(id).addEventListener('input',()=>{
    clearAudition()
    get('approved-consent').checked=false
    sync()
  })
  function pauseAudition() {
    audition?.transport?.stop()
    showHead()
  }

  get('audition').addEventListener('toggle',()=>{
    if (!get('audition').open) {
      pauseAudition()
      if (offlineJob?.kind==='audition') cancelOfflineJob()
    }
  })
  document.addEventListener('visibilitychange',()=>{
    if (document.hidden) { pauseAudition();cancelOfflineJob() }
  })

  async function readTracks(resetRange) {
    pin=context.revision()
    sourceTag=context.sourceTag()
    const previous=get('track').value
    trackInfo=await context.reply(await send('plugin-bounce-tracks'))
    stale=!sourceStillCurrent()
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

  function validateCatalog(data) {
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
    return parameters
  }

  function installCatalog(data, parameters) {
    const existing=automationDocument()
    if (existing && !sameEffect(existing,data)) throw Error('Catalog and automation identify different plug-ins.')
    if (existing && (existing.version!==1 || !Array.isArray(existing.points))) {
      throw Error('Use a version 1 automation document with a points array.')
    }
    const current=sameEffect(catalog,data) ? get('parameter').value : ''
    const oldPoint=get('points').value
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
    if (current && parameters.has(Number(current))) get('parameter').value=current
    else if (choices.length) selectParameter(choices[0].value)
    refreshPoints(oldPoint)
  }

  function inspectParameter() {
    const current=get('catalog-parameter').value
    const parameter=inspectedCatalog?.parameters.find(item=>String(item.id)===current)
    if (!parameter) {
      get('catalog-info').textContent='No parameters reported.'
      return
    }
    const scale=inspectedCatalog.format==='vst3' ? 'normalized' : 'plain values'
    const flags=[parameter.automatable ? 'Automatable' : 'Not automatable',
      parameter.read_only ? 'Read-only' : '',parameter.hidden ? 'Hidden in the effect' : ''].filter(Boolean)
    get('catalog-info').textContent=`ID ${parameter.id} · ${parameter.minimum}–${parameter.maximum} (${scale}) · Default ${parameter.default}`
      +(parameter.unit ? ` · Unit ${parameter.unit}` : '')
      +(parameter.step ? ` · Step ${parameter.step}` : '')+' · '+flags.join(' · ')
  }

  function showDiscoveredCatalog(data) {
    const previous=get('catalog-parameter').value
    const current=sameEffect(inspectedCatalog,data)
    inspectedCatalog=data
    const choices=data.parameters.map(parameter=>new Option(parameter.name || `Parameter ${parameter.id}`,String(parameter.id)))
    get('catalog-parameter').replaceChildren(...choices)
    if (current && choices.some(option=>option.value===previous)) get('catalog-parameter').value=previous
    get('catalog-identity').textContent=`${data.format.toUpperCase()} · ${data.effect} · SHA-256 ${data.plugin_sha256}`
    get('catalog-use').hidden=true
    get('catalog-inspection').hidden=false
    get('catalog-inspection').open=true
    inspectParameter()
  }

  get('catalog-parameter').addEventListener('change',inspectParameter)
  get('catalog-use').addEventListener('click',()=>perform(()=>{
    if (!inspectedCatalog || stale) return
    installCatalog(inspectedCatalog,validateCatalog(inspectedCatalog))
    get('catalog-use').hidden=true
    get('parameters-status').textContent='Using the discovered catalog in the automation editor.'
  }))
  get('parameters-consent').addEventListener('input',sync)
  get('parameters-cancel').addEventListener('click',cancelOfflineJob)
  get('automation-details').addEventListener('toggle',()=>{
    if (get('automation-details').open) return
    get('parameters-consent').checked=false
    if (offlineJob?.kind==='parameters') cancelOfflineJob()
    sync()
  })
  get('parameters-read').addEventListener('click',()=>perform(async()=>{
    if (!approvedEffect || !get('parameters-consent').checked || stale || !sourceStillCurrent()) return
    const effect=approvedEffect
    const job={kind:'parameters',prefix:context.prefix,revision:pin,id:null,cancelled:false,cancellation:null,controller:new AbortController()}
    offlineJob=job
    let complete=false
    const status=get('parameters-status')
    get('parameters-consent').checked=false
    status.textContent='Reading the approved effect’s parameters…'
    sync()
    get('parameters-cancel').focus()
    try {
      const reserved=await context.reply(await send('reserve-plugin-parameters',upload({revision:job.revision,execute:true})))
      if (!/^[0-9a-f]{32}$/.test(reserved.job) || reserved.revision!==job.revision) {
        throw Error('Studio returned an invalid parameter job.')
      }
      job.id=reserved.job
      if (job.cancelled || stale || !sourceStillCurrent()) return
      const result=await context.reply(await send('read-plugin-parameters',{
        ...upload({revision:job.revision,job:job.id}),signal:job.controller.signal
      }))
      if (job.cancelled || stale || !dialog.open || !sourceStillCurrent()) return
      if (result.job!==job.id || result.revision!==job.revision || result.catalog?.format!==effect.format.toLowerCase()) {
        throw Error('Studio returned parameters for a different job, format or revision.')
      }
      const parameters=validateCatalog(result.catalog)
      showDiscoveredCatalog(result.catalog)
      complete=true
      const count=result.catalog.parameters.length
      try {
        installCatalog(result.catalog,parameters)
        status.textContent=`Read ${count} ${count===1 ? 'parameter' : 'parameters'} from ${effect.label}.`
      } catch {
        get('catalog-use').hidden=false
        status.textContent='Parameters are available to inspect. The automation draft is unchanged because it is incomplete or identifies a different effect.'
      }
    } catch (failure) {
      if (!job.cancelled) {
        if (stale) status.textContent='The project changed. Review the latest project before reading parameters.'
        else status.textContent='Parameter read failed. The automation draft is unchanged.'
        throw failure
      }
    } finally {
      if (!complete) await sendCancellation(job)
      if (job.cancelled && !stale && dialog.open) status.textContent='Parameter read cancelled.'
      const restoreFocus=dialog.open && document.activeElement===get('parameters-cancel')
      offlineJob=null
      if (restoreFocus) requestAnimationFrame(()=>{
        if (dialog.open && !stale && (document.activeElement===document.body || document.activeElement===get('parameters-cancel'))) {
          get('parameters-consent').focus()
        }
      })
    }
  }))

  get('catalog').addEventListener('change',()=>perform(async()=>{
    const file=get('catalog').files[0]
    if (!file) { clearCatalog();return }
    if (file.size>2*1024*1024) throw Error('Parameter catalog exceeds 2 MiB.')
    let data
    try { data=JSON.parse(await file.text()) }
    catch { throw Error('Parameter catalog must be valid JSON.') }
    installCatalog(data,validateCatalog(data))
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
  for (const id of transferFields) transfer(id).addEventListener('input',()=>clearTransfer())
  get('automation-packet').addEventListener('input',()=>clearTransfer())
  transfer('preview').addEventListener('click',()=>perform(async()=>{
    clearTransfer()
    const fields=['parameter','from','to','at'].map(transfer)
    if (!fields.every(field=>field.reportValidity())) return
    const [parameter,from,to,at]=fields.map(field=>field.valueAsNumber)
    const edit={action:transfer('action').value,parameter,from,to,at,replace:transfer('replace').checked}
    const file=get('automation-packet').files[0]
    if (!file?.size || file.size>packetLimit) throw Error('Choose a request ZIP within its size limit.')
    const packet_base64=await encoded(file,packetLimit)
    const revision=pin
    const plan=await context.reply(await send('plugin-automation-transfer-preview',upload({revision,packet_base64,edit})))
    if (!dialog.open || stale || !sourceStillCurrent()) return
    transferPlan={...plan,edit,file}
    transfer('status').textContent=plan.blocked ?? (plan.changed ?
      `Reviewed parameter ${plan.parameter}. Source offsets ${from}–${to-1}, destination ${at}–${plan.destination.to-1}.` :
      'The saved request would have the same parameter events.')
    const entries=[...plan.destination.events.map(point=>['Write',point]),
      ...plan.destination.replaced.map(point=>['Replace',point]),
      ...plan.restoration.map(point=>['Restore',point])]
    if (plan.source.reset!==null) entries.push(['Reset source',{sample:from,value:plan.source.reset}])
    transfer('events').replaceChildren(...entries.map(([label,point])=>{
      const item=document.createElement('li')
      item.textContent=`${label} at offset ${point.sample} · ${point.value}`
      return item
    }))
    transfer('review').hidden=!entries.length
  }))
  transfer('apply').addEventListener('click',()=>perform(async()=>{
    const plan=transferPlan
    if (!plan?.changed || plan.blocked || !sourceStillCurrent() || get('automation-packet').files[0]!==plan.file) return
    const revision=pin
    const packet_base64=await encoded(plan.file,packetLimit)
    const response=await send('plugin-automation-transfer',upload({revision,packet_base64,edit:plan.edit,review:plan.review}))
    if (!response.ok) await context.reply(response)
    const packet=await response.blob()
    if (await context.current(revision,()=>dialog.open && transferPlan===plan)) {
      context.download(packet,'transferred-plugin-request.zip')
      clearTransfer('Transferred request ZIP downloaded.')
    }
  }))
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
    clearAudition()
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
  dialog.addEventListener('cancel',event=>{
    if (!working) return
    event.preventDefault()
    if (offlineJob?.kind==='parameters') cancelOfflineJob()
  })
  dialog.addEventListener('close',()=>{
    clearAudition()
    clearTransfer()
    get('parameters-consent').checked=false
    context.focus()
  })
  dialog.querySelector('form').addEventListener('submit',event=>event.preventDefault())

  function open() {
    if (dialog.open) return
    pin=context.revision();sourceTag=context.sourceTag();trackInfo=null;stale=false
    dialog.querySelector('form').reset()
    approvedEffect=null
    inspectedCatalog=null
    get('parameters-status').textContent=''
    get('catalog-inspection').hidden=true
    get('catalog-inspection').open=false
    clearCatalog()
    refreshPoints()
    get('automation-details').open=false
    get('transfer').open=false
    clearTransfer()
    get('advanced').open=false
    get('vst3').open=false
    get('audition').open=false
    get('vst3-report').textContent=''
    clearReview()
    dialog.showModal()
    void readApprovedEffect()
    return perform(()=>readTracks(true))
  }
  open.checkSource=()=>{
    if (dialog.open && !stale && !sourceStillCurrent()) invalidateSource()
  }
  return open
}
