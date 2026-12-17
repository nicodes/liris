/* global $, mode, busy, drag, importing, doc, projectPrefix, request, reloadState, focusControl, pngAssetPath */
const AssetLinksStudio = (() => {
  const el = name => $('#asset-link-'+name)
  const available = () => ['draw','canvas','photo'].includes(mode)
  const imageLimit = 8 * 1024 * 1024
  const variantLimit = 32 * 1024
  let active

  function markup() {
    return `<dialog id="asset-link-dialog" aria-labelledby="asset-link-title">
      <header><h2 id="asset-link-title" tabindex="-1">Linked assets</h2><button type="button" id="asset-link-close">Close</button></header>
      <div class="asset-link-tabs" role="group" aria-label="Linked asset tools">
        <button id="asset-link-sources-tab" type="button" aria-pressed="true">Sources</button>
        <button id="asset-link-variants-tab" type="button" aria-pressed="false">Visibility variants</button>
      </div>
      <section id="asset-link-sources">
        <p id="asset-link-empty" hidden>Place a linked PNG or JPEG to reuse it in this project.</p>
        <div id="asset-link-existing" hidden>
          <label>Linked layer<select id="asset-link-layer"></select></label>
          <div id="asset-link-fallback">
            <img id="asset-link-image" alt="Embedded fallback">
            <div><p id="asset-link-origin"></p><p id="asset-link-copies"></p></div>
          </div>
          <label>Check a local source<input id="asset-link-file" type="file" accept=".png,.jpg,.jpeg,image/png,image/jpeg"></label>
          <p id="asset-link-review"></p>
          <div class="asset-link-buttons">
            <button id="asset-link-compare" type="button">Compare source</button>
            <button id="asset-link-relink" type="button" hidden>Relink all copies</button>
            <button id="asset-link-refresh" type="button" class="cta" hidden>Refresh all copies</button>
            <button id="asset-link-embed" type="button">Embed all copies…</button>
          </div>
        </div>
        <details id="asset-link-new">
          <summary>Place linked image</summary>
          <form id="asset-link-place-form">
            <label>Source ID<input name="source" required maxlength="64" placeholder="cover-photo"></label>
            <label>Layer ID<input name="layer" required maxlength="64" placeholder="cover"></label>
            <label>Local image<input id="asset-link-place-file" type="file" accept=".png,.jpg,.jpeg,image/png,image/jpeg" required></label>
            <button id="asset-link-place" class="cta" type="submit">Place linked image</button>
          </form>
        </details>
      </section>
      <section id="asset-link-variants" hidden>
        <label>Visibility variant<input id="asset-link-variant-file" type="file" accept=".json,application/json"></label>
        <p id="asset-link-variant-name"></p>
        <ul id="asset-link-variant-layers"></ul>
        <div class="asset-link-buttons">
          <button id="asset-link-variant-preview" type="button">Preview variant</button>
          <button id="asset-link-variant-apply" type="button" class="cta">Apply variant</button>
        </div>
      </section>
      <p id="asset-link-status" role="status"></p>
      <p id="asset-link-error" role="alert"></p>
      <button id="asset-link-latest" type="button" hidden>Review latest revision</button>
    </dialog>`
  }

  function status(message='',error='') {
    el('status').textContent=message
    el('error').textContent=error
  }

  function selected() {
    return active?.links.find(link=>link.layer===el('layer').value)
  }

  function stale() {
    return active && active.revision!==doc.revision
  }

  function sync() {
    const trigger=el('open')
    if(trigger) trigger.hidden=!available()
    if(!active) return
    const disabled=active.pending||stale()||busy||drag||importing
    const review=active.review
    el('latest').hidden=!stale()
    el('latest').disabled=active.pending
    el('close').disabled=Boolean(active.mutating)
    el('layer').disabled=active.pending
    for(const name of ['file','place-file','variant-file']) el(name).disabled=active.pending
    el('compare').disabled=disabled||!selected()||!el('file').files[0]
    el('embed').disabled=disabled||!selected()
    el('place').disabled=disabled
    el('relink').hidden=review?.status!=='same'
    el('refresh').hidden=review?.status!=='different'
    el('relink').disabled=el('refresh').disabled=disabled
    el('variant-preview').disabled=disabled||!el('variant-file').files[0]
    el('variant-apply').disabled=disabled||!active.variant
    if(stale()&&!active.pending) el('status').textContent='The project changed. Review the latest revision before editing.'
  }

  function resetReview() {
    active.review=null
    el('review').textContent=''
  }

  function showLink() {
    resetReview()
    el('file').value=''
    const link=selected()
    if(!link) return
    el('image').src=pngAssetPath(link.preview)
    el('origin').textContent=`${link.origin.name} · ${link.origin.source_id} · Embedded fallback`
    el('copies').textContent='Linked copies · '+link.copies.join(', ')
    el('review').textContent='Local source unchecked.'
    sync()
  }

  function showLinks(links,preferred) {
    active.links=links
    el('empty').hidden=Boolean(links.length)
    el('existing').hidden=!links.length
    el('layer').replaceChildren(...links.map(link=>new Option(link.layer,link.layer)))
    if(links.some(link=>link.layer===preferred)) el('layer').value=preferred
    showLink()
  }

  async function load(refresh) {
    const session=active
    if(!session||session.pending) return
    session.pending=true
    sync()
    const preferred=el('layer').value
    try {
      if(refresh) await reloadState()
      if(active!==session) return
      session.revision=doc.revision
      const result=await request(`${projectPrefix}/asset-links?revision=${session.revision}`)
      if(active!==session) return
      showLinks(result.links,preferred)
      session.variant=null
      el('variant-layers').replaceChildren()
      el('variant-name').textContent=''
      status()
    } catch(error) {
      if(active===session) status('',error.message)
    } finally {
      if(active===session) {
        session.pending=false
        sync()
      }
    }
  }

  function upload(file,limit,media) {
    if(!file||!file.size||file.size>limit) throw Error(media==='application/json'
      ? 'Choose a nonempty JSON variant up to 32 KiB.' : 'Choose a nonempty PNG or JPEG up to 8 MiB.')
    return {method:'POST',body:file,headers:{'Content-Type':media,'X-Liris-Filename':encodeURIComponent(file.name)}}
  }

  async function run(name) {
    const session=active
    if(!session||session.pending||stale()||busy||drag||importing) return
    const variant=name.startsWith('variant-'), preview=name==='compare'||name==='variant-preview'
    const link=selected()
    const fields=new URLSearchParams({revision:session.revision})
    const preferred=link?.layer
    if(!preview&&name!=='place'&&!variant&&!link) return
    if(name==='embed'&&!window.confirm('Embed the saved contents and remove the source link for every listed copy?')) return
    session.pending=true
    session.mutating=!preview
    status()
    sync()
    let committed=false
    try {
      let settings, endpoint
      if(variant) {
        endpoint='asset-variant/'+(preview?'preview':'apply')
        settings=upload(el('variant-file').files[0],variantLimit,'application/json')
      } else {
        endpoint='asset-link/'+name
        if(name==='place') {
          const form=el('place-form').elements
          fields.set('layer',form.layer.value.trim())
          fields.set('source_id',form.source.value.trim())
          settings=upload(el('place-file').files[0],imageLimit,'application/octet-stream')
        } else {
          fields.set('layer',link.layer)
          settings=name==='embed'?{method:'POST',body:'{}',headers:{'Content-Type':'application/json'}}
            : upload(el('file').files[0],imageLimit,'application/octet-stream')
          if(name==='refresh') fields.set('source_sha256',session.review.candidate.sha256)
        }
      }
      const result=await request(`${projectPrefix}/${endpoint}?${fields}`,settings)
      if(active!==session) return
      if(name==='compare') {
        session.review=result
        const same=result.status==='same'
        const pixels=result.pixels_match?' The embedded pixels match.':' The replacement pixels differ.'
        el('review').textContent=`${same?'The selected file matches the saved source.':'The selected file differs from the saved source.'}${pixels} ${result.width} × ${result.height} px. Applies to ${link.copies.join(', ')}.`
      } else if(variant&&preview) {
        session.variant=result
        el('variant-name').textContent=result.name
        el('variant-layers').replaceChildren(...result.layers.map(item=>
          Object.assign(document.createElement('li'),{textContent:`${item.layer} · ${item.before?'Visible':'Hidden'} → ${item.after?'Visible':'Hidden'}`})))
        status('Variant validated for the current revision.')
      } else {
        committed=true
        await reloadState()
        if(active!==session) return
        session.revision=result.revision
        if(variant) {
          session.variant=null
          status('Visibility variant applied.')
        } else {
          showLinks(result.links,name==='place'?fields.get('layer'):preferred)
          if(name==='place') el('new').open=false
          status({place:'Linked image placed.',embed:'All copies now use their embedded contents.',relink:'Source relinked for all copies.',refresh:'Embedded fallback refreshed for all copies.'}[name])
        }
      }
    } catch(error) {
      if(active===session) status(committed?'The change was saved. Review the latest revision.':'',error.message)
    } finally {
      if(active===session) {
        session.pending=session.mutating=false
        sync()
      }
    }
  }

  function mount() {
    const dialog=el('dialog')
    const showTab=tab=>{
      for(const name of ['sources','variants']) {
        el(name).hidden=name!==tab
        el(name+'-tab').setAttribute('aria-pressed',String(name===tab))
      }
    }
    el('open').addEventListener('click',()=>{
      if(!available()||busy||drag||importing) return
      const menu=$('#project-menu')
      if(menu.matches(':popover-open')) menu.hidePopover()
      active={revision:doc.revision,links:[]}
      showTab('sources')
      el('new').open=false
      el('place-form').reset()
      el('variant-file').value=''
      el('existing').hidden=true
      status()
      dialog.showModal()
      focusControl(el('title'))
      load(false)
    })
    el('close').addEventListener('click',()=>dialog.close())
    dialog.addEventListener('cancel',event=>{if(active?.mutating)event.preventDefault()})
    dialog.addEventListener('close',()=>{active=null;focusControl($('.project-name'))})
    for(const name of ['sources','variants']) el(name+'-tab').addEventListener('click',()=>showTab(name))
    el('layer').addEventListener('change',showLink)
    el('file').addEventListener('change',()=>{resetReview();sync()})
    el('variant-file').addEventListener('change',()=>{
      active.variant=null
      el('variant-name').textContent=''
      el('variant-layers').replaceChildren()
      status()
      sync()
    })
    el('latest').addEventListener('click',()=>load(true))
    for(const name of ['compare','relink','refresh','embed','variant-preview','variant-apply']) el(name).addEventListener('click',()=>run(name))
    el('place-form').addEventListener('submit',event=>{event.preventDefault();run('place')})
  }

  return {markup,mount,sync}
})()
