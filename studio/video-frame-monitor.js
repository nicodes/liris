/* global $, doc, mode, projectPrefix, request, reloadState, focusControl, activeBoard, saveDownload, downloadIsCurrent */
const VideoMonitorStudio = (() => {
  const get = name => $('#video-frame-monitor-' + name)
  const available = () => mode==='video' && Boolean(doc?.timeline)
  const primary = () => ['red','green','blue'].includes(get('view').value)
  let session

  const markup = () => `
    <dialog id="video-frame-monitor-dialog" aria-labelledby="video-frame-monitor-title">
      <header class="line between"><h2 id="video-frame-monitor-title">Frame monitor</h2>
        <button type="button" id="video-frame-monitor-close">Close</button></header>
      <form id="video-frame-monitor-form">
        <div id="video-frame-monitor-options">
          <label>Timeline frame<input id="video-frame-monitor-frame" type="number" min="0" step="1" required></label>
          <label>Channel view<select id="video-frame-monitor-view">
            <option value="rgb">RGB with alpha</option><option value="rgb-straight">RGB straight</option>
            <option value="alpha">Alpha coverage</option><option value="red">Red</option>
            <option value="green">Green</option><option value="blue">Blue</option>
          </select></label>
          <label>Monitor exposure (stops)<input id="video-frame-monitor-exposure" type="number" min="-6" max="6" step="any" value="0" required></label>
          <label><input id="video-frame-monitor-colorized" type="checkbox"> Colorized channel</label>
          <label>Sample X<input id="video-frame-monitor-x" type="number" min="0" step="1" required></label>
          <label>Sample Y<input id="video-frame-monitor-y" type="number" min="0" step="1" required></label>
        </div>
        <div class="publication-actions">
          <button type="submit" id="video-frame-monitor-render">Render diagnostic</button>
          <button type="button" id="video-frame-monitor-refresh" hidden>Review latest revision</button>
          <button type="button" id="video-frame-monitor-download">Download diagnostic PNG</button>
        </div>
      </form>
      <p id="video-frame-monitor-status" role="status"></p>
      <p id="video-frame-monitor-values"></p>
      <img id="video-frame-monitor-image" alt="Native Video monitor diagnostic" hidden>
    </dialog>`

  function sync() {
    const state=session
    if (!state) return
    if (!available() || state.prefix!==projectPrefix) {
      if (get('dialog').open) get('dialog').close()
      return
    }
    const stale=state.revision!==doc.revision
    if (stale) {
      state.result=null
      state.message='The timeline changed. Review the latest revision before inspecting the frame.'
    }
    const pending=Boolean(state.pending)
    get('exposure').disabled=get('view').value==='alpha'
    get('colorized').disabled=!primary()
    get('render').disabled=pending || stale
    get('refresh').disabled=pending
    get('refresh').hidden=!stale
    get('image').hidden=!state.result
    get('download').disabled=!state.result || pending || stale
    get('status').textContent=state.message
    if (!state.result) get('values').textContent=''
  }

  function clear() {
    session.pending?.abort()
    session.pending=null
    session.result=null
    session.message='Render the selected diagnostic.'
    sync()
  }

  async function render() {
    const state=session
    if (!state || state.revision!==doc.revision || !get('form').reportValidity()) return
    state.pending?.abort()
    const controller=new AbortController()
    state.pending=controller
    state.message='Rendering native monitor diagnostic…'
    sync()
    const view=get('view').value
    const query=new URLSearchParams({revision:state.revision,frame:get('frame').value,board:state.board,view,
      exposure:view==='alpha'?'0':get('exposure').value,colorized:primary() && get('colorized').checked,
      point:`${get('x').value},${get('y').value}`})
    try {
      const result=await request(state.prefix+'/video-frame-monitor?'+query,{signal:controller.signal})
      if (session!==state || controller.signal.aborted || result.revision!==doc.revision) return
      state.result=result
      const info=result.monitor
      state.message=`Frame ${info.frame} · Revision ${result.revision} · ${info.sample_size.join(' × ')} sampled pixels`
      if (info.render_scale<1) state.message+=` from ${info.board_size.join(' × ')}`
      get('x').max=info.sample_size[0]-1
      get('y').max=info.sample_size[1]-1
      const point=info.point
      get('values').textContent=`Sample (${point.xy.join(', ')}) · Source RGBA ${point.source_rgba.join(', ')} · Display RGBA ${point.display_rgba.join(', ')}`
      get('image').src='data:image/png;base64,'+result.png
    } catch(error) {
      if (session===state && !controller.signal.aborted) {
        state.result=null
        state.message=error.message
        if (/revision conflict/i.test(error.message)) await reloadState().catch(()=>{})
      }
    } finally {
      if (state.pending===controller) state.pending=null
      sync()
    }
  }

  function resetPoint() {
    for (const name of ['x','y']) {
      get(name).value='0'
      get(name).removeAttribute('max')
    }
  }

  function open(frame,board) {
    if (!available()) return
    session={prefix:projectPrefix,revision:doc.revision,board,message:''}
    get('frame').max=doc.timeline.frames-1
    get('frame').value=Math.max(0,Math.min(frame,doc.timeline.frames-1))
    get('view').value='rgb'
    get('exposure').value='0'
    get('colorized').checked=false
    resetPoint()
    get('dialog').showModal()
    sync()
    void render()
  }

  function mount() {
    get('close').addEventListener('click',()=>get('dialog').close())
    get('dialog').addEventListener('close',()=>{
      session?.pending?.abort()
      session=null
      get('image').removeAttribute('src')
      focusControl($('#video-scopes-open'))
    })
    get('form').addEventListener('submit',event=>{event.preventDefault();void render()})
    get('form').addEventListener('input',clear)
    get('image').addEventListener('click',event=>{
      const result=session?.result
      if (!result) return
      const rect=get('image').getBoundingClientRect()
      const [w,h]=result.monitor.sample_size
      if (!rect.width || !rect.height) return
      get('x').value=Math.min(w-1,Math.max(0,Math.floor((event.clientX-rect.left)*w/rect.width)))
      get('y').value=Math.min(h-1,Math.max(0,Math.floor((event.clientY-rect.top)*h/rect.height)))
      void render()
    })
    get('refresh').addEventListener('click',async()=>{
      const state=session
      try {
        await reloadState()
        if (session!==state || !available()) return
        state.revision=doc.revision
        state.board=activeBoard().id
        get('frame').max=doc.timeline.frames-1
        get('frame').value=Math.min(get('frame').valueAsNumber||0,doc.timeline.frames-1)
        resetPoint()
        void render()
      } catch(error) {
        if (session===state) state.message=error.message
        sync()
      }
    })
    get('download').addEventListener('click',async()=>{
      const state=session, result=state?.result
      if (!result) return
      const current=()=>session===state && state.result===result
      try {
        if (!await downloadIsCurrent(result.revision,current) || !current()) return
        const bytes=Uint8Array.from(atob(result.png),c=>c.charCodeAt(0))
        saveDownload(new Blob([bytes],{type:'image/png'}),`monitor-${result.monitor.frame}-${result.monitor.options.view}.png`)
      } catch(error) {
        if (session===state) state.message=error.message
        sync()
      }
    })
  }
  return {markup,mount,open,sync}
})()
