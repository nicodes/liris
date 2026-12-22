/* global $, doc, mode, projectPrefix, busy, drag, reloadState, focusControl, jsonReply */
const PublicationNativeBatch = (() => {
  const field = name => $('#publication-native-batch-' + name)
  const slots = () => doc?.publication?.imported_artwork || []
  const available = () => mode === 'canvas' && slots().some(slot => slot.source_frame?.startsWith('INDD frame '))
  const sizeLimit = 16 * 1024 * 1024
  let session
  const markup = () => `
    <dialog id="publication-native-batch-dialog" aria-labelledby="publication-native-batch-title">
      <header class="line between"><h2 id="publication-native-batch-title">Restore cached artwork</h2>
        <button type="button" id="publication-native-batch-close">Close</button></header>
      <p>Choose the original INDD or INDT file and up to eight placements. Verified native crops keep scale and transparent padding. JPEG without a verified crop uses centered cover. Supported TIFF caches are placed as PNG, with up to one row of proxy rounding.</p>
      <label>Original native publication<input id="publication-native-batch-source" type="file" accept=".indd,.indt"></label>
      <fieldset id="publication-native-batch-placements"><legend>Artwork placements</legend>
        <ul id="publication-native-batch-slots"></ul>
        <label id="publication-native-batch-partial-label" hidden><input id="publication-native-batch-partial" type="checkbox"> Crop pictures that cross the original page edge</label>
      </fieldset>
      <p id="publication-native-batch-status" role="status"></p>
      <div class="publication-actions">
        <button type="button" id="publication-native-batch-preview">Review selected placements</button>
        <button type="button" id="publication-native-batch-refresh" hidden>Review latest revision</button>
        <button type="button" id="publication-native-batch-apply">Restore reviewed pictures</button>
      </div>
      <div id="publication-native-batch-proof-actions" class="publication-actions" hidden>
        <label>Proof page<select id="publication-native-batch-page"></select></label>
        <button type="button" id="publication-native-batch-proof">Render combined proof</button>
      </div>
      <img id="publication-native-batch-image" alt="Publication page with all selected cached artwork placements staged" hidden>
    </dialog>`

  function invalidate() {
    const state = session
    state.review = null
    state.proofs.clear()
    field('image').hidden = true
    field('image').removeAttribute('src')
    for (const node of field('slots').querySelectorAll('small')) node.textContent = ''
  }

  function sync() {
    field('open').hidden = !available()
    const state = session
    if (!state) return
    if (state.prefix !== projectPrefix || !available()) {
      field('dialog').close()
      return
    }
    const stale = doc.revision !== state.revision
    if (stale && state.kind !== 'apply') {
      invalidate()
      state.message = 'The publication changed. Review the latest revision and check the selection again.'
    }
    const pending = Boolean(state.kind)
    field('source').disabled = pending
    field('placements').disabled = pending
    field('partial-label').hidden = !slots().some(slot=>slot.cached_artwork_requires_page_trim && state.ids.has(slot.id))
    field('preview').disabled = stale || pending || !state.source || !state.ids.size || state.ids.size > 8
    field('refresh').hidden = !stale
    field('refresh').disabled = pending
    field('apply').disabled = stale || pending || !state.review?.ready
      || !state.review.pages.every(page=>state.proofs.has(page))
    field('close').disabled = state.kind === 'apply'
    field('proof-actions').hidden = !state.review?.ready
    field('proof').disabled = stale || pending
    field('page').disabled = pending
    field('status').textContent = state.message
  }

  function placements() {
    const state = session
    field('slots').replaceChildren(...slots().map(slot => {
      const item = document.createElement('li'), label = document.createElement('label')
      const input = document.createElement('input'), note = document.createElement('small')
      input.type = 'checkbox'
      input.value = slot.id
      input.checked = state.ids.has(slot.id)
      label.append(input,document.createTextNode(` ${slot.id} · ${slot.name}`))
      note.dataset.statusSlot = slot.id
      item.append(label,note)
      return item
    }))
  }

  function showReview(result) {
    const state = session
    for (const node of field('slots').querySelectorAll('small')) {
      const info = result.placements[node.dataset.statusSlot]
      const cache = info?.cached_rendition
      const fit = info?.fit==='verified-native-clipping' ? 'Verified native clipping' : info?.fit==='verified-native-crop' ? 'Verified native crop' : 'Centered cover'
      const format = cache ? `Verified ${cache.width} × ${cache.height} ${cache.media_type==='image/tiff'?'TIFF':'JPEG'}${cache.reduced_proxy?' · Reduced':''} · ${info.placement.page} · ${fit}${info.visible_native_bounds_mm?' · Cropped at page edge':''}` : info?.detail
      node.textContent = format || ''
    }
    const diagnosed = Object.values(result.placements).filter(item=>item.status !== 'skipped' && item.status !== 'ready')
    state.message = result.ready
      ? `${result.selected.length} placements ready · Revision ${result.revision}. Render each affected page proof to restore.`
      : `The selection cannot be restored · Revision ${result.revision}. ${diagnosed.length} placements need review.`
    if (!result.ready) return
    const selected = field('page').value
    field('page').replaceChildren(...result.pages.map(id=>new Option(id,id)))
    if (result.pages.includes(selected)) field('page').value = selected
    if (result.proof) {
      field('image').src = 'data:image/png;base64,'+result.proof.png
      field('image').hidden = false
      state.proofs.add(result.proof.page)
      state.message = `Combined proof for ${result.proof.page} · Revision ${result.revision}. ${state.proofs.size} of ${result.pages.length} pages reviewed.`
    }
  }

  async function call(kind) {
    const state = session
    if (!state?.source || state.kind || state.revision !== doc.revision || busy || drag) return
    const proof = kind === 'proof', apply = kind === 'apply'
    if ((apply || proof) && !state.review?.ready) return
    const fields = new URLSearchParams({revision:state.revision,slots:[...state.ids].join(',')})
    if (state.allowPartialPage) fields.set('allow_partial_page','true')
    if (apply) fields.set('plan',state.review.plan)
    if (proof) fields.set('proof_page',field('page').value)
    if (!apply && !proof) invalidate()
    const controller = new AbortController()
    state.kind = kind
    state.controller = controller
    state.message = apply ? 'Restoring reviewed placements…' : proof ? 'Rendering combined proof…' : 'Verifying the native source and placements…'
    sync()
    try {
      const route = apply ? 'place-native-cached-batch' : 'preview-native-cached-batch'
      const response = await fetch(`${state.prefix}/${route}?${fields}`,{
        method:'POST',headers:{'Content-Type':'application/octet-stream'},body:state.source,signal:controller.signal,
      })
      if (response.status === 409) await reloadState()
      const result = await jsonReply(response)
      if (state !== session || controller.signal.aborted) return
      if (apply) {
        await reloadState()
        if (state !== session) return
        state.revision = doc.revision
        const count = state.ids.size
        state.ids.clear()
        invalidate()
        placements()
        state.message = `${count} cached pictures restored · Revision ${doc.revision}. Use Undo to revert the batch.`
      } else if (result.revision === state.revision && doc.revision === state.revision) {
        state.review = result
        showReview(result)
      }
    } catch (error) {
      if (state === session && !controller.signal.aborted) {
        if (apply || !proof) invalidate()
        state.message = error.message
      }
    } finally {
      state.kind = null
      sync()
    }
  }

  function mount() {
    field('open').addEventListener('click',()=>{
      if (!available() || drag || busy) return
      const menu = $('#project-menu')
      if (menu.matches(':popover-open')) menu.hidePopover()
      session = {prefix:projectPrefix,revision:doc.revision,ids:new Set(),proofs:new Set(),message:''}
      field('source').value = ''
      field('partial').checked = false
      invalidate()
      placements()
      field('dialog').showModal()
      sync()
    })
    field('dialog').addEventListener('cancel',event=>{if (session?.kind==='apply') event.preventDefault()})
    field('dialog').addEventListener('close',()=>{
      session?.controller?.abort()
      session = null
      focusControl($('.project-name'))
    })
    field('close').addEventListener('click',()=>field('dialog').close())
    field('source').addEventListener('change',event=>{
      const file = event.target.files[0]
      invalidate()
      session.source = file?.size > 0 && file.size <= sizeLimit ? file : null
      session.message = session.source ? 'Select artwork slots to review.' : 'Choose a nonempty native file of at most 16 MiB.'
      sync()
    })
    field('slots').addEventListener('change',event=>{
      const input = event.target
      if (input.checked) session.ids.add(input.value)
      else session.ids.delete(input.value)
      if (!slots().some(slot=>slot.cached_artwork_requires_page_trim && session.ids.has(slot.id))) {
        session.allowPartialPage = false
        field('partial').checked = false
      }
      invalidate()
      session.message = session.ids.size > 8 ? 'Choose at most eight placements.' : 'Review the selected placements.'
      sync()
    })
    field('partial').addEventListener('change',event=>{
      session.allowPartialPage = event.target.checked
      invalidate()
      session.message = 'Review the selected placements.'
      sync()
    })
    field('page').addEventListener('change',()=>{field('image').hidden = true})
    field('preview').addEventListener('click',()=>call('preview'))
    field('proof').addEventListener('click',()=>call('proof'))
    field('apply').addEventListener('click',()=>call('apply'))
    field('refresh').addEventListener('click',async ()=>{
      const state = session
      try {
        await reloadState()
        if (session !== state) return
        state.revision = doc.revision
        const current = new Set(slots().map(slot=>slot.id))
        state.ids = new Set([...state.ids].filter(id=>current.has(id)))
        invalidate()
        placements()
        state.message = `Revision ${state.revision} loaded. Review the selected placements.`
      } catch (error) {
        if (session === state) state.message = error.message
      }
      sync()
    })
  }
  return {markup,sync,mount}
})()
