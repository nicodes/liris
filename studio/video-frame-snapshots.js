/* global $, doc, mode, projectPrefix, request, reloadState, activeBoard, focusControl, saveDownload, downloadIsCurrent */
const VideoFrameSnapshots = (() => {
  const get=name=>$('#video-snapshot-'+name)
  const available=()=>mode==='video' && Boolean(doc?.timeline)
  const maximumBytes=12*1024*1024+4096
  let reference, session

  const markup=()=>`
    <dialog id="video-snapshot-dialog" aria-labelledby="video-snapshot-title">
      <header class="line between"><h2 id="video-snapshot-title">Frame snapshots</h2>
        <button type="button" id="video-snapshot-close">Close</button></header>
      <form id="video-snapshot-form">
        <fieldset id="video-snapshot-fields">
          <legend>Saved timeline frame</legend>
          <label>Timeline frame<input id="video-snapshot-frame" type="number" min="0" step="1" required></label>
          <label>Comparison view<select id="video-snapshot-view"><option value="wipe">Wipe</option><option value="difference">Difference</option></select></label>
          <label>Reference shown (%)<input id="video-snapshot-wipe" type="number" min="0" max="100" step="1" value="50" required></label>
        </fieldset>
        <div class="publication-actions">
          <button type="button" id="video-snapshot-take">Take reference</button>
          <button type="submit" id="video-snapshot-compare">Compare frame</button>
          <button type="button" id="video-snapshot-refresh" hidden>Review latest revision</button>
        </div>
      </form>
      <label>Load reference JSON<input id="video-snapshot-file" type="file" accept=".json,application/json"></label>
      <p id="video-snapshot-reference">No reference loaded.</p>
      <div class="publication-actions">
        <button type="button" id="video-snapshot-reference-download">Download reference JSON</button>
        <button type="button" id="video-snapshot-clear">Clear reference</button>
        <button type="button" id="video-snapshot-proof-download">Download comparison PNG</button>
      </div>
      <p id="video-snapshot-status" role="status"></p>
      <p id="video-snapshot-results"></p>
      <img id="video-snapshot-image" alt="Native frame snapshot comparison" hidden>
    </dialog>`

  function sync() {
    if (reference && reference.prefix!==projectPrefix) reference=null
    const s=session
    if (!s) return
    if (!available() || s.prefix!==projectPrefix) {
      if (get('dialog').open) get('dialog').close()
      return
    }
    s.stale ||= s.revision!==doc.revision
    if (s.stale) {
      s.result=null
      s.message='The timeline changed. Review the latest revision. The reference remains available.'
    }
    const pending=Boolean(s.pending)
    const frame=get('frame').valueAsNumber
    const validFrame=Number.isInteger(frame) && frame>=0 && frame<doc.timeline.frames
    get('fields').disabled=pending || s.stale
    get('wipe').disabled=get('view').value==='difference'
    get('file').disabled=pending
    get('take').disabled=pending || s.stale || !validFrame
    get('take').textContent=reference?'Replace reference':'Take reference'
    get('compare').disabled=pending || s.stale || !validFrame || !reference
    get('refresh').hidden=!s.stale
    get('refresh').disabled=pending
    get('reference-download').disabled=pending || !reference
    get('clear').disabled=pending || !reference
    get('proof-download').disabled=pending || !s.result
    get('image').hidden=!s.result
    if (!s.result) {
      get('image').removeAttribute('src')
      get('results').textContent=''
    }
    get('reference').textContent=reference
      ? `Reference frame ${reference.frame.frame}, revision ${reference.frame.revision} · ${reference.frame.view_size.join(' × ')} pixels${reference.frame.scale<1?' (downsampled)':''}.`
      : 'No reference loaded.'
    get('status').textContent=s.message
  }

  function open(frame,board) {
    if (!available()) return
    session={prefix:projectPrefix,revision:doc.revision,board,message:''}
    get('frame').value=Math.min(frame,doc.timeline.frames-1)
    get('frame').max=doc.timeline.frames-1
    get('view').value='wipe'
    get('wipe').value='50'
    get('file').value=''
    get('dialog').showModal()
    sync()
    get('frame').focus()
  }

  function clearResult() {
    if (!session) return
    session.pending?.abort()
    session.pending=null
    session.result=null
    session.message=''
    sync()
  }

  function alive(s,task) {
    return session===s && s.prefix===projectPrefix && get('dialog').open && !task.signal.aborted
  }

  async function run(message,work) {
    const s=session
    if (!s || s.pending) return
    const task=new AbortController()
    s.pending=task
    s.message=message
    sync()
    try {
      await work(s,task)
    } catch(error) {
      if (alive(s,task)) {
        s.message=error.message
        if (/revision conflict/i.test(error.message)) {
          s.stale=true
          await reloadState().catch(()=>{})
        }
      }
    } finally {
      if (s.pending===task) s.pending=null
      if (session===s) sync()
    }
  }

  function frameQuery(s) {
    return new URLSearchParams({revision:s.revision,frame:get('frame').value,board:s.board})
  }

  function take() {
    if (get('take').disabled) return
    void run('Capturing saved frame…',async(s,task)=>{
      const response=await fetch(s.prefix+'/video-frame-snapshot?'+frameQuery(s),{signal:task.signal})
      if (!response.ok) throw Error((await response.json()).error || 'Snapshot capture failed.')
      const bytes=await response.blob()
      const packet=JSON.parse(await bytes.text())
      if (!alive(s,task) || doc.revision!==s.revision || packet.reference.revision!==s.revision) return
      reference={prefix:s.prefix,bytes,frame:packet.reference}
      s.result=null
      s.message='Reference captured.'
    })
  }

  function load() {
    const file=get('file').files[0]
    if (!file) return
    get('file').value=''
    void run('Validating local reference…',async(s,task)=>{
      s.result=null
      sync()
      let packet
      try {
        if (file.size>maximumBytes) throw Error('Video reference exceeds 12 MiB.')
        packet=await request('/inspect-video-frame-snapshot',{
          method:'POST',headers:{'Content-Type':'application/json'},body:file,signal:task.signal})
      } catch (error) {
        const previous=reference ? ' Previous reference retained.' : ''
        throw Error('Could not load reference. '+error.message+previous)
      }
      if (!alive(s,task)) return
      reference={prefix:s.prefix,bytes:file,frame:packet.reference}
      s.result=null
      s.message='Local reference loaded.'
    })
  }

  function compare(event) {
    event.preventDefault()
    if (get('compare').disabled || !get('form').reportValidity()) return
    void run('Comparing native rendered pixels…',async(s,task)=>{
      const query=frameQuery(s)
      query.set('view',get('view').value)
      if (get('view').value==='wipe') query.set('wipe',get('wipe').value)
      const result=await request(s.prefix+'/compare-video-frame-snapshot?'+query,{
        method:'POST',headers:{'Content-Type':'application/json'},body:reference.bytes,signal:task.signal})
      if (!alive(s,task) || doc.revision!==s.revision || result.revision!==s.revision) return
      s.result=result
      const proof=result.comparison
      get('results').textContent=`${proof.changed_pixels.toLocaleString()} changed pixels, ${proof.alpha_changed_pixels.toLocaleString()} with alpha changes. Maximum RGBA difference ${proof.max_delta_rgba.join(', ')}.`
      get('image').src='data:image/png;base64,'+result.png
      s.message=`Compared saved frame ${proof.current.frame} at revision ${result.revision}.`
    })
  }

  function mount() {
    get('close').addEventListener('click',()=>get('dialog').close())
    get('dialog').addEventListener('close',()=>{
      session?.pending?.abort()
      session=null
      get('image').removeAttribute('src')
      focusControl($('#video-scopes-open'))
    })
    get('form').addEventListener('input',clearResult)
    get('form').addEventListener('submit',compare)
    get('take').addEventListener('click',take)
    get('file').addEventListener('change',load)
    get('clear').addEventListener('click',()=>{reference=null;clearResult()})
    get('reference-download').addEventListener('click',()=>{
      if (reference) saveDownload(reference.bytes,'frame-snapshot.json')
    })
    get('proof-download').addEventListener('click',async()=>{
      const s=session, result=s?.result
      if (!result) return
      const current=()=>session===s && s.result===result && s.prefix===projectPrefix
      try {
        if (!await downloadIsCurrent(result.revision,current) || !current()) return
        const png=Uint8Array.from(atob(result.png),char=>char.charCodeAt(0))
        saveDownload(new Blob([png],{type:'image/png'}),'frame-comparison.png')
      } catch(error) {
        if (current()) s.message=error.message
        sync()
      }
    })
    get('refresh').addEventListener('click',()=>{
      void run('Loading current timeline…',async(s,task)=>{
        await reloadState()
        if (!alive(s,task) || !available()) return
        s.revision=doc.revision
        s.board=activeBoard().id
        s.stale=false
        get('frame').max=doc.timeline.frames-1
        get('frame').value=Math.min(get('frame').valueAsNumber || 0,doc.timeline.frames-1)
        s.message='Timeline refreshed. Compare against the retained reference.'
      })
    })
  }

  return {markup,mount,open,sync}
})()
