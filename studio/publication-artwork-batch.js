/* global $, doc, mode, busy, drag, projectPrefix, jsonReply, reloadState, fileBase64, focusControl */
const PublicationArtworkBatch = (() => {
  const field = name => $('#publication-artwork-batch-' + name)
  const available = () => mode === 'canvas' && doc?.publication?.imported_artwork?.length > 0
  let session

  function markup() {
    return `<dialog id="publication-artwork-batch-dialog" aria-labelledby="publication-artwork-batch-title">
      <header class="line between">
        <h2 id="publication-artwork-batch-title">Relink multiple artwork files</h2>
        <button type="button" id="publication-artwork-batch-close">Close</button>
      </header>
      <form id="publication-artwork-batch-form">
        <label>Local PNG or JPEG files<input id="publication-artwork-batch-files" type="file" multiple accept=".png,.jpg,.jpeg,image/png,image/jpeg"></label>
        <p id="publication-artwork-batch-status" role="status"></p>
        <div id="publication-artwork-batch-results" hidden>
          <h3>Selected files</h3><ul id="publication-artwork-batch-file-list"></ul>
          <h3>Artwork placements</h3>
          <p>Choose verified placements. Verified native and IDML crops need a same-aspect source. Unsupported native clipping paths stay unresolved.</p>
          <ul id="publication-artwork-batch-use-list"></ul>
          <div class="publication-actions" id="publication-artwork-batch-proof-actions" hidden>
            <label>Proof page<select id="publication-artwork-batch-page"></select></label>
            <button id="publication-artwork-batch-proof" type="button">Render page proof</button>
          </div>
          <figure id="publication-artwork-batch-proof-view" hidden>
            <img id="publication-artwork-batch-proof-image" alt="Publication page with the selected replacements staged">
            <figcaption id="publication-artwork-batch-proof-label"></figcaption>
          </figure>
        </div>
        <div class="publication-actions">
          <button id="publication-artwork-batch-preview" type="button">Preview matches</button>
          <button id="publication-artwork-batch-review" type="button" hidden>Review selected placements</button>
          <button id="publication-artwork-batch-apply" type="submit" class="cta">Apply reviewed matches</button>
        </div>
      </form>
    </dialog>`
  }

  function clearProof() {
    field('proof-view').hidden = true
    field('proof-image').removeAttribute('src')
  }

  function sync() {
    field('open').hidden = !available()
    const state = session
    if (!state) return
    if (state.prefix !== projectPrefix || !available()) {
      field('dialog').close()
      return
    }
    if (state.result && state.result.revision !== doc.revision) {
      state.review = undefined
      state.result = undefined
      state.message = 'The publication changed. Preview your file selection again.'
      clearProof()
    }
    const pending = Boolean(state.operation)
    field('files').disabled = pending
    field('preview').disabled = pending || !state.files.length
    field('review').hidden = !state.result?.uses.some(use=>use.selectable)
    field('review').disabled = pending || !state.selected.size || state.selected.size>32
    field('apply').disabled = pending || !state.review?.can_apply
    field('close').disabled = state.operation === 'apply'
    field('results').hidden = !state.result
    field('proof-actions').hidden = !state.review?.can_apply
    field('page').disabled = pending
    field('proof').disabled = pending || !state.review?.can_apply || !field('page').value
    for (const input of field('use-list').querySelectorAll('input')) input.disabled = pending
    field('status').textContent = state.message
  }

  const statusNames = {
    matched:'Verified', ambiguous:'Ambiguous', invalid:'Invalid', unused:'Unused', unverified:'Unverified placement',
    unmatched:'No matching file', resolved:'Already resolved', blocked:'Blocked',
  }

  function item(prefix, status, diagnostic) {
    const li = document.createElement('li')
    const name = document.createElement('span')
    name.textContent = `${prefix} · ${statusNames[status] || status}`
    li.append(name)
    if (diagnostic) {
      const explanation = document.createElement('div')
      explanation.textContent = diagnostic
      li.append(explanation)
    }
    return li
  }

  function present(report) {
    const pages = doc.publication.pages
    const state = session
    field('file-list').replaceChildren(...report.files.map(file=>item(file.name,file.status,file.diagnostic)))
    field('use-list').replaceChildren(...report.uses.map(use=>{
      const place = use.placement
      const page = pages.findIndex(page=>page.id===place?.page)
      const title = `${use.name} (${use.id})` + (page === -1 ? '' : ` · Page ${page+1}`)
      const row = item(title,use.status,use.diagnostic)
      if (use.selectable) {
        const checkbox = document.createElement('input')
        const choice = document.createElement('label')
        checkbox.type = 'checkbox'
        checkbox.value = use.id
        checkbox.checked = state.selected.has(use.id)
        choice.className = 'publication-artwork-use'
        choice.append(checkbox,row.firstElementChild)
        row.prepend(choice)
      }
      if (place) {
        const geometry = document.createElement('small')
        const mm = number=>Number(number.toFixed(3))
        const expected = [`X ${mm(place.x_mm)}, Y ${mm(place.y_mm)} mm`, `${mm(place.width_mm)} × ${mm(place.height_mm)} mm`]
        if (place.rotation_degrees) expected.push(`Frame rotation ${mm(place.rotation_degrees)}°`)
        if (place.image_quarter_turns) expected.push(`Image rotation ${90 * place.image_quarter_turns}°`)
        expected.push({ 'verified-idml-crop':'Verified IDML crop',
          'verified-native-crop':'Saved native crop with transparent padding',
          'verified-native-clipping':'Saved native clipping path with transparent holes',
          'unsupported-native-clipping':'Unsupported image clipping'
        }[use.fit] ?? 'Centered cover')
        geometry.textContent = expected.join(' · ')
        row.append(geometry)
      }
      return row
    }))
    const previous = field('page').value
    const selectedPages = new Set(report.uses.filter(use=>use.selected && use.selectable).map(use=>use.placement.page))
    field('page').replaceChildren(...pages.flatMap((page,index)=>selectedPages.has(page.id)
      ? [new Option(`Page ${index+1}`,page.id)] : []))
    if (selectedPages.has(previous)) field('page').value = previous
    if (report.proof) {
      field('proof-image').src = 'data:image/png;base64,' + report.proof.png
      field('proof-label').textContent = `Page ${pages.findIndex(page=>page.id===report.proof.page)+1} · staged selection`
      field('proof-view').hidden = false
    } else clearProof()
  }

  async function requestBatch(action) {
    const state = session
    if (!state || state.operation || !state.files.length || busy || drag) return
    const applying = action === 'apply'
    const proving = action === 'proof'
    if ((applying || proving) && (!state.review?.can_apply || state.review.revision !== doc.revision)) return
    const revision = doc.revision
    const uses = action === 'selected' ? [...state.selected] :
      applying || proving ? state.review.requested_uses ?? undefined : undefined
    const proofPage = proving ? field('page').value : undefined
    const plan = applying ? state.review.plan : undefined
    const count = state.review?.selected_uses ?? 0
    const controller = new AbortController()
    state.operation = action
    state.controller = controller
    if (!applying) state.review = undefined
    state.message = applying ? 'Saving the reviewed placements…' : proving ? 'Rendering the selected page…' : 'Checking file matches and placements…'
    sync()
    try {
      const files = await Promise.all(state.files.map(async file=>({name:file.name,data:await fileBase64(file)})))
      if (session !== state || revision !== doc.revision) throw Error('The publication changed. Preview again.')
      const operation = applying ? 'apply-publication-relink-batch' : 'preview-publication-relink-batch'
      const response = await fetch(`${state.prefix}/${operation}?revision=${revision}`, {
        method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({files,uses,plan,proof_page:proofPage}),signal:controller.signal,
      })
      if (response.status===409) await reloadState()
      const result = await jsonReply(response)
      if (session !== state) return
      if (applying) {
        state.review = undefined
        state.result = undefined
        state.selected.clear()
        clearProof()
        const remaining = result.artwork.filter(use=>use.status!=='resolved').length
        await reloadState()
        state.message = `${count} ${count===1?'placement saved':'placements saved'} · ${remaining} unresolved. Undo restores the batch.`
      } else if (result.revision === doc.revision) {
        state.result = result
        state.review = result
        state.selected = new Set(result.uses.filter(use=>use.selectable && (!uses || uses.includes(use.id))).map(use=>use.id))
        present(result)
        state.message = result.can_apply
          ? `${result.selected_uses} ready to apply · ${result.remaining_missing} will remain unresolved.`
          : result.diagnostic || (result.matched_uses
            ? 'Choose verified placements and review the selection. Other placements remain unresolved.'
            : 'No applicable batch. Review the file and placement statuses.')
      } else throw Error('The publication changed. Preview again.')
    } catch (error) {
      if (!controller.signal.aborted && session===state) {
        state.review=undefined
        state.message=error.message
      }
    } finally {
      if (session === state) {
        state.operation=undefined
        sync()
      }
    }
  }

  function mount() {
    const dialog=field('dialog')
    field('open').addEventListener('click',()=>{
      if (!available() || busy || drag || session) return
      const menu=$('#project-menu')
      if (menu.matches(':popover-open')) menu.hidePopover()
      session={prefix:projectPrefix,files:[],selected:new Set(),message:''}
      clearProof()
      field('files').value=''
      dialog.showModal()
      sync()
      field('files').focus()
    })
    field('files').addEventListener('change',event=>{
      if (!session) return
      const files=[...event.target.files]
      const valid=files.length<=12 && files.reduce((total,file)=>total+file.size,0)<=8*1024*1024
      session.result=undefined
      session.review=undefined
      session.selected.clear()
      session.files=valid?files:[]
      session.message=valid?'':'Choose up to 12 local files totaling 8 MiB.'
      clearProof()
      sync()
    })
    field('use-list').addEventListener('change',event=>{
      if (!session || event.target.type!=='checkbox') return
      if (event.target.checked) session.selected.add(event.target.value)
      else session.selected.delete(event.target.value)
      session.review=undefined
      session.message = session.selected.size>32 ? 'Choose up to 32 placements.'
        : `${session.selected.size} selected. Review these placements before applying.`
      clearProof()
      sync()
    })
    field('page').addEventListener('change',clearProof)
    field('preview').addEventListener('click',()=>requestBatch('all'))
    field('review').addEventListener('click',()=>requestBatch('selected'))
    field('proof').addEventListener('click',()=>requestBatch('proof'))
    field('form').addEventListener('submit',event=>{event.preventDefault();requestBatch('apply')})
    field('close').addEventListener('click',()=>dialog.close())
    dialog.addEventListener('cancel',event=>{if(session?.operation==='apply')event.preventDefault()})
    dialog.addEventListener('close',()=>{
      session?.controller?.abort()
      session=undefined
      focusControl($('[popovertarget="project-menu"]')) || focusControl($('#stage'))
    })
  }

  return {markup,mount,sync}
})()
