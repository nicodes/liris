/* global $, request, reloadState, projectPrefix, focusControl, doc, busy, importing, drag, jsonReply */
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
    if (!session || session.writing) return
    const previous = [element('from').value,element('to').value,element('layer').value]
    const controller = startRead(session)
    element('status').textContent = 'Loading history…'
    try {
      if (refreshState) await reloadState()
      if (active!==session || controller.signal.aborted) return
      if (!Number.isSafeInteger(doc.revision)) throw Error('This revision number requires the CLI.')
      session.revision = doc.revision
      const result = await request(`${projectPrefix}/revision-history?revision=${session.revision}`,{signal:controller.signal})
      if (active!==session || controller.signal.aborted) return
      session.history = result.entries
      session.result = null
      element('result').hidden = true
      clearPreviews(session)
      const entries = result.entries
      for (const name of ['from','to']) element(name).replaceChildren(...entries.map(entry=>
        option(entry.id,`Revision ${entry.id}${entry.location==='current' ? ' · Current' : entry.location==='redo' ? ' · Redo' : ''}`)))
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
      active = null
      focusControl($('.project-name'))
    })
  }

  function open() {
    if (active || busy || importing || drag) return
    const menu = $('#project-menu')
    if (menu.matches(':popover-open')) menu.hidePopover()
    active = {revision:doc.revision,history:[],urls:[],drafts:new Map()}
    for (const name of ['from','to']) element(name).replaceChildren()
    element('result').hidden = true
    element('review').showModal()
    focusControl(element('title'))
    refresh({refreshState:false})
  }

  return {markup,mount,open,sync}
})()
