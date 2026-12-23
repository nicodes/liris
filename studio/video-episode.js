/* global $, EpisodeAudioStudio, EpisodeGraphicsStudio, EpisodePublicationStudio, ProductInsertStudio, RecordingSlate, doc, jsonReply, mode, projectPrefix, reloadState */
const EpisodeStudio = (() => {
  const el = name => $('#video-episode-' + name)
  let context
  let state
  let pending
  let speechRevision
  let speechAudioUrl
  let selectedSegment
  let selectedClip
  let reviewRequest
  let reviewAudioUrl
  let reviewMedia
  const replacementDrafts = new Map()
  const holdDrafts = new Map()

  function dialog() {
    return `<dialog id="video-episode-dialog" aria-labelledby="video-episode-title">
      <header class="video-track-heading"><h2 id="video-episode-title">Episode cut</h2>
        <form method="dialog"><button type="submit">Close</button></form>
      </header>
      <nav class="episode-review-nav" aria-label="Episode editing">
        <button type="button" data-episode-jump="video-episode-draft">Review</button>
        <button type="button" data-episode-jump="video-episode-speech">Speech</button>
        <button type="button" data-episode-jump="video-episode-program-panel">Program</button>
        <button type="button" data-episode-jump="episode-audio-panel">Sound</button>
        <button type="button" data-episode-jump="episode-publication-panel">Captions</button>
        <button type="button" data-episode-jump="episode-graphics-panel">Graphics</button>
        <button type="button" data-episode-jump="product-insert-panel">Product view</button>
      </nav>
      <p id="video-episode-empty" hidden>No saved draft. Choose passages from a recording transcript or import a proposal to create one.</p>
      <section id="video-episode-draft" aria-labelledby="video-episode-draft-title" hidden>
        <div class="episode-review-summary">
          <div><h3 id="video-episode-draft-title" tabindex="-1">Draft choices</h3>
            <p id="video-episode-draft-status" role="status"></p>
            <p id="video-episode-duration"></p>
          </div>
          <div class="episode-actions">
            <span id="video-episode-applied" hidden><span aria-hidden="true">✓ </span>Current cut applied</span>
            <button type="button" id="video-episode-review">Re-review latest revision</button>
            <button type="button" id="video-episode-apply">Apply approved choices</button>
            <button type="button" id="video-episode-discard-all" hidden>Discard all replacements</button>
          </div>
        </div>
        <div id="video-episode-conflicts"></div>
        <div class="episode-review-grid">
          <aside class="episode-review-preview" aria-labelledby="video-episode-source-title">
            <h4 id="video-episode-source-title" tabindex="-1">Selected clip preview</h4>
            <p id="video-episode-source-range"></p>
            <div class="episode-actions">
              <button type="button" id="video-episode-source-start">Preview start</button>
              <button type="button" id="video-episode-source-end">Preview end</button>
            </div>
            <img id="video-episode-source-picture" alt="Preview frame from the selected recording" hidden>
            <audio id="video-episode-source-sound" controls preload="none" aria-label="Audio from the selected clip boundary" hidden></audio>
            <p id="video-episode-source-status" role="status"></p>
          </aside>
          <div class="episode-review-list">
            <div class="episode-review-filters">
              <label>Search choices<input type="search" id="video-episode-search" placeholder="Clip, recording, or reason"></label>
              <label>Filter choices<select id="video-episode-filter">
                <option value="all">All choices</option><option value="pending">Needs review</option>
                <option value="accepted">Accepted</option><option value="rejected">Rejected</option>
                <option value="locked">Locked</option>
              </select></label>
            </div>
            <p id="video-episode-counts" role="status"></p>
            <ol id="video-episode-choices" aria-label="Ordered cut choices"></ol>
            <p id="video-episode-no-matches" hidden>No matching choices.</p>
          </div>
        </div>
        <details id="video-episode-draft-details">
          <summary>Draft source ranges</summary><div id="video-episode-draft-report"></div>
        </details>
      </section>
      <p id="video-episode-status" role="status"></p>
      <details id="video-episode-speech">
        <summary>Choose passages from speech</summary>
        <form id="video-episode-speech-search" class="episode-actions">
          <label>Recording<select name="recording" required></select></label>
          <label>Spoken phrase<input name="phrase" maxlength="256" type="search"></label>
          <label>Minimum transcript gap (seconds)<input type="number" name="pause" min="0" step="0.1"></label>
          <button type="submit">Find passages</button>
        </form>
        <details id="video-episode-timing-panel">
          <summary>Check word timing</summary>
          <form id="video-episode-timing-query">
            <div class="episode-actions">
              <label>Issue type<select name="kind"><option value="zero">Zero duration</option><option value="overlap">Timing overlaps</option><option value="all">Both issues</option></select></label>
              <label><input name="approved" type="checkbox"> Approved cut only</label>
              <label>Approved clip<select name="clip"><option value="">All clips</option></select></label>
            </div>
            <details><summary>Source range</summary>
              <div class="episode-actions">
                <label>From source (µs)<input name="from" type="number" min="0" max="9007199254740991" step="1"></label>
                <label>To source (µs)<input name="to" type="number" min="1" max="9007199254740991" step="1"></label>
              </div>
            </details>
            <button type="submit">Check selected recording</button>
          </form>
          <p id="video-episode-timing-status" role="status"></p>
          <ol id="video-episode-timing-results" aria-label="Word timing findings"></ol>
          <div class="episode-actions" id="video-episode-timing-paging" hidden>
            <button id="video-episode-timing-previous" type="button">Previous timing results</button>
            <button id="video-episode-timing-next" type="button">Next timing results</button>
          </div>
        </details>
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
        <details id="video-episode-segment-correction">
          <summary>Correct segment timing and text</summary>
          <p>Find segment IDs in Recordings under the saved transcript.</p>
          <form id="video-episode-segment-load" class="episode-actions">
            <label>Segment ID<input name="segment" type="number" min="1" max="4294967295" step="1" required></label>
            <button type="submit">Load segment</button>
          </form>
          <form id="video-episode-segment-edit" hidden>
            <div class="episode-actions">
              <label>Start (µs)<input name="start" type="number" min="0" max="9007199254740991" step="1" required></label>
              <label>End (µs)<input name="end" type="number" min="1" max="9007199254740991" step="1" required></label>
            </div>
            <label>Segment text<textarea name="text" maxlength="8192" rows="3" required></textarea></label>
            <details id="video-episode-segment-words">
              <summary>Edit existing words</summary>
              <p id="video-episode-segment-word-count"></p>
              <div id="video-episode-segment-word-fields"></div>
            </details>
            <div class="episode-actions">
              <button type="submit">Preview segment correction</button>
              <button type="button" id="video-episode-segment-apply" disabled>Apply reviewed correction</button>
            </div>
          </form>
          <p id="video-episode-segment-status" role="status" aria-live="polite"></p>
          <section id="video-episode-segment-review" aria-label="Segment correction review" hidden></section>
        </details>
      </details>
      <section id="video-episode-program-panel" aria-labelledby="video-episode-program-title">
        <h3 id="video-episode-program-title" tabindex="-1">Approved program</h3>
        <div id="video-episode-program"></div>
      </section>
      ${EpisodeAudioStudio.markup()}
      ${EpisodePublicationStudio.markup()}
      ${EpisodeGraphicsStudio.markup()}
      ${ProductInsertStudio.markup()}
      <details id="video-episode-proposal-panel">
        <summary>Import a proposal</summary>
        <form id="video-episode-proposal">
          <label>Proposal JSON<textarea name="proposal" rows="5" required spellcheck="false"></textarea></label>
          <div class="episode-actions"><button type="submit" value="preview">Preview proposal</button>
          <button type="submit" value="save">Save draft</button></div>
        </form>
        <section id="video-episode-preview" aria-label="Proposal preview" hidden></section>
      </details>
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
    button.dataset.reviewControl = edit.action === 'decide' ? edit.decision
      : edit.action === 'move' ? name : edit.action
    button.disabled = Boolean(disabled)
    button.addEventListener('click', () => request({action:'edit',edit}))
    return button
  }

  function timecode(us) {
    const milliseconds = Math.floor(us / 1000)
    const digits = (value, width) => String(value).padStart(width, '0')
    return `${digits(Math.floor(milliseconds / 3600000), 2)}:${digits(Math.floor(milliseconds / 60000) % 60, 2)}:${digits(Math.floor(milliseconds / 1000) % 60, 2)}.${digits(milliseconds % 1000, 3)}`
  }

  function trimTime(input, original) {
    if (input === timecode(original)) return original
    const parts = /^(\d{2,}):([0-5]\d):([0-5]\d)(?:\.(\d{1,6}))?$/.exec(input.trim())
    if (!parts) return NaN
    return (Number(parts[1]) * 3600 + Number(parts[2]) * 60 + Number(parts[3])) * 1e6
      + Number((parts[4] ?? '').padEnd(6, '0'))
  }

  function recordingName(id) {
    return doc.recordings?.find(source => source.id === id)?.path ?? id
  }

  function range(source) {
    return `${recordingName(source.recording)} · ${timecode(source.start_us)} – ${timecode(source.end_us)}`
  }

  function report(target, result, includeSummary = true) {
    target.replaceChildren()
    if (!result) return
    if (includeSummary) {
      target.append(node('p', `${timecode(result.duration_us)} of ${timecode(result.brief.target_duration_us)} target · ${result.frame_count} frames · ${result.sample_count} audio samples`))
      target.append(...protectedConflicts(result))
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

  function protectedConflicts(result) {
    if (!result?.uncovered_protected.length) return []
    const heading = node('h4', 'Uncovered protected moments')
    const explanation = node('p', 'Keep each protected source range covered before applying the cut.')
    const list = node('ul')
    for (const id of result.uncovered_protected) {
      const moment = result.brief.protected.find(item => item.id === id)
      list.append(node('li', moment ? `${moment.label || id} · ${range(moment.source)}` : id))
    }
    return [heading, explanation, list]
  }

  function replacementEditor(clip, replacementPending, disabled, open) {
    const {id, source} = clip
    const candidates = (doc.recordings ?? []).filter(recording => replacementPending || recording.id !== source.recording)
    if (!candidates.length) return null
    const draft = replacementDrafts.get(id)
    const details = node('details')
    details.dataset.replaceEditor = id
    details.open = open
    const summary = node('summary', 'Replace source')
    summary.dataset.reviewControl = 'replace-source'
    const form = node('form')
    form.className = 'episode-actions episode-replacement'
    const picker = node('select')
    picker.name = 'recording'
    picker.required = true
    picker.disabled = disabled
    picker.dataset.reviewControl = 'replacement-recording'
    picker.replaceChildren(new Option('Choose a linked recording', ''), ...candidates.map(recording =>
      new Option(recording.path,recording.id)))
    picker.value = candidates.some(item => item.id === draft?.recording) ? draft.recording : ''
    const recording = node('label', 'Replacement recording')
    recording.append(picker)
    form.append(recording)
    for (const [name,label] of [['start_us','Replacement start timecode'],['end_us','Replacement end timecode']]) {
      const field = node('label', label)
      const input = node('input')
      Object.assign(input,{name,value:draft?.[name] ?? timecode(source[name]),type:'text',required:true,disabled})
      input.dataset.reviewControl = 'replacement-' + name
      field.append(input)
      form.append(field)
    }
    const save = node('button', 'Save replacement')
    save.type = 'submit'
    save.disabled = disabled
    save.dataset.reviewControl = 'save-replacement'
    form.append(save)
    form.addEventListener('input', () => {
      const {start_us,end_us} = form.elements
      replacementDrafts.set(id,{recording:picker.value,start_us:start_us.value,end_us:end_us.value})
    })
    form.addEventListener('submit', event => {
      event.preventDefault()
      const start_us = trimTime(form.elements.start_us.value,source.start_us)
      const end_us = trimTime(form.elements.end_us.value,source.end_us)
      if (!Number.isSafeInteger(start_us) || !Number.isSafeInteger(end_us) || end_us <= start_us) {
        el('status').textContent = 'Enter replacement timecodes with the end after the start.'
        return
      }
      if (end_us - start_us !== source.end_us - source.start_us) {
        el('status').textContent = 'Keep the same source duration for the replacement.'
        return
      }
      request({action:'edit',edit:{action:'replace_source', id, source:{recording:picker.value,start_us,end_us}}})
    })
    details.append(summary,form)
    return details
  }

  function pictureHoldEditor(choice, disabled, open) {
    const {clip} = choice
    const length = state?.draft_preview?.clips.find(row=>row.clip.id===clip.id)
    if (!length) return null
    const frames = length.end_frame-length.start_frame
    const values = holdDrafts.get(clip.id) ?? clip.picture_hold ??
      {start_frame:0,end_frame:frames,picture_frame:0}
    const details = node('details')
    details.dataset.holdEditor = clip.id
    details.open = open
    const summary = node('summary', choice.picture_hold_pending ? 'Picture hold · Pending' : 'Picture hold')
    summary.dataset.reviewControl = 'picture-hold'
    details.append(summary, node('p','Hold a picture while narration, captions and source-linked graphics continue. Frames are relative to this shot and start at zero.'))
    const form = node('form')
    form.className = 'episode-actions episode-replacement'
    const fields = [
      ['start_frame','First held frame',frames-1],
      ['end_frame','End frame (excluded)',frames],
      ['picture_frame','Picture frame to hold',frames-1],
    ]
    for (const [name,label,max] of fields) {
      const group = node('label',label)
      const input = node('input')
      Object.assign(input,{name,type:'number',min:name==='end_frame'?'1':'0',max:String(max),
        step:'1',value:String(values[name]),required:true,disabled})
      input.dataset.reviewControl = 'hold-' + name
      group.append(input)
      form.append(group)
    }
    const holdValues = () => Object.fromEntries(fields.map(([name])=>[name,form.elements.namedItem(name).valueAsNumber]))
    const image = node('img')
    image.alt = 'The source picture selected for the hold'
    image.className = 'episode-hold-preview'
    image.hidden = true
    form.addEventListener('input',()=>{
      holdDrafts.set(clip.id,Object.fromEntries(fields.map(([name])=>[name,form.elements.namedItem(name).value])))
      image.removeAttribute('src')
      image.hidden = true
    })
    const proposed = () => {
      const hold = holdValues()
      if (!form.reportValidity()) return null
      if (hold.end_frame <= hold.start_frame) {
        el('status').textContent = 'Choose an end frame after the first held frame.'
        return null
      }
      return hold
    }
    const preview = node('button','Preview held picture')
    Object.assign(preview,{type:'button',disabled})
    preview.dataset.reviewControl = 'preview-picture-hold'
    preview.addEventListener('click',async()=>{
      const hold = proposed()
      if (!hold) return
      const result = await request({action:'preview_picture_hold',id:clip.id,hold})
      if (result && form.isConnected && JSON.stringify(holdValues())===JSON.stringify(hold)) {
        image.src = 'data:image/png;base64,' + result.png
        image.hidden = false
      }
    })
    const save = node('button','Save picture hold')
    Object.assign(save,{type:'submit',disabled})
    save.dataset.reviewControl = 'save-picture-hold'
    form.addEventListener('submit',event=>{
      event.preventDefault()
      const hold = proposed()
      if (hold) request({action:'edit',edit:{action:'set_picture_hold',id:clip.id,hold}})
    })
    form.append(preview,save)
    if (clip.picture_hold) {
      form.append(action('Clear picture hold',{action:'set_picture_hold',id:clip.id,hold:null},disabled))
    }
    details.append(form,image)
    return details
  }

  function choiceRow(choice, index, choices, stale, showTrim, showReplacement, showHold) {
    const {clip, decision, locked} = choice
    const {id, source, reason} = clip
    const item = node('li')
    item.dataset.clip = id
    item.value = index + 1
    const heading = node('h4', id)
    const select = node('button', id)
    select.type = 'button'
    select.dataset.reviewControl = 'select'
    select.setAttribute('aria-pressed', String(id === selectedClip))
    select.addEventListener('click', () => {
      selectedClip = id
      updateReviewSelection()
      if (matchMedia('(max-width: 710px)').matches) el('source-title').focus()
    })
    heading.replaceChildren(select)
    const title = node('div')
    title.className = 'episode-review-choice-title'
    const status = node('span', decision[0].toUpperCase()+decision.slice(1))
    status.className = 'episode-review-decision'
    status.dataset.decision = decision
    title.append(heading, status)
    if (locked) {
      const lock = node('span', 'Locked')
      lock.className = 'episode-review-lock'
      title.append(lock)
    }
    const sourceRange = node('p', range(source))
    sourceRange.className = 'episode-review-timecode'
    item.append(title, sourceRange, node('p', reason))
    const slate = RecordingSlate.label(source.recording)
    if (slate) item.append(node('p', slate))
    const buttons = node('div')
    buttons.className = 'episode-actions'
    const disabled = locked || stale
    buttons.append(
      action('Accept', {action:'decide', id, decision:'accepted'}, disabled || decision==='accepted'),
      action('Reject', {action:'decide', id, decision:'rejected'}, disabled || decision==='rejected' || choice.replacement_pending || choice.picture_hold_pending),
      action('Move up', {action:'move', id, index:index-1}, disabled || index===0 || choices[index-1]?.locked),
      action('Move down', {action:'move', id, index:index+1}, disabled || index===choices.length-1 || choices[index+1]?.locked),
      action(locked ? 'Unlock' : 'Lock', {action:'lock', id, locked:!locked}, stale),
    )
    if (choice.replacement_pending) {
      buttons.append(action('Discard replacement', {action:'discard_replacement',id},disabled))
    }
    if (choice.picture_hold_pending) {
      buttons.append(action('Discard picture hold edit',{action:'discard_picture_hold',id},disabled))
    }
    const trimDisabled = disabled || Boolean(clip.picture_hold) || choice.picture_hold_pending
    const details = node('details')
    details.open = showTrim
    const summary = node('summary', 'Trim range')
    summary.dataset.reviewControl = 'trim'
    details.append(summary)
    const form = node('form')
    form.className = 'episode-actions'
    for (const [name, label] of [['start_us','Start timecode'],['end_us','End timecode']]) {
      const field = node('label', label)
      const input = node('input')
      Object.assign(input, {name, value:timecode(source[name]), type:'text', required:true, disabled:trimDisabled})
      input.dataset.reviewControl = name
      field.append(input)
      form.append(field)
    }
    const trim = node('button','Save trim')
    trim.type = 'submit'
    trim.dataset.reviewControl = 'save-trim'
    trim.disabled = trimDisabled
    form.append(trim)
    form.addEventListener('submit', event => {
      event.preventDefault()
      const start_us = trimTime(form.elements.start_us.value, source.start_us)
      const end_us = trimTime(form.elements.end_us.value, source.end_us)
      if (!Number.isSafeInteger(start_us) || !Number.isSafeInteger(end_us) || end_us <= start_us) {
        el('status').textContent = 'Enter start and end as HH:MM:SS.mmm, with the end after the start.'
        return
      }
      request({action:'edit',edit:{action:'trim',id,start_us,end_us}})
    })
    details.append(form)
    item.append(buttons, details)
    if (state?.program?.clips.some(row => row.clip.id === id) && decision !== 'rejected') {
      if (!clip.picture_hold && !choice.picture_hold_pending) {
        const replacement = replacementEditor(clip,choice.replacement_pending,disabled,showReplacement)
        if (replacement) item.append(replacement)
      }
      if (!choice.replacement_pending) {
        const editor = pictureHoldEditor(choice,disabled,showHold)
        if (editor) item.append(editor)
      }
    }
    const next = choices.slice(index + 1).find(candidate => candidate.decision !== 'rejected')
    const dissolve = clip.transition?.kind === 'cross_dissolve' ? clip.transition : null
    if (decision !== 'rejected' && (next || dissolve)) {
      const editor = node('form')
      editor.className = 'episode-actions'
      const target = dissolve?.to || next?.clip.id
      const field = node('label', `Dissolve to ${target}, frames`)
      const frames = node('input')
      Object.assign(frames, {type:'number',min:'2',max:'60',step:'2',value:String(dissolve?.frames ?? 12),required:true,disabled})
      frames.dataset.reviewControl = 'dissolve-length'
      field.append(frames)
      const profile = node('label','Dissolve blend')
      const blend = node('select')
      blend.dataset.reviewControl = 'dissolve-blend'
      blend.disabled = disabled
      for (const [value,label] of [['encoded','Encoded'],['linear_light','Linear light']]) {
        const choice = node('option',label)
        choice.value = value
        blend.append(choice)
      }
      blend.value = dissolve?.blend ?? 'encoded'
      profile.append(blend)
      const save = node('button','Save dissolve')
      save.type = 'submit'
      save.disabled = disabled || !next || next.locked
      save.dataset.reviewControl = 'save-dissolve'
      editor.append(field, profile, save)
      if (dissolve) {
        editor.append(action('Remove dissolve', {action:'dissolve', id, to:dissolve.to, frames:null}, disabled))
      }
      editor.addEventListener('submit', event => {
        event.preventDefault()
        if (save.disabled || !next || !editor.reportValidity()) return
        request({action:'edit',edit:{action:'dissolve',id,to:next.clip.id,frames:Number(frames.value),blend:blend.value}})
      })
      if (next && next.clip.source.recording !== source.recording) {
        editor.append(node('span','Preview and render check that both recordings have the same color transfer. A recording without a color tag counts as BT.709.'))
      }
      const hint = node('small','Linear light blends BT.709 or sRGB footage and reaches full incoming picture at the end boundary.')
      hint.id = `episode-dissolve-blend-${id}`
      blend.setAttribute('aria-describedby',hint.id)
      editor.append(hint)
      item.append(editor)
    }
    return item
  }

  function render() {
    const choices = state?.draft?.choices ?? []
    const stale = state?.draft_stale
    const list = el('choices')
    const active = document.activeElement
    const focusId = list.contains(active) ? active.closest('li')?.dataset.clip : undefined
    const focusControl = active?.dataset.reviewControl
    const openTrims = new Set([...list.children].filter(row=>row.querySelector('details').open).map(row=>row.dataset.clip))
    const openReplacements = new Set([...list.querySelectorAll('[data-replace-editor][open]')].map(details=>details.dataset.replaceEditor))
    const openHolds = new Set([...list.querySelectorAll('[data-hold-editor][open]')].map(details=>details.dataset.holdEditor))
    if (!choices.some(choice => choice.clip.id === selectedClip)) selectedClip = choices[0]?.clip.id
    list.replaceChildren(...choices.map((choice,index) => choiceRow(choice,index,choices,stale,openTrims.has(choice.clip.id),openReplacements.has(choice.clip.id),openHolds.has(choice.clip.id))))
    el('draft').hidden = !state?.draft
    el('empty').hidden = !state || Boolean(state.draft)
    el('draft-details').hidden = !state?.draft_preview
    filterChoices(choices)
    if (focusId) {
      const row = [...list.children].find(item => item.dataset.clip === focusId && !item.hidden)
      const target = row && [...row.querySelectorAll('[data-review-control]')]
        .find(control => control.dataset.reviewControl === focusControl && !control.disabled)
      const fallback = row?.querySelector('[data-review-control="select"]') || el('search')
      const control = target || fallback
      control.focus({preventScroll:true})
    }
    updateReviewSelection()
    el('draft-status').textContent = stale ? 'Project changed. Re-review the draft before applying choices.'
      : state?.draft_preview_error ?? ''
    el('duration').textContent = state?.draft_preview
      ? `Draft duration ${timecode(state.draft_preview.duration_us)} · Target ${timecode(state.draft.brief.target_duration_us)}`
      : state?.draft ? `Target duration ${timecode(state.draft.brief.target_duration_us)}` : ''
    el('conflicts').replaceChildren(...protectedConflicts(state?.draft_preview))
    el('conflicts').hidden = !el('conflicts').childElementCount
    el('review').hidden = !stale
    const replacements = choices.filter(choice => choice.replacement_pending)
    el('discard-all').hidden = replacements.length < 2
    el('discard-all').disabled = stale || replacements.some(choice => choice.locked)
    const eligible = state?.draft_preview && !stale && !choices.some(choice => choice.decision === 'pending')
      && choices.some(choice => choice.decision === 'accepted') && !state.draft_preview.uncovered_protected.length
    const program = state?.program
    const applied = eligible && program
      && JSON.stringify(state.draft_preview.clips) === JSON.stringify(program.clips)
      && JSON.stringify(state.draft.brief) === JSON.stringify(program.brief)
    el('applied').hidden = !applied
    el('apply').disabled = !eligible || Boolean(applied)
    report(el('draft-report'), state?.draft_preview, false)
    report(el('program'), state?.program)
    if (!state?.program) el('program').textContent = 'No approved program.'
    EpisodePublicationStudio.sync(state?.program)
    EpisodeGraphicsStudio.sync(state?.program)
    ProductInsertStudio.sync(state?.program)
    updateReviewNavigation()
    const sources = (doc.recordings || []).filter(item => item.transcript)
    const recording = el('speech-search').elements.recording
    const selected = recording.value
    recording.replaceChildren(...sources.map(item => new Option(item.path,item.id)))
    if (sources.some(item => item.id === selected)) recording.value = selected
    if (!sources.length) recording.replaceChildren(new Option('No recording with a transcript',''))
    syncTiming()
    el('speech-brief').hidden = Boolean(state?.draft)
    el('speech-trim').hidden = !choices.length
    const choice = el('speech-trim').elements.choice, prior = choice.value
    choice.replaceChildren(...choices.filter(item=>!item.locked).map(item=>new Option(item.clip.id,item.clip.id)))
    if ([...choice.options].some(option=>option.value===prior)) choice.value = prior
    if (speechRevision !== undefined && speechRevision !== doc.revision) clearSpeech()
    syncSegmentCorrection()
  }

  function filterChoices(choices = state?.draft?.choices ?? []) {
    const terms = el('search').value.trim().normalize('NFC').toLocaleLowerCase().split(/\s+/).filter(Boolean)
    const filter = el('filter').value
    const counts = {accepted:0, rejected:0, pending:0}
    let shown = 0
    for (const [index, choice] of choices.entries()) {
      const {clip, decision, locked} = choice
      const searchable = [clip.id, clip.reason, clip.source.recording, range(clip.source),
        RecordingSlate.searchText(clip.source.recording)].join(' ').normalize('NFC').toLocaleLowerCase()
      const matches = (filter === 'all' || filter === decision || (filter === 'locked' && locked))
        && terms.every(term => searchable.includes(term))
      el('choices').children[index].hidden = !matches
      if (matches) shown++
      counts[decision]++
    }
    const reviewed = counts.accepted + counts.rejected
    el('counts').textContent = `${reviewed} of ${choices.length} reviewed · ${counts.accepted} accepted · ${counts.rejected} rejected`
      + (shown === choices.length ? '' : ` · ${shown} shown`)
    el('no-matches').hidden = shown > 0
  }

  function updateReviewNavigation() {
    for (const button of el('dialog').querySelectorAll('[data-episode-jump]')) {
      button.hidden = document.getElementById(button.dataset.episodeJump).hidden
    }
  }

  function clearReviewMedia() {
    reviewRequest?.abort()
    reviewRequest = null
    if (reviewAudioUrl) URL.revokeObjectURL(reviewAudioUrl)
    reviewAudioUrl = null
    for (const name of ['source-picture', 'source-sound']) {
      el(name).hidden = true
      el(name).removeAttribute('src')
    }
    el('source-status').textContent = ''
  }

  function updateReviewSelection() {
    const clip = state?.draft?.choices.find(choice => choice.clip.id === selectedClip)?.clip
    const ready = Boolean(clip && state.revision === doc.revision)
    const key = ready ? JSON.stringify([state.revision, clip.id, clip.source]) : null
    if (key !== reviewMedia) clearReviewMedia()
    reviewMedia = key
    for (const button of el('choices').querySelectorAll('[data-review-control="select"]')) {
      button.setAttribute('aria-pressed', String(button.closest('li').dataset.clip === selectedClip))
    }
    el('source-range').textContent = clip ? `${clip.id} · ${range(clip.source)}` : 'Select a cut choice to preview it.'
    for (const name of ['source-start', 'source-end']) el(name).disabled = !ready
  }

  async function previewChoice(boundary) {
    const clip = state?.draft?.choices.find(choice => choice.clip.id === selectedClip)?.clip
    if (!context || !clip || state.revision !== doc.revision) return
    clearReviewMedia()
    const origin = context, revision = doc.revision
    const controller = new AbortController()
    reviewRequest = controller
    const current = () => reviewRequest === controller && context === origin && revision === doc.revision
    const {recording:id, start_us, end_us} = clip.source
    const duration = Math.min(700, Math.floor((end_us - start_us) / 1000))
    const audioAt = boundary === 'start' ? start_us : end_us - duration * 1000
    const requestAt = async (time, duration_ms) => {
      const response = await fetch(`${origin.prefix}/recording-preview?revision=${revision}`, {
        method:'POST', headers:{'Content-Type':'application/json'},
        body:JSON.stringify({id, time:`${time}/1000000`, duration_ms}),
        signal:controller.signal,
      })
      if (response.status === 409 && current()) {
        el('source-status').textContent = 'Project changed. Choose a preview again after it reloads.'
        await reloadState()
      }
      return jsonReply(response)
    }
    el('source-status').textContent = 'Decoding source preview…'
    try {
      // At EOF the final 48 kHz sample may be up to 21 µs before the boundary.
      const source = doc.recordings?.find(item => item.id === id)
      const pictureAt = Math.max(start_us, Math.min(end_us - 1, source?.audio ? source.duration_us - 22 : end_us - 1))
      const picture = await requestAt(boundary === 'start' ? start_us : pictureAt,
        boundary === 'start' ? Math.max(1,duration) : 1)
      if (!current()) return
      const pts = picture.picture.timestamp * picture.picture.time_base.numerator
        / picture.picture.time_base.denominator * 1e6 - picture.container_origin_us
      const label = `Original frame at ${timecode(Math.max(0, pts))}.`
      el('source-picture').src = `data:image/png;base64,${picture.picture.png}`
      el('source-picture').hidden = false
      el('source-status').textContent = picture.sound ? label : `${label} No source audio.`
      if (!duration || !picture.sound) return
      const data = boundary === 'start' ? picture : await requestAt(audioAt,duration)
      if (!current() || !data.sound) return
      const bytes = Uint8Array.from(atob(data.sound.wav), character=>character.charCodeAt(0))
      reviewAudioUrl = URL.createObjectURL(new Blob([bytes], {type:'audio/wav'}))
      el('source-sound').src = reviewAudioUrl
      el('source-sound').hidden = false
      const milliseconds = Math.round(data.sound.sample_count * 1000 / data.sound.sample_rate)
      el('source-status').textContent = `${label} ${milliseconds} ms audio from ${timecode(audioAt)}.`
    } catch (error) {
      if (current()) el('source-status').textContent = error.message
    } finally {
      if (reviewRequest === controller) reviewRequest = null
    }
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
          el('segment-load').elements.segment.value = proof.segment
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

  let loadedSegment, segmentReview, timingPage

  function invalidateSegmentReview() {
    segmentReview = undefined
    el('segment-review').hidden = true
    el('segment-apply').disabled = true
  }

  function syncSegmentCorrection() {
    if (!loadedSegment) return
    const stale = loadedSegment.revision !== doc.revision ||
      loadedSegment.recording !== el('speech-search').elements.recording.value
    if (stale) {
      invalidateSegmentReview()
      el('segment-status').textContent = 'Project or recording changed. Load the segment again before review.'
    }
    el('segment-edit').querySelector('[type="submit"]').disabled = stale || Boolean(pending)
    el('segment-apply').disabled = stale || Boolean(pending) || !segmentReview
  }

  function fillSegment(data) {
    loadedSegment = data
    invalidateSegmentReview()
    const form = el('segment-edit')
    form.hidden = false
    form.elements.start.value = data.segment.start_us
    form.elements.end.value = data.segment.end_us
    form.elements.text.value = data.segment.text
    el('segment-words').hidden = data.words.length===0
    el('segment-word-count').textContent = data.words.length===data.segment.word_count
      ? `${data.words.length} existing words.`
      : `Showing words ${data.word_offset+1}–${data.word_offset+data.words.length} of ${data.segment.word_count}.`
    el('segment-word-fields').replaceChildren(...data.words.map(word => {
      const fieldset = node('fieldset')
      fieldset.className = 'episode-actions'
      fieldset.dataset.wordId = word.id
      fieldset.append(node('legend', `Word ${word.id}`))
      for (const [field, title, type] of [['text','Text','text'],['start_us','Start (µs)','number'],['end_us','End (µs)','number']]) {
        const label = node('label',title), input = node('input')
        input.type = type
        input.dataset.field = field
        if (type === 'number') { input.min = '0'; input.max = String(Number.MAX_SAFE_INTEGER); input.step = '1' }
        else input.maxLength = 512
        input.required = true
        input.value = word[field]
        label.append(input)
        fieldset.append(label)
      }
      return fieldset
    }))
  }

  function segmentPatch() {
    const fields = el('segment-edit').elements
    const current = loadedSegment.segment
    const patch = {segment:current.id,words:[]}
    for (const [key,value] of [['start_us',fields.start.valueAsNumber],['end_us',fields.end.valueAsNumber],['text',fields.text.value]]) {
      if (value!==current[key]) patch[key] = value
    }
    Array.from(el('segment-word-fields').children).forEach((row,index) => {
      const original = loadedSegment.words[index], word = {id:original.id}
      row.querySelectorAll('input').forEach(input => {
        const key = input.dataset.field, value = input.type==='number' ? input.valueAsNumber : input.value
        if (value!==original[key]) word[key] = value
      })
      if (Object.keys(word).length>1) patch.words.push(word)
    })
    return {recording:loadedSegment.recording,patch}
  }

  function segmentImpact(review) {
    const target = el('segment-review')
    const segment = item => `${item.start_us}–${item.end_us} µs · ${item.text}`
    const caption = item => {
      if (!item) return 'Absent'
      if (item.removed_correction) return `Removed cue, manual correction retained: ${item.removed_correction}`
      const correction = item.correction
      return segment(item)+(correction?.edited ? ` · Manual correction${correction.stale?' needs review':''}: ${correction.text}` : '')
    }
    const graphic = item => item ? [item.range ? `Frames ${item.range.start_frame}–${item.range.end_frame}` : 'Unresolved', ...item.diagnostics].join(' · ') : 'Absent'
    const outputs = [node('p', 'Saved cut timing and linked media stay fixed.'),node('p',`Before: ${segment(review.before)}`),
      node('p',`After: ${segment(review.after)}`),node('p',`${review.words.length} changed word rows.`)]
    for (const [label,result,describe] of [['Caption changes',review.captions,caption],['Graphic changes',review.graphics,graphic]]) {
      const details = node('details')
      details.open = result.count>0
      details.append(node('summary',`${label} (${result.count})`))
      if (result.count>result.shown.length) details.append(node('p',`Showing ${result.shown.length} of ${result.count} changes.`))
      const rows = node('ul')
      result.shown.forEach(row => rows.append(node('li',`${row.id} · ${describe(row.before)} → ${describe(row.after)}`)))
      details.append(rows)
      outputs.push(details)
    }
    target.replaceChildren(...outputs)
    target.hidden = false
  }

  function clearTiming(message='') {
    timingPage=undefined
    el('timing-status').textContent=message
    el('timing-results').replaceChildren()
    el('timing-paging').hidden=true
  }

  function syncTiming() {
    if (timingPage && timingPage.revision!==doc.revision) clearTiming('The project changed. Run the word timing check again.')
    const form=el('timing-query')
    const clip=form.elements.clip
    const remembered=clip.value
    const recording=el('speech-search').elements.recording.value
    const ids=(state?.program?.clips || []).map(row=>row.clip || row)
      .filter(item=>item.source.recording===recording).map(item=>item.id)
    const signature=JSON.stringify(ids)
    if (clip.dataset.ids!==signature) {
      clip.replaceChildren(new Option('All clips',''),...ids.map(id=>new Option(id,id)))
      if (ids.includes(remembered)) clip.value=remembered
      clip.dataset.ids=signature
    }
    for (const field of form.querySelectorAll('input,select')) field.disabled=Boolean(pending)
    clip.disabled ||= !ids.length
    form.querySelector('button').disabled=Boolean(pending) || !recording
    el('timing-previous').disabled=Boolean(pending) || !timingPage?.result.offset
    el('timing-next').disabled=Boolean(pending) || timingPage?.result.next_offset==null
  }

  function openTimingWord(row, queryRevision, recording) {
    if (pending || queryRevision!==doc.revision || recording!==el('speech-search').elements.recording.value) return
    if (loadedSegment?.revision===doc.revision) {
      const patch=segmentPatch().patch
      if (patch.words.length || Object.keys(patch).length>2) {
        el('timing-status').textContent='Review or reload the current segment before opening another word.'
        return
      }
    }
    el('segment-correction').open=true
    el('segment-load').elements.segment.value=row.segment
    requestSegmentCorrection({action:'read_segment',segment:{recording,segment:row.segment,word:row.word.id}})
  }

  function showTiming(result, queryRevision, query) {
    timingPage={result,revision:queryRevision,query}
    const stamp=range=>range.start_us===range.end_us ? `${range.start_us} µs` : `${range.start_us}–${range.end_us} µs`
    const format=result.matched ? `Showing ${result.offset+1}–${result.offset+result.rows.length} of ${result.matched}.` : 'No matching timing issues.'
    el('timing-status').textContent=`${format} ${result.counts.zero} zero duration · ${result.counts.overlap} overlaps · ${result.counts.in_approved} in the approved cut across ${result.counts.approved_occurrences} occurrences.`
    el('timing-results').replaceChildren(...result.rows.map(row=>{
      const item=node('li')
      const button=node('button',`Review word ${row.word.id} in segment ${row.segment}`)
      button.type='button'
      button.onclick=()=>openTimingWord(row,queryRevision,result.recording)
      const neighbor=words=>words.map(item=>item.text).join(' ')
      const line=[neighbor(row.before),`[${row.word.text}]`,neighbor(row.after)].filter(Boolean).join(' ')
      const issue=row.kind==='zero' ? 'Zero duration' : `Overlap with word ${row.earlier.id} in segment ${row.earlier.segment}`
      item.append(node('p',`${line} · ${issue} at source ${stamp(row.affected)}`),button)
      if (row.approved.length) {
        const list=node('ul')
        for (const occurrence of row.approved) {
          list.append(node('li',`${occurrence.clip} · Source ${stamp(occurrence.source_range)} · Episode ${stamp(occurrence.episode_range)} · ${occurrence.speed.numerator}/${occurrence.speed.denominator}×`))
        }
        item.append(list)
      }
      return item
    }))
    el('timing-paging').hidden=result.offset===0 && result.next_offset==null
    syncTiming()
  }

  async function requestTiming(query) {
    if (!context || pending || !query.recording) return
    const origin=context, revision=doc.revision
    pending=origin
    el('timing-status').textContent='Checking saved word timing…'
    syncTiming()
    try {
      const response=await fetch(`${origin.prefix}/speech?revision=${revision}`,{
        method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({action:'timing',query}),
      })
      if (response.status===409) await reloadState()
      const data=await jsonReply(response)
      if (origin!==context || query.recording!==el('speech-search').elements.recording.value) return
      if (revision!==doc.revision || revision!==data.revision) throw Error('The project changed. Run the word timing check again.')
      showTiming(data.timing,revision,query)
    } catch(error) {
      if (origin===context) clearTiming(error.message)
    } finally {
      if (pending===origin) {pending=null;syncTiming();sync()}
    }
  }

  async function requestSegmentCorrection(payload) {
    if (!context || pending) return
    const origin = context, revision = doc.revision
    if (payload.action!=='read_segment' && loadedSegment?.revision!==revision) return
    pending = origin
    const status = el('segment-status')
    status.textContent = 'Working…'
    syncSegmentCorrection()
    try {
      const response = await fetch(`${origin.prefix}/speech?revision=${revision}`, {
        method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify(payload),
      })
      if (response.status===409) await reloadState()
      const data = await jsonReply(response)
      if (origin!==context) return
      if (payload.action==='correct_segment') {
        await reloadState()
        if (origin!==context) return
        loadedSegment = undefined
        invalidateSegmentReview()
        el('segment-edit').hidden = true
        status.textContent = 'Segment correction saved.'
      } else {
        if (doc.revision!==revision || data.revision!==revision) throw Error('Project changed. Load the segment again.')
        if (payload.action==='read_segment') {
          if (data.recording!==el('speech-search').elements.recording.value) {
            status.textContent = 'Recording changed. Load a segment from the current recording.'
            return
          }
          fillSegment(data)
          status.textContent = `Segment ${data.segment.id} loaded.`
          if (data.focus_word) {
            el('segment-words').open = true
            const field = el('segment-word-fields').querySelector(`[data-word-id="${data.focus_word}"]`)
            field?.querySelector('[data-field="start_us"]')?.focus()
            status.textContent = `Segment ${data.segment.id}, word ${data.focus_word} loaded.`
          }
        } else {
          if (JSON.stringify(segmentPatch())!==JSON.stringify(payload.correction)) {
            status.textContent = 'The correction changed. Preview the latest values.'
            return
          }
          segmentReview = {correction:payload.correction,review:data.review}
          segmentImpact(data)
          status.textContent = 'Review the correction before applying.'
        }
      }
    } catch (error) {
      if (origin===context) status.textContent = error.message
    } finally {
      if (pending===origin) {
        pending = null
        syncSegmentCorrection()
        sync()
      }
    }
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
    if (input.action !== 'read' && state?.revision !== doc.revision) {
      el('status').textContent = 'Loading the latest revision. Try the action again when it is ready.'
      await request({action:'read'})
      return
    }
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
      if (input.action==='preview_picture_hold') {
        if (doc.revision !== revision) return
        el('status').textContent = 'Held picture preview ready.'
        return data
      }
      if (input.action==='preview') {
        if (doc.revision !== revision) return
        report(el('preview'), data.preview)
        el('preview').hidden = false
        el('status').textContent = 'Preview ready.'
      } else {
        const firstLoad = !state
        const active = document.activeElement
        state = data
        const replaced = input.action === 'edit' && input.edit.action === 'replace_source'
        const discarded = input.action === 'edit' && input.edit.action === 'discard_replacement'
        const discardedAll = input.action === 'edit' && input.edit.action === 'discard_all_replacements'
        const changedHold = input.action === 'edit' && ['set_picture_hold','discard_picture_hold'].includes(input.edit.action)
        if (changedHold) holdDrafts.delete(input.edit.id)
        if (replaced || discarded) {
          selectedClip = input.edit.id
          replacementDrafts.delete(selectedClip)
        } else if (discardedAll) replacementDrafts.clear()
        if (firstLoad) el('proposal-panel').open = !data.draft
        render()
        if (input.action==='edit') {
          el('preview').hidden = true
          if (input.edit.action === 'save') {
            el('proposal-panel').open = false
            el('draft-title').focus()
          }
          if (input.edit.action === 'review' && active === el('review')) el('draft-title').focus({preventScroll:true})
          if (input.edit.action === 'apply' && active === el('apply')) el('draft-title').focus({preventScroll:true})
          el('status').textContent = replaced ? 'Draft source replaced. Preview and accept it before applying.'
            : discarded ? 'Replacement discarded. The original shot is accepted.'
            : discardedAll ? 'Replacements discarded. The original shots are accepted.'
            : input.edit.action==='apply' ? 'Program applied.' : 'Draft saved.'
          await reloadState()
        }
      }
    } catch (error) {
      if (origin === context) el('status').textContent = error.message
    } finally {
      if (pending === origin) {
        pending = null
        el('dialog').setAttribute('aria-busy','false')
        if (input.action!=='read' && input.action!=='preview_picture_hold') sync()
        else if (origin === context && el('dialog').open) syncTiming()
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
    syncTiming()
    updateReviewSelection()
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
      selectedClip = null
      el('search').value = ''
      el('filter').value = 'all'
      el('proposal-panel').open = false
      el('proposal').reset()
      el('preview').hidden = true
      el('status').textContent = ''
      clearSpeech()
      clearTiming()
      render()
      el('dialog').showModal()
      EpisodeAudioStudio.sync({prefix:projectPrefix,revision:doc.revision})
      request({action:'read'})
    })
    el('dialog').addEventListener('close', () => {
      context = null
      pending = null
      loadedSegment = undefined
      invalidateSegmentReview()
      el('segment-edit').hidden = true
      el('segment-status').textContent = ''
      el('dialog').setAttribute('aria-busy','false')
      clearReviewMedia()
      reviewMedia = null
      replacementDrafts.clear()
      holdDrafts.clear()
      el('open').focus()
      clearSpeech()
      clearTiming()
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
    el('search').addEventListener('input', () => filterChoices())
    el('filter').addEventListener('change', () => filterChoices())
    el('source-start').addEventListener('click', () => previewChoice('start'))
    el('source-end').addEventListener('click', () => previewChoice('end'))
    for (const jump of el('dialog').querySelectorAll('[data-episode-jump]')) {
      jump.addEventListener('click', () => {
        const section = document.getElementById(jump.dataset.episodeJump)
        if (section instanceof HTMLDetailsElement) section.open = true
        section.querySelector('summary, h3')?.focus({preventScroll:true})
        section.scrollIntoView({block:'start'})
      })
    }
    el('review').addEventListener('click', () => request({action:'edit',edit:{action:'review'}}))
    el('apply').addEventListener('click', () => request({action:'edit',edit:{action:'apply'}}))
    el('discard-all').addEventListener('click', () => request({action:'edit',edit:{action:'discard_all_replacements'}}))
    el('speech-search').elements.recording.addEventListener('change', clearSpeech)
    el('speech-search').elements.recording.addEventListener('change', syncSegmentCorrection)
    el('speech-search').elements.recording.addEventListener('change',()=>{clearTiming();syncTiming()})
    el('timing-query').addEventListener('input',()=>{clearTiming();syncTiming()})
    el('timing-query').addEventListener('submit',event=>{
      event.preventDefault()
      const fields=event.currentTarget.elements
      requestTiming({recording:el('speech-search').elements.recording.value,
        kind:fields.kind.value,approved_only:fields.approved.checked,clip:fields.clip.value||null,
        from_us:fields.from.value===''?null:fields.from.valueAsNumber,
        to_us:fields.to.value===''?null:fields.to.valueAsNumber,offset:0})
    })
    el('timing-previous').addEventListener('click',()=>{
      if (timingPage?.revision===doc.revision)
        requestTiming({...timingPage.query,offset:Math.max(0,timingPage.result.offset-timingPage.result.limit)})
    })
    el('timing-next').addEventListener('click',()=>{
      if (timingPage?.revision===doc.revision && timingPage.result.next_offset!==null)
        requestTiming({...timingPage.query,offset:timingPage.result.next_offset})
    })

    el('segment-load').addEventListener('submit', event => {
      event.preventDefault()
      const ready = event.currentTarget.elements.segment.valueAsNumber
      requestSegmentCorrection({action:'read_segment',segment:{
        recording:el('speech-search').elements.recording.value,segment:ready}})
    })
    el('segment-edit').addEventListener('input',invalidateSegmentReview)
    el('segment-edit').addEventListener('submit',event => {
      event.preventDefault()
      if (loadedSegment?.revision!==doc.revision) return
      invalidateSegmentReview()
      requestSegmentCorrection({action:'preview_segment',correction:segmentPatch()})
    })
    el('segment-apply').addEventListener('click',() => {
      if (segmentReview) requestSegmentCorrection({action:'correct_segment',apply:segmentReview})
    })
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
