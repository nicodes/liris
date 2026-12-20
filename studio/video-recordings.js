/* global $, VideoProxies, doc, jsonReply, mode, projectPrefix, reloadState */
const VideoRecordings = (() => {
  const el = name => $('#video-recordings-' + name)
  let session
  let pending = false
  let preview = null
  let checked = null
  let rendered = ''
  let folder = ''

  function dialog() {
    return `<dialog id="video-recordings-dialog" aria-labelledby="video-recordings-title">
      <header class="video-track-heading">
        <h2 id="video-recordings-title">Recordings</h2>
        <form method="dialog"><button type="submit">Close</button></form>
      </header>
      <div class="video-recordings-grid">
        <section aria-labelledby="video-recordings-library-title">
          <h3 id="video-recordings-library-title">Linked sources</h3>
          <label for="video-recordings-source">Recording</label>
          <select id="video-recordings-source"></select>
          <p id="video-recordings-saved"></p>
          <div class="video-recordings-actions">
            <button type="button" data-recording-action="status">Check file</button>
            <button type="button" data-recording-action="remove">Remove link</button>
          </div>
          <p id="video-recordings-status" role="status"></p>
        </section>
        <section aria-labelledby="video-recordings-files-title">
          <h3 id="video-recordings-files-title">Source folder</h3>
          <div class="video-recordings-actions">
            <button type="button" data-recording-action="browse">Browse folder</button>
            <button type="button" data-recording-action="parent" hidden>Parent folder</button>
          </div>
          <p id="video-recordings-folder" hidden></p>
          <ul id="video-recordings-files" aria-label="Files and folders" hidden></ul>
          <label for="video-recordings-path">Path within the media root</label>
          <input id="video-recordings-path" type="text" maxlength="1024" autocomplete="off" spellcheck="false" placeholder="takes/camera.mp4">
          <details>
            <summary>Source ID</summary>
            <label for="video-recordings-attach-id">Custom ID (optional)</label>
            <input id="video-recordings-attach-id" type="text" maxlength="128" autocomplete="off" spellcheck="false">
          </details>
          <div class="video-recordings-actions">
            <button type="button" data-recording-action="probe">Probe file</button>
            <button type="button" data-recording-action="attach">Attach</button>
            <button type="button" data-recording-action="preview_relink">Preview relink</button>
            <button type="button" data-recording-action="relink">Relink</button>
          </div>
          <p id="video-recordings-probe" role="status"></p>
        </section>
      </div>
      ${VideoRecordingPreview.markup()}
      ${VideoProxies.details()}
      <p id="video-recordings-message" role="status"></p>
      <p id="video-recordings-error" role="alert" hidden></p>
    </dialog>`
  }

  const source = () => (doc?.recordings || []).find(item => item.id === el('source').value)
  const control = action => el('dialog').querySelector(`[data-recording-action="${action}"]`)
  const statusLabel = {
    available:'Available', missing:'File missing', changed:'File contents changed',
    unsafe:'File is unreadable or outside the allowed paths',
  }

  function describe(item) {
    if (!item) return ''
    const duration = Math.floor(item.duration_us / 1000000)
    const minutes = Math.floor(duration / 60)
    const clock = `${Math.floor(minutes / 60)}:${String(minutes % 60).padStart(2,'0')}:${String(duration % 60).padStart(2,'0')}`
    const fps = Number((item.fps.numerator / item.fps.denominator).toFixed(3))
    return `${clock} · ${item.width} × ${item.height} · ${fps} fps avg${item.rotation ? ` · ${item.rotation}°` : ''}${item.audio ? ` · ${item.audio.channels} ch, ${item.audio.sample_rate} Hz` : ''}`
  }

  function showMetadata(element, item) {
    element.textContent = describe(item)
    if (item) element.title = `Exact average frame rate ${item.fps.numerator}/${item.fps.denominator} fps`
    else element.removeAttribute('title')
  }

  function sync() {
    if (!el('dialog')?.open || !session) return
    if (session.prefix !== projectPrefix || mode !== 'video') {
      el('dialog').close()
      return
    }
    const items = doc?.recordings || []
    const signature = JSON.stringify(items.map(item => [item.id, item.path]))
    const select = el('source')
    if (signature !== rendered) {
      const old = select.value
      select.replaceChildren(...items.map(item => new Option(item.path, item.id)))
      if (items.some(item => item.id === old)) select.value = old
      if (!items.length) select.replaceChildren(new Option('No linked recordings',''))
      rendered = signature
    }
    const item = source()
    VideoProxies.sync(projectPrefix, doc.revision, item?.id)
    const path = el('path').value
    showMetadata(el('saved'), item)
    el('status').textContent = checked?.source.id === item?.id && checked?.revision === doc.revision
      ? statusLabel[checked.status] : ''
    select.disabled = pending || !items.length
    el('path').disabled = pending
    el('attach-id').disabled = pending
    control('browse').disabled = pending
    control('parent').disabled = pending
    for (const button of el('files').querySelectorAll('button')) button.disabled = pending
    for (const action of ['probe','attach','preview_relink','relink']) control(action).disabled = pending || !path
    for (const action of ['status','remove']) control(action).disabled = pending || !item
    for (const action of ['preview_relink','relink']) control(action).disabled ||= !item
    // The relink confirmation applies only to the candidate just checked at this revision.
    if (preview?.revision !== doc.revision || preview?.preview.id !== item?.id
        || preview?.preview.candidate_path !== path || !preview?.preview.can_relink) {
      control('relink').disabled = true
    }
    el('dialog').setAttribute('aria-busy', String(pending))
    VideoRecordingPreview.sync(item ? {prefix:session.prefix,id:item.id,revision:doc.revision} : null)
  }

  function showFolder(data) {
    folder = data.path
    el('folder').textContent = folder || 'Media root'
    el('folder').hidden = false
    control('parent').hidden = !folder
    const list = el('files')
    list.replaceChildren(...data.entries.map(entry => {
      const row = document.createElement('li')
      const button = document.createElement('button')
      button.type = 'button'
      button.textContent = entry.name + (entry.directory ? '/' : '')
      button.addEventListener('click', () => {
        if (entry.directory) request('browse', entry.path)
        else {
          el('path').value = entry.path
          el('path').dispatchEvent(new Event('input'))
          el('path').focus()
        }
      })
      row.append(button)
      return row
    }))
    list.hidden = !data.entries.length
    if (!data.entries.length) el('message').textContent = 'No MOV or MP4 files or folders here.'
  }

  async function request(action, requestedPath) {
    if (!session || pending) return
    const context = session
    const revision = doc.revision
    const id = source()?.id
    const path = requestedPath ?? el('path').value
    const mutation = ['attach','relink','remove'].includes(action)
    const customId = el('attach-id').value || undefined
    const inputs = {
      browse:{path}, probe:{path}, attach:{path,id:customId}, status:{id},
      preview_relink:{id,path}, relink:{id,path}, remove:{id},
    }
    pending = true
    el('message').textContent = 'Working…'
    el('error').hidden = true
    sync()
    try {
      const response = await fetch(`${context.prefix}/recordings?revision=${revision}`, {
        method:'POST', headers:{'Content-Type':'application/json'},
        body:JSON.stringify({action,...inputs[action]}),
      })
      if (response.status === 409 && context === session) await reloadState().catch(() => {})
      const data = await jsonReply(response)
      if (mutation && context.prefix === projectPrefix) await reloadState()
      if (context !== session) return
      el('message').textContent = ''
      if (action === 'browse') showFolder(data)
      if (action === 'probe') showMetadata(el('probe'), data.source)
      if (action === 'status') checked = data
      if (action === 'preview_relink') {
        showMetadata(el('probe'), null)
        preview = data
        el('probe').textContent = data.preview.can_relink ? 'Identical recording. Ready to relink.'
          : data.preview.status === 'available' ? 'This path is already linked.' : statusLabel[data.preview.status]
      }
      if (mutation) {
        if (action === 'attach') el('attach-id').value = ''
        preview = null
        checked = null
        showMetadata(el('probe'), null)
        el('message').textContent = {attach:'Recording linked.', relink:'Recording relinked.', remove:'Link removed.'}[action]
      }
    } catch (error) {
      if (context !== session) return
      el('message').textContent = ''
      el('error').textContent = error.message
      el('error').hidden = false
    } finally {
      pending = false
      sync()
    }
  }

  function mount() {
    VideoRecordingPreview.mount()
    VideoProxies.mount()
    const open = event => {
      session = {prefix:projectPrefix, opener:event.currentTarget}
      folder = ''
      rendered = ''
      preview = null
      checked = null
      el('path').value = ''
      el('attach-id').value = ''
      el('attach-id').closest('details').open = false
      el('files').hidden = true
      el('folder').hidden = true
      control('parent').hidden = true
      el('message').textContent = ''
      showMetadata(el('probe'), null)
      el('error').hidden = true
      el('dialog').showModal()
      sync()
    }
    for (const button of document.querySelectorAll('[data-open-recordings]')) button.addEventListener('click', open)
    el('dialog').addEventListener('close', () => {
      session?.opener.focus()
      session = null
      VideoRecordingPreview.sync(null)
    })
    el('dialog').addEventListener('click', event => {
      const action = event.target.closest('[data-recording-action]')?.dataset.recordingAction
      if (!action) return
      if (action === 'browse') request(action, folder)
      else if (action === 'parent') request('browse', folder.split('/').slice(0, -1).join('/'))
      else request(action)
    })
    el('source').addEventListener('change', sync)
    el('path').addEventListener('input', () => {
      preview = null
      showMetadata(el('probe'), null)
      sync()
    })
  }

  return {dialog,mount,sync}
})()
