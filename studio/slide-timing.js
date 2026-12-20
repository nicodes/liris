const SlideTiming = (() => {
  const markup = () => `
    <dialog id="slide-timing-dialog" aria-labelledby="slide-timing-title">
      <header class="between">
        <h2 id="slide-timing-title">Copy or clear timing</h2>
        <button id="slide-timing-close" type="button">Close</button>
      </header>
      <form id="slide-timing-form">
        <label>Action
          <select id="slide-timing-action">
            <option value="copy">Copy object effects</option>
            <option value="clear">Clear all slide effects</option>
          </select>
        </label>
        <div id="slide-timing-copy">
          <label>Source object <select id="slide-timing-source"></select></label>
          <fieldset><legend>Destination objects</legend><div id="slide-timing-targets"></div></fieldset>
          <p>Existing destination effects are replaced in place. New sequences are added after existing effects.</p>
        </div>
        <p id="slide-timing-clear" hidden>Clear removes every object effect on this slide. The transition, artwork and clips stay.</p>
        <div class="timing-buttons">
          <button type="submit" id="slide-timing-preview">Preview timing</button>
          <button type="button" id="slide-timing-apply" class="cta" disabled>Apply timing</button>
        </div>
      </form>
      <p id="slide-timing-status" role="status"></p>
      <section id="slide-timing-review" hidden aria-labelledby="slide-timing-review-title">
        <h3 id="slide-timing-review-title">Effect schedule</h3>
        <p id="slide-timing-impact"></p>
        <div class="timing-comparison">
          <div><h4>Saved sequence</h4><ol id="slide-timing-before"></ol></div>
          <div><h4>Resulting sequence</h4><ol id="slide-timing-after"></ol></div>
        </div>
      </section>
    </dialog>`
  let update

  function mount(api) {
    const get = id => document.getElementById('slide-timing-' + id)
    const opener=get('open'), dialog=get('dialog'), form=get('form')
    const targets=get('targets'), source=get('source'), action=get('action')
    const preview=get('preview'), apply=get('apply'), status=get('status')
    let scope, request, reviewed, saving=false
    const picked=()=>Array.from(targets.querySelectorAll('input:checked'),node=>node.value)
    const same=()=>{
      const active=api.current()
      return Boolean(scope && active.prefix===scope.prefix && active.slide===scope.slide && active.revision===scope.revision)
    }

    function invalidate() {
      request?.abort()
      request=reviewed=undefined
      get('review').hidden=true
      apply.disabled=true
    }

    function sync() {
      if (!dialog.open || saving || same()) return
      invalidate()
      preview.disabled=true
      status.textContent='The saved slide changed. Close and reload playback before continuing.'
    }

    function formState() {
      const copying=action.value==='copy'
      get('copy').hidden=!copying
      get('clear').hidden=copying
      preview.disabled=Boolean(request || !same() || (copying && !picked().length))
    }

    function label(id) {
      const obj=scope.objects.find(item=>item.id===id)
      const name=obj?.name
      return name && name!==id ? name+' · '+id : id
    }

    function listTargets(selected=[]) {
      const options=scope.objects.filter(item=>item.id!==source.value)
      targets.replaceChildren(...options.map(item=>{
        const control=document.createElement('input')
        control.type='checkbox'
        control.value=item.id
        control.checked=selected.includes(item.id)
        const row=document.createElement('label')
        row.append(control,' '+label(item.id))
        return row
      }))
    }

    function display(plan) {
      for(const key of ['before','after']) {
        get(key).replaceChildren(...plan[key].events.map(event=>{
          const row=document.createElement('li')
          const group=event.group===0?'Automatic':`Click ${event.group}`
          row.textContent=`${label(event.object)} · ${event.kind} · ${group} + ${event.at_ms} ms · ${event.duration_ms} ms`
          return row
        }))
        if (!plan[key].events.length) {
          const none=document.createElement('li')
          none.textContent='No object effects'
          get(key).append(none)
        }
      }
      get('impact').textContent=plan.changes.kind==='clear' ?
        `Remove ${plan.changes.removed} effects. Keep the transition and clips.` :
        plan.changes.targets.map(item=>`${label(item.object)}: replace ${item.removed}, copy ${item.copied}`).join(' · ')
      get('review').hidden=false
      apply.disabled=false
      status.textContent=`Revision ${plan.revision}. Apply to save as one edit.`
    }

    opener.addEventListener('click',()=>{
      scope=api.active()
      if (!scope) return
      invalidate()
      action.value='copy'
      const affected=new Set(scope.plan.playback.effects.map(effect=>effect.object))
      source.replaceChildren(...scope.objects.filter(item=>affected.has(item.id)).map(item=>new Option(label(item.id),item.id)))
      listTargets()
      dialog.showModal()
      formState()
      if (same()) status.textContent='Choose a source and destinations, or clear the slide’s effects.'
      else sync()
    })
    form.addEventListener('input',event=>{
      if (!same() || saving) return
      invalidate()
      if (event.target===source) listTargets(picked())
      status.textContent='Preview to review the effect schedule.'
      formState()
    })
    get('close').addEventListener('click',()=>{if(!saving)dialog.close()})
    dialog.addEventListener('cancel',event=>{if(saving)event.preventDefault()})
    dialog.addEventListener('close',()=>{
      invalidate()
      scope=undefined
      const focus=opener.disabled?document.getElementById("slide-playback-close"):opener
      focus.focus({preventScroll:true})
    })

    form.addEventListener('submit',async event=>{
      event.preventDefault()
      if (!same() || saving || preview.disabled) return
      const savedScope=scope
      const edit={slide:scope.slide,action:action.value==='clear'?{kind:'clear'}:
        {kind:'copy',source:source.value,targets:picked()}}
      invalidate()
      const controller=request=new AbortController()
      formState()
      status.textContent='Reviewing the playback schedule…'
      try {
        const plan=await api.request(scope.prefix+'/preview-slide-timing',{
          method:'POST',headers:{'Content-Type':'application/json'},signal:controller.signal,
          body:JSON.stringify({revision:scope.revision,edit}),
        })
        if (request!==controller || scope!==savedScope || !dialog.open || !same()) return
        reviewed=edit
        display(plan)
      } catch(error) {
        if(request===controller && !controller.signal.aborted)status.textContent=error.message
      } finally {
        if(request===controller)request=undefined
        if(dialog.open)formState()
      }
    })

    apply.addEventListener('click',async()=>{
      if(!reviewed || !same() || saving) {sync();return}
      saving=true
      form.inert=true
      get('close').disabled=true
      const report=message=>{status.textContent=message}
      report('Saving timing…')
      try {
        if(await api.save({op:'edit_slide_timing',edit:reviewed},report)) dialog.close()
        else if(status.textContent==='Saving timing…') report('Could not save timing. Preview again.')
      } finally {
        saving=false
        form.inert=false
        get('close').disabled=false
        if(dialog.open) {invalidate();sync();formState()}
      }
    })
    update=sync
  }
  return {markup,mount,sync:()=>update?.()}
})()
