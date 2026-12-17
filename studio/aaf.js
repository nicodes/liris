/* global $, mode, doc, busy, projectPrefix, boardHash, escape, request, reloadState, say, focusControl, hasMediaImportDrafts */
const AafStudio = (() => {
  const MB = 1024 * 1024
  let session
  const el = id => $('#studio-aaf-' + id)
  const dialog = () => el('dialog')
  const allowed = () => mode === 'audio' || mode === 'video'
  const append = () => el('destination').value === 'place'
  const selected = () => [...el('tracks').querySelectorAll('input:checked')].map(item => Number(item.value))
  const selectedTracks = () => session?.plan?.tracks?.filter(track => selected().includes(track.id)) || []
  const seconds = value => `${Number((value.numerator / value.denominator).toFixed(6))} s`
  const rateText = rate => rate.denominator === 1 ? String(rate.numerator) : `${rate.numerator}/${rate.denominator}`
  const report = text => { el('error').textContent = text || '' }
  const stale = () => append() && session?.revision !== doc.revision

  function requiredMedia() {
    const ids = new Set(selectedTracks().flatMap(track => track.clips.map(clip => clip.source)))
    return [...ids].map(id => session.plan.sources[id]).filter(source => !source.embedded && !source.packaged)
  }

  function sync() {
    const action = $('#studio-aaf-open')
    if (action) action.hidden = !allowed()
    if (!session || !dialog().open) return
    const isStale = stale()
    el('review').hidden = !isStale
    el('review').disabled = session.working
    el('fields').disabled = session.working
    el('cancel').disabled = session.working
    const missing = requiredMedia().some(source => !session.files.has(source.id))
    const count = selectedTracks().reduce((sum, track) => sum + track.clips.length, 0)
    el('offset-unit').textContent = session.workspace === 'audio' ? 'samples' : 'frames'
    el('submit').textContent = append() ? 'Add tracks' : 'Open project'
    el('submit').disabled = session.working || isStale || missing || !count || busy
    el('status').textContent = isStale
      ? `Project changed to revision ${doc.revision}. Review before adding tracks.`
      : session.message || ''
  }

  function renderSources() {
    const required = requiredMedia()
    const fieldset = el('media')
    fieldset.hidden = !required.length
    const target = el('files')
    target.replaceChildren()
    const counts = new Map()
    for (const source of required) counts.set(source.name, (counts.get(source.name) || 0) + 1)
    for (const source of required) {
      const row = document.createElement('label')
      row.className = 'aaf-source-file'
      const name = document.createElement('span')
      name.textContent = counts.get(source.name) > 1 ? `${source.name} · …${source.id.slice(-8)}` : source.name
      const input = document.createElement('input')
      input.type = 'file'
      input.accept = source.format.kind === 'picture' ? '.mov' : '.wav,.aif,.aiff,.aifc,.flac,.mov'
      input.dataset.source = source.id
      const chosen = document.createElement('small')
      chosen.textContent = session.files.get(source.id)?.name || 'Choose a local file'
      row.append(name,input,chosen)
      target.append(row)
    }
    sync()
  }

  function renderPlan(plan) {
    const compositions = el('composition')
    const multiple = plan.compositions?.length > 1
    compositions.replaceChildren(new Option('Choose a composition', ''))
    for (const item of plan.compositions || []) compositions.add(new Option(item.name, item.id))
    compositions.value = plan.composition?.id || ''
    el('compositions').hidden = !multiple
    el('plan').hidden = !Array.isArray(plan.tracks)
    el('tracks').replaceChildren()
    for (const track of plan.tracks || []) {
      const li = document.createElement('li')
      const blocked = track.unsupported || (track.kind === 'picture' && session.workspace === 'audio'
        ? 'Open in Video to include this picture track.' : '')
      const caption = `${track.name} · ${track.kind === 'picture' ? 'Picture' : track.kind === 'audio' ? 'Audio' : 'Other'} · ${track.clips.length} ${track.clips.length === 1 ? 'clip' : 'clips'}`
      li.innerHTML = `<label><input type="checkbox" value="${track.id}" ${blocked ? 'disabled' : 'checked'}><span>${escape(caption)}</span></label>
        ${blocked ? `<small>${escape(blocked)}</small>` : ''}
        ${track.clips.length ? `<details><summary>Cuts · ${rateText(track.edit_rate)} edit units/s</summary>
          <ul>${track.clips.map(clip => `<li><strong>${escape(clip.name)}</strong>
            <span>Start ${seconds(clip.start)} · Length ${seconds(clip.duration)} · Source in ${seconds(clip.source_start)}</span></li>`).join('')}</ul>
        </details>` : ''}`
      el('tracks').append(li)
    }
    el('summary').textContent = plan.composition
      ? `${plan.composition.name}${plan.timecode ? ` · Timecode start ${plan.timecode.start_frame} frames at ${plan.timecode.nominal_fps} fps` : ''}`
      : 'Choose a composition to inspect its tracks.'
    el('warnings').textContent = plan.warnings?.join(' ') || ''
    renderSources()
  }

  async function inspect(composition = '') {
    if (!session?.file || session.working) return
    const current = session
    current.working = true
    current.message = 'Reading AAF…'
    current.plan = null
    current.files.clear()
    el('plan').hidden = true
    el('media').hidden = true
    report('')
    sync()
    try {
      const query = composition ? '?' + new URLSearchParams({composition}) : ''
      const plan = await request('/read-aaf' + query, {
        method:'POST', headers:{'Content-Type':'application/octet-stream'}, body:current.file,
      })
      if (session !== current) return
      current.plan = plan
      current.message = ''
      renderPlan(plan)
    } catch (error) {
      current.message = ''
      report(error.message)
    } finally {
      current.working = false
      sync()
    }
  }

  function open(opener) {
    if (!allowed() || busy || dialog().open) return
    session = {workspace:mode, opener, revision:doc.revision, file:null, files:new Map(), plan:null}
    el('form').reset()
    el('plan').hidden = el('compositions').hidden = el('media').hidden = true
    el('file-label').textContent = ''
    el('summary').textContent = ''
    report('')
    dialog().showModal()
    sync()
    el('file').focus()
  }

  async function review() {
    try {
      await reloadState()
      if (!session) return
      session.revision = doc.revision
      session.message = `Reviewed revision ${doc.revision}. Track and media selections are ready to apply.`
      report('')
    } catch (error) {
      report(error.message)
    }
    sync()
  }

  function body(current) {
    const files = requiredMedia().map(source => ({id:source.id,file:current.files.get(source.id)}))
    if (files.reduce((sum,item) => sum + item.file.size, 0) > 24 * MB) {
      throw Error('Select at most 24 MiB of mapped media.')
    }
    const manifest = {
      options:{
        destination:current.workspace,
        composition:current.plan.composition.id,
        tracks:selected(),
        prefix:el('prefix').value.trim(),
        offset:el('offset').valueAsNumber,
      },
      aaf_bytes:current.file.size,
      media:files.map(item => ({id:item.id,bytes:item.file.size})),
    }
    const bytes = new TextEncoder().encode(JSON.stringify(manifest))
    const length = new DataView(new ArrayBuffer(4))
    length.setUint32(0,bytes.length,true)
    return new Blob([length.buffer,bytes,current.file,...files.map(item=>item.file)], {type:'application/octet-stream'})
  }

  async function submit(event) {
    event.preventDefault()
    if (!session || el('submit').disabled) return
    const current = session
    const place = append()
    if (!place && hasMediaImportDrafts()) {
      report('Save or discard other edits before opening a new project.')
      return
    }
    current.working = true
    current.message = 'Importing selected tracks…'
    report('')
    sync()
    try {
      const url = place ? projectPrefix + '/place-aaf?revision=' + current.revision : '/import-aaf'
      const response = await request(url,{
        method:'POST', headers:{'Content-Type':'application/octet-stream','X-Liris-Filename':encodeURIComponent(current.file.name)},
        body:body(current),
      })
      if (place) {
        await reloadState()
        dialog().close()
        say('AAF tracks added.')
      } else {
        if (!/^\/projects\/[a-f0-9]{32}\/$/.test(response.project?.url)) throw Error('Studio did not return a valid project.')
        location.assign(response.project.url + boardHash(current.workspace))
      }
    } catch (error) {
      current.message = ''
      report(error.message)
      if (place) await reloadState().catch(() => {})
    } finally {
      current.working = false
      sync()
    }
  }

  function bind() {
    document.body.insertAdjacentHTML('beforeend', `
      <dialog id="studio-aaf-dialog" aria-labelledby="studio-aaf-title">
        <header><h2 id="studio-aaf-title">Import AAF</h2><button type="button" id="studio-aaf-cancel">Cancel</button></header>
        <p id="studio-aaf-status" role="status"></p>
        <button type="button" id="studio-aaf-review" hidden>Review latest</button>
        <p id="studio-aaf-error" role="alert"></p>
        <form id="studio-aaf-form">
          <fieldset id="studio-aaf-fields">
            <label>AAF file <input id="studio-aaf-file" type="file" accept=".aaf,.zip"></label>
            <small id="studio-aaf-file-label"></small>
            <label id="studio-aaf-compositions" hidden>Composition <select id="studio-aaf-composition"></select></label>
            <section id="studio-aaf-plan" hidden>
              <p id="studio-aaf-summary"></p>
              <fieldset><legend>Tracks to import</legend><ul id="studio-aaf-tracks"></ul></fieldset>
              <fieldset id="studio-aaf-media" hidden><legend>Map local media</legend><div id="studio-aaf-files"></div></fieldset>
              <p id="studio-aaf-warnings"></p>
              <label>Destination <select id="studio-aaf-destination">
                <option value="open">New project</option><option value="place">Add to current project</option>
              </select></label>
              <label>Track ID prefix <input id="studio-aaf-prefix" value="aaf" maxlength="64" required></label>
              <label>Offset (<span id="studio-aaf-offset-unit"></span>) <input id="studio-aaf-offset" type="number" value="0" step="1" required></label>
              <button id="studio-aaf-submit" type="submit" class="cta" disabled>Open project</button>
            </section>
          </fieldset>
        </form>
      </dialog>`)
    el('file').addEventListener('change', event => {
      const file = event.target.files[0]
      if (!file) return
      if (!file.size || file.size > (/\.zip$/i.test(file.name) ? 64 : 24) * MB) {
        session.file = session.plan = null
        session.files.clear()
        el('plan').hidden = el('compositions').hidden = el('media').hidden = true
        el('file-label').textContent = ''
        report('Choose an AAF file up to 24 MiB or an AAF ZIP up to 64 MiB.')
        sync()
        return
      }
      session.file = file
      el('file-label').textContent = file.name
      inspect()
    })
    el('composition').addEventListener('change', event => inspect(event.target.value))
    el('tracks').addEventListener('change', renderSources)
    el('files').addEventListener('change', event => {
      const id = event.target.dataset.source, file = event.target.files[0]
      if (!id || !file) return
      if (!file.size || file.size > 24 * MB) {
        report('Choose a nonempty mapped file within the 24 MiB media budget.')
        return
      }
      session.files.set(id,file)
      event.target.nextElementSibling.textContent = file.name
      report('')
      sync()
    })
    el('destination').addEventListener('change', sync)
    el('cancel').addEventListener('click', () => dialog().close())
    dialog().addEventListener('cancel', event => { if (session?.working) event.preventDefault() })
    dialog().addEventListener('close', () => {
      const opener = session?.opener
      session = null
      focusControl(opener) || focusControl($('.project-name'))
    })
    el('review').addEventListener('click', review)
    el('form').addEventListener('submit', submit)
  }

  return {bind, open, sync}
})()

/* global downloadIsCurrent, saveDownload, jsonReply */
const AafExportStudio = (() => {
  const el = id => $('#studio-aaf-export-' + id)
  let session
  const allowed = () => mode === 'video' || mode === 'audio'
  const query = state => {
    const values = new URLSearchParams({revision:state.revision,destination:state.workspace})
    if (state.linked) values.set('linked_audio','true')
    return values
  }
  const stale = () => session && (session.revision !== doc.revision || session.workspace !== mode)

  function sync() {
    if (el('open')) el('open').hidden = !allowed()
    if (!session || !el('dialog').open) return
    const outdated = stale()
    el('review').hidden = !outdated
    el('status').textContent = outdated ? `Project changed to revision ${doc.revision}. Review the latest edit.` : session.message || ''
    el('linked').disabled = session.working
    el('approve').disabled = session.working
    el('submit').disabled = Boolean(!session.plan || outdated || session.working || busy ||
      (session.plan.losses.length && !el('approve').checked))
  }

  async function inspect() {
    if (!session) return
    const next = {...session,revision:doc.revision,workspace:mode,linked:el('linked').checked,plan:null,working:true,message:'Checking sources and cuts…'}
    session = next
    el('approve').checked = false
    el('approval').hidden = true
    el('tracks').replaceChildren()
    el('losses').replaceChildren()
    el('error').textContent = ''
    sync()
    try {
      const plan = await request(projectPrefix + '/read-aaf-export?' + query(next))
      if (session !== next) return
      next.plan = plan
      next.message = `${plan.picture_sources} picture sources · ${plan.embedded_pcm_sources} embedded PCM · ${plan.linked_wav_sources} linked WAV`
      const text = value => Object.assign(document.createElement('li'),{textContent:value})
      el('tracks').replaceChildren(...plan.tracks.map(track => text(`${track.name} · ${track.edits} cuts`)))
      el('losses').replaceChildren(...plan.losses.map(text))
      el('approval').hidden = plan.losses.length === 0
    } catch(error) {
      if (session === next) {
        next.message = ''
        el('error').textContent = error.message
        await reloadState().catch(() => {})
      }
    } finally {
      next.working = false
      sync()
    }
  }

  async function download(event) {
    event.preventDefault()
    if (!session?.plan || el('submit').disabled) return
    const current = session
    const values = query(current)
    if (el('approve').checked) values.set('allow_loss','true')
    const controller = new AbortController()
    current.controller = controller
    current.working = true
    current.message = 'Packaging AAF…'
    sync()
    try {
      const reply = await fetch(projectPrefix + '/export-aaf?' + values,{signal:controller.signal})
      if (!reply.ok) await jsonReply(reply)
      const blob = await reply.blob()
      if (session !== current || !await downloadIsCurrent(current.revision,() => session === current)) return
      const fallback = current.workspace === 'audio' && !current.linked ? 'sequence.aaf' : 'sequence.aaf.zip'
      const filename = /filename="([^"]+)"/.exec(reply.headers.get('Content-Disposition') || '')?.[1] || fallback
      saveDownload(blob,filename)
      current.message = 'AAF downloaded.'
    } catch(error) {
      if (session === current && error.name !== 'AbortError') {
        current.message = ''
        el('error').textContent = error.message
        await reloadState().catch(() => {})
      }
    } finally {
      current.working = false
      sync()
    }
  }

  function bind() {
    document.body.insertAdjacentHTML('beforeend',`
      <dialog id="studio-aaf-export-dialog" aria-labelledby="studio-aaf-export-title">
        <header><h2 id="studio-aaf-export-title">Export AAF</h2><button type="button" id="studio-aaf-export-cancel">Close</button></header>
        <form id="studio-aaf-export-form">
          <label><input id="studio-aaf-export-linked" type="checkbox"> Link WAV files in the ZIP</label>
          <p id="studio-aaf-export-status" role="status"></p>
          <p id="studio-aaf-export-error" role="alert"></p>
          <button type="button" id="studio-aaf-export-review" hidden>Review latest revision</button>
          <ul id="studio-aaf-export-tracks"></ul>
          <ul id="studio-aaf-export-losses"></ul>
          <label id="studio-aaf-export-approval" hidden><input id="studio-aaf-export-approve" type="checkbox"> Export with these omissions</label>
          <button id="studio-aaf-export-submit" class="cta" type="submit" disabled>Download AAF</button>
        </form>
      </dialog>`)
    el('linked').addEventListener('change',inspect)
    el('review').addEventListener('click',inspect)
    el('approve').addEventListener('change',sync)
    el('form').addEventListener('submit',download)
    el('cancel').addEventListener('click',() => el('dialog').close())
    el('dialog').addEventListener('close',() => {
      const current = session
      session = null
      current?.controller?.abort()
      focusControl(current?.opener)
    })
    sync()
  }

  function open(opener) {
    if (!allowed() || busy || el('dialog').open) return
    session = {opener}
    el('form').reset()
    el('dialog').showModal()
    inspect()
    el('linked').focus()
  }

  return { bind, open, sync }
})()
