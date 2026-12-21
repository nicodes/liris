const VideoCaptionGestures = (() => {
  const field = name => document.getElementById('caption-gesture-' + name)
  const markup = () => `
    <details id="caption-gesture-panel">
      <summary>Relative timing</summary>
      <form id="caption-gesture-form">
        <label>Cues for relative edit
          <select id="caption-gesture-cues" multiple size="5" required></select>
        </label>
        <div class="caption-fields">
          <label>Timing edit <select id="caption-gesture-action">
            <option value="move">Move cues</option>
            <option value="trim-start">Trim starts</option>
            <option value="trim-end">Trim ends</option>
          </select></label>
          <label>Change in frames <input id="caption-gesture-frames" type="number" min="-2147483648" max="2147483647" step="1" value="0" required></label>
        </div>
        <div class="caption-actions">
          <button id="caption-gesture-preview" type="submit">Preview timing edit</button>
          <button id="caption-gesture-apply" type="button" disabled>Apply timing edit</button>
          <button id="caption-gesture-undo" type="button" hidden>Undo timing edit</button>
        </div>
      </form>
      <p id="caption-gesture-status" role="status"></p>
      <ul id="caption-gesture-ranges" aria-label="Preview cue ranges" hidden></ul>
    </details>`

  function mount(hooks) {
    let key, listKey, plan, pending, undo, token=0
    const status=message=>{field('status').textContent=message}
    const picked=()=>[...field('cues').selectedOptions].map(option=>option.value)
    const same=(context, state)=>state && context.open && state.project===context.project &&
      context.revision===state.revision && state.track===context.track?.id
    function clear(message='') {
      plan=undefined
      token++
      pending?.abort()
      pending=undefined
      field('ranges').hidden=true
      field('ranges').replaceChildren()
      status(message)
    }
    function sync() {
      const context=hooks.context()
      const identity=JSON.stringify([context.project,context.track?.id,context.cue])
      const stale=context.revision!==context.latest
      if (identity!==key) {
        key=identity
        listKey=undefined
        clear()
      }
      if (stale && (plan || pending)) clear('The project changed. Load the latest values and preview again.')
      const cues=context.track?.cues ?? []
      const signature=context.latest
      if (signature!==listKey) {
        const selected=new Set(listKey===undefined ? [context.cue] : picked())
        field('cues').replaceChildren(...cues.map(cue=>new Option(
          `${cue.start}–${cue.end} · ${cue.text.split('\n')[0].slice(0,52)}`,
          cue.id,false,selected.has(cue.id))))
        listKey=signature
      }
      const blocked=stale || context.busy || context.track?.locked || !cues.length || context.dirty
      field('panel').hidden=!cues.length
      for (const name of ['cues','action','frames']) field(name).disabled=Boolean(blocked)
      field('preview').disabled=Boolean(blocked || pending || !picked().length)
      field('apply').disabled=Boolean(blocked || pending || !plan?.applied_frames)
      field('undo').hidden=!same(context,undo) || stale
      field('undo').disabled=Boolean(blocked || pending)
    }

    function show(result) {
      const requested=result.requested_frames
      const applied=result.applied_frames
      status(applied===0 ? `Requested ${requested} frames · no timing change` :
        `Requested ${requested} frames · applied ${applied} frames`)
      field('ranges').replaceChildren(...result.cues.map(cue=>{
        const row=document.createElement('li')
        row.textContent=`${cue.id} · [${cue.before.join(', ')}) to [${cue.after.join(', ')})`
        return row
      }))
      field('ranges').hidden=false
    }

    field('form').addEventListener('input',()=>{clear();sync()})
    field('form').addEventListener('submit',async event=>{
      event.preventDefault()
      if (field('preview').disabled) return
      const context=hooks.context()
      const edit={op:'edit_caption_gesture',track:context.track.id,cues:picked(),action:field('action').value,frames:field('frames').valueAsNumber}
      const state={project:context.project,track:edit.track,revision:context.revision}
      clear()
      const stamp=token
      const controller=pending=new AbortController()
      status('Checking saved cue boundaries…')
      sync()
      try {
        const result=await hooks.preview(edit,state.revision,controller.signal)
        const latest=hooks.context()
        if (stamp!==token || !same(latest,state)) return
        if (result.revision!==latest.latest) {
          clear('The project changed. Load the latest values and preview again.')
          return
        }
        plan={...result,edit,...state}
        show(plan)
      } catch (error) {
        if (stamp===token && same(hooks.context(),state)) {
          status(error.message)
          if (/revision conflict/i.test(error.message)) await hooks.refresh().catch(()=>{})
        }
      } finally {
        if (pending===controller) pending=undefined
        sync()
      }
    })
    field('apply').onclick=async()=>{
      const review=plan
      if (field('apply').disabled || !same(hooks.context(),review)) return
      await hooks.apply(review.edit,review.revision,newRevision=>{
        undo=newRevision===review.revision+1 ? {...review,revision:newRevision} : undefined
        clear()
      },status)
      sync()
    }
    field('undo').onclick=async()=>{
      if (!same(hooks.context(),undo) || field('undo').disabled) return
      await hooks.undo(undo.revision,()=>{
        undo=undefined
        clear()
      },status)
      sync()
    }
    return {sync,reset:()=>{key=listKey=undo=undefined;clear()}}
  }

  return {markup,mount}
})()
