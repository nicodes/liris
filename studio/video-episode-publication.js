/* global $, doc, jsonReply, projectPrefix, reloadState */
const EpisodePublicationStudio = (() => {
  const el = name => $('#episode-publication-' + name)
  let data, revision, pending, activeProgram

  function markup() {
    return `<details id="episode-publication-panel" hidden>
      <summary>Captions and publication copy</summary>
      <p id="episode-publication-status" role="status"></p>
      <button type="button" id="episode-publication-reload">Refresh from approved cut</button>
      <section id="episode-publication-editor" hidden>
        <h4>Captions</h4>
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
    el('chapter').elements.text.value = part?.title.text ?? ''
    el('chapter').hidden = !part
    el('copy').elements.text.value = data?.fields[field]?.text ?? ''
    if (updateFrame && item && activeProgram?.clock) {
      const clock = activeProgram.clock
      el('frame').elements.frame.value = Math.min(activeProgram.frame_count-1,Math.ceil(item.start_us*clock.numerator/(clock.denominator*1e6)))
    }
  }

  function render() {
    el('editor').hidden = !data
    if (!data) return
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
    syncFields(true)
  }

  function download(name, body, type) {
    const link=document.createElement('a')
    link.href=URL.createObjectURL(new Blob([body],{type}))
    link.download=name; link.click()
    setTimeout(()=>URL.revokeObjectURL(link.href),1000)
  }

  async function request(input) {
    if (pending || !activeProgram || !el('panel').open) return
    const origin=projectPrefix, expected=doc.revision
    pending=true
    el('panel').setAttribute('aria-busy','true')
    el('status').textContent='Working…'
    try {
      const response=await fetch(`${origin}/episode-publication?revision=${expected}`,{
        method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify(input),
      })
      if (response.status===409) await reloadState()
      const result=await jsonReply(response)
      if (origin!==projectPrefix || !el('panel').open) return
      if (input.action==='caption_file') download(`episode.${input.format}`,result.text,'text/plain;charset=utf-8')
      else if (input.action==='metadata_file') download('episode-metadata.json',JSON.stringify(result.metadata,null,2),'application/json')
      else if (input.action==='frame') {
        el('picture').src=`data:image/png;base64,${result.png}`
        el('picture').hidden=false
      } else {
        data=result.publication; revision=result.revision
        el('picture').hidden=true
        if (input.action==='edit') await reloadState()
        render()
      }
      el('status').textContent=input.action==='edit' ? 'Publication edit saved.' : ''
    } catch (error) {
      if (origin===projectPrefix) el('status').textContent=error.message
    } finally {
      pending=false
      el('panel').setAttribute('aria-busy','false')
    }
  }

  function sync(program) {
    activeProgram=program
    el('panel').hidden=!program
    if (!program) { el('panel').open=false; data=null; revision=null; return }
    if (el('panel').open && revision!==doc.revision) request({action:'read'})
  }

  function mount() {
    el('panel').addEventListener('toggle',()=>{
      if(el('panel').open) request({action:'read'})
      else { data=null; revision=null; el('picture').hidden=true; render() }
    })
    el('reload').onclick=()=>request({action:'read'})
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
