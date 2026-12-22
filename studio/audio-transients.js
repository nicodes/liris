const AudioTransients = (() => {
  const markup = () => `
    <dialog id="audio-transient-dialog" aria-labelledby="audio-transient-title">
      <header class="between">
        <h2 id="audio-transient-title">Find audio transients</h2>
        <button id="audio-transient-close" type="button">Close</button>
      </header>
      <p id="audio-transient-clip"></p>
      <form id="audio-transient-form">
        <div class="audio-transient-fields">
          <label>First timeline sample<input id="audio-transient-from" type="number" min="0" step="1" required></label>
          <label>End sample (exclusive)<input id="audio-transient-to" type="number" min="1" step="1" required></label>
          <label>Sensitivity (0–1)<input id="audio-transient-sensitivity" type="number" min="0" max="1" step="0.05" value="0.5" required></label>
        </div>
        <button id="audio-transient-review" type="submit">Find transients</button>
      </form>
      <p id="audio-transient-status" role="status"></p>
      <section id="audio-transient-result" hidden>
        <label>Detected attack<select id="audio-transient-choice"></select></label>
        <div class="audio-transient-actions">
          <button id="audio-transient-previous" type="button">Previous attack</button>
          <button id="audio-transient-next" type="button">Next attack</button>
          <button id="audio-transient-jump" type="button">Jump to attack</button>
          <button id="audio-transient-play" type="button">Play saved mix at attack</button>
        </div>
        <p id="audio-transient-position" role="status"></p>
        <p id="audio-transient-play-status" role="status"></p>
      </section>
      <p class="muted">Scans up to eight seconds of source samples. Audition plays the saved mix.</p>
    </dialog>`
  let controls

  function mount(api) {
    const get = name => document.getElementById('audio-transient-'+name)
    const dialog = get('dialog'), form = get('form'), from = get('from'), to = get('to')
    const sensitivity=get('sensitivity'), choice=get('choice'), preview=get('review'), play=get('play')
    const previousButton=get('previous'), nextButton=get('next')
    let session, pending, report
    const fresh=()=>{
      const now=api.current()
      return dialog.open && session && now && now.prefix===session.prefix && now.revision===session.revision
    }
    const status=text=>{get('status').textContent=text}
    const selected=()=>report?.transients[Number(choice.value)]
    const next=()=>report?.transients.findIndex(hit=>hit.timeline_sample>api.head()) ?? -1
    const previous=()=>report?.transients.findLastIndex(hit=>hit.timeline_sample<api.head()) ?? -1
    function stop() {
      if (api.playing()) api.stop()
      get('play-status').textContent=''
    }
    function clear(message='') {
      pending?.abort()
      pending=report=undefined
      get('result').hidden=true
      get('position').textContent=''
      stop()
      status(message)
      preview.disabled=!fresh()
    }
    function syncNavigation(head) {
      if (!dialog.open || !report) return
      const first=report.transients[0], last=report.transients.at(-1)
      const atStart=!first || first.timeline_sample>=head
      const atEnd=!last || last.timeline_sample<=head
      if (previousButton.disabled!==atStart) previousButton.disabled=atStart
      if (nextButton.disabled!==atEnd) nextButton.disabled=atEnd
    }
    function sync() {
      if (!dialog.open) return
      if (!fresh()) {
        if (pending || report || !preview.disabled) clear('The saved clip changed. Reopen transient review.')
        return
      }
      preview.disabled=Boolean(pending)
      syncNavigation(api.head())
      get('jump').disabled=!selected()
      play.disabled=!selected()
      play.textContent=api.playing() ? 'Stop transient audition' : 'Play saved mix at attack'
    }
    function open(opener) {
      const current=api.current()
      if (!current?.clip || dialog.open) return
      session={...current,opener}
      const clip=current.clip
      get('clip').textContent=clip.name || clip.id
      const end=clip.start+clip.length
      const limit=current.rate*8
      const head=api.head()
      from.min=String(clip.start)
      to.max=String(end)
      from.value=String(head>=clip.start && head<end ? Math.min(head,Math.max(clip.start,end-limit)) : clip.start)
      to.value=String(Math.min(end,Number(from.value)+limit))
      dialog.showModal()
      clear()
      from.focus()
    }

    form.addEventListener('input',()=>{clear();sync()})
    form.addEventListener('submit',async event=>{
      event.preventDefault()
      if (!fresh() || pending) return
      clear()
      const {prefix,revision,clip}=session
      const query=new URLSearchParams({revision,clip:clip.id,from:from.value,to:to.value,sensitivity:sensitivity.value})
      const ticket=pending=new AbortController()
      status('Scanning source samples…')
      sync()
      try {
        const result=await api.request(prefix+'/audio-transients?'+query,{signal:ticket.signal,cache:'no-store'})
        if (pending!==ticket || !fresh()) return
        report=result.report
        choice.replaceChildren(...report.transients.map((hit,i)=>new Option(
          `Sample ${hit.timeline_sample} · source ${hit.source_sample} · channel ${hit.channel+1}`,String(i))))
        get('result').hidden=!report.transients.length
        const count=report.transients.length
        status(count ? `Found ${count} probable attack${count===1?'':'s'}.` : 'No probable attacks in this window.')
      } catch (error) {
        if (pending===ticket && !ticket.signal.aborted) status(error.message)
      } finally {
        if (pending===ticket) pending=undefined
        sync()
      }
    })
    choice.addEventListener('change',()=>{stop();get('position').textContent='';sync()})
    function jump(index) {
      if (!fresh() || !report?.transients[index]) return
      const hit=report.transients[index]
      choice.value=String(index)
      api.seek(hit.timeline_sample)
      get('position').textContent=`Playhead at sample ${hit.timeline_sample}. Source sample ${hit.source_sample}.`
      sync()
    }
    previousButton.addEventListener('click',()=>jump(previous()))
    nextButton.addEventListener('click',()=>jump(next()))
    get('jump').addEventListener('click',()=>jump(Number(choice.value)))
    play.addEventListener('click',()=>{
      const hit=selected()
      if (!fresh() || !hit) return
      if (api.playing()) {stop();sync();return}
      const active=session
      api.play({
        transientReview:true,
        revision:active.revision,
        start:hit.timeline_sample,
        end:Math.min(report.clip_timeline[1],hit.timeline_sample+active.rate),
        notify:message=>{
          if (session===active && fresh()) {get('play-status').textContent=message;sync()}
        },
      }).finally(sync)
      sync()
    })
    get('close').addEventListener('click',()=>dialog.close())
    dialog.addEventListener('close',()=>{
      clear()
      const opener=session?.opener
      session=undefined
      api.focus(opener)
    })
    controls={open,sync,syncNavigation}
  }

  return {markup,mount,open:button=>controls?.open(button),sync:()=>controls?.sync(),syncNavigation:head=>controls?.syncNavigation(head)}
})()
