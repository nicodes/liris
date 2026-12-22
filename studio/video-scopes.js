/* global $, doc, mode, videoFrame, projectPrefix, request, reloadState, focusControl, activeBoard, saveDownload, VideoMonitorStudio */
const VideoScopesStudio = (() => {
  const get = name => $('#video-scopes-' + name)
  const available = () => mode === 'video' && Boolean(doc?.timeline)
  const inks = ['#ff818e','#83e6ac','#8ec0ff']
  let session

  const markup = () => `
    <dialog id="video-scopes-dialog" aria-labelledby="video-scopes-title">
      <header class="line between"><h2 id="video-scopes-title">Video scopes</h2>
        <button type="button" id="video-scopes-close">Close</button></header>
      <form id="video-scopes-form">
        <label>Timeline frame<input id="video-scopes-frame" type="number" min="0" step="1" required></label>
        <label>Alpha policy<select id="video-scopes-alpha"><option value="visible">Visible pixels</option>
          <option value="opaque">Opaque pixels only</option></select></label>
        <div class="publication-actions">
          <button type="button" id="video-scopes-previous">Previous frame</button>
          <button type="button" id="video-scopes-next">Next frame</button>
          <button type="submit" id="video-scopes-analyze">Analyze frame</button>
          <button type="button" id="video-scopes-monitor">Frame monitor…</button>
          <button type="button" id="video-scopes-snapshots">Frame snapshots…</button>
          <button type="button" id="video-scopes-refresh" hidden>Review latest revision</button>
        </div>
      </form>
      <p id="video-scopes-status" role="status"></p>
      <div id="video-scopes-result" hidden>
        <p id="video-scopes-summary"></p>
        <div id="video-scopes-plots">
          <figure>
            <figcaption>RGB histogram</figcaption>
            <canvas id="video-scopes-histogram" role="img" aria-label="Full-range red, green and blue code distributions" width="384" height="160">
              RGB distributions are available in the JSON measurements.
            </canvas>
            <p>Red, green, blue · Code 0 to 255 · Log count</p>
          </figure>
          <figure>
            <figcaption>Luma waveform</figcaption>
            <canvas id="video-scopes-waveform" role="img" aria-label="Rec.709 luma waveform across the sampled picture" width="384" height="256">
              Left-to-right luma counts are available in the JSON measurements.
            </canvas>
            <p>Left to right · Code 255 at top · Log density</p>
          </figure>
        </div>
        <button type="button" id="video-scopes-download">Download measurements</button>
      </div>
    </dialog>`

  function sync() {
    const opener = get('open')
    if (opener) opener.hidden = !available()
    const state = session
    if (!state) return
    if (!available() || state.prefix !== projectPrefix) {
      if (get('dialog').open) get('dialog').close()
      return
    }
    const stale = state.revision !== doc.revision
    if (stale) {
      state.response = null
      state.message = 'The timeline changed. Review the latest revision before measuring.'
    }
    const pending = Boolean(state.pending)
    const frame = get('frame').valueAsNumber
    get('result').hidden = !state.response
    get('refresh').hidden = !stale
    get('refresh').disabled = pending
    get('analyze').disabled = pending || stale
    get('monitor').disabled = stale || !Number.isInteger(frame) || frame<0 || frame>=doc.timeline.frames
    get('snapshots').disabled = get('monitor').disabled
    get('previous').disabled = pending || stale || !Number.isInteger(frame) || frame <= 0
    get('next').disabled = pending || stale || !Number.isInteger(frame) || frame >= doc.timeline.frames - 1
    get('status').textContent = state.message
  }

  function plotArea(canvas, levels) {
    const ctx = canvas.getContext('2d')
    ctx.fillStyle = '#111820'
    ctx.fillRect(0,0,canvas.width,canvas.height)
    ctx.strokeStyle = '#2e3b47'
    ctx.beginPath()
    for (const n of [.25,.5,.75]) {
      if (levels) {
        ctx.moveTo(0,canvas.height*n)
        ctx.lineTo(canvas.width,canvas.height*n)
      } else {
        ctx.moveTo(canvas.width*n,0)
        ctx.lineTo(canvas.width*n,canvas.height)
      }
    }
    ctx.stroke()
    return ctx
  }

  function histogram(scope) {
    const canvas = get('histogram'), ctx = plotArea(canvas,false)
    const peak = Math.max(1,...scope.rgb_counts.flat())
    const scale = Math.log1p(peak)
    for (const [channel,bins] of scope.rgb_counts.entries()) {
      ctx.strokeStyle = inks[channel]
      ctx.beginPath()
      for (const [index,count] of bins.entries()) {
        const x=index*(canvas.width-1)/255
        const y=(canvas.height-2)*(1-Math.log1p(count)/scale)+1
        if (index===0) ctx.moveTo(x,y)
        else ctx.lineTo(x,y)
      }
      ctx.stroke()
    }
  }

  function waveform(scope) {
    const canvas=get('waveform'),ctx=plotArea(canvas,true),columns=scope.waveform.counts
    const peak=columns.reduce((top,counts)=>Math.max(top,...counts),1)
    const width=canvas.width/columns.length
    for (const [column,counts] of columns.entries()) for (const [level,count] of counts.entries()) {
      if (!count) continue
      const brightness=.2+.8*Math.log1p(count)/Math.log1p(peak)
      ctx.fillStyle=`rgba(127,226,190,${brightness})`
      ctx.fillRect(column*width,255-level,Math.ceil(width),1)
    }
  }

  function present(response) {
    const scope=response.scopes, pixels=scope.included_pixels
    const sample=scope.sample_size.join(' × ')
    const scale=scope.render_scale<1 ? ` Downscaled from ${scope.board_size.join(' × ')}.` : ''
    const mean=scope.luma.mean==null ? 'No included pixels.' :
      `Luma median ${scope.luma.median}; mean ${scope.luma.mean.toFixed(1)}; ends ${scope.luma.min}–${scope.luma.max}. `+
      `${scope.luma.shadow_le_15.toLocaleString()} shadow and ${scope.luma.highlight_ge_240.toLocaleString()} highlight pixels. `+
      `${scope.any_channel_zero.toLocaleString()} pixels at channel floor and ${scope.any_channel_max.toLocaleString()} at channel ceiling.`
    get('summary').textContent=`${pixels.toLocaleString()} included pixels of ${sample}.${scale} `+
      `${scope.alpha.transparent.toLocaleString()} transparent and ${scope.alpha.partial.toLocaleString()} partial-alpha pixels. ${mean}`
    histogram(scope)
    waveform(scope)
  }

  async function analyze() {
    const state=session
    if (!state || state.revision!==doc.revision || !get('form').reportValidity()) return
    state.pending?.abort()
    const reading=new AbortController()
    state.pending=reading
    state.response=null
    const frame=get('frame').value
    const fields=new URLSearchParams({revision:state.revision,frame,board:state.board,columns:64,alpha:get('alpha').value})
    state.message='Measuring saved picture…'
    sync()
    try {
      const response=await request(state.prefix+'/video-scopes?'+fields,{signal:reading.signal})
      if (state!==session || reading.signal.aborted || response.revision!==doc.revision) return
      state.response=response
      state.message=`Frame ${response.scopes.frame} · Revision ${response.revision} · Full-range SDR`
      present(response)
    } catch(error) {
      if (state===session && !reading.signal.aborted) {
        state.message=error.message
        if (/revision conflict/i.test(error.message)) await reloadState().catch(()=>{})
      }
    } finally {
      if (state.pending===reading) state.pending=null
      sync()
    }
  }

  function clear() {
    session.pending?.abort()
    session.pending=null
    session.response=null
    session.message='Analyze the selected frame.'
    sync()
  }

  function mount() {
    get('open').addEventListener('click',()=>{
      if (!available()) return
      session={prefix:projectPrefix,revision:doc.revision,board:activeBoard().id,message:''}
      get('frame').max=doc.timeline.frames-1
      get('frame').value=Math.min(videoFrame,doc.timeline.frames-1)
      get('dialog').showModal()
      sync()
      void analyze()
    })
    get('close').addEventListener('click',()=>get('dialog').close())
    get('dialog').addEventListener('close',()=>{
      session?.pending?.abort()
      session=null
      focusControl(get('open'))
    })
    get('form').addEventListener('submit',event=>{event.preventDefault();void analyze()})
    get('frame').addEventListener('input',clear)
    get('alpha').addEventListener('change',clear)
    for (const [name,delta] of [['previous',-1],['next',1]]) get(name).addEventListener('click',()=>{
      get('frame').value=get('frame').valueAsNumber+delta
      void analyze()
    })
    get('refresh').addEventListener('click',async()=>{
      const state=session
      try {
        await reloadState()
        if (session!==state || !available()) return
        state.revision=doc.revision
        state.board=activeBoard().id
        get('frame').max=doc.timeline.frames-1
        get('frame').value=Math.min(get('frame').valueAsNumber || 0,doc.timeline.frames-1)
        void analyze()
      } catch(error) {
        if (session===state) state.message=error.message
        sync()
      }
    })
    get('snapshots').addEventListener('click',()=>{
      const state=session, frame=get('frame').valueAsNumber
      if (!state || state.revision!==doc.revision) return
      get('dialog').close()
      VideoFrameSnapshots.open(frame,state.board)
    })
    get('monitor').addEventListener('click',()=>{
      const state=session, frame=get('frame').valueAsNumber
      if (!state || state.revision!==doc.revision) return
      get('dialog').close()
      VideoMonitorStudio.open(frame,state.board)
    })
    get('download').addEventListener('click',()=>{
      const data=session?.response
      if (!data || data.revision!==doc.revision) return
      saveDownload(new Blob([JSON.stringify(data)+'\n'],{type:'application/json'}),`video-scopes-${data.scopes.frame}.json`)
    })
  }
  return {markup,mount,sync}
})()
