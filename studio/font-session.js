const FontSessionStudio=(()=>{
  const node=id=>document.getElementById('font-session-'+id)
  let hooks, session

  function markup() {
    return `<dialog id="font-session-dialog" aria-labelledby="font-session-title">
      <header class="font-collection-header"><h2 id="font-session-title">Font session kit</h2><button type="button" id="font-session-close">Close</button></header>
      <p>Export selected original faces for a temporary Fontconfig session. Only processes you start with the kit’s environment can see them. Liris does not install fonts.</p>
      <div class="font-session-body">
        <fieldset id="font-session-faces"><legend>Choose up to eight project faces</legend><div id="font-session-choices"></div></fieldset>
        <section id="font-session-review" hidden aria-labelledby="font-session-review-title">
          <h3 id="font-session-review-title" tabindex="-1">Review full font files</h3>
          <ul id="font-session-details"></ul>
          <p>Embedding flags are technical metadata. They do not establish permission to copy or distribute a font.</p>
          <label class="font-session-check"><input id="font-session-rights" type="checkbox"> I have permission to copy and share these full font files.</label>
        </section>
      </div>
      <p id="font-session-status" role="status"></p>
      <div class="font-collection-actions">
        <button type="button" id="font-session-latest" hidden>Review latest fonts</button>
        <button type="button" id="font-session-preview">Review selected faces</button>
        <button type="button" class="cta" id="font-session-download" disabled>Download kit ZIP</button>
      </div>
    </dialog>`
  }

  function clear() {
    session.review=null
    node('review').hidden=true
    node('rights').checked=false
  }

  function sync() {
    if (!hooks || !session) return
    const scope=hooks.context()
    if (!scope.active || scope.project!==session.project) {node('dialog').close();return}
    const stale=scope.revision!==session.revision
    if (stale && session.review) clear()
    const blocked=Boolean(session.working)||stale
    node('faces').disabled=blocked
    node('preview').disabled=blocked || !session.fonts.size || session.fonts.size>8
    node('rights').disabled=blocked || !session.review?.can_export
    node('download').disabled=blocked || !session.review?.can_export || !node('rights').checked
    node('latest').hidden=!stale
    node('latest').disabled=Boolean(session.working)
    node('close').disabled=session.working==='export'
    node('status').textContent=stale?'The project changed. Review the latest font list and selected faces.':session.message
  }

  async function list(refresh=false) {
    const state=session
    if (!state || state.working) return
    state.working='list'
    state.message='Reading project fonts…'
    sync()
    try {
      if (refresh) await hooks.refresh()
      const expected=hooks.context().revision
      const report=await hooks.read(state.project,expected)
      if (session!==state||state.project!==hooks.context().project||expected!==hooks.context().revision) return
      state.revision=report.revision
      const faces=report.families.flatMap(family=>family.faces.map(face=>({...face,family:family.family})))
      const active=new Set(faces.map(face=>face.font))
      state.fonts=new Set([...state.fonts].filter(id=>active.has(id)))
      node('choices').replaceChildren(...faces.map(face=>{
        const label=document.createElement('label'), input=document.createElement('input')
        input.type='checkbox'
        input.checked=state.fonts.has(face.font)
        input.dataset.face=face.font
        const distinct=faces.some(other=>other.font!==face.font&&other.family===face.family&&other.style===face.style)
        const name=face.family+' · '+face.style+(distinct?' · '+face.font.slice(0,8):'')
        label.className='font-session-check'
        label.append(input,document.createTextNode(name))
        return label
      }))
      state.message=faces.length?'Choose the original faces this kit should contain.':'Add a supported font to the project first.'
    } catch(error) {
      if (session===state) state.message=error.message
    } finally {state.working=null;sync()}
  }

  async function send(exporting) {
    if (node(exporting?'download':'preview').disabled) return
    const state=session, revision=state.revision
    const body={revision,fonts:[...state.fonts]}
    if (exporting) {
      body.plan=state.review.plan
      body.acknowledge_rights=true
    } else clear()
    state.working=exporting?'export':'preview'
    state.message=exporting?'Preparing session kit…':'Checking selected font faces…'
    sync()
    try {
      const endpoint=exporting?'export-font-session':'preview-font-session'
      const response=await fetch(state.project+'/'+endpoint,{
        method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify(body),
      })
      if (response.status===409) await hooks.refresh()
      if (!response.ok) throw Error((await response.json()).error||'Font kit request failed.')
      if (exporting) {
        const bytes=await response.blob()
        if (session!==state||state.project!==hooks.context().project) return
        const url=URL.createObjectURL(bytes)
        const link=document.createElement('a')
        link.href=url
        link.download='font-session.zip'
        link.click()
        setTimeout(()=>URL.revokeObjectURL(url),1000)
        state.message='Kit downloaded. Extract into a new private directory and follow the included session instructions.'
      } else {
        const report=await response.json()
        if (session!==state||revision!==hooks.context().revision||report.revision!==revision) return
        state.review=report
        node('details').replaceChildren(...report.faces.map(face=>{
          const row=document.createElement('li')
          const flag=face.fs_type==null?'missing OS/2 flags':'fsType 0x'+face.fs_type.toString(16).padStart(4,'0')
          row.textContent=face.family+' · '+face.style+' · '+flag+' · '+face.diagnostic
          return row
        }))
        node('review').hidden=false
        node('review-title').focus()
        state.message=report.can_export?'Review full-file permission before downloading.':'Remove ineligible faces and review again.'
      }
    } catch(error) {
      if (session===state) state.message=error.message
    } finally {state.working=null;sync()}
  }

  function setup(options) {
    hooks=options
    const dialog=node('dialog')
    node('open').onclick=()=>{
      if (session||!hooks.context().active) return
      const {project,revision}=hooks.context()
      session={project,revision,fonts:new Set(),message:''}
      clear()
      node('choices').replaceChildren()
      dialog.showModal()
      node('close').focus()
      list()
    }
    const close=()=>{if (session?.working!=='export') dialog.close()}
    node('close').onclick=close
    dialog.addEventListener('cancel',event=>{event.preventDefault();close()})
    dialog.addEventListener('close',()=>{session=undefined;node('open').focus()})
    node('choices').onchange=event=>{
      const input=event.target, id=input.dataset.face
      if (!id) return
      if (input.checked) session.fonts.add(id)
      else session.fonts.delete(id)
      clear()
      session.message=session.fonts.size>8?'Choose at most eight faces.':'Review the current selection to continue.'
      sync()
    }
    node('rights').onchange=sync
    node('latest').onclick=()=>list(true)
    node('preview').onclick=()=>send(false)
    node('download').onclick=()=>send(true)
  }

  return {markup,setup,sync}
})()
