/* global $, EpisodeAudioStudio, EpisodeGraphicsStudio, EpisodePublicationStudio, ProductInsertStudio, doc, jsonReply, mode, projectPrefix, reloadState */
const EpisodeStudio = (() => {
  const el = name => $('#video-episode-' + name)
  let context
  let state
  let pending
  let speechRevision
  let speechAudioUrl
  let selectedSegment

  function dialog() {
    return `<dialog id="video-episode-dialog" aria-labelledby="video-episode-title">
      <header class="video-track-heading"><h2 id="video-episode-title">Episode cut</h2>
        <form method="dialog"><button type="submit">Close</button></form>
      </header>
      <form id="video-episode-proposal">
        <label>Proposal JSON<textarea name="proposal" rows="5" required spellcheck="false"></textarea></label>
        <div class="episode-actions"><button type="submit" value="preview">Preview proposal</button>
        <button type="submit" value="save">Save draft</button></div>
      </form>
      <section id="video-episode-preview" aria-label="Proposal preview" hidden></section>
      <details id="video-episode-speech">
        <summary>Choose passages from speech</summary>
        <form id="video-episode-speech-search" class="episode-actions">
          <label>Recording<select name="recording" required></select></label>
          <label>Spoken phrase<input name="phrase" maxlength="256" type="search"></label>
          <label>Minimum transcript gap (seconds)<input type="number" name="pause" min="0" step="0.1"></label>
          <button type="submit">Find passages</button>
        </form>
        <ul id="video-episode-speech-results" aria-label="Matches and gaps"></ul>
        <form id="video-episode-speech-range" class="episode-actions">
          <label>First word ID<input name="first" type="number" min="1" step="1"></label>
          <label>Last word ID<input name="last" type="number" min="1" step="1"></label>
          <button type="submit" value="range">Check range</button>
          <button type="submit" value="before">Before selection</button>
          <button type="submit" value="start">Preview picture and sound</button>
          <button type="submit" value="end">Near end</button>
        </form>
        <p id="video-episode-speech-proof" role="status"></p>
        <img id="video-episode-speech-image" alt="Original recording preview" hidden>
        <audio id="video-episode-speech-audio" controls hidden></audio>
        <form id="video-episode-speech-stage" class="episode-actions">
          <label>Choice ID<input name="id" maxlength="128" required></label>
          <label>Reason for keeping this passage<input name="reason" maxlength="512" required></label>
          <div id="video-episode-speech-brief" class="episode-actions">
            <label>Episode audience<input name="audience" maxlength="512"></label>
            <label>Target length (seconds)<input name="target" type="number" min="0.001" step="0.001"></label>
          </div>
          <button type="submit">Add selected passage</button>
        </form>
        <form id="video-episode-speech-trim" class="episode-actions" hidden>
          <label>Choice to trim<select name="choice" required></select></label>
          <button type="submit">Trim choice to selection</button>
        </form>
        <form id="video-episode-speech-correction" class="episode-actions">
          <label>Word ID to correct<input name="word" type="number" min="1" step="1" required></label>
          <label>Corrected word<input name="text" maxlength="512" required></label>
          <label>Corrected segment text (optional)<input name="segment" maxlength="8192"></label>
          <button type="submit">Save text correction</button>
        </form>
      </details>
      <section aria-labelledby="video-episode-draft-title">
        <h3 id="video-episode-draft-title">Draft choices</h3>
        <p id="video-episode-draft-status"></p>
        <ol id="video-episode-choices"></ol>
        <div class="episode-actions">
          <button type="button" id="video-episode-review">Re-review latest revision</button>
          <button type="button" id="video-episode-apply">Apply approved choices</button>
        </div>
        <div id="video-episode-draft-report"></div>
      </section>
      <section aria-labelledby="video-episode-program-title">
        <h3 id="video-episode-program-title">Approved program</h3>
        <div id="video-episode-program"></div>
      </section>
      ${EpisodeAudioStudio.markup()}
      ${EpisodePublicationStudio.markup()}
      ${EpisodeGraphicsStudio.markup()}
      ${ProductInsertStudio.markup()}
      <p id="video-episode-status" role="status"></p>
    </dialog>`
  }

  function node(tag, text) {
    const element = document.createElement(tag)
    if (text !== undefined) element.textContent = text
    return element
  }

  function action(name, edit, disabled) {
    const button = node('button', name)
    button.type = 'button'
    button.disabled = Boolean(disabled)
    button.addEventListener('click', () => request({action:'edit',edit}))
    return button
  }

  function seconds(us) {
    return `${(us / 1e6).toFixed(3)} s`
  }

  function recordingName(id) {
    return doc.recordings?.find(source => source.id === id)?.path ?? id
  }

  function range(source) {
    return `${recordingName(source.recording)} · ${seconds(source.start_us)} – ${seconds(source.end_us)}`
  }

  function report(target, result) {
    target.replaceChildren()
    if (!result) return
    target.append(node('p', `${seconds(result.duration_us)} of ${seconds(result.brief.target_duration_us)} target · ${result.frame_count} frames · ${result.sample_count} audio samples`))
    if (result.uncovered_protected.length) {
      target.append(node('p', `Uncovered protected moments: ${result.uncovered_protected.join(', ')}`))
    }
    for (const [key, label] of [['kept','Kept source ranges'],['omitted','Omitted source ranges']]) {
      const details = node('details')
      details.append(node('summary', label+` (${result[key].length})`))
      const list = node('ul')
      list.append(...result[key].map(item => node('li', range(item))))
      details.append(list)
      target.append(details)
    }
  }

  function choiceRow(choice, index, choices, stale) {
    const {clip, decision, locked} = choice
    const {id, source, reason} = clip
    const item = node('li')
    const heading = node('h4', id)
    item.append(heading, node('p', range(source)), node('p', reason),
      node('p', decision[0].toUpperCase()+decision.slice(1)+(locked ? ' · Locked' : '')))
    const buttons = node('div')
    buttons.className = 'episode-actions'
    const disabled = locked || stale
    buttons.append(
      action('Accept', {action:'decide', id, decision:'accepted'}, disabled || decision==='accepted'),
      action('Reject', {action:'decide', id, decision:'rejected'}, disabled || decision==='rejected'),
      action('Move up', {action:'move', id, index:index-1}, disabled || index===0 || choices[index-1]?.locked),
      action('Move down', {action:'move', id, index:index+1}, disabled || index===choices.length-1 || choices[index+1]?.locked),
      action(locked ? 'Unlock' : 'Lock', {action:'lock', id, locked:!locked}, stale),
    )
    const details = node('details')
    details.append(node('summary', 'Trim range'))
    const form = node('form')
    form.className = 'episode-actions'
    for (const [name, label] of [['start_us','Start (µs)'],['end_us','End (µs)']]) {
      const field = node('label', label)
      const input = node('input')
      Object.assign(input, {name, value:source[name], type:'number', min:'0', step:'1', required:true, disabled})
      field.append(input)
      form.append(field)
    }
    const trim = node('button','Save trim')
    trim.type = 'submit'
    trim.disabled = disabled
    form.append(trim)
    form.addEventListener('submit', event => {
      event.preventDefault()
      const start_us = Number(form.elements.start_us.value), end_us = Number(form.elements.end_us.value)
      if (!Number.isSafeInteger(start_us) || !Number.isSafeInteger(end_us)) {
        el('status').textContent = 'Enter exact whole microseconds.'
        return
      }
      request({action:'edit',edit:{action:'trim',id,start_us,end_us}})
    })
    details.append(form)
    item.append(buttons, details)
    return item
  }

  function render() {
    const choices = state?.draft?.choices ?? []
    const stale = state?.draft_stale
    el('choices').replaceChildren(...choices.map((choice,index) => choiceRow(choice,index,choices,stale)))
    el('draft-status').textContent = stale ? 'Project changed. Re-review the draft before applying choices.'
      : state?.draft_preview_error ?? (state?.draft ? '' : 'No saved draft.')
    el('review').hidden = !stale
    el('apply').disabled = !choices.length || Boolean(stale) || choices.some(choice => choice.decision==='pending')
      || !choices.some(choice => choice.decision==='accepted')
    report(el('draft-report'), state?.draft_preview)
    report(el('program'), state?.program)
    if (!state?.program) el('program').textContent = 'No approved program.'
    EpisodePublicationStudio.sync(state?.program)
    EpisodeGraphicsStudio.sync(state?.program)
    ProductInsertStudio.sync(state?.program)
    const sources = (doc.recordings || []).filter(item => item.transcript)
    const recording = el('speech-search').elements.recording
    const selected = recording.value
    recording.replaceChildren(...sources.map(item => new Option(item.path,item.id)))
    if (sources.some(item => item.id === selected)) recording.value = selected
    if (!sources.length) recording.replaceChildren(new Option('No recording with a transcript',''))
    el('speech-brief').hidden = Boolean(state?.draft)
    el('speech-trim').hidden = !choices.length
    const choice = el('speech-trim').elements.choice, prior = choice.value
    choice.replaceChildren(...choices.filter(item=>!item.locked).map(item=>new Option(item.clip.id,item.clip.id)))
    if ([...choice.options].some(option=>option.value===prior)) choice.value = prior
    if (speechRevision !== undefined && speechRevision !== doc.revision) clearSpeech()
  }

  function clearSpeech() {
    speechRevision = undefined
    selectedSegment = undefined
    el('speech-results').replaceChildren()
    el('speech-proof').textContent = ''
    clearSpeechMedia()
  }

  function clearSpeechMedia() {
    if (speechAudioUrl) URL.revokeObjectURL(speechAudioUrl)
    speechAudioUrl = undefined
    for (const name of ['speech-image','speech-audio']) {
      const media = el(name)
      media.hidden = true
      media.removeAttribute('src')
    }
  }

  function selection() {
    const range = el('speech-range').elements
    const recording = el('speech-search').elements.recording.value
    if (recording && selectedSegment) return {recording,segment:selectedSegment}
    const first_word = range.first.valueAsNumber, last_word = range.last.valueAsNumber
    if (!recording || !Number.isSafeInteger(first_word) || !Number.isSafeInteger(last_word)) {
      throw Error('Choose a recording and both word IDs.')
    }
    return {recording,first_word,last_word}
  }

  function chooseWords(first, last) {
    selectedSegment = undefined
    const fields = el('speech-range').elements
    fields.first.value = first
    fields.last.value = last
    el('speech-correction').elements.word.value = first
  }

  function showSpeechResults(results) {
    const rows = []
    for (const proof of results.matches) {
      const item = node('li')
      item.append(node('strong',proof.text),node('p',range(proof.source)),node('p',[proof.before,proof.after].filter(Boolean).join(' … ')))
      const button = node('button','Choose this take')
      button.type = 'button'
      button.onclick = () => {
        if (proof.segment) {
          chooseWords('','')
          selectedSegment = proof.segment
        } else chooseWords(proof.first_word,proof.last_word)
        el('speech-proof').textContent = `${range(proof.source)} · ${proof.text}`
      }
      item.append(button)
      rows.push(item)
    }
    for (const pause of results.pauses) {
      const item = node('li',`Transcript gap · ${range(pause.source)} · ${pause.before} … ${pause.after}`)
      const button = node('button','Choose words around gap')
      button.type = 'button'
      button.onclick = () => chooseWords(pause.before_word,pause.after_word)
      item.append(button)
      rows.push(item)
    }
    el('speech-results').replaceChildren(...rows)
    el('speech-proof').textContent = `${results.matches.length} matching passages · ${results.pauses.length} gaps${results.more_matches || results.more_pauses ? ' · Results limited' : ''}`
  }

  async function requestSpeech(input) {
    if (!context || pending) return
    const origin = context, revision = doc.revision
    pending = origin
    el('speech-proof').textContent = 'Working…'
    try {
      const response = await fetch(`${origin.prefix}/speech?revision=${revision}`, {
        method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify(input),
      })
      if (response.status===409) await reloadState()
      const data = await jsonReply(response)
      if (origin !== context) return
      if (input.action==='correct') {
        await reloadState()
        if (origin !== context) return
        clearSpeech()
        el('speech-proof').textContent = 'Text corrected.'
      } else {
        if (doc.revision !== revision) throw Error('Project changed. Repeat the transcript selection.')
        if (input.action==='search') clearSpeech()
        else clearSpeechMedia()
        speechRevision = revision
        if (input.action==='search') showSpeechResults(data.results)
        else {
          el('speech-proof').textContent = `${range(data.proof.source)} · ${data.proof.text}`
          if (data.media?.picture) {
            el('speech-image').src = `data:image/png;base64,${data.media.picture.png}`
            el('speech-image').hidden = false
          }
          if (data.media?.sound) {
            const audio = Uint8Array.from(atob(data.media.sound.wav), character=>character.charCodeAt(0))
            speechAudioUrl = URL.createObjectURL(new Blob([audio],{type:'audio/wav'}))
            el('speech-audio').src = speechAudioUrl
            el('speech-audio').hidden = false
          }
        }
      }
    } catch (error) {
      if (origin === context) el('speech-proof').textContent = error.message
    } finally {
      if (pending === origin) { pending = null; sync() }
    }
  }

  async function request(input) {
    if (!context || pending) return
    const origin = context
    const revision = doc.revision
    pending = origin
    el('dialog').setAttribute('aria-busy','true')
    el('status').textContent = ''
    try {
      const response = await fetch(`${origin.prefix}/episode?revision=${revision}`, {
        method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify(input),
      })
      if (response.status===409) await reloadState()
      const data = await jsonReply(response)
      if (origin !== context) return
      if (input.action==='preview') {
        report(el('preview'), data.preview)
        el('preview').hidden = false
        el('status').textContent = 'Preview ready.'
      } else {
        state = data
        render()
        if (input.action==='edit') {
          el('preview').hidden = true
          el('status').textContent = input.edit.action==='apply' ? 'Program applied.' : 'Draft saved.'
          await reloadState()
        }
      }
    } catch (error) {
      if (origin === context) el('status').textContent = error.message
    } finally {
      if (pending === origin) {
        pending = null
        el('dialog').setAttribute('aria-busy','false')
        if (input.action!=='read') sync()
      }
    }
  }

  function sync() {
    if (!context || !el('dialog').open) return
    if (projectPrefix !== context.prefix || mode !== 'video') {
      el('dialog').close()
      return
    }
    EpisodeAudioStudio.sync({prefix:projectPrefix,revision:doc.revision})
    if (state && state.revision !== doc.revision) request({action:'read'})
  }

  function mount() {
    EpisodeAudioStudio.mount()
    EpisodePublicationStudio.mount()
    EpisodeGraphicsStudio.mount()
    ProductInsertStudio.mount()
    el('open').addEventListener('click', () => {
      context = {prefix:projectPrefix}
      state = null
      el('proposal').reset()
      el('preview').hidden = true
      clearSpeech()
      render()
      el('dialog').showModal()
      EpisodeAudioStudio.sync({prefix:projectPrefix,revision:doc.revision})
      request({action:'read'})
    })
    el('dialog').addEventListener('close', () => {
      context = null
      pending = null
      el('dialog').setAttribute('aria-busy','false')
      el('open').focus()
      clearSpeech()
      EpisodeAudioStudio.sync(null)
    })
    el('proposal').addEventListener('submit', event => {
      event.preventDefault()
      try {
        const proposal = JSON.parse(event.currentTarget.elements.proposal.value)
        request(event.submitter?.value==='save' ? {action:'edit',edit:{action:'save',proposal}} : {action:'preview',proposal})
      } catch {
        el('status').textContent = 'Enter a valid JSON episode proposal.'
      }
    })
    el('proposal').addEventListener('input', () => { el('preview').hidden = true })
    el('review').addEventListener('click', () => request({action:'edit',edit:{action:'review'}}))
    el('apply').addEventListener('click', () => request({action:'edit',edit:{action:'apply'}}))
    el('speech-search').elements.recording.addEventListener('change', clearSpeech)
    el('speech-range').addEventListener('input', () => { selectedSegment = undefined; clearSpeechMedia() })
    el('speech-search').addEventListener('submit', event => {
      event.preventDefault()
      const fields = event.currentTarget.elements
      const search = {recording:fields.recording.value,phrase:fields.phrase.value.trim() || null,
        minimum_pause_us:fields.pause.value ? Math.round(fields.pause.valueAsNumber * 1e6) : null}
      requestSpeech({action:'search',search})
    })
    const selected = (event, action) => {
      event.preventDefault()
      try { action(selection()) }
      catch (error) { el('speech-proof').textContent = error.message }
    }
    el('speech-range').addEventListener('submit', event => selected(event, choice => {
      const value = event.submitter?.value
      requestSpeech({action:'preview',preview:{selection:choice,media:value==='range' ? null : value}})
    }))
    el('speech-stage').addEventListener('submit', event => selected(event, choice => {
      const fields = event.currentTarget.elements
      const edit = {action:'stage_speech',id:fields.id.value,reason:fields.reason.value,selection:choice}
      if (!state?.draft) edit.brief = {audience:fields.audience.value,target_duration_us:Math.round(fields.target.valueAsNumber * 1e6)}
      request({action:'edit',edit})
    }))
    el('speech-trim').addEventListener('submit', event => selected(event, choice => {
      request({action:'edit',edit:{action:'trim_speech',id:event.currentTarget.elements.choice.value,selection:choice}})
    }))
    el('speech-correction').addEventListener('submit', event => {
      event.preventDefault()
      const fields = event.currentTarget.elements
      requestSpeech({action:'correct',correction:{recording:el('speech-search').elements.recording.value,
        word:fields.word.valueAsNumber,text:fields.text.value,segment_text:fields.segment.value || null}})
    })
  }

  return {dialog,mount,sync}
})()
