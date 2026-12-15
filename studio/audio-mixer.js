function audioMixerDialog() {
  return `<dialog id="audio-mixer-dialog" aria-labelledby="audio-mixer-title">
    <h2 id="audio-mixer-title">Audio mixer</h2>
    <p id="audio-mixer-status" role="status"></p>
    <label class="mix-track">Track <select id="audio-mixer-track"></select></label>
    <form id="audio-mixer-form">
      <fieldset id="audio-mixer-settings" class="mix-fields">
        <label>Gain (dB)<input id="audio-mixer-gain" name="gain_db" type="number" min="-144" max="36" step="any" required></label>
        <label>Pan (−1 left, +1 right)<input id="audio-mixer-pan" name="pan" type="number" min="-1" max="1" step="any" required></label>
        <label class="mix-check"><input id="audio-mixer-mute" name="mute" type="checkbox">Mute</label>
        <label class="mix-check"><input id="audio-mixer-solo" name="solo" type="checkbox">Solo</label>
        <label>Low-pass (Hz)<input id="audio-mixer-low-pass" name="low_pass_hz" title="500 to 12,000 Hz or 0 to bypass" type="number" min="0" max="12000" step="1" required></label>
        <label>Echo delay (ms)<input id="audio-mixer-echo-delay" name="echo_delay" type="number" min="1" max="500" step="1" required></label>
        <label>Echo wet (%)<input id="audio-mixer-echo-mix" name="echo_mix" type="number" min="0" max="100" step="any" required></label>
      </fieldset>
      <fieldset id="audio-mixer-keys">
        <legend>Automation</legend>
        <div class="mix-fields">
          <label>Lane<select id="audio-mixer-automation"><option value="gain_keys">Gain (dB)</option><option value="pan_keys">Pan</option></select></label>
          <label>Sample frame<input id="audio-mixer-key-frame" type="number" min="0" max="8388596" step="1"></label>
          <label>Value<input id="audio-mixer-key-value" type="number" step="any"></label>
        </div>
        <div class="mix-actions mix-key-actions">
          <button type="button" id="audio-mixer-playhead">Use playhead</button>
          <button type="button" id="audio-mixer-key-add">Set key at frame</button>
        </div>
        <div id="audio-mixer-key-list" aria-label="Automation keys"></div>
      </fieldset>
      <div class="mix-actions">
        <button type="button" id="audio-mixer-review" hidden>Review latest</button>
        <button type="button" id="audio-mixer-discard" hidden>Discard edits</button>
        <button type="submit" id="audio-mixer-apply" class="cta">Apply mix</button>
      </div>
    </form>
    <details id="audio-mixer-routing">
      <summary>Audio track routing</summary>
      <p id="audio-mixer-members" class="muted"></p>
      <div class="mix-route">
        <label>Clip<select id="audio-mixer-clip"></select></label>
        <button type="button" id="audio-mixer-move-clip">Move to selected track</button>
      </div>
      <div class="mix-route">
        <label>New track name<input id="audio-mixer-new-name" type="text" maxlength="80"></label>
        <button type="button" id="audio-mixer-add-track">Add audio track</button>
      </div>
    </details>
    <div class="mix-actions mix-footer">
      <button type="button" id="audio-mixer-preview">Play saved mix</button>
      <button type="button" id="audio-mixer-close">Close</button>
    </div>
  </dialog>`
}

function createAudioMixer(hooks) {
  const node = key => document.getElementById('audio-mixer-' + key)
  const dialog = node('dialog'), form = node('form'), drafts = new Map()
  let state, busy = false, epoch = 0, editedFrame
  const select = node('track'), lane = node('automation')
  const chosen = () => state?.tracks.find(track => track.id === select.value)
  const pending = () => drafts.get(select.value)
  const report = message => { node('status').textContent = message }
  const saved = () => chosen()?.mix
  const values = () => ({...saved(), ...pending()?.patch})
  const keyChanges = () => values()[lane.value] || []

  function mark(key, value) {
    if (!chosen() || chosen().locked || state.revision !== hooks.revision()) return
    const draft = pending() || {revision:state.revision, patch:{}}
    if (JSON.stringify(value) === JSON.stringify(saved()[key])) delete draft.patch[key]
    else draft.patch[key] = value
    if (Object.keys(draft.patch).length) drafts.set(select.value,draft)
    else drafts.delete(select.value)
    sync()
  }

  function sync() {
    if (!dialog.open) return
    const channel = chosen(), draft = pending()
    const stale = state && (state.revision !== hooks.revision() || draft && draft.revision !== hooks.revision())
    const disabled = busy || !channel || channel.locked || Boolean(stale)
    node('settings').disabled = node('keys').disabled = disabled
    node('apply').disabled = disabled || !draft
    node('review').hidden = !stale
    node('discard').hidden = !draft
    node('review').disabled = node('discard').disabled = busy
    node('preview').disabled = !hooks.canPlay()
    node('preview').textContent = hooks.playing() ? 'Stop playback' : 'Play saved mix'
    node('move-clip').disabled = disabled || Boolean(draft) || channel?.kind !== 'audio' || !node('clip').value
    node('add-track').disabled = busy || !state || Boolean(stale)
    if (stale && !busy) report('The project changed. Review the latest mixer before applying.')
  }

  function paintKeys() {
    const list = node('key-list')
    list.replaceChildren(...keyChanges().map((key, index) => {
      const row = document.createElement('div'), button = document.createElement('button')
      const label = document.createElement('span')
      row.className = 'mix-key-row'
      label.textContent = `Sample ${key.frame.toLocaleString()} · ${key.value}`
      button.type = 'button'
      button.textContent = 'Remove'
      button.setAttribute('aria-label', 'Remove key at sample ' + key.frame)
      button.addEventListener('click', () => {
        mark(lane.value,keyChanges().filter((_,i)=>i!==index))
        paintKeys()
      })
      const edit = document.createElement('button')
      edit.type = 'button'
      edit.textContent = 'Edit'
      edit.setAttribute('aria-label','Edit key at sample ' + key.frame)
      edit.addEventListener('click',()=>{
        node('key-frame').value = key.frame
        node('key-value').value = key.value
        editedFrame = key.frame
        node('key-frame').focus()
      })
      row.append(label,edit,button)
      return row
    }))
  }

  function paint() {
    editedFrame = undefined
    const channel = chosen()
    const mix = values()
    for (const key of ['gain_db','pan','low_pass_hz']) form.elements[key].value = mix[key] ?? 0
    for (const key of ['mute','solo']) {
      form.elements[key].checked = Boolean(mix[key])
      form.elements[key].closest('label').hidden = channel?.kind === 'master'
    }
    form.elements.echo_delay.value = mix.echo?.delay_ms ?? 120
    form.elements.echo_mix.value = (mix.echo?.mix ?? 0)*100
    node('members').textContent = channel?.kind === 'audio'
      ? (channel.clips.length ? 'Contains ' + channel.clips.join(', ') : 'No clips on this track.')
      : 'Select an Audio track to change clip routing.'
    const routes = state?.tracks.filter(track=>track.kind==='audio') || []
    const clip = node('clip')
    clip.replaceChildren(...routes.flatMap(track=>track.clips.filter(id=>!channel?.clips?.includes(id)).map(id=>new Option(id,id))))
    node('key-frame').value = hooks.frame()
    node('key-value').value = lane.value === 'gain_keys' ? mix.gain_db ?? 0 : mix.pan ?? 0
    paintKeys()
    sync()
  }

  async function load(review = false) {
    const ticket = ++epoch, current = select.value
    busy = true
    report(review ? 'Reading the latest mixer…' : 'Reading mixer…')
    sync()
    try {
      if (review) await hooks.refresh()
      const next = await hooks.read(hooks.revision())
      if (ticket !== epoch || !dialog.open) return
      state = next
      select.replaceChildren(...state.tracks.map(track=>{
        const label = track.placements?.length
          ? track.name + ' · ' + track.placements.join(', ')
          : track.name
        return new Option(label,track.id)
      }))
      if (state.tracks.some(track=>track.id===current)) select.value = current
      const draft = pending()
      if (review && draft) draft.revision = state.revision
      report(review ? `Reviewed revision ${state.revision}. Apply to save your edited controls.`
        : `${state.sample_rate.toLocaleString()} Hz · Saved mix and exports use these controls.`)
    } catch (error) {
      if (ticket === epoch) report(error.message)
    } finally {
      if (ticket === epoch) {busy=false;paint()}
    }
  }

  async function commit(changes, editedId) {
    if (!state || busy || state.revision !== hooks.revision()) {sync();return}
    busy = true
    sync()
    let failure
    try {
      const ok = await hooks.apply(changes,state.revision,error=>{failure=error})
      if (ok) {
        if (editedId) drafts.delete(editedId)
        await load()
        if (dialog.open) report('Mixer changes saved.')
      } else report(failure || 'The mixer change could not be saved.')
    } finally {busy=false;sync()}
  }

  form.addEventListener('input', event=>{
    const field=event.target
    if (['gain_db','pan','low_pass_hz'].includes(field.name) && Number.isFinite(field.valueAsNumber)) mark(field.name,field.valueAsNumber)
    else if (['mute','solo'].includes(field.name)) mark(field.name,field.checked)
    else if (['echo_delay','echo_mix'].includes(field.name)) {
      const delay_ms=form.elements.echo_delay.valueAsNumber,mix=form.elements.echo_mix.valueAsNumber/100
      if (!Number.isFinite(delay_ms)||!Number.isFinite(mix)) return
      mark('echo',mix===0 && !saved().echo ? undefined : {delay_ms,mix})
    }
  })
  form.addEventListener('submit',event=>{
    event.preventDefault()
    const draft=pending()
    if (draft?.revision===hooks.revision()) commit([{op:'set_mix_track',track:select.value,mix:draft.patch}],select.value)
  })
  select.addEventListener('change',paint)
  lane.addEventListener('change',paint)
  node('playhead').addEventListener('click',()=>{node('key-frame').value=hooks.frame()})
  node('key-add').addEventListener('click',()=>{
    const frame=node('key-frame').valueAsNumber,value=node('key-value').valueAsNumber
    const gain=lane.value==='gain_keys', min=gain?-144:-1,max=gain?36:1
    if (!Number.isInteger(frame)||frame<0||frame>=8388597||!(value>=min&&value<=max)) {
      report(`Enter a sample frame and a value from ${min} to ${max}.`)
      return
    }
    const keys=[...keyChanges().filter(key=>key.frame!==frame&&key.frame!==editedFrame),{frame,value}].sort((a,b)=>a.frame-b.frame)
    if(keys.length>128){report('An automation lane supports up to 128 keys.');return}
    mark(lane.value,keys)
    editedFrame = undefined
    paintKeys()
  })
  node('discard').addEventListener('click',()=>{drafts.delete(select.value);paint();report('Mixer edits discarded.')})
  node('review').addEventListener('click',()=>load(true))
  node('preview').addEventListener('click',hooks.play)
  node('clip').addEventListener('change',sync)
  node('move-clip').addEventListener('click',()=>{
    const channel=chosen()
    if(!channel||channel.kind!=='audio'||!node('clip').value)return
    const edits=state.saved_tracks?[]:[{op:'save_audio_tracks'}]
    edits.push({op:'move_to_track',id:node('clip').value,track:channel.id.slice(6)})
    commit(edits)
  })
  node('add-track').addEventListener('click',()=>{
    const name=node('new-name').value.trim()
    if(!name){report('Enter a name for the new audio track.');return}
    const edits=state.saved_tracks?[]:[{op:'save_audio_tracks'}]
    let n=1
    while(state.tracks.some(track=>track.id==='audio:mix-track-'+n))n++
    edits.push({op:'add_track',id:'mix-track-'+n,kind:'audio',name})
    commit(edits)
  })
  node('close').addEventListener('click',()=>dialog.close())
  dialog.addEventListener('close',()=>{epoch++;busy=false})
  return {
    open(){dialog.showModal();load()},
    close(){if(dialog.open)dialog.close()},
    sync,
  }
}
