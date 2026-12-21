const VideoReplacePictureStudio = (() => {
  const q = key => document.getElementById('replace-picture-' + key)
  const views = [
    ['before-first','Current · first frame'], ['after-first','Replacement · first frame'],
    ['before-last','Current · last frame'], ['after-last','Replacement · last frame'],
  ]
  const markup = () => `
    <dialog id="replace-picture-dialog" aria-labelledby="replace-picture-title">
      <header class="line between"><h2 id="replace-picture-title">Replace clip picture</h2>
        <button type="button" id="replace-picture-close">Close</button></header>
      <p id="replace-picture-target"></p>
      <p>Choose a saved picture. The cut, clip effects and current sound stay in place.</p>
      <form id="replace-picture-form">
        <label>Saved donor picture<select id="replace-picture-source" required></select></label>
        <label id="replace-picture-frame-label">Donor start frame
          <input id="replace-picture-frame" type="number" min="0" max="1023" step="1" value="0" required>
        </label>
        <div class="cluster">
          <button id="replace-picture-preview" type="submit">Preview replacement</button>
          <button id="replace-picture-apply" class="cta" type="button" disabled>Apply reviewed picture</button>
        </div>
      </form>
      <p id="replace-picture-status" role="status"></p>
      <div id="replace-picture-results" hidden>
        ${views.map(([view,name])=>`<figure><img id="replace-picture-${view}" alt="${name}">
          <figcaption>${name}</figcaption></figure>`).join('')}
      </div>
      <div class="cluster">
        <button type="button" id="replace-picture-reload">Reload saved clip</button>
        <button type="button" id="replace-picture-undo">Undo last project edit</button>
      </div>
    </dialog>`
  let openDialog
  function mount({scope,candidates,request,reload,apply,undo}) {
    const dialog=q('dialog'), chooser=q('source'), frame=q('frame'), save=q('apply')
    let session, donorList=[], opener, reviewed, pending, objectUrls=[]
    const same=active=>active && active===session && dialog.open && scope()?.prefix===active.prefix
    const fresh=active=>same(active) && scope()?.revision===active.revision
    const status=message=>{q('status').textContent=message}
    function clearReview() {
      pending?.abort()
      pending=undefined
      reviewed=undefined
      save.disabled=true
      q('results').hidden=true
      for (const [view] of views) q(view).removeAttribute('src')
      for (const url of objectUrls) URL.revokeObjectURL(url)
      objectUrls=[]
    }
    function fields() {
      const donor=donorList.find(item=>item.id===chooser.value)
      q('frame-label').hidden=!donor?.moving
      frame.disabled=!donor?.moving
      q('preview').disabled=!donor
    }
    function load(active, id, donor='', ordinal='0') {
      clearReview()
      session={...active,id}
      donorList=candidates(id)
      q('target').textContent=`Target clip · ${id}`
      chooser.replaceChildren(new Option('Choose a saved donor',''),
        ...donorList.map(item=>new Option(item.label,item.id)))
      if (donorList.some(item=>item.id===donor)) chooser.value=donor
      frame.value=ordinal
      fields()
      status(donorList.length ? '' : 'Add another still or sequence as a saved layer before replacing this picture.')
    }
    const endpoint=(active,replacement,view)=>active.prefix+'/video-clip-picture-replacement?'+new URLSearchParams({
      revision:active.revision,clip:active.id,source:replacement.source,source_frame:replacement.source_frame,
      ...(view?{view}:{}),
    })
    openDialog=(control,id)=>{
      const active=scope()
      if (!active || !id || dialog.open) return
      opener=control
      load(active,id)
      dialog.showModal()
      chooser.focus()
    }
    q('close').onclick=()=>dialog.close()
    dialog.addEventListener('close',()=>{
      clearReview()
      session=undefined
      if (opener?.isConnected) opener.focus()
      else document.querySelector('[data-action="video-replace-picture-open"]')?.focus()
    })
    chooser.addEventListener('change',()=>{
      clearReview()
      frame.value='0'
      fields()
      status('')
    })
    frame.addEventListener('input',()=>{clearReview();status('')})

    async function refresh(message='') {
      const active=session, donor=chooser.value, ordinal=frame.value
      if (!same(active)) return
      clearReview()
      try {
        await reload()
        if (same(active)) {
          load(scope(),active.id,donor,ordinal)
          status(message)
        }
      } catch(error) {if (same(active)) status(error.message)}
    }
    q('reload').onclick=()=>refresh('Saved revision loaded. Preview the picture again.')
    q('undo').onclick=async ()=>{
      const active=session
      if (!fresh(active) || active.busy) {status('Reload the saved clip before undoing.');return}
      clearReview()
      active.busy=true
      try {
        const changed=await undo(active.revision,message=>{if (same(active)) status(message)})
        if (changed && same(active)) await refresh('Last project edit undone.')
      } catch(error) {if (same(active)) status(error.message)}
      finally {active.busy=false}
    }
    q('form').onsubmit=async event=>{
      event.preventDefault()
      const active=session
      clearReview()
      if (!fresh(active) || active.busy) {status('Reload the saved clip before reviewing.');return}
      const replacement={source:chooser.value,source_frame:frame.disabled?0:frame.valueAsNumber}
      if (!replacement.source || !Number.isInteger(replacement.source_frame)) return
      const controller=new AbortController()
      pending=controller
      const options={signal:controller.signal,cache:'no-store'}
      const current=()=>same(active) && pending===controller
      status('Rendering the first and last frames…')
      try {
        const {review,revision}=await request(endpoint(active,replacement),options)
        if (!current()) return
        if (revision!==active.revision || !fresh(active)) {status('Reload the saved clip before reviewing.');return}
        for (const [view] of views) {
          const response=await fetch(endpoint(active,replacement,view),options)
          if (!response.ok) {
            const problem=await response.json()
            throw new Error(problem.error || 'The timeline preview did not render.')
          }
          const blob=await response.blob()
          if (!current()) return
          const url=URL.createObjectURL(blob)
          objectUrls.push(url)
          const image=q(view)
          image.src=url
          await image.decode()
          if (!current()) return
        }
        if (!fresh(active)) {clearReview();status('Reload the saved clip before reviewing.');return}
        const [first,end]=review.timeline, audio=review.linked_audio
        status(`Timeline [${first}, ${end}) · ${review.kind} picture, source frames ${review.source_frames.join('–')}. `+
          (audio ? `Linked audio ${audio.timeline_samples.join('–')} samples unchanged.` : 'No donor sound is copied.')+
          (review.target_output_enabled ? '' : ' The target is hidden or its track output is disabled.'))
        q('results').hidden=false
        reviewed=replacement
        save.disabled=false
      } catch(error) {
        if (current()) {clearReview();status(error.message)}
      } finally {
        if (current()) pending=undefined
      }
    }
    save.onclick=async ()=>{
      const active=session, replacement=reviewed
      if (!fresh(active) || !replacement || active.busy) {
        clearReview()
        status('Reload the saved clip and review the picture again.')
        return
      }
      clearReview()
      active.busy=true
      try {
        const changed=await apply([{op:'replace_clip_picture',id:active.id,replacement}],active.revision,
          message=>{if (same(active)) status(message)})
        if (changed && same(active)) await refresh('Picture replaced. Timing and original sound kept.')
      } catch(error) {if (same(active)) status(error.message)}
      finally {active.busy=false}
    }
  }
  return {markup,mount,open:(control,id)=>openDialog?.(control,id)}
})()
