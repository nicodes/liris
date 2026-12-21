/* global $, request, reloadState, projectPrefix, focusControl, doc, busy, importing, drag, jsonReply, saveDownload */
const RevisionReviewStudio = (() => {
  const element = name => $('#revision-'+name)
  let active
  const escape = value => String(value).replaceAll('_',' ')
  const node = (tag, text) => Object.assign(document.createElement(tag), {textContent:text})
  const option = (value, text) => Object.assign(node('option',text), {value})

  function markup() {
    return `<dialog id="revision-review" aria-labelledby="revision-title">
      <header><h2 id="revision-title" tabindex="-1">Revision history</h2><button id="revision-close" type="button">Close</button></header>
      <div class="revision-pair">
        <label>Before<select id="revision-from"></select></label>
        <label>After<select id="revision-to"></select></label>
      </div>
      <div class="revision-controls">
        <button id="revision-compare" type="button">Compare</button>
        <button id="revision-refresh" type="button">Refresh history</button>
      </div>
      <p id="revision-status" role="status"></p>
      <p id="revision-error" role="alert"></p>
      <section aria-labelledby="revision-jump-heading">
        <h3 id="revision-jump-heading">Jump to a saved revision</h3>
        <div class="revision-controls">
          <label>Saved revision<select id="revision-jump-target"></select></label>
          <button id="revision-jump-preview" type="button">Preview jump</button>
        </div>
        <div id="revision-jump-result" hidden>
          <p id="revision-jump-summary" role="status"></p>
          <ul id="revision-jump-changes"></ul>
          <button id="revision-jump-apply" type="button">Jump to revision</button>
        </div>
      </section>
      <section id="revision-copy" aria-labelledby="revision-copy-heading">
        <h3 id="revision-copy-heading">Copy a saved revision</h3>
        <p>Download an editable project at revision zero. It includes the selected revision’s hidden layers. History, review notes and sync settings stay with the original.</p>
        <div class="revision-controls">
          <label>Revision to copy<select id="revision-copy-target"></select></label>
          <button id="revision-copy-preview" type="button">Preview artwork</button>
          <button id="revision-copy-download" type="button">Download editable copy</button>
        </div>
        <figure><img id="revision-copy-image" alt="Artwork in the saved revision" hidden></figure>
      </section>
      <section id="revision-result" hidden>
        <div class="revision-pair">
          <figure><figcaption id="revision-before-title"></figcaption><img id="revision-before" alt="Before artwork" hidden><p id="revision-before-error"></p></figure>
          <figure><figcaption id="revision-after-title"></figcaption><img id="revision-after" alt="After artwork" hidden><p id="revision-after-error"></p></figure>
        </div>
        <p id="revision-summary"></p>
        <div id="revision-details" hidden>
          <label>Changed layer<select id="revision-layer"></select></label>
          <ul id="revision-fields"></ul>
          <ul id="revision-comments" aria-label="Local revision comments"></ul>
          <form id="revision-note">
            <label>Local comment<textarea id="revision-text" rows="2" maxlength="512" required></textarea></label>
            <button id="revision-save" type="submit">Save comment</button>
          </form>
          <button id="revision-revert" type="button">Revert layer change…</button>
          <p id="revision-revert-info"></p>
        </div>
      </section>
    </dialog>`
  }

  function clearPreviews(session) {
    for (const url of session.urls) URL.revokeObjectURL(url)
    session.urls = []
    for (const side of ['before','after']) {
      const preview = element(side)
      preview.removeAttribute('src')
      preview.hidden = true
      element(side+'-error').textContent = ''
    }
  }

  function target() {
    if (!active?.result || element('details').hidden) return null
    const layer = active.result.layers.find(layer=>layer.id===element('layer').value)
    if (!layer) return null
    return {from:active.result.from,to:active.result.to,layer:layer.id}
  }

  function key(target) {
    return target && JSON.stringify([target.from,target.to,target.layer])
  }

  function stale() {
    return Boolean(active && active.revision !== doc.revision)
  }

  function sync() {
    if (!active) return
    const pending = active.reading || active.writing
    const selected = target()
    const validPair = element('from').selectedIndex >= 0
      && element('from').selectedIndex < element('to').selectedIndex
    element('compare').disabled = pending || stale() || !validPair
    const jumpTarget = element('jump-target')
    jumpTarget.disabled = pending || active.history.length < 2
    element('jump-preview').disabled = pending || stale() || !jumpTarget.value
    element('jump-apply').disabled = pending || stale() || !active.jump || busy || importing || drag
    if (stale() && active.jump) clearJump(active)
    const copy = element('copy-target')
    copy.disabled = pending || active.prefix !== projectPrefix || !active.history.length
    for (const name of ['copy-preview','copy-download']) {
      element(name).disabled = copy.disabled || stale() || !copy.value
    }
    if (stale() && active.copyUrl) clearCopy(active)
    element('refresh').disabled = active.writing
    element('close').disabled = active.writing
    for (const name of ['from','to','layer']) element(name).disabled = pending || active.history.length < 2
    const permitted = Boolean(!pending && !stale() && selected && !busy && !importing && !drag)
    element('save').disabled = !permitted || !element('text').value.trim()
    element('revert').disabled = !permitted || !active.result?.layers.find(layer=>layer.id===selected?.layer)?.revertible
    element('revert-info').textContent = !selected ? '' : stale() ? 'The project changed. Refresh history before editing.' :
      active.result.layers.find(layer=>layer.id===selected.layer)?.revertible ? '' :
      'This change is unavailable for selective revert.'
    if (stale() && !pending) element('status').textContent = 'The project changed. Refresh history to review the saved revisions.'
  }

  function clearCopy(session) {
    if (session.copyUrl) URL.revokeObjectURL(session.copyUrl)
    session.copyUrl = null
    element('copy-image').hidden = true
    element('copy-image').removeAttribute('src')
  }

  async function copyRevision(download) {
    const session = active
    const control = element(download ? 'copy-download' : 'copy-preview')
    if (!session || control.disabled || projectPrefix !== session.prefix) return
    const saved = element('copy-target').value
    const controller = startRead(session)
    if (!download) clearCopy(session)
    element('status').textContent = download ? 'Preparing the editable copy…' : 'Rendering saved artwork…'
    try {
      const query = new URLSearchParams({revision:session.revision,saved})
      const endpoint = download ? 'revision-copy.json' : 'revision-preview.png'
      const response = await fetch(`${session.prefix}/${endpoint}?${query}`,{signal:controller.signal})
      if (response.status === 409 && active === session) {
        await refresh()
        if (active === session) element('status').textContent = 'The project changed. Review the revision before copying again.'
        return
      }
      if (!response.ok) await jsonReply(response)
      const blob = await response.blob()
      if (active !== session || controller.signal.aborted || projectPrefix !== session.prefix || stale()) return
      if (blob.type.split(';')[0] !== (download ? 'application/json' : 'image/png')) throw Error('Studio returned an unexpected file format.')
      if (download) {
        saveDownload(blob,`revision-${saved}-copy.json`)
      } else {
        session.copyUrl = URL.createObjectURL(blob)
        element('copy-image').src = session.copyUrl
        element('copy-image').hidden = false
      }
      element('status').textContent = download ? `Editable copy of revision ${saved} downloaded.` : `Artwork at revision ${saved}.`
    } catch (error) {
      if (active === session && !controller.signal.aborted) {
        element('status').textContent = ''
        element('error').textContent = error.message
      }
    } finally {
      if (active === session && controller === session.controller) {
        session.reading = false
        sync()
      }
    }
  }

  function clearJump(session) {
    session.jump = null
    element('jump-result').hidden = true
  }

  async function previewJump() {
    const session = active
    if (!session || element('jump-preview').disabled) return
    const controller = startRead(session)
    const saved = element('jump-target').value
    clearJump(session)
    element('status').textContent = 'Reviewing the history jump…'
    try {
      const query = new URLSearchParams({revision:session.revision,saved})
      const response = await fetch(`${session.prefix}/preview-revision-jump?${query}`,{signal:controller.signal})
      if (response.status===409) {
        if (active===session && projectPrefix===session.prefix) {
          session.reading=false
          await refresh()
          if (active===session) element('status').textContent='The project changed. Review a new jump preview.'
        }
        return
      }
      const result = await jsonReply(response)
      if (active!==session || controller.signal.aborted || projectPrefix!==session.prefix || stale()) return
      session.jump = result
      const count = result.layers.length + result.omitted_layers
      element('jump-summary').textContent = `Revision ${result.from} → ${result.to} · ${result.steps} ${result.direction==='undo'?'Undo':'Redo'} ${result.steps===1?'step':'steps'}. You can return through history until you make a new edit.`
      const changes = [
        ...result.document_fields.map(escape),
        ...result.layers.slice(0,12).map(layer=>`${layer.name} · ${layer.change}`),
        ...(count>12 ? [`${count-12} more changed layers`] : []),
        ...(result.unidentified_steps ? [`${result.unidentified_steps} legacy entries without saved IDs along this path`] : []),
      ]
      element('jump-changes').replaceChildren(...(changes.length ? changes : ['No saved content differences.']).map(text=>node('li',text)))
      element('jump-result').hidden = false
      element('status').textContent = ''
    } catch (error) {
      if (active===session && !controller.signal.aborted) {
        element('status').textContent = ''
        element('error').textContent = error.message
      }
    } finally {
      if (active===session && session.controller===controller) {
        session.reading = false
        sync()
      }
    }
  }

  async function applyJump() {
    sync()
    const session = active
    if (!session || element('jump-apply').disabled || projectPrefix!==session.prefix) return
    const preview = session.jump
    session.writing = true
    element('error').textContent = ''
    sync()
    try {
      const response = await fetch(session.prefix+'/jump-revision',{
        method:'POST',headers:{'Content-Type':'application/json'},
        body:JSON.stringify({revision:preview.revision,saved:preview.to}),
      })
      if (active!==session || projectPrefix!==session.prefix) return
      if (response.status===409) {
        clearJump(session)
        session.writing = false
        await refresh()
        if (active===session) element('status').textContent = 'The project changed. Review a new jump preview.'
        return
      }
      const result = await jsonReply(response)
      if (active!==session || projectPrefix!==session.prefix) return
      session.writing = false
      await refresh()
      if (active===session && !element('error').textContent) {
        element('status').textContent = `Revision ${result.current} is current. Select another saved revision to return.`
        focusControl(element('jump-target'))
      }
    } catch (error) {
      if (active===session) element('error').textContent = error.message
    } finally {
      if (active===session) {
        session.writing = false
        sync()
      }
    }
  }

  function showLayer() {
    const selected = target()
    const layer = active?.result?.layers.find(layer=>layer.id===selected?.layer)
    element('text').value = active.drafts.get(key(selected)) ?? ''
    const value = input => typeof input === 'string' ? input : JSON.stringify(input)
    element('fields').replaceChildren(...(layer?.fields ?? []).map(field => node('li',
      Object.hasOwn(field,'before') || Object.hasOwn(field,'after')
        ? `${escape(field.field)} · ${value(field.before) ?? '—'} → ${value(field.after) ?? '—'}`
        : escape(field.field)
    )))
    element('comments').replaceChildren(...(active.result?.comments ?? []).filter(comment=>comment.target.layer===layer?.id)
      .map(comment=>node('li',comment.text)))
    sync()
  }

  function showComparison(result, preferred) {
    element('result').hidden = false
    element('before-title').textContent = 'Before · Revision ' + result.from
    element('after-title').textContent = 'After · Revision ' + result.to
    const count = result.layers.length + result.omitted_layers
    element('summary').textContent = [
      `${count} changed ${count===1 ? 'layer' : 'layers'}`,
      result.omitted_layers ? `${result.omitted_layers} omitted from this list` : '',
      result.document_fields.length ? 'Project changes · ' + result.document_fields.map(escape).join(', ') : '',
    ].filter(Boolean).join(' · ')
    element('details').hidden = !result.layers.length
    const select = element('layer')
    select.replaceChildren(...result.layers.map(layer => option(layer.id,`${layer.name} · ${layer.change}`)))
    if (result.layers.some(layer=>layer.id===preferred)) select.value = preferred
    showLayer()
  }

  function startRead(session) {
    session.controller?.abort()
    session.controller = new AbortController()
    session.reading = true
    element('error').textContent = ''
    sync()
    return session.controller
  }

  async function preview(session, controller, id, side) {
    try {
      const query = new URLSearchParams({revision:session.revision,saved:id})
      const response = await fetch(`${projectPrefix}/revision-preview.png?${query}`,{signal:controller.signal})
      if (!response.ok) await jsonReply(response)
      const image = await response.blob()
      if (image.type !== 'image/png') throw Error('Studio returned an invalid preview.')
      if (active!==session || controller.signal.aborted) return
      const url = URL.createObjectURL(image)
      session.urls.push(url)
      element(side).src = url
      element(side).hidden = false
    } catch (error) {
      if (active===session && !controller.signal.aborted) element(side+'-error').textContent = error.message
    }
  }

  async function compare(preferred) {
    const session = active
    if (!session || session.writing || element('compare').disabled) return
    const controller = startRead(session)
    const from = element('from').value, to = element('to').value
    clearPreviews(session)
    session.result = null
    element('result').hidden = true
    element('status').textContent = 'Comparing revisions…'
    try {
      const query = new URLSearchParams({revision:session.revision,from,to})
      const result = await request(`${projectPrefix}/revision-diff?${query}`,{signal:controller.signal})
      if (active!==session || controller.signal.aborted) return
      session.result = result
      showComparison(result,preferred)
      await preview(session,controller,from,'before')
      if (!controller.signal.aborted) await preview(session,controller,to,'after')
      if (active===session && !controller.signal.aborted) element('status').textContent = ''
    } catch (error) {
      if (active===session && !controller.signal.aborted) {
        element('status').textContent = ''
        element('error').textContent = error.message
      }
    } finally {
      if (active===session && session.controller===controller) {
        session.reading = false
        sync()
      }
    }
  }

  async function refresh({comparePair=false, refreshState=true}={}) {
    const session = active
    if (!session || session.writing || session.prefix!==projectPrefix) return
    const previous = [element('from').value,element('to').value,element('layer').value]
    const previousJump = element('jump-target').value
    const previousCopy = element('copy-target').value
    clearCopy(session)
    clearJump(session)
    const controller = startRead(session)
    element('status').textContent = 'Loading history…'
    try {
      if (refreshState) await reloadState()
      if (active!==session || controller.signal.aborted || session.prefix!==projectPrefix) return
      if (!Number.isSafeInteger(doc.revision)) throw Error('This revision number requires the CLI.')
      session.revision = doc.revision
      const result = await request(`${projectPrefix}/revision-history?revision=${session.revision}`,{signal:controller.signal})
      if (active!==session || controller.signal.aborted || session.prefix!==projectPrefix) return
      if (result.entries.some(entry=>!Number.isSafeInteger(entry.id))) {
        throw Error('These saved revision numbers require the CLI.')
      }
      session.history = result.entries
      session.result = null
      element('result').hidden = true
      clearPreviews(session)
      const entries = result.entries
      for (const name of ['from','to']) element(name).replaceChildren(...entries.map(entry=>
        option(entry.id,`Revision ${entry.id}${entry.location==='current' ? ' · Current' : entry.location==='redo' ? ' · Redo' : ''}`)))
      const copies = element('copy-target')
      copies.replaceChildren(...entries.map(entry=>option(entry.id,
        `Revision ${entry.id} · ${entry.location==='current'?'Current':entry.location==='redo'?'Redo':'Undo'}`)))
      copies.value = entries.some(entry=>String(entry.id)===previousCopy) ? previousCopy : String(result.current)
      const choices = entries.filter(entry=>entry.location!=='current')
      element('jump-target').replaceChildren(...choices.map(entry=>
        option(entry.id,`Revision ${entry.id} · ${entry.location==='redo'?'Redo':'Undo'}`)))
      if (choices.some(entry=>String(entry.id)===previousJump)) element('jump-target').value = previousJump
      const first = entries.findIndex(entry=>String(entry.id)===previous[0])
      const second = entries.findIndex(entry=>String(entry.id)===previous[1])
      const now = entries.findIndex(entry=>entry.id===result.current)
      const after = Math.max(1,now)
      element('from').selectedIndex = first>=0 && second>first ? first : Math.max(0,after-1)
      element('to').selectedIndex = first>=0 && second>first ? second : Math.min(after,entries.length-1)
      element('status').textContent = entries.length < 2 ? 'Save another edit to compare two revisions.' :
        result.unidentified ? `${result.unidentified} older entries have no saved revision ID.` : ''
      session.reading = false
      sync()
      if (comparePair && !element('compare').disabled) await compare(previous[2])
    } catch (error) {
      if (active===session && !controller.signal.aborted) {
        element('status').textContent = ''
        element('error').textContent = error.message
      }
    } finally {
      if (active===session && session.controller===controller) {
        session.reading = false
        sync()
      }
    }
  }

  async function mutate(comment) {
    sync()
    const session = active
    if (!session || element(comment?'save':'revert').disabled) return
    const selected = target()
    if (!comment && !window.confirm('Revert the selected layer change? You can undo this edit.')) return
    session.writing = true
    element('error').textContent = ''
    sync()
    try {
      const text = element('text').value.trim()
      await request(projectPrefix+(comment?'/revision-comment':'/revert-revision-layer'),{
        method:'POST', headers:{'Content-Type':'application/json'},
        body:JSON.stringify({revision:session.revision,target:selected,...(comment?{text}:{})}),
      })
      if (comment) session.drafts.delete(key(selected))
      session.writing = false
      await refresh({comparePair:true})
      if (active===session && !element('error').textContent) element('status').textContent =
        comment ? 'Comment saved locally.' : 'Layer change reverted.'
    } catch (error) {
      element('error').textContent = error.message
    } finally {
      if (active===session) {
        session.writing = false
        sync()
      }
    }
  }

  function mount() {
    const dialog = element('review')
    element('close').addEventListener('click',()=>dialog.close())
    element('compare').addEventListener('click',()=>compare())
    element('jump-preview').addEventListener('click',previewJump)
    element('copy-target').addEventListener('change',()=>{
      clearCopy(active)
      element('status').textContent = ''
      element('error').textContent = ''
      sync()
    })
    element('copy-preview').addEventListener('click',()=>copyRevision(false))
    element('copy-download').addEventListener('click',()=>copyRevision(true))
    element('jump-apply').addEventListener('click',applyJump)
    element('jump-target').addEventListener('change',()=>{clearJump(active);sync()})
    element('refresh').addEventListener('click',()=>refresh())
    for (const name of ['from','to']) element(name).addEventListener('change',()=>{
      active.result = null
      element('result').hidden = true
      clearPreviews(active)
      sync()
    })
    element('layer').addEventListener('change',showLayer)
    element('text').addEventListener('input',()=>{
      active.drafts.set(key(target()),element('text').value)
      sync()
    })
    element('note').addEventListener('submit',event=>{event.preventDefault();mutate(true)})
    element('revert').addEventListener('click',()=>mutate(false))
    dialog.addEventListener('cancel',event=>{if (active?.writing) event.preventDefault()})
    dialog.addEventListener('close',()=>{
      if (!active) return
      active.controller?.abort()
      clearPreviews(active)
      clearCopy(active)
      active = null
      focusControl($('.project-name'))
    })
  }

  function open() {
    if (active || busy || importing || drag) return
    const menu = $('#project-menu')
    if (menu.matches(':popover-open')) menu.hidePopover()
    active = {prefix:projectPrefix,revision:doc.revision,history:[],urls:[],drafts:new Map()}
    clearJump(active)
    for (const name of ['from','to','copy-target']) element(name).replaceChildren()
    element('result').hidden = true
    element('review').showModal()
    focusControl(element('title'))
    refresh({refreshState:false})
  }

  return {markup,mount,open,sync}
})()

const ProjectVersionsStudio = (() => {
  const element = name => $('#project-version-' + name)
  let active

  function markup() {
    return `<dialog id="project-version-dialog" aria-labelledby="project-version-heading">
      <header><h2 id="project-version-heading" tabindex="-1">Named versions</h2>
        <button id="project-version-close" type="button">Close</button></header>
      <p class="muted">Copies of this project file include its named versions. Sync and shared transfer keep named versions local.</p>
      <form id="project-version-create">
        <label for="project-version-new-name">New version name</label>
        <input id="project-version-new-name" type="text" maxlength="160" required>
        <button id="project-version-add" type="submit">Save current version</button>
      </form>
      <section id="project-version-saved" hidden>
        <label for="project-version-list">Saved version</label>
        <select id="project-version-list"></select>
        <p id="project-version-info" class="muted"></p>
        <form id="project-version-rename">
          <label for="project-version-name">Version name</label>
          <input id="project-version-name" type="text" maxlength="160" required>
          <button id="project-version-rename-button" type="submit">Rename</button>
        </form>
        <div class="project-version-actions">
          <button id="project-version-restore" type="button">Restore…</button>
          <button id="project-version-replace" type="button">Replace with current…</button>
          <button id="project-version-delete" type="button">Delete…</button>
        </div>
      </section>
      <div class="project-version-actions">
        <button id="project-version-refresh" type="button">Refresh versions</button>
        <p id="project-version-status" role="status"></p>
      </div>
      <p id="project-version-error" role="alert"></p>
    </dialog>`
  }

  function surface() {
    return active && active.prefix === projectPrefix && active.dialog.open
  }

  function selected() {
    return active?.versions.find(version => version.id === element('list').value)
  }

  function sync() {
    if (!active) return
    const stale = active.prefix !== projectPrefix || active.revision !== doc.revision
    const enabled = !stale && !active.work && !busy && !importing && !drag
    const version = selected()
    element('add').disabled = !enabled || active.versions.length >= active.limit
    element('list').disabled = Boolean(active.work)
    element('close').disabled = active.work === 'write'
    element('refresh').disabled = Boolean(active.work) || active.prefix !== projectPrefix
    for (const id of ['rename-button','restore','replace','delete']) {
      element(id).disabled = !enabled || !version
    }
    element('status').textContent = stale && !active.work
      ? 'The project changed. Refresh versions before editing.'
      : active.message
  }

  function selectVersion() {
    const version = selected()
    element('name').value = version?.name ?? ''
    element('info').textContent = version ? `Captured at revision ${version.captured_revision} · ID ${version.id}` : ''
    sync()
  }

  async function refresh(preferred, message) {
    const session = active
    if (!surface() || session.work) return
    const revision = doc.revision
    const controller = new AbortController()
    session.controller = controller
    session.work = 'read'
    session.message = 'Loading versions…'
    element('error').textContent = ''
    sync()
    try {
      const data = await request(session.prefix + '/project-versions?' + new URLSearchParams({revision}), {signal:controller.signal})
      if (active !== session || !surface() || doc.revision !== revision) return
      session.revision = revision
      session.versions = data.versions
      session.limit = data.limit
      element('saved').hidden = !data.versions.length
      element('list').replaceChildren(...data.versions.map(version => new Option(version.name, version.id)))
      if (data.versions.some(version => version.id === preferred)) element('list').value = preferred
      selectVersion()
      session.message = message ?? (data.versions.length
        ? `${data.versions.length} of ${data.limit} version slots used`
        : 'No named versions yet.')
    } catch (error) {
      if (active === session && !controller.signal.aborted) element('error').textContent = error.message
    } finally {
      if (active === session) {
        session.work = undefined
        if (session.message === 'Loading versions…') session.message = ''
        sync()
      }
    }
  }

  function open() {
    if (!doc || active || busy || importing || drag) return
    const dialog = element('dialog')
    active = {dialog,prefix:projectPrefix,revision:doc.revision,versions:[],limit:0,message:''}
    element('saved').hidden = true
    element('new-name').value = ''
    $('#project-menu').hidePopover()
    dialog.showModal()
    element('heading').focus()
    refresh()
  }

  async function save(action) {
    const session = active, version = selected()
    if (!surface() || session.work || session.revision !== doc.revision || busy || importing || drag) return
    if (action !== 'create' && !version) return
    const id = action === 'create' ? 'v-' + crypto.randomUUID() : version.id
    const edit = {action,id}
    if (action === 'create' || action === 'rename') {
      edit.name = element(action === 'create' ? 'new-name' : 'name').value.trim()
      if (!edit.name) return
    }
    const questions = {
      restore: 'Restore this version as a new edit and clear Redo? Undo will return to the current artwork.',
      replace: 'Replace the saved contents of this named version with the current artwork?',
      delete: 'Delete this named version from the project file?'
    }
    if (questions[action] && !window.confirm(questions[action])) return
    if (action === 'replace' || action === 'delete') edit.confirm = true
    session.work = 'write'
    session.message = 'Saving…'
    element('error').textContent = ''
    sync()
    let saved = false
    try {
      await request(session.prefix + '/project-version', {
        method:'POST',headers:{'Content-Type':'application/json'},
        body: JSON.stringify({revision:session.revision,edit})
      })
      saved = true
      if (action === 'create') element('new-name').value = ''
    } catch (error) {
      if (active === session) element('error').textContent = error.message
    }
    try {
      await reloadState()
    } catch (error) {
      if (active === session) element('error').textContent = error.message
    }
    if (active !== session) return
    session.work = undefined
    session.message = ''
    if (saved) {
      const status = {create:'Version saved.',rename:'Version renamed.',replace:'Version replaced.',
        delete:'Version deleted.',restore:'Version restored. Undo returns to the previous artwork.'}
      await refresh(id,status[action])
    }
    sync()
  }

  function mount() {
    const dialog = element('dialog')
    element('close').addEventListener('click', () => dialog.close())
    dialog.addEventListener('cancel', event => { if (active?.work === 'write') event.preventDefault() })
    dialog.addEventListener('close', () => {
      active?.controller?.abort()
      active = undefined
      focusControl($('.project-name'))
    })
    element('list').addEventListener('change', selectVersion)
    element('refresh').addEventListener('click', () => refresh(selected()?.id))
    for (const action of ['delete','replace','restore']) element(action).addEventListener('click', () => save(action))
    for (const action of ['create','rename']) element(action).addEventListener('submit', event => {
      event.preventDefault()
      save(action)
    })
  }

  return {markup,mount,open,sync}
})()
