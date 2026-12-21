const VideoReverseKeys = (() => {
  const field = name => document.getElementById('video-reverse-keys-' + name)
  const properties={x:'X position',y:'Y position',opacity:'Opacity',rotation:'Rotation',scale_x:'Scale X',scale_y:'Scale Y',
    anchor_x:'Anchor X',anchor_y:'Anchor Y'}
  const markup=()=>`
    <dialog id="video-reverse-keys-dialog" aria-labelledby="video-reverse-keys-title">
      <header class="video-cut-header">
        <h2 id="video-reverse-keys-title">Reverse animation keys</h2>
        <button type="button" id="video-reverse-keys-close">Close</button>
      </header>
      <p id="video-reverse-keys-layer"></p>
      <form id="video-reverse-keys-form">
        <div class="reverse-key-limits">
          <label>First shown frame <input type="number" id="video-reverse-keys-start" min="0" step="1" required></label>
          <label>Last shown frame <input type="number" id="video-reverse-keys-end" min="0" step="1" required></label>
        </div>
        <fieldset id="video-reverse-keys-selection">
          <legend>Keys to reverse</legend>
          <div class="video-cut-actions">
            <button type="button" id="video-reverse-keys-all">Select shown keys</button>
            <button type="button" id="video-reverse-keys-clear">Clear key selection</button>
          </div>
          <div id="video-reverse-keys-options"></div>
        </fieldset>
        <div class="video-cut-actions">
          <button type="submit" id="video-reverse-keys-preview">Preview reversal</button>
          <button type="button" id="video-reverse-keys-apply" class="cta">Apply reversal</button>
          <button type="button" id="video-reverse-keys-reload">Review latest keys</button>
        </div>
      </form>
      <p id="video-reverse-keys-status" role="status"></p>
      <ul id="video-reverse-keys-result" aria-label="Reversed key positions" hidden></ul>
    </dialog>`

  function mount(hooks) {
    const dialog=field('dialog'), form=field('form')
    let session
    const status=text=>{field('status').textContent=text}
    const live=entry=>Boolean(entry && dialog.open && session===entry && entry.project===hooks.project() && hooks.active())
    const stale=entry=>entry.revision!==hooks.revision() || entry.conflict
    const inputs=()=>[...field('options').querySelectorAll('input')]
    const checked=()=>inputs().filter(input=>input.checked).map(input=>({frame:Number(input.dataset.frame),property:input.value}))
    function reset(entry) {
      entry.plan=undefined
      field('result').replaceChildren()
      field('result').hidden=true
    }
    function sync(entry) {
      if (!live(entry)) return
      const draft=hooks.draft(entry.id)
      const disabled=entry.busy || stale(entry) || draft
      for (const name of ['start','end','selection']) field(name).disabled=Boolean(disabled)
      field('reload').disabled=entry.busy
      field('preview').disabled=Boolean(disabled || checked().length<2)
      field('apply').disabled=Boolean(disabled || !entry.plan)
      if (draft) status('Save or discard the layer’s timing or keyframe draft before reversing.')
    }
    function draw(entry, preserve=[]) {
      reset(entry)
      const selected=new Set(preserve.map(key=>key.frame+':'+key.property))
      const a=field('start'), b=field('end')
      if (!a.validity.valid || !b.validity.valid || a.valueAsNumber>b.valueAsNumber) {
        field('options').replaceChildren()
        status('Choose an ordered frame interval.')
        sync(entry)
        return
      }
      const options=[]
      let limitReached=false
      for (const key of hooks.layer(entry.id)?.keyframes ?? []) {
        if (key.frame<a.valueAsNumber || key.frame>b.valueAsNumber) continue
        for (const [id,label] of Object.entries(properties)) {
          if (key[id]===undefined) continue
          if (options.length===512) {limitReached=true;break}
          const input=document.createElement('input'), row=document.createElement('label')
          input.type='checkbox'
          input.value=id
          input.dataset.frame=key.frame
          input.checked=selected.has(key.frame+':'+id)
          row.append(input,`Frame ${key.frame} · ${label}`)
          options.push(row)
        }
        if (limitReached) break
      }
      field('options').replaceChildren(...(limitReached?[]:options))
      status(limitReached ? 'Narrow the interval to show at most 512 keys.' :
        options.length ? 'Select adjacent keys on each property to reverse.' : 'No scalar keys are saved in this interval.')
      sync(entry)
    }
    function setup(entry,preserve=[]) {
      const layer=hooks.layer(entry.id)
      const keys=layer?.keyframes ?? []
      field('layer').textContent=hooks.label(layer)
      for(const name of ['start','end']) field(name).max=hooks.frames()-1
      if (!preserve.length || field('start').value==='') {
        field('start').value=keys[0]?.frame ?? 0
        field('end').value=keys.at(-1)?.frame ?? 0
      }
      draw(entry,preserve)
    }
    function open() {
      const layer=hooks.selected()
      if (!hooks.active() || !layer?.keyframes?.length || dialog.open) return
      session={id:layer.id,project:hooks.project(),revision:hooks.revision(),busy:false}
      dialog.showModal()
      setup(session)
    }
    function report(result) {
      const items=result.channels.flatMap(channel=>channel.keys.map(key=>{
        const node=document.createElement('li')
        const curve=Array.isArray(key.easing) ? 'cubic' : key.easing?.points ? 'position curve' : key.easing || 'linear'
        node.textContent=`${properties[channel.property]} · ${key.from} → ${key.to} · ${curve}`
        return node
      }))
      field('result').replaceChildren(...items)
      field('result').hidden=false
      status(`${items.length} keys ready to reverse.`)
    }
    async function work(save) {
      const entry=session
      if (!live(entry) || entry.busy || stale(entry) || hooks.draft(entry.id)) return
      if (save && !entry.plan) return
      const selection={op:'reverse_video_keys',id:entry.id,keys:checked()}
      if (selection.keys.length<2) return
      const controller=entry.controller=new AbortController()
      entry.busy=true
      sync(entry)
      try {
        if (!save) {
          const plan=await hooks.preview(selection,entry.revision,controller.signal)
          if (!live(entry) || controller.signal.aborted) return
          if (plan.revision!==entry.revision || stale(entry)) {
            entry.conflict=true
            reset(entry)
            status('The project changed. Review the latest keys before applying.')
            return
          }
          entry.plan=plan
          report(plan)
        } else {
          let message
          const accepted=await hooks.apply([selection],entry.revision,error=>{message=error})
          if (!live(entry)) return
          if (accepted) dialog.close()
          else if (message) throw Error(message)
        }
      } catch (error) {
        if (live(entry) && !controller.signal.aborted) {
          entry.conflict=/revision conflict/i.test(error.message)
          reset(entry)
          status(error.message)
        }
      } finally {
        if (live(entry)) {entry.busy=false;sync(entry)}
      }
    }
    for (const name of ['start','end']) field(name).oninput=()=>draw(session,checked())
    field('options').onchange=()=>{
      reset(session)
      status('')
      sync(session)
    }
    for (const [name,on] of [['all',true],['clear',false]]) field(name).onclick=()=>{
      for (const input of inputs()) input.checked=on
      reset(session)
      status('')
      sync(session)
    }
    form.onsubmit=event=>{event.preventDefault();work(false)}
    field('apply').onclick=()=>work(true)
    field('close').onclick=()=>dialog.close()
    field('reload').onclick=async()=>{
      const entry=session
      if (!live(entry) || entry.busy) return
      const picks=checked()
      entry.busy=true
      sync(entry)
      try {
        await hooks.reload()
        if (!live(entry)) return
        entry.revision=hooks.revision()
        entry.conflict=false
        setup(entry,picks)
      } catch (error) {
        if (live(entry)) status(error.message)
      } finally {
        if (live(entry)) {entry.busy=false;sync(entry)}
      }
    }
    document.addEventListener('click',event=>{
      if (event.target.closest('#video-reverse-keys-open')) open()
    })
    dialog.addEventListener('close',()=>{
      session?.controller?.abort()
      session=undefined
      document.getElementById('video-reverse-keys-open')?.focus({preventScroll:true})
    })
  }
  return {markup,mount}
})()
