function drawAnimationImportMarkup() {
  return `<dialog id="draw-animation-import" aria-labelledby="draw-animation-title">
    <div class="between"><h2 id="draw-animation-title">Import animation</h2><button type="button" id="draw-animation-close">Close</button></div>
    <form id="draw-animation-form">
      <label>Source<select id="draw-animation-source"><option value="file">FLA, XFL package or SVG file</option><option value="folder">Unpacked XFL project folder</option></select></label>
      <label id="draw-animation-file-row">Animation file<input id="draw-animation-file" type="file" accept=".fla,.xfl,.svg,.zip"></label>
      <label id="draw-animation-folder-row" hidden>XFL folder<input id="draw-animation-folder" type="file" webkitdirectory multiple></label>
      <div class="draw-animation-fields">
        <label id="draw-animation-scene-row">Scene<input id="draw-animation-scene" type="number" min="1" value="1" required></label>
        <label id="draw-animation-fps-row" hidden>SVG frames per second<input id="draw-animation-fps" type="number" min="1" max="240" value="24" step="any" required></label>
        <label>Preview frame<input id="draw-animation-frame" type="number" min="1" value="1" required></label>
      </div>
      <button type="submit" id="draw-animation-review">Review animation</button>
    </form>
    <figure id="draw-animation-preview" hidden><img id="draw-animation-image" alt="Imported artwork at the selected frame"></figure>
    <p id="draw-animation-report" role="status"></p>
    <ul id="draw-animation-layers" hidden aria-label="Source layers"></ul>
    <ul id="draw-animation-warnings" hidden aria-label="Import changes"></ul>
    <label id="draw-animation-consent-row" hidden><input id="draw-animation-consent" type="checkbox">Accept the listed changes</label>
    <label>Destination<select id="draw-animation-destination"><option value="new">New drawing project</option><option value="replace">Replace the current project, with Undo</option></select></label>
    <button type="button" class="cta" id="draw-animation-apply" hidden>Import drawing</button>
    <p id="draw-animation-error" role="alert" hidden></p>
  </dialog>`
}

function setupDrawAnimationImport(context) {
  const $ = part => document.querySelector('#draw-animation-'+part)
  const dialog = $('import')
  const limit = 16*1024*1024
  let session
  let imageUrl

  function message(error='') {
    $('error').textContent=error
    $('error').hidden=!error
  }

  function clearReview() {
    if (imageUrl) URL.revokeObjectURL(imageUrl)
    imageUrl=undefined
    $('image').removeAttribute('src')
    $('preview').hidden=true
    $('report').textContent=''
    for (const part of ['warnings','layers']) {
      $(part).replaceChildren()
      $(part).hidden=true
    }
    $('consent').checked=false
    $('consent-row').hidden=true
    $('apply').hidden=true
    if (session) session.review=null
  }

  function update() {
    if (!session) return
    const stale=$('destination').value==='replace' && session.review && session.review.revision!==context.revision()
    $('review').disabled=session.busy
    $('apply').disabled=Boolean(session.busy || stale || !$('consent-row').hidden && !$('consent').checked)
    $('apply').textContent=$('destination').value==='replace'?'Replace drawing':'Open imported drawing'
    if (stale) message('The drawing changed. Review the source again before replacing it.')
  }

  function format() {
    if ($('source').value==='folder') return 'xfl'
    const extension=$('file').files[0]?.name.split('.').at(-1).toLowerCase()
    return extension==='zip'?'xfl':extension
  }

  function sourceChanged() {
    clearReview()
    if (session) {session.folderBody=null;session.generation++}
    const folder=$('source').value==='folder', svg=format()==='svg'
    $('file-row').hidden=folder
    $('folder-row').hidden=!folder
    $('scene-row').hidden=svg
    $('scene').disabled=svg
    $('fps-row').hidden=!svg
    $('fps').disabled=!svg
    $('frame').value='1'
    $('frame').removeAttribute('max')
    $('scene').removeAttribute('max')
    message()
  }

  function open(trigger) {
    if (!context.ready() || dialog.open) return
    session={trigger,busy:false,review:null,folderBody:null,generation:0}
    $('source').value='file'
    $('file').value=''
    $('folder').value=''
    $('scene').value='1'
    $('fps').value='24'
    $('destination').value='new'
    sourceChanged()
    context.beforeOpen()
    dialog.showModal()
    context.focus($('file'))
  }

  function encode(bytes) {
    let binary=''
    for (let at=0;at<bytes.length;at+=8192) binary+=String.fromCharCode(...bytes.subarray(at,at+8192))
    return btoa(binary)
  }

  async function source(active,generation) {
    const type=format()
    if (!['fla','xfl','svg'].includes(type)) throw Error('Choose a FLA, XFL, ZIP package or SVG.')
    if ($('source').value==='file') {
      const file=$('file').files[0]
      if (!file.size || file.size>limit) throw Error('Choose an animation file of at most 16 MiB.')
      return {type,folder:false,body:file,filename:file.name,media:'application/octet-stream'}
    }
    if (active.folderBody) return active.folderBody
    const files=[...$('folder').files]
    const root=files.find(file=>/^[^/]+\/DOMDocument\.xml$/.test(file.webkitRelativePath))
    if (!root) throw Error('Choose the XFL folder containing DOMDocument.xml.')
    const prefix=root.webkitRelativePath.split('/')[0]+'/'
    const parts=[]
    let bytes=0
    for (const file of files) {
      if (!file.webkitRelativePath.startsWith(prefix)) continue
      const path=file.webkitRelativePath.slice(prefix.length)
      if (path!=='DOMDocument.xml' && !/^LIBRARY\/.+\.xml$/.test(path)) continue
      bytes+=file.size
      if (parts.length===256 || bytes>limit || file.size>4*1024*1024) throw Error('The XFL XML exceeds its size or part budget.')
      parts.push({path,base64:encode(new Uint8Array(await file.arrayBuffer()))})
    }
    const prepared={type,folder:true,body:JSON.stringify({files:parts}),filename:prefix.slice(0,-1)+'.xfl',media:'application/json'}
    if (active.generation===generation) active.folderBody=prepared
    return prepared
  }

  function query(review) {
    const fields=new URLSearchParams({format:review.input.type,folder:String(review.input.folder),scene:review.scene})
    if (review.input.type==='svg') fields.set('fps',review.fps)
    return fields
  }

  function list(part,items) {
    $(part).replaceChildren(...items.map(item=>{
      const li=document.createElement('li')
      li.textContent=item
      return li
    }))
    $(part).hidden=items.length===0
  }

  async function review(event) {
    event.preventDefault()
    const active=session
    if (!active || active.busy) return
    active.busy=true
    clearReview()
    message()
    update()
    const generation=active.generation
    const data={revision:context.revision(),scene:$('scene').disabled?'1':$('scene').value,fps:$('fps').value}
    const frame=String(Number($('frame').value)-1)
    try {
      data.input=await source(active,generation)
      if (active!==session || active.generation!==generation) return
      const fields=query(data)
      fields.set('frame',frame)
      const result=await context.post('/inspect-draw-animation?'+fields,data.input)
      if (active!==session || active.generation!==generation) return
      active.review=data
      const {report,svg}=result
      $('frame').max=String(report.frames)
      $('scene').max=String(report.scene_count)
      $('report').textContent=`${report.frames} frames · ${report.fps} fps · ${report.width} × ${report.height}`
      list('layers',(report.layers??[]).map(layer=>`${layer.name} · ${layer.keyframes.length} keyframes`))
      list('warnings',report.warnings??[])
      $('consent-row').hidden=!(report.warnings??[]).length
      imageUrl=URL.createObjectURL(new Blob([svg],{type:'image/svg+xml'}))
      $('image').src=imageUrl
      $('preview').hidden=false
      $('apply').hidden=false
    } catch (error) {if (active===session && active.generation===generation) message(error.message)}
    finally {active.busy=false; if (active===session) update()}
  }

  async function apply() {
    const active=session,review=active?.review
    if (!review || active.busy || $('apply').disabled) return
    if (context.hasDrafts()) {
      message('Save or discard open drawing drafts before importing.')
      return
    }
    const replace=$('destination').value==='replace'
    active.busy=true
    message()
    update()
    try {
      const fields=query(review)
      fields.set('allow_loss',String($('consent').checked))
      if (replace) {
        fields.set('revision',String(review.revision))
        await context.post(context.prefix+'/replace-draw-animation?'+fields,review.input)
        await context.reload()
        if (active===session){dialog.close();context.announce('Animation imported. Undo restores the previous project.')}
      } else {
        const result=await context.post('/import-draw-animation?'+fields,review.input)
        if (active===session) context.openProject(result.project.url)
      }
    } catch (error) {if (active===session) message(error.message)}
    finally {active.busy=false; if (active===session) update()}
  }

  for (const part of ['source','file','folder']) $(part).addEventListener('change',sourceChanged)
  for (const part of ['scene','fps']) $(part).addEventListener('input',()=>{if(session)session.generation++;clearReview();message();$('frame').value='1'})
  $('destination').addEventListener('change',()=>{message();update()})
  $('consent').addEventListener('change',update)
  $('form').addEventListener('submit',review)
  $('apply').addEventListener('click',apply)
  $('close').addEventListener('click',()=>dialog.close())
  dialog.addEventListener('close',()=>{
    const trigger=session?.trigger
    clearReview()
    session=undefined
    if (!context.focus(trigger)) context.restoreFocus()
  })
  return {open,update,leave(){if(dialog.open)dialog.close()}}
}
