const AudioStereoReview = (() => {
  const markup = () => `
    <details id="audio-stereo-review">
      <summary>Stereo compatibility</summary>
      <div class="mix-section">
        <p class="muted">Review up to eight seconds of the saved mix. Mono playback averages left and right.</p>
        <div class="mix-fields">
          <label>Review first sample<input id="audio-stereo-from" type="number" min="0" step="1" required></label>
          <label>Review end sample (exclusive)<input id="audio-stereo-to" type="number" min="1" step="1" required></label>
          <label>Window length (ms)<input id="audio-stereo-window" type="number" value="100" min="50" max="1000" step="1" required></label>
        </div>
        <div class="mix-actions">
          <button type="button" id="audio-stereo-head">Set review from playhead</button>
          <button type="button" id="audio-stereo-measure">Review saved stereo mix</button>
        </div>
        <p id="audio-stereo-status" role="status"></p>
        <div id="audio-stereo-results" hidden>
          <label>Measured window<select id="audio-stereo-choice"></select></label>
          <table>
            <thead><tr><th scope="col">Signal</th><th scope="col">Sample peak</th><th scope="col">RMS</th></tr></thead>
            <tbody id="audio-stereo-levels"></tbody>
          </table>
          <p id="audio-stereo-phase"></p>
          <p id="audio-stereo-fold"></p>
          <ul id="audio-stereo-warnings" aria-label="Compatibility warnings"></ul>
          <div class="mix-actions">
            <button type="button" id="audio-stereo-flag">Select first flagged window</button>
            <button type="button" id="audio-stereo-play">Play mono window</button>
          </div>
          <p id="audio-stereo-play-status" role="status"></p>
        </div>
      </div>
    </details>`
  const messages = {
    silence:'Both channels are digitally silent.',
    'left-silent':'Left channel is silent.',
    'right-silent':'Right channel is silent.',
    'mono-silent':'The mono fold is silent.',
    'antiphase-cancellation':'Anti-phase cancellation reduces the mono level by at least 6 dB.',
    'stereo-over-full-scale':'A stereo sample peak exceeds full scale.',
  }

  function mount(hooks) {
    const node = id=>document.getElementById('audio-stereo-'+id)
    const details = node('review'), start = node('from'), end = node('to'), windowField = node('window')
    const measure = node('measure'), choice = node('choice'), play = node('play')
    let active, result
    const scope = ()=>({revision:hooks.revision(),project:hooks.projectScope()})
    const current = saved=>saved.revision===hooks.revision() && saved.project===hooks.projectScope()
    const status = message=>{node('status').textContent=message}
    function clear(message='') {
      active?.controller.abort()
      active=result=undefined
      node('results').hidden=true
      if (hooks.monoReviewActive()) hooks.stopRange()
      node('play-status').textContent=''
      status(message)
    }

    const selected = ()=>Number(choice.value)<0 ? result?.review.overall : result?.review.windows[Number(choice.value)]
    const flagAt = ()=>result?.review.windows.findIndex(window=>window.warnings.length) ?? -1
    const span = ({start,end})=>`Samples ${start.toLocaleString()}–${(end-1).toLocaleString()}`
    const number = value=>value.toLocaleString(undefined,{maximumSignificantDigits:5})
    function paint() {
      const window = selected()
      if (!window) return
      node('levels').replaceChildren(...[['Left',window.left],['Right',window.right],['Mono',window.mono]].map(([label,meter])=>{
        const row = document.createElement('tr')
        const title = document.createElement('th')
        title.scope='row'
        title.textContent=label
        const peak = document.createElement('td'), rms = document.createElement('td')
        peak.textContent=number(meter.peak)
        peak.title=meter.peak_sample===null ? 'No nonzero peak' : `Sample ${meter.peak_sample}`
        rms.textContent=number(meter.rms)
        row.append(title,peak,rms)
        return row
      }))
      node('phase').textContent=window.correlation===null ? 'Correlation undefined for a silent channel.'
        : `Phase correlation ${number(window.correlation)}`
      const fold=window.mono_relative_db
      node('fold').textContent=fold!==null ? `Mono versus stereo RMS: ${number(fold)} dB`
        : window.stereo_rms===0 ? 'Fold level undefined for a silent stereo range.' : 'Mono averages to zero.'
      node('warnings').replaceChildren(...window.warnings.map(code=>{
        const li=document.createElement('li')
        li.textContent=messages[code] ?? code
        return li
      }))
    }

    function sync() {
      if (!details.open) return
      if (result && !current(result) || active && !current(active)) {
        clear('The saved mix changed. Review the range again.')
      }
      const extent=hooks.extent()
      start.max=String(Math.max(0,extent-1))
      end.max=String(extent)
      node('head').disabled=!extent || Boolean(active)
      measure.disabled=!extent || Boolean(active)
      node('flag').disabled=flagAt()<0
      play.disabled=!result || !selected()
      play.textContent=hooks.monoReviewActive() ? 'Stop mono playback' : 'Play mono window'
    }
    function fromHead() {
      const extent=hooks.extent()
      if (!extent) return
      const first=Math.min(hooks.frame(),extent-1)
      start.value=first
      end.value=Math.min(extent,first+hooks.sampleRate())
      clear()
      sync()
    }

    details.addEventListener('toggle',()=>{
      if (!details.open) clear()
      else if (!end.value) fromHead()
      sync()
    })
    for (const field of [start,end,windowField]) field.addEventListener('input',()=>{clear();sync()})
    node('head').addEventListener('click',fromHead)
    measure.addEventListener('click',async()=>{
      clear()
      if (![start,end,windowField].every(field=>field.reportValidity())) return
      const from=start.valueAsNumber,to=end.valueAsNumber
      if (from>=to || to-from>8*hooks.sampleRate()) {
        status('Choose an increasing range within eight seconds.')
        return
      }
      const controller=new AbortController()
      const ticket=active={...scope(),controller}
      status('Measuring the saved mix…')
      sync()
      try {
        const payload=await hooks.readStereoReview({start:from,end:to,revision:ticket.revision,
          window_ms:windowField.valueAsNumber},controller.signal)
        if (active!==ticket || !details.open || !current(ticket)) return
        result={...ticket,review:payload.review}
        choice.replaceChildren(new Option('Whole reviewed range','-1'),
          ...result.review.windows.map((window,i)=>new Option(span(window)+(window.warnings.length?' · flagged':''),String(i))))
        node('results').hidden=false
        paint()
        status(`Reviewed ${result.review.windows.length} windows at ${result.review.sample_rate.toLocaleString()} Hz.`)
      } catch (error) {
        if (active===ticket && !controller.signal.aborted) status(error.message)
      } finally {
        if (active===ticket) {
          active=undefined
          sync()
        }
      }
    })
    function selectWindow() {
      if (hooks.monoReviewActive()) hooks.stopRange()
      node('play-status').textContent=''
      paint()
      sync()
    }
    choice.addEventListener('change',selectWindow)
    node('flag').addEventListener('click',()=>{
      const index=flagAt()
      if (index<0) return
      choice.value=String(index)
      selectWindow()
      choice.focus()
    })
    play.addEventListener('click',()=>{
      if (hooks.monoReviewActive()) {hooks.stopRange();return}
      const window=selected()
      if (!result || !window || !current(result)) return
      hooks.playRange({start:window.start,end:window.end,revision:result.revision,monoReview:true,
        notify:message=>{node('play-status').textContent=message}})
    })
    return {sync,close:()=>clear()}
  }

  return {markup,mount}
})()
