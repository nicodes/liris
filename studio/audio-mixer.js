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
        <label class="mix-check" title="Keep this source audible when another track is soloed. Manual mute still applies."><input id="audio-mixer-solo-safe" name="solo_safe" type="checkbox">Solo Safe</label>
        <label>Low-pass (Hz)<input id="audio-mixer-low-pass" name="low_pass_hz" title="500 to 12,000 Hz or 0 to bypass" type="number" min="0" max="12000" step="1" required></label>
        <label>Echo delay (ms)<input id="audio-mixer-echo-delay" name="echo_delay" type="number" min="1" max="500" step="1" required></label>
        <label>Echo wet (%)<input id="audio-mixer-echo-mix" name="echo_mix" type="number" min="0" max="100" step="any" required></label>
      </fieldset>
      <details id="audio-mixer-signal">
        <summary>Output and sends</summary>
        <fieldset id="audio-mixer-signal-controls" class="mix-section">
          <label>Output <select id="audio-mixer-output"></select></label>
          <div id="audio-mixer-send-list"></div>
          <div class="mix-route">
            <label>Send to <select id="audio-mixer-send-target"></select></label>
            <button type="button" id="audio-mixer-add-send">Add send</button>
          </div>
        </fieldset>
      </details>
      <details id="audio-mixer-rack">
        <summary>Insert rack</summary>
        <fieldset id="audio-mixer-rack-controls" class="mix-section">
          <div id="audio-mixer-insert-list"></div>
          <div class="mix-route">
            <label>Built-in effect <select id="audio-mixer-effect"></select></label>
            <button type="button" id="audio-mixer-add-insert">Add insert</button>
          </div>
        </fieldset>
      </details>
      <details id="audio-mixer-ducking">
        <summary>Sidechain ducking</summary>
        <fieldset id="audio-mixer-duck-controls" class="mix-section">
          <label>Key input <select id="audio-mixer-duck-key"></select></label>
          <fieldset id="audio-mixer-duck-parameters" class="mix-fields" aria-label="Sidechain timing and gain">
            <label>Threshold (dB)<input id="audio-mixer-duck-threshold_db" type="number" min="-72" max="0" step="any" required></label>
            <label>Ratio (to 1)<input id="audio-mixer-duck-ratio" type="number" min="1" max="20" step="any" required></label>
            <label>Attack (ms)<input id="audio-mixer-duck-attack_ms" type="number" min="0.1" max="200" step="any" required></label>
            <label>Release (ms)<input id="audio-mixer-duck-release_ms" type="number" min="5" max="2000" step="any" required></label>
          </fieldset>
          <p class="muted" id="audio-mixer-duck-note">Set the key track’s output to Disconnected for detector-only routing.</p>
        </fieldset>
      </details>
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
    <details id="audio-mixer-write">
      <summary>Write automation range</summary>
      <div class="mix-section">
        <p class="muted">Hold a value over an exact sample range. Existing keys still control the samples outside it.</p>
        <div class="mix-fields">
          <label>Automation lane<select id="audio-mixer-write-lane">
            <option value="gain">Gain (dB)</option><option value="pan">Pan</option>
          </select></label>
          <label>Value<input id="audio-mixer-write-value" type="number" step="any" required></label>
          <label>First sample<input id="audio-mixer-write-start" type="number" min="0" max="8388596" step="1" required></label>
          <label>End sample (exclusive)<input id="audio-mixer-write-end" type="number" min="1" max="86400000" step="1" required></label>
        </div>
        <div class="mix-actions">
          <button type="button" id="audio-mixer-write-head">Start at playhead</button>
          <button type="button" id="audio-mixer-write-preview">Preview range</button>
          <button type="button" id="audio-mixer-write-apply" class="cta">Write range</button>
        </div>
        <p id="audio-mixer-write-status" role="status"></p>
        <ul id="audio-mixer-write-plan" aria-label="Range preview" hidden></ul>
        <details id="audio-mixer-write-saved" hidden>
          <summary>Saved holds</summary><ul id="audio-mixer-write-holds"></ul>
        </details>
      </div>
    </details>
    <details id="audio-mixer-split-mono">
      <summary>Split stereo to mono</summary>
      <fieldset id="audio-mixer-split-controls" class="mix-section">
        <legend>New mono tracks</legend>
        <p class="muted">Keep the stereo source muted and edit two hard-panned mono copies. The selected source must use centered, direct-master routing.</p>
        <div class="mix-fields">
          <label>Left track ID<input id="audio-mixer-split-left" maxlength="48" required></label>
          <label>Right track ID<input id="audio-mixer-split-right" maxlength="48" required></label>
          <label>Left track name<input id="audio-mixer-split-left-name" maxlength="128"></label>
          <label>Right track name<input id="audio-mixer-split-right-name" maxlength="128"></label>
        </div>
        <div class="mix-actions">
          <button type="button" id="audio-mixer-split-preview">Preview mono split</button>
          <button type="button" id="audio-mixer-split-apply" class="cta">Split into mono tracks</button>
        </div>
        <p id="audio-mixer-split-status" role="status"></p>
        <ul id="audio-mixer-split-plan" aria-label="Mono split preview" hidden></ul>
      </fieldset>
    </details>
    <details id="audio-mixer-thin">
      <summary>Thin automation keys</summary>
      <div class="mix-section">
        <p class="muted">Remove interior keys while keeping the selected endpoints, outside samples and saved holds. Zero tolerance requires exact values.</p>
        <div class="mix-fields">
          <label>Lane to thin<select id="audio-mixer-thin-lane">
            <option value="gain">Gain (dB)</option><option value="pan">Pan balance</option>
          </select></label>
          <label><span id="audio-mixer-thin-units">Tolerance (dB)</span><input id="audio-mixer-thin-tolerance" type="number" value="0" min="0" max="180" step="any" required></label>
          <label>First sample to thin<input id="audio-mixer-thin-start" type="number" min="0" max="8388596" step="1" required></label>
          <label>End sample to thin (exclusive)<input id="audio-mixer-thin-end" type="number" min="1" max="86400000" step="1" required></label>
        </div>
        <div class="mix-actions">
          <button type="button" id="audio-mixer-thin-bounds">Use key bounds</button>
          <button type="button" id="audio-mixer-thin-preview">Preview thinning</button>
          <button type="button" id="audio-mixer-thin-apply" class="cta">Apply thinning</button>
        </div>
        <p id="audio-mixer-thin-status" role="status"></p>
      </div>
    </details>
    <details id="audio-mixer-transfer">
      <summary>Transfer automation</summary>
      <fieldset id="audio-mixer-transfer-controls" class="mix-section">
        <legend>Saved gain and pan ranges</legend>
        <p class="muted">Use the selected mixer track as the source. Move and clear reset the source range to the static slider value. Samples outside each edited lane range retain their automation.</p>
        <div class="mix-fields">
          <label>Transfer action<select id="audio-mixer-transfer-action">
            <option value="copy">Copy range</option><option value="move">Move range</option><option value="clear">Clear range</option>
          </select></label>
          <label>Transfer lane<select id="audio-mixer-transfer-lane">
            <option value="gain">Gain (dB)</option><option value="pan">Pan balance</option>
          </select></label>
          <label>Source first sample<input id="audio-mixer-transfer-start" type="number" min="0" max="8388596" step="1" required></label>
          <label>Source end sample (exclusive)<input id="audio-mixer-transfer-end" type="number" min="1" max="86400000" step="1" required></label>
          <label>Destination track<select id="audio-mixer-transfer-destination"></select></label>
          <label>Destination first sample<input id="audio-mixer-transfer-at" type="number" min="0" max="8388596" step="1" required></label>
          <label class="mix-check"><input id="audio-mixer-transfer-replace" type="checkbox">Replace destination automation</label>
        </div>
        <div class="mix-actions">
          <button type="button" id="audio-mixer-transfer-preview">Preview transfer</button>
          <button type="button" id="audio-mixer-transfer-apply" class="cta">Apply transfer</button>
        </div>
        <p id="audio-mixer-transfer-status" role="status"></p>
        <ul id="audio-mixer-transfer-plan" aria-label="Automation transfer preview" hidden></ul>
      </fieldset>
    </details>
    <details id="audio-mixer-strip">
      <summary>Mixer strip preset</summary>
      <div class="mix-section">
        <button type="button" id="audio-mixer-strip-export">Download saved strip</button>
        <label>Strip preset JSON <input type="file" id="audio-mixer-strip-file" accept=".json,application/json"></label>
        <div class="mix-actions">
          <button type="button" id="audio-mixer-strip-preview">Preview settings</button>
          <button type="button" id="audio-mixer-strip-apply" class="cta">Apply preset</button>
        </div>
        <p id="audio-mixer-strip-status" role="status"></p>
        <ul id="audio-mixer-strip-changes" aria-label="Preset changes" hidden></ul>
      </div>
    </details>
    <details id="audio-mixer-print">
      <summary>Print wet track</summary>
      <div class="mix-section">
        <label>Printed track name<input id="audio-mixer-print-name" maxlength="80"></label>
        <div class="mix-fields">
          <label>New track ID<input id="audio-mixer-print-track" maxlength="80"></label>
          <label>New clip ID<input id="audio-mixer-print-clip" maxlength="80"></label>
          <label>Tail samples<input id="audio-mixer-print-tail" type="number" min="0" max="8388596" step="1" placeholder="Automatic"></label>
        </div>
        <div class="mix-actions">
          <button type="button" id="audio-mixer-print-preview">Preview track print</button>
          <button type="button" id="audio-mixer-print-apply" class="cta">Print and mute source</button>
        </div>
        <p id="audio-mixer-print-status" role="status"></p>
        <ul id="audio-mixer-print-plan" aria-label="Track print plan" hidden></ul>
      </div>
    </details>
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
    <details id="audio-mixer-buses">
      <summary>Buses</summary>
      <div class="mix-route">
        <label>Bus name <input id="audio-mixer-new-bus" maxlength="80"></label>
        <button type="button" id="audio-mixer-add-bus">Add bus</button>
      </div>
      <button type="button" id="audio-mixer-remove-bus" hidden>Remove selected bus</button>
    </details>
    ${AudioStereoReview.markup()}
    <details id="audio-mixer-audition">
      <summary>Audition saved sample range</summary>
      <div class="mix-section">
        <div class="mix-fields">
          <label>First sample<input id="audio-mixer-audition-start" type="number" min="0" step="1" required></label>
          <label>End sample (exclusive)<input id="audio-mixer-audition-end" type="number" min="1" step="1" required></label>
        </div>
        <label class="mix-check"><input id="audio-mixer-audition-loop" type="checkbox">Loop range</label>
        <div class="mix-actions">
          <button type="button" id="audio-mixer-audition-use-head">Start at playhead</button>
          <button type="button" id="audio-mixer-audition-play">Play range</button>
        </div>
        <p id="audio-mixer-audition-status" role="status"></p>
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
  const stereoReview = AudioStereoReview.mount(hooks)
  let state, busy = false, epoch = 0, editedFrame, stripPreview, printPreview, printInput = 0
  let writePreview, writeInput = 0, thinPreview, thinInput = 0
  let transferPreview, transferInput = 0, splitPreview, splitInput = 0
  const select = node('track'), lane = node('automation')
  const chosen = () => state?.tracks.find(track => track.id === select.value)
  const pending = () => drafts.get(select.value)
  const report = message => { node('status').textContent = message }
  const saved = () => chosen()?.mix
  const values = () => ({...saved(), ...pending()?.patch})
  const keyChanges = () => values()[lane.value] || []
  const sends = () => values().sends || []
  const inserts = () => values().inserts || []
  const catalog = () => state?.insert_catalog?.effects || []
  const buses = () => state?.tracks.filter(track=>track.kind==='bus') || []
  const duckDefaults = {threshold_db:-18,ratio:4,attack_ms:10,release_ms:150}

  function mark(key, value) {
    if (!chosen() || chosen().locked || state.revision !== hooks.revision()) return
    const draft = pending() || {revision:state.revision, patch:{}}
    const fallback = {output:'master', sends:[], inserts:[], sidechain:null}
    if (JSON.stringify(value) === JSON.stringify(saved()[key] ?? fallback[key])) delete draft.patch[key]
    else draft.patch[key] = value
    if (Object.keys(draft.patch).length) drafts.set(select.value,draft)
    else drafts.delete(select.value)
    sync()
  }

  function sync() {
    if (!dialog.open) return
    stereoReview.sync()
    const channel = chosen(), draft = pending()
    const stale = state && (state.revision !== hooks.revision() || draft && draft.revision !== hooks.revision())
    const disabled = busy || !channel || channel.locked || Boolean(stale)
    node('settings').disabled = node('keys').disabled = disabled
    node('signal-controls').disabled = node('rack-controls').disabled = node('duck-controls').disabled = disabled
    node('apply').disabled = disabled || !draft
    node('review').hidden = !stale
    node('discard').hidden = !draft
    node('review').disabled = node('discard').disabled = busy
    node('preview').disabled = !hooks.canPlay()
    node('preview').textContent = hooks.playing() ? 'Stop playback' : 'Play saved mix'
    node('move-clip').disabled = disabled || Boolean(draft) || channel?.kind !== 'audio' || !node('clip').value
    node('add-track').disabled = busy || !state || Boolean(stale)
    node('add-bus').disabled = busy || !state || Boolean(stale) || buses().length >= state.maximum_buses
    node('remove-bus').hidden = channel?.kind !== 'bus'
    node('remove-bus').disabled = disabled || Boolean(draft)
    const savedChannel = channel && (channel.kind !== 'audio' || state.saved_tracks)
    const canPreviewStrip = !disabled && savedChannel && !draft && node('strip-file').files?.length
    node('strip-export').disabled = busy || !savedChannel || Boolean(stale)
    node('strip-preview').disabled = !canPreviewStrip
    node('strip-apply').disabled = !canPreviewStrip || !stripPreview?.report.changes.length
    if (stripPreview && (stale || stripPreview.change.track !== channel?.id || draft)) {
      clearStrip('Preview again after reviewing the saved mixer.')
    }
    const canPrint = !disabled && state?.saved_tracks && channel?.kind==='audio' && channel.clips?.length && !draft
    node('print-preview').disabled = !canPrint
    node('print-apply').disabled = !canPrint || !printPreview
    if (printPreview && (stale || printPreview.change.source !== channel?.id.slice(6) || draft)) {
      clearPrint('Preview again after reviewing the saved mixer.')
    }
    const canSplit = !disabled && !draft && channel?.kind==='audio' && channel.clips.length
    if (splitPreview && (stale || draft || splitPreview.change.source !== channel?.id.slice(6))) {
      clearSplit('Preview again after reviewing the saved mixer.')
    }
    node('split-controls').disabled = !canSplit
    node('split-preview').disabled = !canSplit
    node('split-apply').disabled = !canSplit || !splitPreview
    const canWrite = !disabled && !draft
    node('write-head').disabled = !canWrite
    node('write-preview').disabled = !canWrite
    node('write-apply').disabled = !canWrite || !writePreview?.report.changed
    if (writePreview && (stale || writePreview.change.track !== channel?.id || draft)) {
      clearWrite('Preview again after reviewing the saved mixer.')
    }
    if (thinPreview && (stale || thinPreview.change.track !== channel?.id || draft)) {
      clearThin('Preview again after reviewing the saved mixer.')
    }
    node('thin-bounds').disabled = !canWrite
    node('thin-preview').disabled = !canWrite
    node('thin-apply').disabled = !canWrite || !thinPreview?.report.changed
    const transferAction = node('transfer-action').value
    const destination = state?.tracks.find(track=>track.id===node('transfer-destination').value)
    const blockedDestination = transferAction !== 'clear' &&
      (!destination || destination.locked || drafts.has(destination.id))
    if (transferPreview && (stale || draft || blockedDestination || transferPreview.change.source !== channel?.id)) {
      clearTransfer('Preview again after reviewing the saved mixer.')
    }
    node('transfer-controls').disabled = !channel || busy || Boolean(stale)
    node('transfer-preview').disabled = busy || !channel || Boolean(stale || draft || blockedDestination) ||
      channel?.locked && transferAction !== 'copy'
    node('transfer-apply').disabled = node('transfer-preview').disabled ||
      !transferPreview?.report.changed || Boolean(transferPreview?.report.blocked)
    const auditionActive = hooks.rangeActive()
    const auditionStart = node('audition-start'), auditionEnd = node('audition-end')
    auditionStart.max = String(Math.max(0,hooks.extent()-1))
    auditionEnd.max = String(hooks.extent())
    const rangeAvailable = state && !stale && !busy && hooks.extent()>0
    node('audition-use-head').disabled = !rangeAvailable
    node('audition-play').disabled = !(auditionActive || rangeAvailable && auditionStart.checkValidity() && auditionEnd.checkValidity())
    node('audition-play').textContent = auditionActive ? 'Stop range' : 'Play range'
    if (stale && !busy) report('The project changed. Review the latest mixer before applying.')
  }

  function clearWrite(message = '') {
    writeInput++
    writePreview = undefined
    node('write-status').textContent = message
    node('write-plan').hidden = true
    node('write-plan').replaceChildren()
    node('write-apply').disabled = true
  }

  function clearThin(message = '') {
    thinInput++
    thinPreview = undefined
    node('thin-status').textContent = message
    node('thin-apply').disabled = true
  }

  function clearSplit(message = '') {
    splitInput++
    splitPreview = undefined
    node('split-status').textContent = message
    node('split-plan').hidden = true
    node('split-plan').replaceChildren()
    node('split-apply').disabled = true
  }

  function fillSplitNames() {
    if (chosen()?.kind !== 'audio') return
    const id = select.value.slice(6,44)
    for (const side of ['left','right']) {
      const taken = new Set(state.tracks.map(track=>track.id))
      let target = `${id}-${side}`, suffix = 1
      while (taken.has('audio:' + target)) target = `${id}-${side}-${++suffix}`
      node('split-' + side).value = target
      node('split-' + side + '-name').value = side === 'left' ? 'Left channel' : 'Right channel'
    }
  }

  function clearTransfer(message = '') {
    transferInput++
    transferPreview = undefined
    node('transfer-status').textContent = message
    node('transfer-plan').replaceChildren()
    node('transfer-plan').hidden = true
    node('transfer-apply').disabled = true
  }

  function paintTransfer() {
    const destination = node('transfer-destination')
    const previous = destination.value || select.value
    destination.replaceChildren(...(state?.tracks ?? []).map(track=>{
      const option = new Option(track.name,track.id)
      option.disabled = track.locked || drafts.has(track.id)
      return option
    }))
    if ([...destination.options].some(option=>option.value===previous && !option.disabled)) {
      destination.value = previous
    }
    if (!node('transfer-end').value) {
      const first = Math.min(hooks.frame(),8388596)
      node('transfer-start').value = first
      node('transfer-end').value = Math.max(first+1,Math.min(hooks.extent(),86400000))
      node('transfer-at').value = hooks.frame()
    }
  }

  function fillThinBounds() {
    const keys = saved()?.[node('thin-lane').value + '_keys'] ?? []
    node('thin-start').value = keys[0]?.frame ?? 0
    node('thin-end').value = keys.length ? keys[keys.length - 1].frame + 1 : Math.max(1,hooks.extent())
    clearThin()
    sync()
  }

  function paintWrite() {
    const gain = node('write-lane').value === 'gain'
    const value = node('write-value')
    value.min = gain ? -144 : -1
    value.max = gain ? 36 : 1
    if (!value.value) value.value = (gain ? saved()?.gain_db : saved()?.pan) ?? 0
    const holds = (gain ? saved()?.gain_holds : saved()?.pan_holds) ?? []
    const list = node('write-holds')
    const unit = gain ? ' dB' : ''
    list.replaceChildren(...holds.map(hold => {
      const item = document.createElement('li')
      const value = hold.ramp ? 'Transferred ramp' : `${hold.value}${unit}`
      item.textContent = `Samples ${hold.start.toLocaleString()}–${hold.end.toLocaleString()} exclusive · ${value}`
      return item
    }))
    node('write-saved').hidden = !holds.length
  }

  function fillWriteStart(force) {
    if (!state) return
    const start = node('write-start'), end = node('write-end')
    if (force || !start.value || !end.value) {
      start.value = Math.min(hooks.frame(), 8388596)
      end.value = Math.min(86400000, Math.max(Number(start.value)+1,
        Math.min(Number(start.value)+state.sample_rate,hooks.extent())))
    }
    paintWrite()
  }

  function clearStrip(message = '') {
    stripPreview = undefined
    node('strip-status').textContent = message
    node('strip-changes').hidden = true
    node('strip-changes').replaceChildren()
    node('strip-apply').disabled = true
  }

  function showStrip(preview) {
    const labels = {gain_db:'Gain (dB)',pan:'Pan',low_pass_hz:'Low-pass (Hz)',echo:'Echo',inserts:'Insert rack'}
    const format = (key,value) => {
      if (key==='echo') return value ? `${value.delay_ms} ms · ${value.mix*100}% wet` : 'Off'
      if (key==='low_pass_hz' && !value) return 'Off'
      if (key==='inserts') return value.map(row => {
        const {kind,...settings} = row.effect
        const name = catalog().find(effect=>effect.kind===kind)?.label ?? kind
        const parameters = Object.entries(settings).map(([id,setting])=>`${id} ${setting}`).join(', ')
        return `${name}${parameters ? ` (${parameters})` : ''}${row.bypass?' · bypassed':''}`
      }).join(' → ') || 'Empty'
      return String(value)
    }
    const list = node('strip-changes')
    list.replaceChildren(...preview.changes.map(({property,before,after})=>{
      const entry=document.createElement('li')
      entry.textContent=`${labels[property]} · ${format(property,before)} → ${format(property,after)}`
      return entry
    }))
    list.hidden = !preview.changes.length
    const {gain_keys,pan_keys,sidechain} = preview.retained
    const retained = []
    if (gain_keys) retained.push(`${gain_keys} gain automation ${gain_keys===1?'key':'keys'}`)
    if (pan_keys) retained.push(`${pan_keys} pan automation ${pan_keys===1?'key':'keys'}`)
    if (sidechain) retained.push('sidechain')
    node('strip-status').textContent = (preview.changes.length ?
      `Preview for ${chosen().name}. Routing stays in place.` : 'The saved strip already has these settings.') +
      (retained.length ? ` Retains ${retained.join(', ')}.` : '')
  }

  async function readSavedChannel(work, onError) {
    const track=select.value, revision=state.revision, ticket=epoch
    busy=true
    sync()
    try {
      const result=await work(track,revision)
      if (dialog.open && ticket===epoch && revision===hooks.revision() && select.value===track) return result
    } catch(error) {
      if (ticket===epoch && dialog.open) onError(error.message)
    } finally {
      if (ticket===epoch) {busy=false;sync()}
    }
  }

  function button(text, label, handler) {
    const result = document.createElement('button')
    result.type = 'button'
    result.textContent = text
    result.setAttribute('aria-label', label)
    result.addEventListener('click', handler)
    return result
  }

  function field(label, type, value, change, options = {}) {
    const wrapper = document.createElement('label')
    const input = document.createElement(type === 'select' ? 'select' : 'input')
    if (type === 'select') {
      input.replaceChildren(...options.choices.map(choice=>new Option(choice.label, choice.value)))
      input.value = value
    } else {
      input.type = type
      if (type === 'checkbox') {
        wrapper.className = 'mix-check'
        input.checked = value
      } else {
        input.value = value
        Object.assign(input, options)
        input.required = true
      }
    }
    input.addEventListener(type === 'number' ? 'input' : 'change', ()=>{
      if (!input.checkValidity()) return
      change(type === 'number' ? input.valueAsNumber : type === 'checkbox' ? input.checked : input.value)
    })
    if (type === 'checkbox') wrapper.append(input, label)
    else wrapper.append(label, input)
    return wrapper
  }

  function updateRow(key, index, update) {
    const current = key === 'sends' ? sends() : inserts()
    mark(key, current.map((row, i)=>i === index ? update(row) : row))
  }

  function paintSignal() {
    node('signal').hidden = chosen()?.kind === 'master'
    const choices = buses().filter(bus=>bus.id!==select.value)
    const output = node('output')
    output.replaceChildren(new Option('Master','master'), new Option('Disconnected','none'),
      ...choices.map(bus=>new Option(bus.name, bus.id)))
    const selected = values().output ?? 'master'
    if (![...output.options].some(option=>option.value===selected)) output.add(new Option('Unavailable bus',selected))
    output.value = selected
    const available = choices.filter(bus=>!sends().some(send=>'bus:'+send.bus===bus.id))
    node('send-target').replaceChildren(...available.map(bus=>new Option(bus.name,bus.id.slice(4))))
    node('add-send').disabled = !available.length || sends().length >= (state?.maximum_sends ?? 0)
    node('send-list').replaceChildren(...sends().map((send,index)=>{
      const row = document.createElement('div'), header = document.createElement('div'), fields = document.createElement('div')
      row.className = 'mix-card'; header.className = 'mix-card-heading'; fields.className = 'mix-fields'
      const name = buses().find(bus=>bus.id==='bus:'+send.bus)?.name ?? send.bus
      const title = document.createElement('strong'); title.textContent = name
      header.append(title, button('Remove',`Remove send to ${name}`,()=>{
        mark('sends',sends().filter((_,i)=>i!==index)); paintSignal()
      }))
      const change = (key,value) => updateRow('sends',index,row=>({...row,[key]:value}))
      fields.append(field('Gain (dB)','number',send.gain_db,value=>change('gain_db',value),{min:-144,max:12,step:'any'}),
        field('Pre-fader','checkbox',send.pre_fader,value=>change('pre_fader',value)),
        field('Mute send','checkbox',send.mute,value=>change('mute',value)))
      row.append(header,fields)
      return row
    }))
  }

  function paintRack() {
    const chosenEffect = node('effect').value
    node('effect').replaceChildren(...catalog().map(effect=>new Option(effect.label,effect.kind)))
    if (catalog().some(effect=>effect.kind===chosenEffect)) node('effect').value=chosenEffect
    const rack = inserts()
    node('add-insert').disabled = !catalog().length || rack.length >= (state?.insert_catalog?.maximum_inserts ?? 0)
    node('insert-list').replaceChildren(...rack.map((insert,index)=>{
      const definition = catalog().find(effect=>effect.kind===insert.effect.kind)
      const row = document.createElement('div'), heading = document.createElement('div'), fields = document.createElement('div')
      row.className='mix-card'; heading.className='mix-card-heading'; fields.className='mix-fields'
      const title = document.createElement('strong'); title.textContent = `${index+1}. ${definition?.label ?? insert.effect.kind}`
      const label = `insert ${index+1}`
      const move = step=>{
        const next = inserts().slice(), target = index+step
        if (target<0 || target>=next.length) return
        const moving = next[index]
        next[index] = next[target]
        next[target] = moving
        mark('inserts',next); paintRack()
      }
      const up = button('↑',`Move ${label} up`,()=>move(-1)), down = button('↓',`Move ${label} down`,()=>move(1))
      up.disabled = index===0; down.disabled = index===rack.length-1
      heading.append(title,up,down,button('Remove',`Remove ${label}`,()=>{
        mark('inserts',inserts().filter((_,i)=>i!==index)); paintRack()
      }))
      fields.append(field('Bypass','checkbox',insert.bypass,bypass=>updateRow('inserts',index,row=>({...row,bypass}))))
      for (const parameter of definition?.parameters || []) {
        fields.append(field(parameter.label,parameter.choices?'select':'number',insert.effect[parameter.id],value=>
          updateRow('inserts',index,row=>({...row,effect:{...row.effect,[parameter.id]:value}})),
          parameter.choices ? {choices:parameter.choices} : {min:parameter.min,max:parameter.max,step:parameter.step}))
      }
      row.append(heading,fields)
      return row
    }))
  }

  function paintDucking() {
    const key = node('duck-key')
    const ducking = values().sidechain
    const tracks = state?.tracks.filter(track=>track.kind !== 'master' && track.id !== select.value) || []
    node('ducking').hidden = !chosen() || chosen().kind === 'master'
    key.replaceChildren(new Option('None', ''), ...tracks.map(track=>new Option(track.name, track.id)))
    if (ducking && !tracks.some(track=>track.id===ducking.key)) key.add(new Option('Unavailable key',ducking.key))
    key.value = ducking?.key ?? ''
    node('duck-parameters').hidden = node('duck-parameters').disabled = !key.value
    node('duck-note').hidden = !key.value
    for (const [name, value] of Object.entries(duckDefaults)) node('duck-'+name).value = ducking?.[name] ?? value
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
    for (const key of ['mute','solo','solo_safe']) {
      form.elements[key].checked = Boolean(mix[key])
      form.elements[key].closest('label').hidden = channel?.kind === 'master' || key !== 'mute' && channel?.kind === 'bus'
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
    if (node('write').open) fillWriteStart(false)
    if (node('transfer').open) paintTransfer()
    if (node('split-mono').open && !node('split-left').value) fillSplitNames()
    paintSignal()
    paintRack()
    paintDucking()
    sync()
  }

  async function load(review = false, nextSelection) {
    const ticket = ++epoch, current = nextSelection ?? select.value
    busy = true
    report(review ? 'Reading the latest mixer…' : 'Reading mixer…')
    sync()
    try {
      if (review) await hooks.refresh()
      const next = await hooks.read(hooks.revision())
      if (ticket !== epoch || !dialog.open) return
      state = next
      if (node('audition').open) fillAuditionRange(false)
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

  async function commit(changes, editedId, nextSelection) {
    if (!state || busy || state.revision !== hooks.revision()) {sync();return}
    busy = true
    sync()
    let failure
    try {
      const ok = await hooks.apply(changes,state.revision,error=>{failure=error})
      if (ok) {
        if (editedId) drafts.delete(editedId)
        await load(false,nextSelection)
        if (dialog.open) report('Mixer changes saved.')
      } else report(failure || 'The mixer change could not be saved.')
    } finally {busy=false;sync()}
  }

  form.addEventListener('input', event=>{
    const field=event.target
    if (['gain_db','pan','low_pass_hz'].includes(field.name) && Number.isFinite(field.valueAsNumber)) mark(field.name,field.valueAsNumber)
    else if (['mute','solo','solo_safe'].includes(field.name)) mark(field.name,field.checked)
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
  node('duck-key').addEventListener('change', event=>{
    const key = event.currentTarget.value
    const settings = values().sidechain ?? saved()?.sidechain ?? duckDefaults
    mark('sidechain', key ? {...settings,key} : null)
    paintDucking()
  })
  for (const name of Object.keys(duckDefaults)) {
    node('duck-'+name).addEventListener('input', event=>{
      const field = event.currentTarget
      const settings = values().sidechain
      if (settings && field.checkValidity()) mark('sidechain', {...settings,[name]:field.valueAsNumber})
    })
  }
  node('output').addEventListener('change',event=>mark('output',event.target.value))
  node('add-send').addEventListener('click',()=>{
    const bus = node('send-target').value
    if (!bus) return
    mark('sends',[...sends(),{bus,gain_db:-144,pre_fader:false,mute:false}]); paintSignal()
  })
  node('add-insert').addEventListener('click',()=>{
    const definition = catalog().find(effect=>effect.kind===node('effect').value)
    if (!definition) return
    const effect = {kind:definition.kind,...Object.fromEntries(definition.parameters.map(p=>[p.id,p.default]))}
    mark('inserts',[...inserts(),{effect,bypass:false}]); paintRack()
  })
  node('add-bus').addEventListener('click',()=>{
    const name = node('new-bus').value.trim()
    if (!name) {report('Enter a name for the new bus.');return}
    let number=1
    while (buses().some(bus=>bus.id==='bus:return-'+number)) number++
    const id = 'return-'+number
    commit([{op:'add_mix_bus',id,name}],undefined,'bus:'+id)
  })
  node('remove-bus').addEventListener('click',()=>{
    if (chosen()?.kind==='bus') commit([{op:'remove_mix_bus',id:select.value.slice(4)}])
  })
  node('strip-file').addEventListener('change',()=>{clearStrip();sync()})
  node('strip-export').addEventListener('click',async()=>{
    const preset=await readSavedChannel(hooks.exportStrip,clearStrip)
    if (!preset) return
    hooks.downloadStrip(preset)
    node('strip-status').textContent='Mixer strip downloaded.'
  })
  node('strip-preview').addEventListener('click',async()=>{
    clearStrip()
    const file=node('strip-file').files[0]
    if (!file) return
    if (file.size>8192) {clearStrip('Mixer strip presets must be at most 8192 bytes.');return}
    const result=await readSavedChannel(async(track,revision)=>{
      let preset
      try {preset=JSON.parse(await file.text())}
      catch {throw new Error('Choose a valid mixer strip JSON file.')}
      const change={op:'apply_mix_strip',track,preset}
      const report=await hooks.previewEdit(change,revision)
      return {change,report,revision}
    },clearStrip)
    if (!result || node('strip-file').files[0]!==file) return
    stripPreview=result
    showStrip(result.report)
    sync()
  })
  node('strip-apply').addEventListener('click',async()=>{
    const next=stripPreview
    if (!next?.report.changes.length || next.revision!==hooks.revision() || next.change.track!==select.value || pending()) return
    clearStrip()
    await commit([next.change],select.value)
  })
  function clearPrint(message = '') {
    printInput++
    printPreview = undefined
    node('print-status').textContent = message
    node('print-plan').hidden = true
    node('print-plan').replaceChildren()
    node('print-apply').disabled = true
  }

  function fillPrintDefaults() {
    const source=chosen()
    if (source?.kind!=='audio') return
    if (!node('print-name').value) node('print-name').value=Array.from('Wet '+source.name).slice(0,80).join('')
    const channels=new Set(state.tracks.map(track=>track.id))
    const clips=new Set(state.tracks.flatMap(track=>track.clips ?? []))
    let index=1
    while (channels.has('audio:wet-track-'+index) || clips.has('wet-clip-'+index)) index++
    if (!node('print-track').value) node('print-track').value='wet-track-'+index
    if (!node('print-clip').value) node('print-clip').value='wet-clip-'+index
  }

  node('print').addEventListener('toggle',()=>{
    if (node('print').open) fillPrintDefaults()
  })
  node('print').addEventListener('input',()=>{clearPrint();sync()})
  node('print-preview').addEventListener('click',async()=>{
    clearPrint()
    const token=printInput
    const name=node('print-name').value.trim(), track=node('print-track').value.trim(),clip=node('print-clip').value.trim()
    const tail=node('print-tail')
    if (!name || !track || !clip || !tail.checkValidity()) {
      clearPrint('Enter a new track name, track ID, clip ID and a valid tail if needed.')
      return
    }
    const result=await readSavedChannel(async(source,revision)=>{
      const change={op:'print_audio_track',source:source.slice(6),name,track,clip,tail_samples:tail.value?tail.valueAsNumber:null}
      return {change,report:await hooks.previewEdit(change,revision),revision}
    },clearPrint)
    if (!result || token!==printInput) return
    const p=result.report
    const sends=p.sends.map(send=>`${send.bus} · ${send.gain_db} dB${send.mute?' · muted':''}`).join(', ')
    const details=[
      `Clip samples ${p.start}–${p.end} (end exclusive), including ${p.tail_samples} tail samples.`,
      `Output: ${p.output}.${sends?` Post-fader sends: ${sends}.`:''}`,
      `Session end: ${p.session_end_before} → ${p.session_end_after} samples.`,
      p.solo ? 'Solo moves to the print. The original track is muted and stays editable.'
        : 'The original track will be muted and remain editable.',
    ]
    if (p.solo_safe) details.push('The print stays Solo Safe. Manual mute still applies.')
    const plan=node('print-plan')
    plan.replaceChildren(...details.map(text=>{
      const row=document.createElement('li')
      row.textContent=text
      return row
    }))
    plan.hidden=false
    node('print-status').textContent=`Preview for ${chosen().name}.`
    printPreview=result
    sync()
  })
  node('print-apply').addEventListener('click',async()=>{
    const next=printPreview
    if (!next || next.revision!==hooks.revision() || pending()) return
    clearPrint()
    await commit([next.change],undefined,'audio:'+next.change.track)
  })
  node('write').addEventListener('toggle',()=>{
    if (node('write').open) fillWriteStart(false)
    if (node('transfer').open) paintTransfer()
    if (node('split-mono').open && !node('split-left').value) fillSplitNames()
    else clearWrite()
    sync()
  })
  node('write').addEventListener('input',event=>{
    if (event.target === node('write-lane')) {
      node('write-value').value = ''
      paintWrite()
    }
    clearWrite()
    sync()
  })
  node('write-head').addEventListener('click',()=>{
    fillWriteStart(true)
    clearWrite()
    sync()
  })
  node('write-preview').addEventListener('click',async()=>{
    clearWrite()
    const token = writeInput
    const fields = ['write-start','write-end','write-value'].map(node)
    for (const field of fields) {
      if (!field.reportValidity()) return
    }
    const [start,end,value] = fields.map(field=>field.valueAsNumber)
    if (start >= end) {clearWrite('The end sample must be after the first sample.');return}
    const lane = node('write-lane').value
    const result = await readSavedChannel(async(track,revision)=>{
      const change = {op:'write_mix_range',track,lane,start,end,value}
      return {change,report:await hooks.previewEdit(change,revision),revision}
    },clearWrite)
    if (!result || token!==writeInput) return
    const p = result.report
    const unit = lane === 'gain' ? ' dB' : ''
    const number = value => value.toLocaleString(undefined,{maximumFractionDigits:6})
    const details = [
      `Samples ${number(p.start)} through ${number(p.end-1)} · ${number(value)}${unit}`,
      `Previous value at first sample: ${number(p.first_before.value)}${unit}. At last sample: ${number(p.last_before.value)}${unit}.`,
      ...[p.outside_before,p.outside_after].filter(Boolean).map(({sample,value})=>
        `Sample ${number(sample)} stays at ${number(value)}${unit}.`),
    ]
    const plan = node('write-plan')
    plan.replaceChildren(...details.map(text=>{
      const item = document.createElement('li')
      item.textContent = text
      return item
    }))
    plan.hidden = false
    writePreview = result
    node('write-status').textContent = p.changed ? `Preview for ${chosen().name}.` : 'This hold is already saved.'
    sync()
  })
  node('write-apply').addEventListener('click',async()=>{
    const next = writePreview
    if (!next?.report.changed || next.revision !== hooks.revision() || pending()) return
    clearWrite()
    await commit([next.change])
  })
  node('thin').addEventListener('toggle',()=>{
    if (node('thin').open && !node('thin-end').value) fillThinBounds()
    if (!node('thin').open) clearThin()
  })
  node('thin').addEventListener('input',event=>{
    if (event.target === node('thin-lane')) {
      const gain = event.target.value === 'gain'
      node('thin-units').textContent = gain ? 'Tolerance (dB)' : 'Tolerance (balance units)'
      node('thin-tolerance').max = gain ? 180 : 2
      node('thin-tolerance').value = 0
      fillThinBounds()
    } else {
      clearThin()
      sync()
    }
  })
  node('thin-bounds').addEventListener('click',fillThinBounds)
  node('thin-preview').addEventListener('click',async()=>{
    clearThin()
    const token = thinInput
    const fields = ['thin-start','thin-end','thin-tolerance'].map(node)
    if (!fields.every(field=>field.reportValidity())) return
    const [start,end,tolerance] = fields.map(field=>field.valueAsNumber)
    if (start >= end) {clearThin('The end sample must be after the first sample.');return}
    const lane = node('thin-lane').value
    const result = await readSavedChannel(async(track,revision)=>{
      const change = {op:'thin_mix_automation',track,lane,start,end,tolerance}
      return {change,report:await hooks.previewEdit(change,revision),revision}
    },clearThin)
    if (!result || token !== thinInput) return
    thinPreview = result
    const p = result.report
    const error = p.peak_error.deviation.toPrecision(6)
    const underlying = p.underlying_peak_error.deviation.toPrecision(6)
    node('thin-status').textContent = p.changed
      ? `Selected keys: ${p.before_selected_points} to ${p.after_selected_points}. Peak lane error: ${error} ${p.unit}. Underlying key error: ${underlying} ${p.unit}.`
      : `No keys can be removed at this tolerance. ${p.before_selected_points} selected.`
    sync()
  })
  node('thin-apply').addEventListener('click',async()=>{
    const next = thinPreview
    if (!next?.report.changed || next.revision !== hooks.revision() || pending()) return
    clearThin()
    await commit([next.change])
  })
  node('transfer').addEventListener('toggle',()=>{
    if (node('transfer').open) paintTransfer()
    if (node('split-mono').open && !node('split-left').value) fillSplitNames()
    else clearTransfer()
    sync()
  })
  node('transfer').addEventListener('input',()=>{
    const clear = node('transfer-action').value === 'clear'
    for (const name of ['destination','at','replace']) node('transfer-' + name).closest('label').hidden = clear
    clearTransfer()
    sync()
  })
  node('transfer-preview').addEventListener('click',async()=>{
    clearTransfer()
    const token = transferInput
    const action = node('transfer-action').value
    const names = action === 'clear' ? ['start','end'] : ['start','end','at']
    const fields = names.map(name=>node('transfer-' + name))
    if (!fields.every(field=>field.reportValidity())) return
    const [start,end,at] = fields.map(field=>field.valueAsNumber)
    const change = {op:'transfer_mix_automation',action,source:select.value,
      lane:node('transfer-lane').value,start,end}
    if (action !== 'clear') {
      change.destination = node('transfer-destination').value
      change.at = at
      change.replace = node('transfer-replace').checked
    }
    const result = await readSavedChannel(async(_,revision)=>({
      change,report:await hooks.previewEdit(change,revision),revision,
    }),clearTransfer)
    if (!result || token !== transferInput) return
    transferPreview = result
    const preview = result.report
    const plan = node('transfer-plan')
    const unit = change.lane === 'gain' ? ' dB' : ''
    const value = x=>x.toLocaleString(undefined,{maximumFractionDigits:6}) + unit
    const describe = ({track,start,end,before,after})=>{
      const label = state.tracks.find(item=>item.id===track)?.name ?? track
      return `${label} · samples ${start}–${end-1}. First ${value(before.first)} → ${value(after.first)}. Last ${value(before.last)} → ${value(after.last)}.`
    }
    plan.replaceChildren(...[preview.source,preview.destination].filter(Boolean).map(range=>{
      const item = document.createElement('li')
      item.textContent = describe(range)
      return item
    }))
    plan.hidden = false
    node('transfer-status').textContent = preview.blocked ??
      (preview.changed ? `Reviewed ${preview.frames} samples.` : 'The saved lane already has these values.')
    sync()
  })
  node('transfer-apply').addEventListener('click',async()=>{
    const next = transferPreview
    if (node('transfer-apply').disabled || !next || next.revision !== hooks.revision()) return
    clearTransfer()
    await commit([next.change])
  })
  node('split-mono').addEventListener('toggle',()=>{
    if (node('split-mono').open) fillSplitNames()
    else clearSplit()
    sync()
  })
  node('split-mono').addEventListener('input',()=>{clearSplit();sync()})
  node('split-preview').addEventListener('click',async()=>{
    clearSplit()
    const token=splitInput
    const fields=['left','right'].map(side=>node('split-'+side))
    if (!fields.every(field=>field.reportValidity())) return
    const [left,right]=fields.map(field=>field.value.trim())
    const left_name=node('split-left-name').value.trim() || null
    const right_name=node('split-right-name').value.trim() || null
    const result=await readSavedChannel(async(track,revision)=>{
      const change={op:'split_audio_track_mono',source:track.slice(6),left,right,left_name,right_name}
      return {change,report:await hooks.previewEdit(change,revision),revision}
    },clearSplit)
    if (!result || token!==splitInput) return
    splitPreview=result
    const preview=result.report
    const details=[
      `Stereo source: unmuted → muted${preview.original.solo_before ? ', Solo moves to both copies' : preview.original.excluded_by_solo_before ? ', another track remains soloed' : ''}.`,
      ...preview.outputs.map(({track,name,pan,solo,solo_safe})=>`${name} (${track}) · mono, hard ${pan<0?'left':'right'}${solo?' · Solo':''}${solo_safe?' · Solo Safe':''}`),
      ...preview.clips.map(({source,start,end,offset,depth,muted})=>
        `${source} · samples ${start}–${end-1} · source offset ${offset} · ${depth}${muted?' · muted':''}`),
    ]
    const list=node('split-plan')
    list.replaceChildren(...details.map(text=>{
      const li=document.createElement('li')
      li.textContent=text
      return li
    }))
    list.hidden=false
    node('split-status').textContent=`Reviewed ${preview.clips.length} stereo clips and two mono tracks.`
    sync()
  })
  node('split-apply').addEventListener('click',async()=>{
    const next=splitPreview
    if (node('split-apply').disabled || !next || next.revision!==hooks.revision()) return
    clearSplit()
    await commit([next.change],undefined,'audio:'+next.change.left)
  })
  select.addEventListener('change',()=>{
    clearTransfer()
    clearSplit()
    if (node('split-mono').open) fillSplitNames()
    if (node('thin').open) fillThinBounds()
    else {node('thin-end').value='';clearThin()}
    clearStrip()
    clearPrint()
    clearWrite()
    node('write-value').value = ''
    for (const field of ['print-name','print-track','print-clip','print-tail']) node(field).value=''
    if (node('print').open) fillPrintDefaults()
    paint()
  })
  lane.addEventListener('change',paint)
  node('playhead').addEventListener('click',()=>{node('key-frame').value=hooks.frame()})
  node('key-add').addEventListener('click',()=>{
    const frame=node('key-frame').valueAsNumber,value=node('key-value').valueAsNumber
    const gain=lane.value==='gain_keys', min=gain?-144:-1,max=gain?36:1
    if (!Number.isInteger(frame)||frame<0||frame>=86400000||!(value>=min&&value<=max)) {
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
  function fillAuditionRange(useHead) {
    if (!state || !hooks.extent()) return
    const start=node('audition-start'), end=node('audition-end')
    if (useHead || !start.value || !end.value) {
      start.value=Math.min(hooks.frame(),hooks.extent()-1)
      end.value=Math.min(Number(start.value)+state.sample_rate,hooks.extent())
    }
    sync()
  }

  node('audition').addEventListener('toggle',()=>{
    if (node('audition').open) fillAuditionRange(false)
    else hooks.stopRange()
  })
  node('audition-use-head').addEventListener('click',()=>{
    hooks.stopRange()
    fillAuditionRange(true)
  })
  node('audition').addEventListener('input',()=>{
    hooks.stopRange()
    node('audition-status').textContent=''
    sync()
  })
  node('audition-play').addEventListener('click',()=>{
    if (hooks.rangeActive()) {hooks.stopRange();return}
    if (node('audition-play').disabled) return
    const start=node('audition-start').valueAsNumber,end=node('audition-end').valueAsNumber
    const notify=message=>{node('audition-status').textContent=message}
    if (start>=end) {notify('The audition end must be after its first sample.');return}
    if (end-start>state.audition_max_frames) {
      notify(`Choose at most ${state.audition_max_frames} samples per audition.`)
      return
    }
    hooks.playRange({start,end,revision:state.revision,loop:node('audition-loop').checked,notify})
  })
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
  dialog.addEventListener('close',()=>{
    stereoReview.close()
    hooks.stopRange()
    node('audition-status').textContent=''
    epoch++;busy=false;clearStrip();clearPrint();clearWrite();clearThin();clearTransfer();clearSplit();node('split-left').value='';node('strip-file').value=''
  })
  return {
    open(){dialog.showModal();load()},
    close(){if(dialog.open)dialog.close()},
    sync,
  }
}
