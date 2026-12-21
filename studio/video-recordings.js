/* global $, VideoRecordingPreview, VideoProxies, RecordingSlate, doc, jsonReply, mode, projectPrefix, reloadState */
const VideoRecordings = (() => {
  const el = name => $('#video-recordings-' + name)
  let session
  let pending = false
  let preview = null
  let checked = null
  let rendered = ''
  let folder = ''
  let transcript = null
  let search = null
  let speakerReview = null
  const pageSize = 20
  const exactSeconds = us => `${Math.floor(us/1000000)}.${String(us%1000000).padStart(6,'0')}`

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
      ${RecordingSlate.markup()}
      ${VideoRecordingPreview.markup()}
      ${VideoProxies.details()}
      <section class="video-recordings-transcript" aria-labelledby="video-recordings-transcript-title">
        <h3 id="video-recordings-transcript-title">Transcript</h3>
        <label for="video-recordings-transcript-file">Native or Whisper JSON</label>
        <input id="video-recordings-transcript-file" type="file" accept=".json,application/json">
        <div class="video-recordings-actions">
          <button type="button" data-transcript-action="preview">Preview transcript file</button>
          <button type="button" data-transcript-action="import">Import preview</button>
          <label id="video-recordings-transcript-replace-label" hidden><input id="video-recordings-transcript-replace" type="checkbox"> Replace saved transcript</label>
        </div>
        <div class="video-recordings-actions">
          <button type="button" data-transcript-action="read">Read saved transcript</button>
          <button type="button" data-transcript-action="export">Download JSON</button>
          <button type="button" data-transcript-action="remove">Remove transcript</button>
        </div>
        <p id="video-recordings-transcript-status" role="status"></p>
        <div id="video-recordings-transcript-reader" hidden>
          <form id="video-recordings-transcript-search-form">
            <label for="video-recordings-transcript-search">Search transcript text</label>
            <input id="video-recordings-transcript-search" type="search" maxlength="256" autocomplete="off">
            <button type="submit">Find transcript matches</button>
          </form>
          <section id="video-recordings-transcript-results" hidden aria-labelledby="video-recordings-transcript-results-title">
            <h4 id="video-recordings-transcript-results-title">Search results</h4>
            <p id="video-recordings-transcript-result-count" role="status"></p>
            <ol id="video-recordings-transcript-matches" aria-label="Matches in recording time"></ol>
            <div class="video-recordings-actions">
              <button type="button" id="video-recordings-transcript-previous">Previous matches</button>
              <button type="button" id="video-recordings-transcript-next">Next matches</button>
              <button type="button" id="video-recordings-transcript-clear">Clear search results</button>
            </div>
          </section>
          <details id="video-recordings-speaker-editor" hidden>
            <summary>Speaker display names</summary>
            <p>Choose an original label. This changes the name in the project and leaves the transcript file, captions and source timing intact.</p>
            <form id="video-recordings-speaker-form">
              <label for="video-recordings-speaker-filter">Filter speaker labels</label>
              <input id="video-recordings-speaker-filter" type="search" maxlength="96" autocomplete="off">
              <label for="video-recordings-speaker-label">Original speaker label</label>
              <select id="video-recordings-speaker-label" name="speaker"></select>
              <label for="video-recordings-speaker-name">New display name</label>
              <input id="video-recordings-speaker-name" name="name" maxlength="96" autocomplete="off">
              <label id="video-recordings-speaker-restore-label"><input type="checkbox" name="restore">Restore original label</label>
              <div class="video-recordings-actions">
                <button type="submit">Preview speaker name</button>
                <button type="button" id="video-recordings-speaker-apply" disabled>Apply reviewed name</button>
              </div>
              <p id="video-recordings-speaker-status" role="status"></p>
            </form>
          </details>
          <ol id="video-recordings-transcript-lines" aria-label="Transcript segments"></ol>
          <button type="button" data-transcript-action="more" hidden>Show more segments</button>
        </div>
      </section>
      <p id="video-recordings-message" role="status"></p>
      <p id="video-recordings-error" role="alert" hidden></p>
    </dialog>`
  }

  const source = () => (doc?.recordings || []).find(item => item.id === el('source').value)
  const control = action => el('dialog').querySelector(`[data-recording-action="${action}"]`)
  const transcriptControl = action => el('dialog').querySelector(`[data-transcript-action="${action}"]`)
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
    syncTranscript(item)
    RecordingSlate.sync(item, pending)
  }

  function transcriptCurrent(item = source()) {
    return transcript && transcript.id === item?.id && transcript.revision === doc.revision
  }

  function syncTranscript(item) {
    const saved = Boolean(item?.transcript)
    const current = transcriptCurrent(item)
    el('transcript-file').disabled = pending || !item?.audio
    el('transcript-replace-label').hidden = !saved
    el('transcript-replace').disabled = pending || !saved
    transcriptControl('preview').disabled = pending || !item?.audio || !el('transcript-file').files.length
    transcriptControl('import').disabled = pending || !current || !transcript.preview
      || (saved && !el('transcript-replace').checked)
    for (const action of ['read','remove']) transcriptControl(action).disabled = pending || !saved
    transcriptControl('export').disabled = pending || !current || transcript.preview
    el('transcript-reader').hidden = !current
    if (transcript && !current && !pending) {
      el('transcript-status').textContent = 'Project updated. Read the saved transcript again.'
    }
    el('transcript-search-form').querySelector('button').hidden = Boolean(transcript?.preview)
    el('transcript-search').disabled = pending || !current
    el('transcript-search-form').querySelector('button').disabled = pending || !current
    el('transcript-previous').disabled = pending || !search?.offset
    el('transcript-next').disabled = pending || search?.next_offset == null
    el('transcript-clear').disabled = pending
    el('speaker-editor').hidden = !current || transcript.preview || !transcript.speakers?.length
    const speaker = el('speaker-label'), form=el('speaker-form')
    for (const input of form.querySelectorAll('input, select, button')) input.disabled = pending
    form.elements.name.disabled ||= !speaker.value || form.elements.restore.checked
    form.elements.restore.disabled ||= !speaker.value
    form.querySelector('[type="submit"]').disabled ||= !speaker.value
    el('speaker-apply').disabled ||= !speakerReview || speakerReview.revision!==doc.revision
    control('remove').disabled ||= saved
  }

  function transcriptClock(us) {
    const ms = Math.floor(us / 1000)
    const seconds = Math.floor(ms / 1000)
    return `${Math.floor(seconds / 3600)}:${String(Math.floor(seconds / 60) % 60).padStart(2,'0')}:${String(seconds % 60).padStart(2,'0')}.${String(ms % 1000).padStart(3,'0')}`
  }

  function showTranscript() {
    if (!transcriptCurrent()) return
    const query = transcript.preview ? el('transcript-search').value.trim().toLowerCase() : ''
    const {segments,language} = transcript.data
    const matching = query ? segments.filter(segment => segment.text.toLowerCase().includes(query)
      || segment.words?.some(word => word.text.toLowerCase().includes(query))) : segments
    const aliases = new Map(transcript.speakers?.map(item=>[item.speaker,item.display_name]))
    el('transcript-lines').hidden=Boolean(search)
    el('transcript-results').hidden=!search
    el('transcript-lines').replaceChildren(...matching.slice(0, transcript.limit).map(segment => {
      const line = document.createElement('li')
      const timing = document.createElement('small')
      timing.textContent = [ `Segment ${segment.id}`, `${transcriptClock(segment.start_us)} – ${transcriptClock(segment.end_us)}`,
        aliases.get(segment.speaker) ?? segment.speaker, segment.language, segment.confidence == null ? null : `${Math.round(segment.confidence * 100)}%`,
      ].filter(Boolean).join(' · ')
      const text = document.createElement('span')
      text.textContent = segment.text
      line.append(timing,text)
      if (segment.words?.length) {
        const words = document.createElement('details')
        const title = document.createElement('summary')
        title.textContent = 'Word timings'
        const list = document.createElement('ul')
        words.addEventListener('toggle', () => {
          if (!words.open || list.childElementCount) return
          list.replaceChildren(...segment.words.map(word => {
            const item = document.createElement('li')
            const confidence = word.confidence == null ? '' : ` · ${Math.round(word.confidence * 100)}%`
            item.textContent = `${transcriptClock(word.start_us)} – ${transcriptClock(word.end_us)} · ${word.text}${confidence}`
            return item
          }))
        })
        words.append(title,list)
        line.append(words)
      }
      return line
    }))
    transcriptControl('more').hidden = Boolean(search) || matching.length <= transcript.limit
    const count = query ? `${matching.length} of ${segments.length}` : segments.length
    el('transcript-status').textContent = `${transcript.preview ? 'Preview · ' : ''}${count} segments${language ? ` · ${language}` : ''}`
  }

  function resetTranscript() {
    transcript = search = speakerReview = null
    el('speaker-editor').open=false
    el('speaker-filter').value=''
    el('speaker-label').replaceChildren()
    el('speaker-name').value=''
    el('speaker-form').elements.restore.checked=false
    el('speaker-status').textContent=''
    el('transcript-matches').replaceChildren()
    el('transcript-results').hidden=true
    el('transcript-search').value = ''
    el('transcript-lines').replaceChildren()
    el('transcript-replace').checked = false
    el('transcript-status').textContent = ''
  }

  async function requestTranscript(action) {
    const context = session
    const item = source()
    if (!context || pending || !item) return
    if (action === 'more' && transcriptCurrent()) {
      transcript.limit += 50
      showTranscript()
      return
    }
    if (action === 'export' && transcriptCurrent() && !transcript.preview) {
      const blob = new Blob([JSON.stringify(transcript.data)], {type:'application/json'})
      const link = document.createElement('a')
      link.href = URL.createObjectURL(blob)
      link.download = `${item.id}-transcript.json`
      link.click()
      setTimeout(() => URL.revokeObjectURL(link.href), 1000)
      return
    }
    const revision = doc.revision
    const id = item.id
    const payload = {action,id}
    pending = true
    el('error').hidden = true
    el('transcript-status').textContent = 'Working…'
    sync()
    try {
      if (action === 'preview') {
        const file = el('transcript-file').files[0]
        if (!file || file.size > 16 * 1024 * 1024) throw Error('Choose a JSON transcript up to 16 MiB.')
        payload.data = JSON.parse(await file.text())
      }
      if (action === 'import') {
        if (!transcriptCurrent() || !transcript.preview) throw Error('Preview the transcript file again.')
        payload.data = transcript.data
        payload.replace = el('transcript-replace').checked
      }
      const data = await jsonReply(await fetch(`${context.prefix}/transcripts?revision=${revision}`, {
        method:'POST', headers:{'Content-Type':'application/json'}, body:JSON.stringify(payload),
      }))
      if (context !== session) return
      if (action === 'import' || action === 'remove') {
        const imported = action === 'import' ? transcript.data : null
        await reloadState()
        if (context !== session) return
        resetTranscript()
        if (imported) {
          transcript = {id,revision:data.revision,data:imported,speakers:data.speakers,preview:false,limit:50}
          el('transcript-file').value = ''
          showTranscript()
          showSpeakerOptions()
        } else {
          el('transcript-status').textContent = 'Transcript removed.'
        }
      } else {
        resetTranscript()
        transcript = {id,revision:data.revision,data:data.transcript,speakers:data.speakers,preview:action==='preview',limit:50}
        showTranscript()
        showSpeakerOptions()
      }
    } catch (error) {
      if (context !== session) return
      el('transcript-status').textContent = ''
      el('error').textContent = error.message
      el('error').hidden = false
      if (error.status === 409) await reloadState().catch(() => {})
    } finally {
      pending = false
      sync()
    }
  }

  function showSpeakerOptions() {
    const select=el('speaker-label'), prior=select.value
    const query=el('speaker-filter').value.trim().toLowerCase()
    const items=(transcript?.speakers || []).filter(item =>
      !query || item.speaker.toLowerCase().includes(query) || item.display_name.toLowerCase().includes(query))
    const rows=items.slice(0,100)
    const previous=items.find(item=>item.speaker===prior)
    if (previous && !rows.includes(previous)) rows.unshift(previous)
    select.replaceChildren(new Option(items.length>100?'Choose or filter more speaker labels':'Choose a speaker',''),
      ...rows.map(item=>new Option(item.display_name===item.speaker?item.speaker:`${item.speaker} → ${item.display_name}`,item.speaker)))
    if (previous) select.value=prior
  }

  function showMatches(report) {
    search=report
    showTranscript()
    el('transcript-result-count').textContent=report.total
      ? `${report.offset+1}–${report.offset+report.matches.length} of ${report.total} matches`
      : 'No matching transcript text.'
    el('transcript-matches').replaceChildren(...report.matches.map(hit=>{
      const line=document.createElement('li')
      const time=document.createElement('small'), text=document.createElement('span'), jump=document.createElement('button')
      time.textContent=`${exactSeconds(hit.start_us)}–${exactSeconds(hit.end_us)} s · ${hit.first_word==null?'Segment time':'Word time'}${hit.display_name?' · '+hit.display_name:''}`
      text.textContent=hit.first_word!=null && !hit.text.toLowerCase().includes(report.query.trim().toLowerCase())
        ? `${hit.text} · Timed words: ${hit.matched_text}` : hit.text
      jump.type='button'
      jump.textContent=`Preview source at ${exactSeconds(hit.start_us)} s`
      jump.addEventListener('click',()=>{
        if (transcriptCurrent() && search===report) VideoRecordingPreview.seekSource(hit.start_us)
      })
      line.append(time,text,jump)
      return line
    }))
  }

  async function requestReview(payload) {
    const context=session, id=source()?.id, revision=doc.revision, current=transcript
    if (!context || !id || pending || !transcriptCurrent() || transcript.preview) return
    const speaker=payload.action!=='search'
    const status=el(speaker?'speaker-status':'transcript-status')
    pending=true
    status.textContent=speaker?'Checking speaker name…':'Finding transcript matches…'
    if (payload.action==='preview_speaker') speakerReview=null
    sync()
    try {
      const data=await jsonReply(await fetch(`${context.prefix}/transcripts?revision=${revision}`,{
        method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({id,...payload}),
      }))
      if (context!==session || transcript!==current || source()?.id!==id) return
      if (payload.action==='rename_speaker') {
        await reloadState()
        if (context!==session || source()?.id!==id) return
        if (doc.revision!==data.revision) throw Error('The project changed again. Read the saved transcript before continuing.')
        const item=current.speakers.find(item=>item.speaker===data.review.speaker)
        if (item) item.display_name=data.review.after
        current.revision=data.revision
        speakerReview=null
        search=null
        showSpeakerOptions()
        showTranscript()
        status.textContent='Speaker display name saved.'
      } else if (revision!==doc.revision) {
        throw Error('Project updated. Read the saved transcript again.')
      } else if (speaker) {
        speakerReview={revision,payload}
        const result=data.review
        status.textContent=`${result.before} → ${result.after} · ${result.segments} segments, ${result.words} timed words.`
      } else {
        showMatches({...data.report,query:payload.query})
      }
    } catch(error) {
      if (context!==session) return
      speakerReview=null
      status.textContent=error.message
      if (error.status===409) await reloadState().catch(()=>{})
    } finally {
      pending=false
      sync()
    }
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
    RecordingSlate.mount(id => {
      el('source').value = id
      resetTranscript()
      sync()
      el('source').focus()
    })
    const open = event => {
      session = {prefix:projectPrefix, opener:event.currentTarget}
      folder = ''
      rendered = ''
      preview = null
      checked = null
      resetTranscript()
      el('transcript-file').value = ''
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
      RecordingSlate.close()
    })
    el('dialog').addEventListener('click', event => {
      const transcriptAction = event.target.closest('[data-transcript-action]')?.dataset.transcriptAction
      if (transcriptAction) { requestTranscript(transcriptAction); return }
      const action = event.target.closest('[data-recording-action]')?.dataset.recordingAction
      if (!action) return
      if (action === 'browse') request(action, folder)
      else if (action === 'parent') request('browse', folder.split('/').slice(0, -1).join('/'))
      else request(action)
    })
    el('source').addEventListener('change', () => { resetTranscript(); sync() })
    el('transcript-file').addEventListener('change', () => { resetTranscript(); sync() })
    el('transcript-replace').addEventListener('change', sync)
    el('transcript-search').addEventListener('input', () => {
      if (!transcript) return
      if (transcript.preview) {
        transcript.limit=50
        showTranscript()
      } else if (search) {
        search=null
        showTranscript()
        sync()
      }
    })
    el('transcript-search-form').addEventListener('submit', event=>{
      event.preventDefault()
      if (!transcript?.preview) requestReview({action:'search',query:el('transcript-search').value,offset:0,limit:pageSize})
    })
    el('transcript-previous').addEventListener('click',()=>{
      if (search?.offset) requestReview({action:'search',query:search.query,offset:Math.max(0,search.offset-pageSize),limit:pageSize})
    })
    el('transcript-next').addEventListener('click',()=>{
      if (search?.next_offset!=null) requestReview({action:'search',query:search.query,offset:search.next_offset,limit:pageSize})
    })
    el('transcript-clear').addEventListener('click',()=>{
      search=null
      showTranscript()
      el('transcript-search').focus()
    })
    el('speaker-form').addEventListener('input',event=>{
      if (event.target===el('speaker-filter')) showSpeakerOptions()
      speakerReview=null
      el('speaker-status').textContent=''
      sync()
    })
    el('speaker-form').addEventListener('submit',event=>{
      event.preventDefault()
      const {speaker,name,restore}=event.currentTarget.elements
      requestReview({action:'preview_speaker',speaker:speaker.value,
        name:restore.checked?{action:'restore'}:{action:'set',name:name.value}})
    })
    el('speaker-apply').addEventListener('click',()=>{
      if (speakerReview?.revision===doc.revision) requestReview({...speakerReview.payload,action:'rename_speaker'})
    })
    el('path').addEventListener('input', () => {
      preview = null
      showMetadata(el('probe'), null)
      sync()
    })
  }

  return {dialog,mount,sync}
})()
