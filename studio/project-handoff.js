/* global $, doc, focusControl, jsonReply, project, projectPrefix, reloadState */
const ProjectHandoffStudio = (() => {
  const limit = 8192
  const field = name => $('#project-handoff-' + name)
  const encoder = new TextEncoder()
  let session, memoryDraft

  function markup() {
    return `<dialog id="project-handoff-dialog" aria-labelledby="project-handoff-title">
      <header><h2 id="project-handoff-title">Project handoff note</h2>
      <button type="button" id="project-handoff-close">Close</button></header>
      <p id="project-handoff-scope">Stored locally in this project. Maximum 8 KiB.</p>
      <form id="project-handoff-form">
        <label for="project-handoff-text">Note for the next person or agent</label>
        <textarea id="project-handoff-text" rows="8" aria-describedby="project-handoff-scope project-handoff-size"></textarea>
        <output id="project-handoff-size" for="project-handoff-text"></output>
        <section id="project-handoff-conflict" hidden aria-labelledby="project-handoff-conflict-title">
          <h3 id="project-handoff-conflict-title">The saved note changed</h3>
          <pre id="project-handoff-latest"></pre>
          <div class="project-handoff-actions">
            <button type="button" id="project-handoff-use-latest">Use saved note</button>
            <button type="button" id="project-handoff-retain">Keep my draft</button>
          </div>
        </section>
        <p id="project-handoff-status" role="status"></p>
        <div class="project-handoff-actions">
          <button type="button" id="project-handoff-reload" hidden>Reload saved note</button>
          <button type="button" id="project-handoff-clear">Clear saved note</button>
          <button type="submit" id="project-handoff-save" class="cta" aria-keyshortcuts="Control+Enter Meta+Enter">Save note</button>
        </div>
      </form>
    </dialog>`
  }

  const storageKey = () => 'liris-handoff-draft:' + (project?.project || projectPrefix || project?.filename || '/')
  const active = s => session === s && field('dialog').open
  const status = text => { field('status').textContent = text }
  const size = () => encoder.encode(field('text').value).length

  function loadDraft() {
    try {
      const draft = JSON.parse(sessionStorage.getItem(storageKey()))
      if (draft && typeof draft.text === 'string' && typeof draft.saved === 'string') return draft
    } catch {}
    return memoryDraft
  }

  function keepDraft() {
    const s = session
    if (!s?.baseline) return
    const text = field('text').value, saved = s.baseline.note ?? ''
    const draft = text === saved ? null : {text,saved}
    memoryDraft = draft
    try {
      if (draft) sessionStorage.setItem(storageKey(),JSON.stringify(draft))
      else sessionStorage.removeItem(storageKey())
    } catch {}
  }

  function syncControls() {
    const s = session
    if (!s) return
    const bytes = size(), enabled = Boolean(s.baseline && !s.loading && !s.saving)
    field('size').value = `${bytes.toLocaleString()} / ${limit.toLocaleString()} bytes`
    field('text').readOnly = !enabled
    field('save').disabled = !enabled || Boolean(s.conflict) || bytes > limit
      || field('text').value === (s.baseline?.note ?? '')
    field('clear').disabled = !enabled || Boolean(s.conflict) || s.baseline?.note == null
    field('close').disabled = s.saving
    field('reload').hidden = !s.failed
    field('reload').disabled = s.loading || s.saving
    field('conflict').hidden = !s.conflict
    field('latest').textContent = s.conflict ? s.latest?.note ?? 'No saved note.' : ''
  }

  async function load(s, draft = loadDraft()) {
    if (!active(s) || s.loading || s.saving) return
    s.loading = true
    s.failed = false
    status('Reading saved note…')
    syncControls()
    try {
      const reply = await fetch(projectPrefix + '/project-handoff',{cache:'no-store',signal:s.controller.signal})
      const latest = await jsonReply(reply)
      if (!active(s)) return
      s.latest = latest
      const remote = latest.note ?? ''
      const text = draft?.text ?? remote
      s.conflict = Boolean(draft && draft.saved !== remote && text !== remote)
      s.baseline = s.conflict ? {revision:undefined,note:draft.saved} : latest
      field('text').value = text
      status(s.conflict ? 'Review the current saved note before replacing it.'
        : draft && text !== remote ? 'Unsaved draft restored.' : '')
      keepDraft()
    } catch (error) {
      if (!active(s) || s.controller.signal.aborted) return
      s.failed = true
      status(error.message)
    } finally {
      if (active(s)) { s.loading = false; syncControls() }
    }
  }

  function choose(keep) {
    const s = session
    if (!s?.conflict || !s.latest) return
    s.baseline = s.latest
    s.conflict = false
    if (!keep) field('text').value = s.latest.note ?? ''
    keepDraft()
    status(keep ? 'Your draft is ready to save over the current note.' : 'Loaded the saved note.')
    syncControls()
    field('text').focus()
  }

  async function save(clear) {
    const s = session
    if (!s || field(clear ? 'clear' : 'save').disabled) return
    const draft = {text:field('text').value,saved:s.baseline.note ?? ''}
    const body = clear ? {action:'clear',revision:s.baseline.revision}
      : {action:'set',revision:s.baseline.revision,note:draft.text}
    s.saving = true
    status('Saving local note…')
    syncControls()
    try {
      const response = await fetch(projectPrefix + '/project-handoff',{
        method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify(body),
        signal:s.controller.signal,
      })
      if (!active(s)) return
      if (response.status === 409) {
        s.saving = false
        await load(s,draft)
        return
      }
      const result = await jsonReply(response)
      if (!active(s)) return
      s.baseline = s.latest = result
      field('text').value = result.note ?? ''
      keepDraft()
      status(result.note === null ? 'Saved note cleared.' : 'Saved locally.')
      await reloadState()
    } catch (error) {
      if (active(s) && !s.controller.signal.aborted) status(error.message)
    } finally {
      if (active(s)) { s.saving = false; syncControls() }
    }
  }

  function mount() {
    const dialog = field('dialog'), open = field('open')
    open.addEventListener('click', () => {
      if (!doc || session) return
      $('#project-menu').hidePopover()
      session = {controller:new AbortController()}
      field('text').value = loadDraft()?.text ?? ''
      dialog.showModal()
      load(session)
      field('text').focus()
    })
    field('close').addEventListener('click', () => dialog.close())
    field('reload').addEventListener('click', () => load(session))
    field('text').addEventListener('input', () => { keepDraft(); syncControls() })
    field('form').addEventListener('submit', event => { event.preventDefault(); save(false) })
    field('text').addEventListener('keydown', event => {
      if (event.key === 'Enter' && (event.ctrlKey || event.metaKey) && !event.isComposing) {
        event.preventDefault()
        save(false)
      }
    })
    field('clear').addEventListener('click', () => save(true))
    field('use-latest').addEventListener('click', () => choose(false))
    field('retain').addEventListener('click', () => choose(true))
    dialog.addEventListener('cancel', event => { if (session?.saving) event.preventDefault() })
    dialog.addEventListener('close', () => {
      if (!session) return
      keepDraft()
      session.controller.abort()
      session = null
      focusControl($('.project-name'))
    })
  }

  function sync() {
    const s = session
    if (s?.latest && doc.revision > s.latest.revision && !s.saving) load(s)
  }

  return {markup,mount,sync}
})()
