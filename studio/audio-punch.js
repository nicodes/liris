const AudioPunch = (() => {
  const q = part => document.getElementById('audio-punch-' + part)
  const markup = () => `
    <dialog id="audio-punch-dialog" aria-labelledby="audio-punch-title">
      <header class="line between">
        <h2 id="audio-punch-title">Punch in from another take</h2>
        <button type="button" id="audio-punch-close">Close</button>
      </header>
      <p id="audio-punch-target"></p>
      <form>
        <fieldset id="audio-punch-fields">
          <legend>Replacement passage</legend>
          <label>Alternate take<select id="audio-punch-take" required></select></label>
          <label>From timeline sample<input type="number" id="audio-punch-start" min="0" step="1" required></label>
          <label>Exclusive end sample<input type="number" id="audio-punch-end" min="1" step="1" required></label>
          <label>Start within trimmed take<input type="number" id="audio-punch-take-from" min="0" step="1" value="0" required></label>
          <p id="audio-punch-take-window" class="muted"></p>
        </fieldset>
        <div class="png-actions">
          <button type="submit" id="audio-punch-preview">Review punch</button>
          <button type="button" id="audio-punch-apply" class="cta" disabled>Apply reviewed punch</button>
          <button type="button" id="audio-punch-refresh">Review latest clips</button>
        </div>
      </form>
      <p id="audio-punch-status" role="status"></p>
      <ul id="audio-punch-pieces" aria-label="Planned clip pieces"></ul>
      <fieldset id="audio-punch-audition" hidden>
        <legend>Audition the saved and proposed mix</legend>
        <label>Listen around<select id="audio-punch-boundary">
          <option value="beginning">Beginning of the punch</option>
          <option value="end">End of the punch</option>
        </select></label>
        <p id="audio-punch-audition-window" class="muted"></p>
        <div class="png-actions">
          <button type="button" id="audio-punch-before">Prepare original audio</button>
          <button type="button" id="audio-punch-after">Prepare proposed audio</button>
        </div>
        <audio id="audio-punch-player" controls preload="metadata" aria-label="Punch audition" hidden></audio>
        <p id="audio-punch-audition-status" role="status"></p>
      </fieldset>
    </dialog>`

  let show, refreshState
  function mount(hooks) {
    const dialog=q('dialog'), form=dialog.querySelector('form'), player=q('player')
    let session, preview, work, audition, url, opener
    const status=text=>{q('status').textContent=text}
    const active=entry=>Boolean(entry && session===entry && dialog.open && hooks.scope()?.prefix===entry.prefix)
    const stale=entry=>entry.conflict || hooks.scope()?.revision!==entry.revision
    const draft=entry=>hooks.draft(entry.target) || hooks.draft(q('take').value)
    const selectedTake=()=>hooks.clips().find(clip=>clip.id===q('take').value)
    const makeEdit=()=>({op:'punch_audio_range',target:session.target,take:q('take').value,
      start:q('start').valueAsNumber,end:q('end').valueAsNumber,take_from:q('take-from').valueAsNumber})

    function stopAudition() {
      audition?.abort()
      audition=undefined
      player.pause()
      player.removeAttribute('src')
      player.hidden=true
      if (url) {
        URL.revokeObjectURL(url)
        url=undefined
      }
      q('audition-status').textContent=''
    }
    function clear() {
      preview=undefined
      stopAudition()
      q('pieces').replaceChildren()
      q('audition').hidden=true
    }
    function sync(entry) {
      if (!active(entry)) return
      const frozen=stale(entry) || draft(entry) || Boolean(work)
      q('fields').disabled=frozen
      q('preview').disabled=frozen || !q('take').value
      q('apply').disabled=frozen || !preview
      q('close').disabled=work==='apply'
      q('refresh').disabled=Boolean(work)
      q('audition').disabled=frozen
      if (stale(entry) && !work) {
        clear()
        status('The project changed. Review the latest clips before continuing.')
      } else if (draft(entry)) {
        status('Save or discard pending changes on both clips before reviewing.')
      }
    }
    function takeWindow() {
      const take=selectedTake()
      q('take-from').max=take ? take.length - 1 : 0
      q('take-window').textContent=take ? `Trimmed take contains ${take.length} sample frames.` : ''
    }
    function load(entry,preserve) {
      const clip=hooks.clips().find(item=>item.id===entry.target)
      if (!clip) {
        status('The destination clip is no longer available.')
        q('take').replaceChildren()
        sync(entry)
        return
      }
      q('target').textContent=`${hooks.label(clip)} · Timeline [${clip.start}, ${clip.start+clip.length}) samples`
      q('take').replaceChildren(...hooks.clips().filter(item=>item.id!==entry.target)
        .map(item=>new Option(hooks.label(item),item.id)))
      if (preserve && [...q('take').options].some(option=>option.value===preserve.take)) q('take').value=preserve.take
      q('start').min=clip.start
      q('start').max=clip.start+clip.length-1
      q('end').min=clip.start+1
      q('end').max=clip.start+clip.length
      const left=Math.max(1,Math.floor(clip.length/3))
      if (!preserve) {
        q('start').value=clip.start+Math.min(left,clip.length-1)
        q('end').value=Math.min(clip.start+clip.length,clip.start+left*2)
      }
      takeWindow()
      sync(entry)
    }
    function boundary() {
      stopAudition()
      const window=preview?.audition[q('boundary').value]
      q('audition-window').textContent=window ? `Timeline samples [${window[0]}, ${window[1]})` : ''
    }
    function display(plan) {
      q('pieces').replaceChildren(...plan.pieces.map(piece=>{
        const row=document.createElement('li')
        const type=piece.id===plan.inserted ? 'Alternate take' : 'Original take'
        row.textContent=`${type} · ${piece.id} · [${piece.start}, ${piece.start+piece.length}) · source offset ${piece.offset}`
        return row
      }))
      q('audition').hidden=false
      boundary()
      status(`Review ${plan.frames} replacement sample frames on ${plan.track}. Hard cuts at both boundaries.`)
    }
    async function review(event) {
      event.preventDefault()
      const entry=session
      if (!active(entry)) return
      sync(entry)
      if (q('preview').disabled || !form.reportValidity()) return
      const edit=makeEdit()
      clear()
      const controller = entry.review = new AbortController()
      work='preview'
      status('Checking source ranges…')
      sync(entry)
      try {
        const result=await hooks.preview(edit,entry.revision,controller.signal)
        if (!active(entry) || controller.signal.aborted) return
        if (stale(entry) || result.revision!==entry.revision) throw Error('Revision conflict. Review the latest clips.')
        preview=result
        display(result)
      } catch (error) {
        if (active(entry) && !controller.signal.aborted) {
          entry.conflict=/revision conflict/i.test(error.message)
          status(error.message)
        }
      } finally {
        if (active(entry)) {work=undefined;sync(entry)}
      }
    }
    async function prepare(kind) {
      const entry=session
      if (!active(entry) || stale(entry) || !preview || work) return
      stopAudition()
      const controller=audition=new AbortController()
      const {target,take,start,end,take_from}=makeEdit()
      const query=new URLSearchParams({revision:entry.revision,target,take,start,end,take_from,
        output:`${kind}-${q('boundary').value}`})
      q('audition-status').textContent='Preparing a bounded audition…'
      try {
        const response=await fetch(entry.prefix+'/punch-audition.wav?'+query,{signal:controller.signal})
        if (!response.ok) throw Error((await response.json()).error || 'Could not prepare the audition')
        const wav=await response.blob()
        if (!active(entry) || stale(entry) || audition!==controller) return
        url=URL.createObjectURL(wav)
        player.src=url
        player.hidden=false
        q('audition-status').textContent=kind==='before' ? 'Original audio ready. Use Play to listen.' :
          'Proposed audio ready. Use Play to listen.'
      } catch (error) {
        if (active(entry) && audition===controller && !controller.signal.aborted) {
          if (/revision conflict/i.test(error.message)) {
            entry.conflict=true
            sync(entry)
          } else q('audition-status').textContent=error.message
        }
      }
    }
    show=control=>{
      const scope=hooks.scope()
      if (!scope?.target || dialog.open) return
      opener=control
      session={...scope}
      form.reset()
      clear()
      status('')
      dialog.showModal()
      load(session)
    }
    refreshState=()=>{
      if (!active(session) && dialog.open && work!=='apply') dialog.close()
      else sync(session)
    }
    form.addEventListener('submit',review)
    q('fields').addEventListener('input',()=>{
      clear()
      status('')
      takeWindow()
      sync(session)
    })
    q('boundary').addEventListener('change',boundary)
    q('before').addEventListener('click',()=>void prepare('before'))
    q('after').addEventListener('click',()=>void prepare('after'))
    q('close').addEventListener('click',()=>dialog.close())
    q('apply').addEventListener('click',async()=>{
      const entry=session
      if (!active(entry)) return
      sync(entry)
      if (q('apply').disabled) return
      work='apply'
      stopAudition()
      sync(entry)
      let failure
      try {
        const saved=await hooks.apply([makeEdit()],entry.revision,message=>{failure=message})
        if (active(entry) && saved) dialog.close()
        else if (active(entry) && failure) {
          entry.conflict=/revision conflict/i.test(failure)
          clear()
          status(failure)
        }
      } finally {
        if (active(entry)) {work=undefined;sync(entry)}
      }
    })
    q('refresh').addEventListener('click',async()=>{
      const entry=session
      if (!active(entry) || work) return
      const preserve=makeEdit()
      clear()
      work='refresh'
      sync(entry)
      try {
        await hooks.reload()
        if (!active(entry)) return
        entry.revision=hooks.scope().revision
        entry.conflict=false
        status('')
        load(entry,preserve)
      } catch (error) {
        if (active(entry)) status(error.message)
      } finally {
        if (active(entry)) {work=undefined;sync(entry)}
      }
    })
    dialog.addEventListener('cancel',event=>{if(work==='apply')event.preventDefault()})
    dialog.addEventListener('close',()=>{
      session?.review?.abort()
      session=work=undefined
      clear()
      if (opener?.isConnected) opener.focus()
      else document.querySelector('[data-action="audio-punch"]')?.focus()
    })
  }
  return {markup,mount,open:control=>show?.(control),sync:()=>refreshState?.()}
})()
