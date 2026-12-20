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
          <h3>Artwork placements</h3><ul id="publication-artwork-batch-use-list"></ul>
        </div>
        <div class="publication-actions">
          <button id="publication-artwork-batch-preview" type="button">Preview matches</button>
          <button id="publication-artwork-batch-apply" type="submit" class="cta">Apply reviewed matches</button>
        </div>
      </form>
    </dialog>`
  }

  function sync() {
    field('open').hidden = !available()
    const state = session
    if (!state) return
    if (state.prefix !== projectPrefix || !available()) {
      field('dialog').close()
      return
    }
    if (state.review && state.review.revision !== doc.revision) {
      state.review = undefined
      state.message = 'The publication changed. Preview your file selection again.'
    }
    field('files').disabled = Boolean(state.operation)
    field('preview').disabled = Boolean(state.operation) || !state.files.length
    field('apply').disabled = Boolean(state.operation) || !state.review?.can_apply
    field('close').disabled = state.operation === 'apply'
    field('results').hidden = !state.review
    field('status').textContent = state.message
  }

  const statusNames = {
    matched:'Ready', ambiguous:'Ambiguous', invalid:'Invalid', unused:'Unused', unverified:'Unverified placement',
    unmatched:'No matching file', resolved:'Already resolved', blocked:'Blocked',
  }

  function item(prefix, status, diagnostic) {
    const li = document.createElement('li')
    li.textContent = `${prefix} · ${statusNames[status] || status}`
    if (diagnostic) {
      const explanation = document.createElement('div')
      explanation.textContent = diagnostic
      li.append(explanation)
    }
    return li
  }

  function present(report) {
    const pages = doc.publication.pages
    field('file-list').replaceChildren(...report.files.map(file=>item(file.name,file.status,file.diagnostic)))
    field('use-list').replaceChildren(...report.uses.map(use=>{
      const page = pages.findIndex(page=>page.id===use.placement?.page)
      const title = `${use.name} (${use.id})` + (page === -1 ? '' : ` · Page ${page+1}`)
      return item(title,use.status,use.diagnostic)
    }))
  }

  async function requestBatch(applying) {
    const state = session
    if (!state || state.operation || !state.files.length || busy || drag) return
    if (applying && (!state.review?.can_apply || state.review.revision !== doc.revision)) return
    const revision = doc.revision
    const plan = applying ? state.review.plan : undefined
    const controller = new AbortController()
    state.operation = applying ? 'apply' : 'preview'
    state.controller = controller
    if (!applying) state.review = undefined
    state.message = applying ? 'Saving the reviewed placements…' : 'Checking file matches and placements…'
    sync()
    try {
      const files = await Promise.all(state.files.map(async file=>({name:file.name,data:await fileBase64(file)})))
      if (session !== state || revision !== doc.revision) throw Error('The publication changed. Preview again.')
      const operation = applying ? 'apply-publication-relink-batch' : 'preview-publication-relink-batch'
      const response = await fetch(`${state.prefix}/${operation}?revision=${revision}`, {
        method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({files,plan}),signal:controller.signal,
      })
      if (response.status===409) await reloadState()
      const result = await jsonReply(response)
      if (session !== state) return
      if (applying) {
        state.review = undefined
        state.files = []
        field('files').value = ''
        await reloadState()
        state.message = 'Artwork resolved. The placements were saved together.'
      } else if (result.revision === doc.revision) {
        state.review=result
        present(result)
        state.message=result.can_apply
          ? `${result.matched_uses} verified placements ready for review.`
          : result.diagnostic || 'No applicable batch. Review the file and placement statuses.'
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
      session={prefix:projectPrefix,files:[],message:''}
      field('files').value=''
      dialog.showModal()
      sync()
      field('files').focus()
    })
    field('files').addEventListener('change',event=>{
      if (!session) return
      const files=[...event.target.files]
      const valid=files.length<=12 && files.reduce((total,file)=>total+file.size,0)<=8*1024*1024
      session.review=undefined
      session.files=valid?files:[]
      session.message=valid?'':'Choose up to 12 local files totaling 8 MiB.'
      sync()
    })
    field('preview').addEventListener('click',()=>requestBatch(false))
    field('form').addEventListener('submit',event=>{event.preventDefault();requestBatch(true)})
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
