/* global $, doc, jsonReply, mode, projectPrefix, reloadState */
const EpisodeStudio = (() => {
  const el = name => $('#video-episode-' + name)
  let context
  let state
  let pending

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
    if (state && state.revision !== doc.revision) request({action:'read'})
  }

  function mount() {
    el('open').addEventListener('click', () => {
      context = {prefix:projectPrefix}
      state = null
      el('proposal').reset()
      el('preview').hidden = true
      render()
      el('dialog').showModal()
      request({action:'read'})
    })
    el('dialog').addEventListener('close', () => {
      context = null
      pending = null
      el('dialog').setAttribute('aria-busy','false')
      el('open').focus()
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
  }

  return {dialog,mount,sync}
})()
