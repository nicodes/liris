/* global $, doc, jsonReply, projectPrefix, reloadState */
const EpisodePublicationStudio = (() => {
  const el = name => $('#episode-publication-' + name)
  let data, revision, pending, activeProgram, passInfo, passRevision, passPlan, passIssues=[], reportPage=0
  let panelSession=0

  function markup() {
    return `<details id="episode-publication-panel" hidden>
      <summary>Captions and publication copy</summary>
      <p id="episode-publication-status" role="status"></p>
      <button type="button" id="episode-publication-reload">Refresh from approved cut</button>
      <section id="episode-publication-editor" hidden>
        <h4>Captions</h4>
        <details id="episode-publication-pass">
          <summary>Reviewed caption pass</summary>
          <form id="episode-publication-pass-form">
            <label for="episode-publication-pass-clip">Approved clip</label>
            <select id="episode-publication-pass-clip"></select>
            <p id="episode-publication-pass-context"></p>
            ${EpisodeCaptionEditor.markup()}
            <label><input id="episode-publication-pass-uncovered" type="checkbox"> Allow uncovered generated timing after review</label>
            <label id="episode-publication-pass-ack-label" hidden><input id="episode-publication-pass-ack" type="checkbox"> Keep existing corrections for this clip dormant until the pass is cleared</label>
            <div class="episode-actions">
              <button id="episode-publication-pass-preview" type="submit">Preview caption pass</button>
              <button id="episode-publication-pass-save" type="button">Approve caption pass</button>
              <button id="episode-publication-pass-clear" type="button">Clear caption pass</button>
            </div>
          </form>
          <p id="episode-publication-pass-status" role="status"></p>
          <p id="episode-publication-pass-report-count" aria-live="polite"></p>
          <ul id="episode-publication-pass-report" aria-label="Caption pass review"></ul>
          <div id="episode-publication-pass-report-controls" class="episode-actions" hidden>
            <button type="button" id="episode-publication-pass-report-prev">Previous issues</button>
            <button type="button" id="episode-publication-pass-report-next">Next issues</button>
          </div>
        </details>
        <form id="episode-publication-cue" class="episode-actions">
          <label>Cue<select name="id" required></select></label>
          <label>Caption text<textarea name="text" rows="2" maxlength="400"></textarea></label>
          <button type="submit" value="save">Save caption correction</button>
          <button type="submit" value="clear">Use generated caption</button>
        </form>
        <form id="episode-publication-frame" class="episode-actions">
          <label>Episode frame<input name="frame" type="number" min="0" step="1" value="0" required></label>
          <label><input type="checkbox" name="burn" checked> Burn caption into preview</label>
          <button type="submit">Preview caption frame</button>
        </form>
        <img id="episode-publication-picture" alt="Approved source picture with optional caption" hidden>
        <div class="episode-actions">
          <button type="button" data-publication-download="srt">Download SRT</button>
          <button type="button" data-publication-download="vtt">Download WebVTT</button>
        </div>
        <h4>Publication copy</h4>
        <form id="episode-publication-copy" class="episode-actions">
          <label>Section<select name="field"><option value="title">Title</option><option value="description">Description</option><option value="show_notes">Show notes</option></select></label>
          <label>Text<textarea name="text" rows="4" maxlength="8000"></textarea></label>
          <button type="submit" value="save">Save copy</button>
          <button type="submit" value="clear">Use drafted copy</button>
        </form>
        <form id="episode-publication-chapter" class="episode-actions">
          <label>Chapter<select name="id" required></select></label>
          <label>Chapter title<input name="text" maxlength="160"></label>
          <button type="submit" value="save">Save chapter title</button>
          <button type="submit" value="clear">Use drafted title</button>
        </form>
        <form id="episode-publication-markers">
          <fieldset><legend>Public chapter markers</legend><div id="episode-publication-marker-options"></div></fieldset>
          <button type="submit">Set public markers</button>
        </form>
        <button type="button" data-publication-download="metadata">Download publication JSON</button>
        <ul id="episode-publication-stale" aria-label="Publication drafts needing review"></ul>
      </section>
    </details>`
  }

  const seconds = us => `${(us/1e6).toFixed(3)} s`
  const cue = () => data?.cues.find(item=>item.id===el('cue').elements.id.value)
  const chapter = () => data?.chapters.find(item=>item.id===el('chapter').elements.id.value)

  function options(select, items) {
    const previous = select.value
    select.replaceChildren(...items.map(([id,label])=>new Option(label,id)))
    if (items.some(([id])=>id===previous)) select.value = previous
  }

  function syncFields(updateFrame) {
    const item = cue(), part = chapter()
    const field = el('copy').elements.field.value
    el('cue').elements.text.value = item?.correction?.text ?? item?.text ?? ''
    el('cue').hidden = !item
    el('cue').elements.text.readOnly = Boolean(item?.reviewed_pass)
    for (const button of el('cue').querySelectorAll('button')) button.disabled=Boolean(item?.reviewed_pass)
    el('chapter').elements.text.value = part?.title.text ?? ''
    el('chapter').hidden = !part
    el('copy').elements.text.value = data?.fields[field]?.text ?? ''
    if (updateFrame && item && activeProgram?.clock) {
      const clock = activeProgram.clock
      el('frame').elements.frame.value = Math.min(activeProgram.frame_count-1,Math.ceil(item.start_us*clock.numerator/(clock.denominator*1e6)))
    }
  }

  const passStatus = (message='') => { el('pass-status').textContent=message }
  const passClip = () => el('pass-clip').value

  function renderPassControls() {
    EpisodeCaptionEditor.sync(doc?.revision,Boolean(pending))
    const ready=Boolean(passInfo && passClip()===passInfo.clip && EpisodeCaptionEditor.ready() && !pending)
    if (passPlan && passPlan.revision!==doc.revision) {
      passPlan=null
      passIssues=[]
      renderPassIssues()
    }
    el('pass-preview').disabled=!ready
    el('pass-save').disabled=!ready || !passPlan?.review
    el('pass-clear').disabled=!ready || !passInfo?.saved
    el('pass-clip').disabled=Boolean(pending)
  }

  function clearPassPreview() {
    passPlan=null
    passIssues=[]
    reportPage=0
    renderPassIssues()
    passStatus('')
    renderPassControls()
  }

  function readPass() {
    clearPassPreview()
    passInfo=null
    EpisodeCaptionEditor.close()
    renderPassControls()
    if (passClip()) request({action:'caption_pass_read',clip:passClip()})
  }

  function formatPassContext(result) {
    const exact = EpisodeCaptionEditor.seconds
    el('pass-context').textContent=`Clip clock 0–${exact(result.duration_us)} s. Program clock starts at ${exact(result.start_us)} s.`
    EpisodeCaptionEditor.load(result,passRevision,projectPrefix)
    passStatus(result.saved_stale_reason || (result.saved?'A reviewed pass is saved for this clip.':''))
  }

  function renderPassIssues() {
    const size=12,start=reportPage*size
    const visible=passIssues.slice(start,start+size)
    el('pass-report-count').textContent=visible.length?`Review items ${start+1}–${start+visible.length} of ${passIssues.length}.`:''
    el('pass-report').replaceChildren(...visible.map(text=>{
      const item=document.createElement('li')
      item.textContent=text
      return item
    }))
    el('pass-report-controls').hidden=passIssues.length<=size
    el('pass-report-prev').disabled=!reportPage
    el('pass-report-next').disabled=start+size>=passIssues.length
  }

  function showPassReview(result, spec, atRevision) {
    passPlan=result.review ? {review:result.review,spec,revision:atRevision} : null
    const exact=EpisodeCaptionEditor.seconds
    passIssues=[
      ...result.blockers,
      ...result.uncovered.map(interval=>`Uncovered generated time: ${exact(interval.start_us)}–${exact(interval.end_us)} s (${interval.cue}).`),
      ...result.hidden_corrections.map(correction=>`Hidden until reset: ${correction.text} (${correction.id}).`)
    ]
    reportPage=0
    renderPassIssues()
    const count=spec.cues.length
    passStatus(result.review ? `${count} cues checked. Review the timing and wording, then approve this exact pass.` : 'Resolve the coverage or correction review before approval.')
  }

  function render() {
    el('editor').hidden = !data
    if (!data) return
    options(el('pass-clip'),(activeProgram.clips || []).map(item=>item.clip || item).map(item=>[item.id,item.id]))
    options(el('cue').elements.id,data.cues.map(item=>[item.id,`${seconds(item.start_us)} · ${item.text.replaceAll('\n',' ')}`]))
    options(el('chapter').elements.id,data.chapters.map(item=>[item.id,`${seconds(item.start_us)} · ${item.title.text}`]))
    el('frame').elements.frame.max = activeProgram.frame_count-1
    const markers = (doc.timeline_markers||[]).filter(marker=>marker.kind==='chapter')
    el('marker-options').replaceChildren(...markers.map(marker=>{
      const label=document.createElement('label'), checkbox=document.createElement('input')
      checkbox.type='checkbox'; checkbox.value=marker.id; checkbox.name='marker'
      checkbox.checked=data.public_markers.includes(marker.id)
      label.append(checkbox,` ${marker.name}`)
      return label
    }))
    el('markers').hidden = !markers.length && !data.missing_markers.length
    const stale = el('stale')
    stale.replaceChildren()
    const messages = []
    for (const [name,field] of Object.entries(data.fields)) if(field.stale) messages.push(`Review ${name.replaceAll('_',' ')}.`)
    for (const item of data.cues) if(item.correction?.stale) messages.push(`Review the caption correction at ${seconds(item.start_us)}.`)
    for (const item of data.chapters) if(item.title.stale) messages.push(`Review the chapter title at ${seconds(item.start_us)}.`)
    for (const id of data.missing_markers) messages.push(`Public marker ${id} is absent from the approved cut.`)
    if (data.missing_transcripts.length) messages.push(`${data.missing_transcripts.length} approved recordings have no transcript.`)
    for (const message of [...new Set(messages)]) {
      const li=document.createElement('li'); li.textContent=message; stale.append(li)
    }
    for (const [action, entries] of [['caption',data.removed_corrections],['chapter',data.removed_chapters]]) {
      for (const item of entries) {
        const row=document.createElement('li'), button=document.createElement('button')
        row.textContent=`Removed ${action} with saved text: ${item.text} `
        button.type='button'; button.textContent='Clear removed correction'
        button.onclick=()=>request({action:'edit',edit:{action,id:item.id,text:null}})
        row.append(button); stale.append(row)
      }
    }
    for (const pass of data.caption_passes ?? []) {
      if (pass.state!=='stale') continue
      const row=document.createElement('li'), button=document.createElement('button')
      row.textContent=`Caption pass for ${pass.clip}: ${pass.reason}. `
      button.type='button'
      button.textContent='Clear stale caption pass'
      button.onclick=()=>request({action:'caption_pass_edit',edit:{action:'clear',clip:pass.clip}})
      row.append(button)
      stale.append(row)
    }
    syncFields(true)
    renderPassControls()
  }

  function download(name, body, type) {
    const link=document.createElement('a')
    link.href=URL.createObjectURL(new Blob([body],{type}))
    link.download=name; link.click()
    setTimeout(()=>URL.revokeObjectURL(link.href),1000)
  }

  async function request(input, expected=doc.revision, recoveryClip) {
    const panel=el('panel'), origin=projectPrefix, session=panelSession
    const isCurrent=()=>origin===projectPrefix && panel===el('panel')
      && session===panelSession && panel.open && activeProgram
    if (!isCurrent() || pending?.isCurrent()) return
    const operation={isCurrent}
    let refreshPass=false, conflictedClip
    pending=operation
    renderPassControls()
    panel.setAttribute('aria-busy','true')
    el('status').textContent='Working…'
    try {
      const response=await fetch(`${origin}/episode-publication?revision=${expected}`,{
        method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify(input),
      })
      if (response.status===409 && isCurrent()) {
        if (input.action==='caption_pass_preview') conflictedClip=input.pass.clip
        if (input.action==='caption_pass_edit') conflictedClip=input.edit.pass?.clip ?? input.edit.clip
        await reloadState()
      }
      const result=await jsonReply(response)
      if (!isCurrent() || (input.action==='read' && result.revision!==doc.revision)) return
      if (input.action==='caption_file') download(`episode.${input.format}`,result.text,'text/plain;charset=utf-8')
      else if (input.action==='metadata_file') download('episode-metadata.json',JSON.stringify(result.metadata,null,2),'application/json')
      else if (input.action==='caption_pass_read') {
        if (passClip()!==input.clip || result.revision!==doc.revision) return
        passInfo=result.caption_pass
        passRevision=result.revision
        formatPassContext(passInfo)
      } else if (input.action==='caption_pass_preview') {
        if (passClip()!==input.pass.clip || result.revision!==doc.revision) return
        showPassReview(result.caption_pass,input.pass,result.revision)
      } else if (input.action==='frame') {
        el('picture').src=`data:image/png;base64,${result.png}`
        el('picture').hidden=false
      } else {
        data=result.publication; revision=result.revision
        el('picture').hidden=true
        if (input.action==='edit' || input.action==='caption_pass_edit') {
          if (input.edit?.action==='apply' && input.edit.pass?.clip)
            EpisodeCaptionEditor.saved(input.edit.pass.clip)
          passPlan=null
          passInfo=null
          await reloadState()
          if (!isCurrent()) return
        }
        refreshPass=el('pass').open && (!passInfo || passRevision!==revision)
        render()
      }
      if (recoveryClip && !Array.from(el('pass-clip').options).some(option=>option.value===recoveryClip)) {
        el('pass-clip').selectedIndex=-1
        el('status').textContent='This clip is no longer in the approved cut. Choose a clip to continue.'
      } else {
        el('status').textContent=input.action==='edit' || input.action==='caption_pass_edit' ? 'Publication edit saved.' : ''
      }
    } catch (error) {
      if (isCurrent()) {
        el('status').textContent=error.message
        if (input.action.startsWith('caption_pass_')) passStatus(error.message)
      }
    } finally {
      if (pending===operation) {
        pending=undefined
        panel.setAttribute('aria-busy','false')
        if (isCurrent()) {
          renderPassControls()
          if (conflictedClip && doc.revision!==expected) request({action:'read'},doc.revision,conflictedClip)
          else if (refreshPass) readPass()
        }
      }
    }
  }

  function sync(program) {
    activeProgram=program
    el('panel').hidden=!program
    if (!program) { el('panel').open=false; data=null; revision=null; passInfo=null; passPlan=null; EpisodeCaptionEditor.close(); return }
    renderPassControls()
    if (el('panel').open && revision!==doc.revision) request({action:'read'})
  }

  function mount() {
    EpisodeCaptionEditor.mount(clearPassPreview)
    el('panel').addEventListener('toggle',()=>{
      if(el('panel').open) request({action:'read'})
      else {
        panelSession++
        data=null; revision=null; passInfo=null; passPlan=null
        EpisodeCaptionEditor.close(); el('picture').hidden=true; render()
      }
    })
    el('reload').onclick=()=>request({action:'read'})
    el('pass').addEventListener('toggle',()=>{
      if (el('pass').open) readPass()
      else {passInfo=null;passPlan=null;EpisodeCaptionEditor.close()}
    })
    el('pass-clip').onchange=readPass
    el('pass-report-prev').onclick=()=>{reportPage--;renderPassIssues();el('pass-report-count').scrollIntoView({block:'nearest'})}
    el('pass-report-next').onclick=()=>{reportPage++;renderPassIssues();el('pass-report-count').scrollIntoView({block:'nearest'})}
    el('pass-form').onsubmit=event=>{
      event.preventDefault()
      if (!passInfo || !EpisodeCaptionEditor.ready()) return
      try {
        const pass=EpisodeCaptionEditor.spec()
        clearPassPreview()
        request({action:'caption_pass_preview',pass},EpisodeCaptionEditor.revision())
      } catch (error) {passStatus(error.message)}
    }
    el('pass-save').onclick=()=>{
      if (passPlan && passPlan.revision===doc.revision && EpisodeCaptionEditor.ready())
        request({action:'caption_pass_edit',edit:{action:'apply',pass:passPlan.spec,review:passPlan.review}},passPlan.revision)
    }
    el('pass-clear').onclick=()=>{
      if (passInfo?.saved && EpisodeCaptionEditor.ready())
        request({action:'caption_pass_edit',edit:{action:'clear',clip:passClip()}},EpisodeCaptionEditor.revision())
    }

    el('cue').elements.id.onchange=()=>syncFields(true)
    el('chapter').elements.id.onchange=()=>syncFields(false)
    el('copy').elements.field.onchange=()=>syncFields(false)
    for (const [form, action, key] of [['cue','caption','id'],['chapter','chapter','id'],['copy','metadata','field']]) {
      el(form).onsubmit=event=>{
        event.preventDefault()
        const fields=event.currentTarget.elements
        request({action:'edit',edit:{action,[key]:fields[key].value,text:event.submitter?.value==='clear'?null:fields.text.value}})
      }
    }
    el('markers').onsubmit=event=>{
      event.preventDefault()
      const ids=[...event.currentTarget.querySelectorAll('input:checked')].map(input=>input.value)
      request({action:'edit',edit:{action:'public_markers',ids}})
    }
    el('frame').onsubmit=event=>{
      event.preventDefault()
      const fields=event.currentTarget.elements
      request({action:'frame',frame:fields.frame.valueAsNumber,burn:fields.burn.checked})
    }
    for (const button of el('panel').querySelectorAll('[data-publication-download]')) {
      button.onclick=()=>button.dataset.publicationDownload==='metadata' ? request({action:'metadata_file'})
        : request({action:'caption_file',format:button.dataset.publicationDownload})
    }
  }

  return {markup,mount,sync}
})()
