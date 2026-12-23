/* global $, mode, doc, busy, projectPrefix, beatVoices, beatAllVoices, beatVoiceName, sequenceState, audioPosition, roundedBeatTick,
          request, apply, reloadState, focusControl, say, escape */
const BeatSettings = (() => {
  let session
  const element = name => $('#beat-settings-' + name)
  const current = () => sequenceState()
  const dialog = () => element('dialog')
  const active = () => session && dialog()?.open
  const chosen = () => current().instruments?.[element('voice').value] || {kind:'builtin'}
  const choices = ['builtin','synth','sample','layers']
  const report = text => { element('error').textContent = text || '' }

  function sync() {
    if (!active()) return
    const stale = session.revision !== doc.revision
    element('review').hidden = !stale
    element('review').disabled = session.working
    element('fields').disabled = stale || session.working
    element('close').disabled = session.working
    element('status').textContent = stale ? `Project changed from revision ${session.revision} to ${doc.revision}. Review the saved settings before applying your draft.` : ''
  }

  function describeTempo(points) {
    if (!points.length) return 'No stepped tempo changes.'
    const head = points.slice(0, 4).map(point => `tick ${point.tick}: ${point.bpm} BPM`).join(', ')
    return points.length > 4 ? head + `, and ${points.length - 4} more.` : head + '.'
  }

  function tempoRows(points) {
    element('points').replaceChildren()
    for (const point of points) appendPoint(point)
    element('empty').hidden = points.length > 0
  }

  function appendPoint(point) {
    const row = document.createElement('li')
    row.className = 'beat-tempo-row'
    row.innerHTML = `
      <label>Tick <input name="tick" type="number" min="1" max="1000000" step="1" required></label>
      <label>BPM <input name="bpm" type="number" min="10" max="522" step="any" required></label>
      <button type="button" data-beat-tempo-remove>Remove</button>`
    row.querySelector('[name=tick]').value = point.tick
    row.querySelector('[name=bpm]').value = point.bpm
    element('points').append(row)
    element('empty').hidden = true
    return row
  }

  function points() {
    return Array.from(element('points').children, row => ({
      tick: row.querySelector('[name=tick]').valueAsNumber,
      bpm: row.querySelector('[name=bpm]').valueAsNumber,
    }))
  }

  function showKind() {
    const kind = element('kind').value
    for (const type of ['synth','sample']) {
      const group = element(type)
      group.hidden = type !== kind
      group.disabled = type !== kind
    }
  }

  function loadVoice() {
    const saved = chosen()
    const config = saved.synth || {}
    const sample = saved.source
    element('kind').value = saved.kind
    element('waveform').value = config.waveform ?? 'sine'
    element('attack').value = config.attack_ms ?? 4
    element('release').value = config.release_ms ?? 15
    element('gain').value = config.gain ?? 0.5
    element('name').value = sample?.name ?? beatVoices[element('voice').value] ?? element('voice').value
    element('root').value = sample?.root_key ?? 60
    element('playback').value = sample?.playback ?? 'gate'
    element('file').value = ''
    element('origin').textContent = sample ? `Embedded sample: ${sample.name}` : ''
    // Only the command line writes layers. Studio keeps them until another kind replaces them.
    element('kind').querySelector('[value=layers]').disabled = saved.kind !== 'layers'
    showKind()
  }

  function voiceText(saved) {
    return saved.kind === 'sample' ? `sample ${saved.source.name}, root ${saved.source.root_key}, ${saved.source.playback}`
      : saved.kind === 'layers' ? `${saved.layers.layers.length} layers`
      : saved.kind === 'synth' ? `${saved.synth.waveform} synth, gain ${saved.synth.gain}` : 'built-in instrument'
  }

  function open(kind, opener) {
    if (mode !== 'audio' || busy || active()) return
    session = {kind, revision: doc.revision, working: false, dirty: false, opener}
    element('title').textContent = kind === 'tempo' ? 'Stepped tempo map' : 'Beats instruments'
    element('tempo').hidden = element('tempo').disabled = kind !== 'tempo'
    element('instrument').hidden = element('instrument').disabled = kind !== 'instrument'
    element('saved').textContent = ''
    report('')
    if (kind === 'tempo') {
      element('base').textContent = `${current().bpm} BPM before the first point.`
      tempoRows(current().tempo_points || [])
    } else {
      element('voice').innerHTML = beatAllVoices().map(voice => `<option value="${escape(voice)}">${beatVoiceName(voice)}</option>`).join('')
      element('voice').value = 'keys'
      loadVoice()
    }
    dialog().showModal()
    sync()
    focusControl(kind === 'tempo' ? element('add') : element('voice'))
  }

  async function review() {
    if (!active() || session.working) return
    const draft = session
    try {
      await reloadState()
      if (session !== draft) return
      draft.revision = doc.revision
      if (draft.kind === 'tempo') {
        element('base').textContent = `${current().bpm} BPM before the first point.`
        element('saved').textContent = 'Saved map now: ' + describeTempo(current().tempo_points || [])
      } else {
        element('saved').textContent = 'Saved instrument now: ' + voiceText(chosen()) + '.'
      }
      report('')
    } catch (error) {
      report(error.message)
    }
    sync()
  }

  async function save(event) {
    event.preventDefault()
    if (!active() || session.working || session.revision !== doc.revision || busy) return
    const draft = session
    draft.working = true
    sync()
    report('')
    try {
      let change
      if (draft.kind === 'tempo') {
        const values = points().sort((a, b) => a.tick - b.tick)
        change = {op:'set_tempo_map', points:values}
      } else {
        const voice = element('voice').value
        const kind = element('kind').value
        if (kind === 'layers') throw Error('Change the layers of an instrument with liris audio set-instrument.')
        if (kind === 'builtin') change = {op:'reset_beat_instrument', voice}
        if (kind === 'synth') change = {
          op:'set_beat_synth', voice, synth:{
            waveform:element('waveform').value,
            attack_ms:element('attack').valueAsNumber,
            release_ms:element('release').valueAsNumber,
            gain:element('gain').valueAsNumber,
          },
        }
        if (kind === 'sample') {
          const file = element('file').files[0]
          const options = {
            name:element('name').value.trim(), root_key:element('root').valueAsNumber,
            playback:element('playback').value,
          }
          if (!file && chosen().kind === 'sample') {
            const {asset, sample_rate, frames, ...saved} = chosen().source
            change = {op:'set_beat_sample_controls', voice, options:{...saved, ...options}}
          } else {
            if (!file?.size || file.size > 16 * 1024 * 1024) {
              throw Error('Choose a nonempty WAV, AIFF or FLAC sample of at most 16 MiB.')
            }
            const query = new URLSearchParams({revision:draft.revision, voice, ...options})
            await request(projectPrefix + '/beat-sample?' + query, {
              method:'POST', headers:{'Content-Type':'application/octet-stream'}, body:file,
            })
            await reloadState()
          }
        }
      }
      if (change && !await apply([change], draft.revision, report)) return
      draft.working = false
      draft.dirty = false
      dialog().close()
      say(draft.kind === 'tempo' ? 'Tempo map saved.' : 'Instrument saved.')
    } catch (error) {
      report(error.message)
      await reloadState().catch(() => {})
    } finally {
      draft.working = false
      sync()
    }
  }

  function bind() {
    document.body.insertAdjacentHTML('beforeend', `
      <dialog id="beat-settings-dialog" aria-labelledby="beat-settings-title">
        <header><h2 id="beat-settings-title"></h2><button type="button" id="beat-settings-close">Close</button></header>
        <p id="beat-settings-status" role="status"></p>
        <button type="button" id="beat-settings-review" hidden>Review latest</button>
        <p id="beat-settings-saved"></p>
        <p id="beat-settings-error" role="alert"></p>
        <form id="beat-settings-form">
          <fieldset id="beat-settings-fields">
            <fieldset id="beat-settings-tempo" hidden>
              <legend>Absolute song ticks</legend>
              <p id="beat-settings-base"></p>
              <p id="beat-settings-empty">No stepped tempo changes.</p>
              <ol id="beat-settings-points"></ol>
              <button type="button" id="beat-settings-add">Add tempo point</button>
            </fieldset>
            <fieldset id="beat-settings-instrument" hidden>
              <legend>Voice settings</legend>
              <label>Voice <select id="beat-settings-voice"></select></label>
              <label>Instrument <select id="beat-settings-kind">
                ${choices.map((kind, index) => `<option value="${kind}">${['Built-in','Synth','Sample','Layers'][index]}</option>`).join('')}
              </select></label>
              <fieldset id="beat-settings-synth" hidden>
                <legend>Synth</legend>
                <label>Waveform <select id="beat-settings-waveform">
                  ${['sine','triangle','saw','square'].map(shape => `<option value="${shape}">${shape}</option>`).join('')}
                </select></label>
                <label>Attack (ms) <input type="number" id="beat-settings-attack" min="0" max="500" step="any" required></label>
                <label>Release (ms) <input type="number" id="beat-settings-release" min="0" max="500" step="any" required></label>
                <label>Gain <input type="number" id="beat-settings-gain" min="0" max="1" step="any" required></label>
              </fieldset>
              <fieldset id="beat-settings-sample" hidden>
                <legend>Local sample</legend>
                <p id="beat-settings-origin"></p>
                <label>Audio file <input type="file" id="beat-settings-file" accept=".wav,.aiff,.aif,.aifc,.flac"></label>
                <label>Name <input id="beat-settings-name" maxlength="128" required></label>
                <label>Root MIDI key <input id="beat-settings-root" type="number" min="0" max="127" step="1" required></label>
                <label>Playback <select id="beat-settings-playback"><option value="gate">Gate at note-off</option><option value="one-shot">One-shot inside clip</option></select></label>
              </fieldset>
              <p>MIDI exports the notes and tempo. WAV and stems include the instrument sounds.</p>
            </fieldset>
            <button type="submit" id="beat-settings-apply" class="cta">Save settings</button>
          </fieldset>
        </form>
      </dialog>`)
    element('close').addEventListener('click', () => dialog().close())
    dialog().addEventListener('cancel', event => {
      if (session?.working) event.preventDefault()
    })
    dialog().addEventListener('close', () => {
      const opener = session?.opener
      const kind = session?.kind
      session = null
      focusControl(opener) || focusControl($('#beats-open-' + kind))
    })
    element('review').addEventListener('click', review)
    element('add').addEventListener('click', () => {
      if (element('points').children.length >= 256) return report('At most 256 tempo points are supported.')
      const occupied = new Set(points().map(point => point.tick))
      let tick = Math.max(1, roundedBeatTick(audioPosition()))
      while (occupied.has(tick)) tick++
      session.dirty = true
      appendPoint({tick, bpm:current().bpm}).querySelector('[name=tick]').focus()
    })
    element('points').addEventListener('click', event => {
      if (!event.target.closest('[data-beat-tempo-remove]')) return
      event.target.closest('li').remove()
      element('empty').hidden = element('points').children.length > 0
      element('add').focus()
      session.dirty = true
    })
    element('voice').addEventListener('change', loadVoice)
    element('kind').addEventListener('change', showKind)
    element('file').addEventListener('change', () => {
      const file = element('file').files[0]
      if (file && !element('name').value.trim()) element('name').value = file.name.replace(/\.[^.]+$/, '')
    })
    element('form').addEventListener('input', () => { if (session) session.dirty = true })
    element('form').addEventListener('submit', save)
  }

  return {bind, open, sync, dirty:() => Boolean(active() && session.dirty)}
})()
