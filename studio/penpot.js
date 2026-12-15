const penpotMedia = 'application/vnd.penpot'
const penpotLimit = 16 * 1024 * 1024

function canvasPenpotMarkup() {
  return `<dialog id="penpot-dialog" aria-labelledby="penpot-title">
    <form>
      <h2 id="penpot-title">Penpot exchange</h2>
      <p id="penpot-scope"></p>
      <label id="penpot-file-label">Penpot file<input id="penpot-file" type="file" accept=".penpot,${penpotMedia}"></label>
      <label id="penpot-library-label" hidden><input id="penpot-library" type="checkbox">Import only component sources and color tokens</label>
      <section id="penpot-report" aria-labelledby="penpot-report-title" hidden>
        <h3 id="penpot-report-title">Preflight</h3>
        <p id="penpot-counts"></p>
        <div id="penpot-collisions" hidden><p>Resolve these conflicts in the destination before placing this design.</p><ul></ul></div>
        <ul id="penpot-warnings" hidden></ul>
        <label id="penpot-consent-label" hidden><input id="penpot-consent" type="checkbox">I accept the listed changes.</label>
      </section>
      <p id="penpot-status" role="status" tabindex="-1"></p>
      <p id="penpot-error" role="alert" hidden></p>
      <footer>
        <button type="button" id="penpot-close">Close</button>
        <button type="button" id="penpot-review" hidden>Review current revision</button>
        <button type="submit" id="penpot-commit" class="cta" disabled></button>
      </footer>
    </form>
  </dialog>`
}

function setupCanvasPenpot(context) {
  const dialog = document.querySelector('#penpot-dialog')
  const element = name => dialog.querySelector('#penpot-' + name)
  let session

  function sync() {
    if (!session) return
    const stale = session.action !== 'open' && (context.revision() !== session.revision || session.stale)
    const collisions = Boolean(session.result?.collisions?.length)
    const needsConsent = Boolean(session.result?.report?.warnings.length)
    element('commit').disabled = !session.result || session.working || stale || collisions ||
      needsConsent && !element('consent').checked
    const canRetry = !session.result && !session.working && (session.action === 'export' || session.file)
    element('review').hidden = !stale && !canRetry
    element('review').textContent = stale ? 'Review current revision' : 'Run preflight again'
    element('review').disabled = Boolean(session.working)
    element('close').disabled = Boolean(session.mutating)
    element('consent').disabled = Boolean(session.working || stale || collisions)
    for (const control of ['file', 'library']) element(control).disabled = Boolean(session.mutating)
    const message = session.error || (stale ? 'The project changed. Review the current revision before continuing.' : '')
    const error = element('error')
    if (error.textContent !== message) error.textContent = message
    error.hidden = !message
  }

  function render(result) {
    session.result = result
    element('report').hidden = !result
    element('consent').checked = false
    if (!result) return
    const report = result.report
    element('counts').textContent = [
      [report.boards, 'screen'], [report.shapes, 'shape'], [report.components, 'component'],
      [report.variants, 'variant'], [report.instances, 'linked instance'],
      [report.tokens, 'color token'], [report.bindings, 'paint binding'],
      [report.interactions, 'prototype link']
    ].map(([count, label]) => `${count} ${label}${count === 1 ? '' : 's'}`).join(' · ')
    function list(container, messages) {
      container.replaceChildren(...messages.map(message => {
        const item = document.createElement('li')
        item.textContent = message
        return item
      }))
    }
    list(element('warnings'), report.warnings)
    element('warnings').hidden = element('consent-label').hidden = !report.warnings.length
    const collisions = result.collisions || []
    list(element('collisions').querySelector('ul'), collisions)
    element('collisions').hidden = !collisions.length
  }

  function upload(file, signal) {
    return {method:'POST', body:file, signal, headers:{
      'Content-Type':penpotMedia, 'X-Liris-Filename':encodeURIComponent(file.name)
    }}
  }

  async function request(url, options) {
    const response = await fetch(url, options)
    try {
      return await context.jsonReply(response)
    } catch (error) {
      error.status = response.status
      throw error
    }
  }

  async function preflight() {
    const active = session
    if (!active || active.mutating) return
    active.controller?.abort()
    const controller = active.controller = new AbortController()
    const {action, file} = active
    active.revision = context.revision()
    active.stale = false
    active.working = false
    active.error = ''
    render(null)
    element('status').textContent = ''
    if (action !== 'export') {
      if (!file) { sync(); return }
      if (!/\.penpot$/i.test(file.name) || !file.size || file.size > penpotLimit) {
        active.error = 'Choose a .penpot archive of at most 16 MiB.'
        sync()
        return
      }
    }
    const query = new URLSearchParams({revision:active.revision, library_only:element('library').checked})
    active.working = true
    element('status').textContent = 'Checking Penpot package…'
    sync()
    try {
      const result = action === 'export'
        ? await request(`${context.prefix}/penpot-info?revision=${active.revision}`, {signal:controller.signal})
        : await request(action === 'open' ? '/inspect-penpot' : `${context.prefix}/inspect-penpot-place?${query}`, upload(file, controller.signal))
      if (session !== active || controller.signal.aborted) return
      render(result)
      element('status').textContent = 'Preflight complete.'
    } catch (error) {
      if (session !== active || controller.signal.aborted) return
      active.error = error.message
      active.stale = error.status === 409
      element('status').textContent = ''
    } finally {
      if (session === active && !controller.signal.aborted) {
        active.working = false
        sync()
      }
    }
  }

  async function commit(event) {
    event.preventDefault()
    const active = session
    sync()
    if (!active || element('commit').disabled || !context.ready()) return
    const {action, file, revision} = active
    const exporting = action === 'export'
    if (!exporting && context.hasDrafts()) {
      active.error = 'Save or discard your active edits before importing.'
      sync()
      return
    }
    const allow_loss = element('consent').checked
    const query = new URLSearchParams({revision, allow_loss})
    const controller = active.controller = new AbortController()
    active.working = true
    active.mutating = !exporting
    active.error = ''
    if (!exporting) context.importing(true)
    element('status').textContent = exporting ? 'Preparing download…' : 'Importing editable design…'
    sync()
    try {
      if (exporting) {
        const response = await fetch(`${context.prefix}/export.penpot?${query}`, {signal:controller.signal})
        if (!response.ok) {
          active.stale = response.status === 409
          await context.jsonReply(response)
        }
        if (response.headers.get('Content-Type')?.split(';')[0] !== penpotMedia) throw Error('Studio did not return a Penpot package.')
        const blob = await response.blob()
        if (await blob.slice(0,4).text() !== 'PK\x03\x04') throw Error('The Penpot package was incomplete.')
        if (!await context.downloadCurrent(revision, () => session === active && !controller.signal.aborted)) return
        context.download(blob, context.filename().replace(/\.[^.]+$/, '') + '.penpot')
        element('status').textContent = 'Penpot downloaded.'
      } else if (action === 'open') {
        const created = await request('/import-penpot?' + new URLSearchParams({allow_loss}), upload(file, controller.signal))
        const url = created.project?.url
        if (!/^\/projects\/[a-f0-9]{32}\/$/.test(url)) throw Error('Studio did not return a valid project.')
        context.openProject(url)
      } else {
        query.set('library_only', element('library').checked)
        await request(`${context.prefix}/place-penpot?${query}`, upload(file, controller.signal))
        await context.reload()
        const libraryOnly = element('library').checked
        active.mutating = false
        dialog.close()
        context.announce(libraryOnly ? 'Component library imported.' : 'Penpot design added.')
      }
    } catch (error) {
      if (session !== active || controller.signal.aborted) return
      active.error = error.message
      active.stale ||= error.status === 409
      element('status').textContent = ''
    } finally {
      if (!exporting) context.importing(false)
      if (session === active && !controller.signal.aborted) {
        active.working = active.mutating = false
        sync()
      }
    }
  }

  function open(action, opener) {
    if (!context.ready() || dialog.open) return
    context.beforeOpen()
    session = {action, opener, revision:context.revision()}
    element('title').textContent = {open:'Open Penpot',place:'Add Penpot design or library',export:'Export Penpot'}[action]
    element('scope').textContent = {
      open:'Open a Penpot 2.x archive as a new editable Canvas project.',
      place:'Add design artwork or copy just its local component library into this project.',
      export:'Download a Penpot 2.x archive for editable design exchange.'
    }[action]
    element('commit').textContent = {open:'Open project',place:'Add to project',export:'Download Penpot'}[action]
    element('file').value = ''
    element('library').checked = false
    element('file-label').hidden = action === 'export'
    element('library-label').hidden = action !== 'place'
    element('status').textContent = ''
    render(null)
    sync()
    dialog.showModal()
    context.focus(element(action === 'export' ? 'close' : 'file'))
    if (action === 'export') preflight()
  }

  dialog.querySelector('form').addEventListener('submit', commit)
  element('file').addEventListener('change', event => {
    if (!session) return
    session.file = event.currentTarget.files[0]
    preflight()
  })
  element('library').addEventListener('change', preflight)
  element('consent').addEventListener('change', sync)
  element('review').addEventListener('click', async () => {
    const active = session
    const pending = preflight()
    context.focus(element('status'))
    await pending
    if (session === active && document.activeElement === element('status')) {
      context.focus(element('consent')) || context.focus(element('commit')) || context.focus(element('close'))
    }
  })
  element('close').addEventListener('click', () => dialog.close())
  dialog.addEventListener('cancel', event => { if (session?.mutating) event.preventDefault() })
  dialog.addEventListener('close', () => {
    const active = session
    session = undefined
    active?.controller?.abort()
    if (!context.focus(active?.opener)) context.restoreFocus()
  })
  return {open, sync, leave:() => { if (dialog.open && !session?.mutating) dialog.close() }}
}
