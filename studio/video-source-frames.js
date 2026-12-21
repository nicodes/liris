const VideoSourceFrames = (() => {
  const field = name => document.getElementById('source-frames-' + name)
  let laneMarkers
  const markup = () => `
    <dialog id="source-frames-dialog" aria-labelledby="source-frames-title">
      <header class="video-cut-header">
        <h2 id="source-frames-title">Source frames</h2>
        <button type="button" id="source-frames-close">Close</button>
      </header>
      <label>Picture clip <select id="source-frames-clip"></select></label>
      <form id="source-frames-match-form">
        <label>Timeline frame <input id="source-frames-timeline" type="number" min="0" step="1" required></label>
        <button type="submit" id="source-frames-match">Match frame</button>
      </form>
      <img id="source-frames-image" alt="Original source frame" hidden>
      <form id="source-frames-reverse-form">
        <label>Original source frame <input id="source-frames-original" type="number" min="0" step="1" required></label>
        <button type="submit" id="source-frames-reverse">Find timeline uses</button>
      </form>
      <div class="video-cut-actions">
        <button type="button" id="source-frames-duplicates">List reused frames</button>
        <button type="button" id="source-frames-reload">Reload saved timeline</button>
      </div>
      <label class="source-frames-check"><input type="checkbox" id="source-frames-markers"> Show reused ranges in timeline lanes</label>
      <p id="source-frames-status" role="status"></p>
      <ul id="source-frames-ranges" aria-label="Matching frame ranges" hidden></ul>
    </dialog>`

  function ranges(prefix, revision, clip) {
    return laneMarkers?.prefix===prefix && laneMarkers.revision===revision ? laneMarkers.clips.get(clip) ?? [] : []
  }

  function mount(api) {
    const dialog=field('dialog'), opener=document.getElementById('video-source-frames-open')
    let active
    const status=text=>{field('status').textContent=text}
    const live=session=>Boolean(session && dialog.open && active===session && api.prefix()===session.prefix)
    const select=field('clip')
    const endpoint=(session, name, fields={})=>session.prefix+'/'+name+'?'+new URLSearchParams({revision:session.revision,...fields})
    function reset() {
      field('image').hidden=true
      field('image').removeAttribute('src')
      field('ranges').hidden=true
      field('ranges').replaceChildren()
    }
    function sync() {
      const unavailable=active?.busy || active?.stale || active?.revision!==api.revision()
      for (const name of ['clip','match','reverse']) field(name).disabled=Boolean(unavailable || !select.options.length)
      field('duplicates').disabled=Boolean(unavailable)
      field('markers').disabled=Boolean(unavailable)
      field('reload').disabled=Boolean(active?.busy)
      field('markers').checked=laneMarkers?.prefix===active?.prefix && laneMarkers?.revision===active?.revision
    }
    function switchClip(preserve=false) {
      reset()
      const clip=active.clips.find(item=>item.id===select.value)
      if (!clip) {status('No editable sequence clips are available.');return}
      const playhead=api.frame()
      if (!preserve) field('timeline').value=playhead>=clip.start && playhead<clip.end ? playhead : clip.start
      if (!preserve) field('original').value=''
      field('timeline').max=api.total()-1
      field('original').removeAttribute('max')
      status('Frame numbers start at zero.')
    }
    function setClips(wanted, preserve=false) {
      active.clips=api.clips()
      select.replaceChildren(...active.clips.map(clip=>new Option(clip.label,clip.id)))
      if (active.clips.some(clip=>clip.id===wanted)) select.value=wanted
      switchClip(preserve && wanted===select.value)
      sync()
    }
    async function execute(name, fields, receive) {
      const session=active
      if (!live(session) || session.busy || session.stale) return
      if (session.revision!==api.revision()) {
        session.stale=true
        reset()
        status('The timeline changed. Reload the saved timeline to continue.')
        return sync()
      }
      const controller=new AbortController()
      session.controller=controller
      session.busy=true
      reset()
      sync()
      status('Reading saved source frames…')
      try {
        const result=await api.request(endpoint(session,name,fields),{signal:controller.signal,cache:'no-store'})
        if (!live(session) || controller.signal.aborted) return
        if (result.revision!==api.revision() || result.revision!==session.revision) {
          session.stale=true
          status('The timeline changed. Reload the saved timeline to continue.')
          return
        }
        receive(session,result)
      } catch (error) {
        if (live(session) && !controller.signal.aborted) {
          session.stale=/revision conflict/i.test(error.message)
          status(error.message)
        }
      } finally {
        if (live(session)) {session.busy=false;sync()}
      }
    }
    function displayRuns(session, rows) {
      const entries=rows.flatMap(row=>row.ranges.map(([start,end])=>{
        const entry=document.createElement('li')
        const button=document.createElement('button')
        button.type='button'
        const range=start+1===end ? String(start) : `${start}–${end-1}`
        button.textContent=`${api.label(row.clip)} · ${range}${row.visible?'':' · hidden'}`
        button.setAttribute('aria-label',`Go to ${api.label(row.clip)} at frame ${start}`)
        button.onclick=()=>{
          if (!live(session) || api.revision()!==session.revision) {
            status('The timeline changed. Reload the saved timeline to continue.')
            return
          }
          dialog.close()
          api.seek(row.clip,start)
        }
        entry.append(button)
        return entry
      }))
      field('ranges').replaceChildren(...entries)
      field('ranges').hidden=!entries.length
      return entries.length
    }
    function omitted(scope) {
      const count=scope.skipped_grouped_or_nested+scope.skipped_multicam+scope.skipped_static_or_generated
      return count ? ` · ${count} unsupported layers skipped` : ''
    }
    function duplicates(show=false) {
      execute('video-duplicate-frames',{},(session,result)=>{
        const count=displayRuns(session,result.markers)
        if (show) {
          laneMarkers={prefix:session.prefix,revision:session.revision,clips:new Map(result.markers.map(row=>[row.clip,row.ranges]))}
          api.redraw()
        }
        status(count ? `${count} reused timeline ranges${omitted(result.scope)}` : `No reused timeline ranges${omitted(result.scope)}`)
      })
    }

    opener.addEventListener('click',()=>{
      if (!api.available()) return
      active={prefix:api.prefix(),revision:api.revision(),busy:false}
      setClips(api.selected())
      dialog.showModal()
    })
    field('close').onclick=()=>dialog.close()
    dialog.addEventListener('close',()=>{
      active?.controller?.abort()
      active=undefined
      reset()
      opener.focus({preventScroll:true})
    })
    select.onchange=()=>switchClip()
    field('reload').onclick=async()=>{
      const session=active
      if (!live(session) || session.busy) return
      const wanted=select.value
      session.busy=true
      try {
        await api.reload()
        if (!live(session)) return
        session.revision=api.revision()
        session.stale=false
        setClips(wanted,true)
      } catch (error) {
        if (live(session)) status(error.message)
      } finally {
        if (live(session)) {session.busy=false;sync()}
      }
    }
    field('match-form').addEventListener('submit',event=>{
      event.preventDefault()
      const fields={clip:select.value,frame:field('timeline').value}
      execute('video-source-frame',fields,(session,result)=>{
        field('original').value=result.source.frame
        field('original').max=result.source.frames-1
        field('image').src=endpoint(session,'video-source-frame.png',fields)
        field('image').hidden=false
        status(`Timeline frame ${result.timeline_frame} uses original frame ${result.source.frame} of ${result.source.frames} frames${result.visible?'':' · hidden clip'}.`)
      })
    })
    field('image').addEventListener('error',()=>{
      if (active && !field('image').hidden) status('The source image could not be read. Reload the saved timeline to continue.')
    })
    field('reverse-form').addEventListener('submit',event=>{
      event.preventDefault()
      execute('video-source-uses',{clip:select.value,frame:field('original').value},(session,result)=>{
        const count=displayRuns(session,result.uses)
        status(count ? `Original frame ${result.source_frame} appears in ${count} timeline ranges${omitted(result.scope)}` :
          `Original frame ${result.source_frame} has no active timeline use${omitted(result.scope)}`)
      })
    })
    field('duplicates').onclick=()=>duplicates()
    field('markers').onchange=()=>{
      if (field('markers').checked) duplicates(true)
      else {laneMarkers=undefined;api.redraw()}
    }
  }
  return {markup,mount,ranges}
})()
