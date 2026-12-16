function vectorPdfDialog() {
  return `<dialog id="vector-pdf-dialog" aria-labelledby="vector-pdf-title">
    <div class="between"><h2 id="vector-pdf-title"></h2><button type="button" id="vector-pdf-close">Close</button></div>
    <form id="vector-pdf-import" hidden>
      <label>PDF or PDF-compatible AI <input id="vector-pdf-file" type="file" accept=".pdf,.ai,application/pdf,application/postscript"></label>
      <label>Page <input id="vector-pdf-page" type="number" min="1" value="1" required></label>
      <div id="vector-pdf-position" hidden>
        <label>Place at X <input id="vector-pdf-x" type="number" value="0" step="any" aria-label="Place at X"></label>
        <label>Place at Y <input id="vector-pdf-y" type="number" value="0" step="any" aria-label="Place at Y"></label>
      </div>
      <button type="submit" id="vector-pdf-review">Review page</button>
    </form>
    <form id="vector-pdf-export" hidden>
      <label>Pages <select id="vector-pdf-pages"><option value="active">Current artboard</option><option value="all">All artboards</option></select></label>
      <label>Format <select id="vector-pdf-format"><option value="pdf">Vector PDF</option><option value="ai">PDF-compatible AI</option></select></label>
      <button type="submit" id="vector-pdf-check">Review export</button>
    </form>
    <figure id="vector-pdf-preview" hidden><img id="vector-pdf-image" alt="Editable PDF artwork preview"></figure>
    <p id="vector-pdf-info" role="status"></p>
    <ul id="vector-pdf-warnings" hidden></ul>
    <label id="vector-pdf-consent-row" hidden><input type="checkbox" id="vector-pdf-consent">Continue with these changes</label>
    <button type="button" id="vector-pdf-apply" class="cta" hidden></button>
    <p id="vector-pdf-error" role="alert" hidden></p>
  </dialog>`
}

function setupVectorPdf(context) {
  const $ = part => document.querySelector('#vector-pdf-'+part)
  const dialog=$('dialog')
  const titles={open:'Open editable PDF or AI',place:'Place editable PDF or AI',export:'Export drawing PDF or AI'}
  const buttons={open:'Open drawing project',place:'Place artwork',export:'Download artwork'}
  let session
  let previewUrl

  function displayError(message='') {
    $('error').textContent=message
    $('error').hidden=!message
  }

  function discardPreview() {
    if (previewUrl) URL.revokeObjectURL(previewUrl)
    previewUrl=undefined
    $('image').removeAttribute('src')
    $('preview').hidden=true
    $('info').textContent=''
    $('warnings').replaceChildren()
    $('warnings').hidden=true
    $('consent-row').hidden=true
    $('consent').checked=false
    $('apply').hidden=true
    if (session) session.review=null
  }

  function update() {
    if (!session) return
    const stale=session.mode!=='open' && session.review && session.review.revision!==context.revision()
    $('apply').disabled=Boolean(session.busy || stale || !$('consent-row').hidden && !$('consent').checked)
    $('review').disabled=session.busy
    $('check').disabled=session.busy
    if (stale) displayError('The drawing changed. Review again before continuing.')
  }

  function open(action, trigger) {
    if (!context.ready() || dialog.open) return
    session={mode:action,trigger,busy:false,review:null}
    $('title').textContent=titles[action]
    $('import').hidden=action==='export'
    $('export').hidden=action!=='export'
    $('position').hidden=action!=='place'
    $('page').value='1'
    $('page').removeAttribute('max')
    const board=context.board()
    $('x').value=String(board.x ?? 0)
    $('y').value=String(board.y ?? 0)
    $('file').value=''
    $('pages').value='active'
    $('format').value='pdf'
    $('apply').textContent=buttons[action]
    discardPreview()
    displayError()
    context.beforeOpen()
    dialog.showModal()
    context.focus(action==='export' ? $('pages') : $('file'))
  }

  function report(summary,svg) {
    const warnings=summary.warnings??[]
    $('warnings').replaceChildren(...warnings.map(warning=>{
      const item=document.createElement('li')
      item.textContent=warning
      return item
    }))
    $('warnings').hidden=!warnings.length
    $('consent-row').hidden=!warnings.length
    $('consent').checked=false
    if (session.mode==='export') {
      const count=summary.pages.length
      $('info').textContent=`${count} ${count===1?'artboard':'artboards'} · ${Math.ceil(summary.bytes/1024)} KiB`
    } else {
      $('page').max=String(summary.pages)
      $('info').textContent=`Page ${summary.page} of ${summary.pages} · ${summary.width} × ${summary.height} pt · ${summary.path_count} ${summary.path_count===1?'path':'paths'}`
      if (svg) {
        previewUrl=URL.createObjectURL(new Blob([svg],{type:'image/svg+xml'}))
        $('image').src=previewUrl
        $('preview').hidden=false
      }
    }
    $('apply').hidden=false
    update()
  }

  function parameters(active) {
    const query=new URLSearchParams({revision:String(active.revision)})
    if (active.all) query.set('all','true')
    else query.set('board',active.board)
    return query
  }

  async function review(event) {
    event.preventDefault()
    if (!session || session.busy) return
    const active=session
    discardPreview()
    displayError()
    const captured={revision:context.revision(),board:context.board().id,all:$('pages').value==='all',
      file:$('file').files[0],page:$('page').value}
    if (active.mode!=='export' && (!captured.file?.size || captured.file.size>8*1024*1024)) {
      displayError('Choose a PDF or PDF-compatible AI file of at most 8 MiB.')
      return
    }
    active.busy=true
    update()
    try {
      if (active.mode==='export') {
        const summary=await context.get(context.prefix+'/vector-pdf-info?'+parameters(captured))
        if (session!==active) return
        active.review=captured
        report(summary)
      } else {
        const result=await context.post('/inspect-vector-pdf?'+new URLSearchParams({page:captured.page}),captured.file)
        if (session!==active) return
        active.review=captured
        report(result.report,result.svg)
      }
    } catch (error) { if (session===active) displayError(error.message) }
    finally { active.busy=false; if (session===active) update() }
  }

  async function apply() {
    const active=session, reviewed=active?.review
    if (!reviewed || active.busy || $('apply').disabled) return
    if (active.mode==='open' && context.hasDrafts()) {
      displayError('Save or discard the current drawing draft before opening another project.')
      return
    }
    const allowed=String($('consent').checked)
    active.busy=true
    displayError()
    update()
    try {
      if (active.mode==='export') {
        const extension=$('format').value
        const query=parameters(reviewed)
        query.set('allow_loss',allowed)
        const response=await fetch(context.prefix+'/export-vector.'+extension+'?'+query)
        if (!response.ok) await context.jsonReply(response)
        const blob=await response.blob()
        if (!await context.isCurrent(reviewed.revision,()=>session===active)) return
        context.download(blob,context.filename(extension))
        context.announce('Drawing artwork exported.')
      } else {
        const query=new URLSearchParams({page:reviewed.page,allow_loss:allowed})
        if (active.mode==='open') {
          const result=await context.post('/import-vector-pdf?'+query,reviewed.file)
          if (session===active) context.openProject(result.project.url)
        } else {
          const id=context.makeId()
          query.set('id',id)
          query.set('revision',String(reviewed.revision))
          query.set('x',$('x').value)
          query.set('y',$('y').value)
          await context.post(context.prefix+'/place-vector-pdf?'+query,reviewed.file)
          await context.reload()
          if (session===active) {
            dialog.close()
            context.placed(id)
            context.announce('PDF artwork placed as an editable group.')
          }
        }
      }
    } catch (error) { if (session===active) displayError(error.message) }
    finally { active.busy=false; if (session===active) update() }
  }

  $('close').addEventListener('click',()=>dialog.close())
  dialog.addEventListener('close',()=>{
    const trigger=session?.trigger
    discardPreview()
    session=undefined
    if (!context.focus(trigger)) context.restoreFocus()
  })
  $('import').addEventListener('submit',review)
  $('export').addEventListener('submit',review)
  $('apply').addEventListener('click',apply)
  $('consent').addEventListener('change',update)
  for (const field of ['file','page','pages','format']) $(field)?.addEventListener('change',discardPreview)
  return {open,update,leave(){if (dialog.open) dialog.close()}}
}
