/* global $, apply, busy, doc, focusControl, jsonReply, mode, projectPrefix, reloadState, request */
const PhotoLens = (() => {
  const element=name=>$('#photo-lens-'+name)
  let session, working=false

  function markup() {
    return `<dialog id="photo-lens-dialog" aria-labelledby="photo-lens-title">
      <header><h2 id="photo-lens-title" tabindex="-1">Lens correction</h2>
        <button id="photo-lens-close" type="button">Close</button></header>
      <p id="photo-lens-status" role="status"></p>
      <p id="photo-lens-error" role="alert"></p>
      <button id="photo-lens-review" type="button" hidden>Review latest image</button>
      <form id="photo-lens-form">
        <fieldset id="photo-lens-fields" disabled>
          <label>Distortion<input id="photo-lens-distortion" type="number" min="-100" max="100" step="any" value="0" required aria-describedby="photo-lens-help"></label>
          <label>Outside the image<select id="photo-lens-edge">
            <option value="transparency">Transparent</option>
            <option value="extend">Extend edge</option>
            <option value="black">Black</option>
            <option value="white">White</option>
          </select></label>
        </fieldset>
        <p id="photo-lens-help">Use −100 to +100. Negative amounts can expose the image edges.</p>
        <div class="photo-lens-pictures">
          <figure id="photo-lens-before" hidden>
            <figcaption>Current image</figcaption><img id="photo-lens-source" alt="Current photo">
          </figure>
          <figure id="photo-lens-after" hidden>
            <figcaption>Preview</figcaption><img id="photo-lens-output" alt="Photo with the reviewed radial correction">
          </figure>
        </div>
        <div class="png-actions">
          <button id="photo-lens-preview" type="submit" disabled>Preview correction</button>
          <button id="photo-lens-apply" type="button" class="cta" disabled>Apply correction</button>
        </div>
      </form>
    </dialog>`
  }

  const write=(id,value)=>{element(id).textContent=value}
  const lens=()=>({distortion:element('distortion').valueAsNumber,edge:element('edge').value})
  const stale=()=>session?.source && (session.conflict || session.source.revision!==doc?.revision)
  const change=value=>({op:'edit_photo_dimensions',edit:{action:'radial_lens',lens:value}})

  function replaceImage(name, blob) {
    const url=name+'Url'
    if (session?.[url]) URL.revokeObjectURL(session[url])
    element(name).removeAttribute('src')
    if (session) session[url]=blob ? URL.createObjectURL(blob) : null
    if (session?.[url]) element(name).src=session[url]
    element(name==='source'?'before':'after').hidden=!blob
  }

  function discardPreview() {
    replaceImage('output')
    if (session) session.reviewed=null
  }

  function sync() {
    element('open').hidden=mode!=='photo'
    if (!element('dialog').open) return
    if (mode!=='photo') { element('dialog').close(); return }
    const changed=stale()
    const disabled=Boolean(working || changed || !session?.source?.can_edit_pixels)
    const valid=element('distortion').validity.valid
    element('fields').disabled=disabled
    element('preview').disabled=disabled || !valid
    element('apply').disabled=disabled || !valid || lens().distortion===0
      || session?.reviewed!==JSON.stringify(lens())
    element('close').disabled=working
    element('review').hidden=Boolean(session?.source) && !changed
    element('review').disabled=working
    if (changed) {
      discardPreview()
      write('status','The project changed. Review the latest image before applying a correction.')
    }
  }

  async function checkedImage(path, options) {
    const current=session
    const response=await fetch(projectPrefix+path,options)
    if (response.status===409 && current===session) current.conflict=true
    if (!response.ok) await jsonReply(response)
    return response.blob()
  }

  async function perform(action) {
    if (!session || working || busy) return
    const current=session
    working=true
    write('error','')
    sync()
    try { await action(current) }
    catch (failure) {
      if (session===current) {
        write('status','')
        write('error',failure.message)
      }
    } finally {
      working=false
      sync()
    }
  }

  function load() {
    return perform(async current=>{
      discardPreview()
      replaceImage('source')
      current.source=null
      current.conflict=false
      write('status','Loading image…')
      await reloadState()
      const source=await request(`${projectPrefix}/photo-dimensions?revision=${doc.revision}`)
      if (session!==current) return
      current.source=source
      if (!source.can_edit_pixels) {
        write('status','Lens correction requires one unlocked, unmasked full-canvas 8-bit raster.')
        return
      }
      const image=await checkedImage(`/export.png?revision=${source.revision}`)
      if (session!==current || stale()) return
      replaceImage('source',image)
      write('status',`${source.width} × ${source.height} pixels`)
    })
  }

  function preview() {
    if (element('preview').disabled) return
    const value=lens()
    return perform(async current=>{
      discardPreview()
      write('status','Rendering correction…')
      const image=await checkedImage('/photo-lens-preview.png',{
        method:'POST',headers:{'Content-Type':'application/json'},
        body:JSON.stringify({revision:current.source.revision,lens:value}),
      })
      if (session!==current || stale()) return
      replaceImage('output',image)
      current.reviewed=JSON.stringify(value)
      write('status','Correction ready to apply.')
    })
  }

  function bind() {
    const dialog=element('dialog')
    element('open').addEventListener('click',()=>{
      if (mode!=='photo' || busy || working) return
      const menu=$('#project-menu')
      if (menu.matches(':popover-open')) menu.hidePopover()
      session={}
      element('form').reset()
      dialog.showModal()
      focusControl(element('title'))
      void load()
    })
    element('close').addEventListener('click',()=>dialog.close())
    dialog.addEventListener('cancel',event=>{if (working) event.preventDefault()})
    dialog.addEventListener('close',()=>{
      discardPreview()
      replaceImage('source')
      session=null
      focusControl($('.project-name'))
    })
    element('review').addEventListener('click',load)
    element('form').addEventListener('input',()=>{
      discardPreview()
      write('error','')
      write('status','')
      sync()
    })
    element('form').addEventListener('submit',event=>{
      event.preventDefault()
      void preview()
    })
    element('apply').addEventListener('click',()=>{
      if (element('apply').disabled) return
      const value=lens()
      void perform(async current=>{
        const saved=await apply([change(value)],current.source.revision,message=>{
          if (current===session) {
            current.conflict=/revision conflict/i.test(message)
            write('error',message)
          }
        })
        if (saved && current===session) dialog.close()
      })
    })
  }

  return {markup,bind,sync}
})()
