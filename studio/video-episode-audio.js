/* global $, jsonReply, reloadState */
const EpisodeAudioStudio = (() => {
  const el = name => $('#episode-audio-' + name)
  const number = (label,name,value,min,max,step='any') =>
    `<label>${label}<input name="${name}" type="number" value="${value}" min="${min}" max="${max}" step="${step}" required></label>`
  const dynamics = (prefix, threshold, ratio, attack, release) =>
    number('Threshold (dB)', prefix + 'threshold', threshold, -72, 0)
    + number('Ratio', prefix + 'ratio', ratio, 1, 20)
    + number('Attack (ms)', prefix + 'attack', attack, 0.1, 200)
    + number('Release (ms)', prefix + 'release', release, 5, 2000)

  let context, request, state, dirty
  let urls = []

  function markup() {
    return `<details id="episode-audio-panel">
      <summary>Dialogue and mix</summary>
      <form id="episode-audio-settings">
        <fieldset><legend>Dialogue</legend>
          <label class="episode-audio-toggle"><input type="checkbox" name="noise"> Noise reduction</label>
          <fieldset data-audio-when="noise" aria-label="Noise reduction settings" class="episode-audio-fields">
            ${number('Threshold (dB)','noise_threshold',-45,-84,-12)}
            ${number('Reduction (dB)','noise_amount',12,0,36)}
          </fieldset>
          <label class="episode-audio-toggle"><input type="checkbox" name="level"> Speech leveling</label>
          <fieldset data-audio-when="level" aria-label="Speech leveling settings" class="episode-audio-fields">
            ${dynamics('level_',-18,3,10,150)}
            ${number('Makeup gain (dB)','level_makeup',0,-60,18)}
          </fieldset>
          <label class="episode-audio-toggle"><input type="checkbox" name="fade"> Fade dialogue cuts</label>
          <fieldset data-audio-when="fade" aria-label="Dialogue fade settings" class="episode-audio-fields">
            ${number('Fade length (ms)','fade_ms',12,0,100,'1')}
          </fieldset>
        </fieldset>
        <fieldset><legend>Mix</legend>
          <div class="episode-audio-fields">
            ${number('Dialogue gain (dB)','dialogue_gain',0,-60,18)}
            <label>Music track<select name="music"><option value="">None</option></select></label>
            ${number('Music gain (dB)','music_gain',-6,-60,18)}
            <label>Effects track<select name="effects"><option value="">None</option></select></label>
            ${number('Effects gain (dB)','effects_gain',0,-60,18)}
          </div>
          <label class="episode-audio-toggle"><input type="checkbox" name="duck"> Duck music under dialogue</label>
          <fieldset data-audio-when="duck" aria-label="Music ducking settings" class="episode-audio-fields">
            ${dynamics('duck_',-24,4,20,250)}
          </fieldset>
          <div class="episode-audio-fields">
            ${number('Loudness reference (LUFS)','loudness',-14,-36,-5)}
            ${number('True peak reference (dBTP)','peak',-1,-12,0)}
          </div>
          <p class="muted">References guide meter readings in preview and delivery verification. Setting them does not change the audio level.</p>
        </fieldset>
        <div class="episode-actions">
          <button type="submit" value="save">Save audio settings</button>
          <button type="button" id="episode-audio-reset">Reset audio settings</button>
        </div>
      </form>
      <form id="episode-audio-audition" class="episode-audio-fields">
        ${number('Program start (seconds)','seconds',0,0,86400, 'any')}
        ${number('Preview length (ms)','duration',1000,1,2000,'1')}
        <button type="submit">Preview original and mix</button>
      </form>
      <p class="muted">This excerpt previews the saved mix. Full-program mastering is selected when queuing a render and cannot be predicted from the excerpt.</p>
      <section id="episode-audio-players" aria-label="Original and processed audio" hidden>
        <label>Original dialogue<audio id="episode-audio-dry" controls preload="metadata"></audio></label>
        <label>Processed mix<audio id="episode-audio-processed" controls preload="metadata"></audio></label>
        <p id="episode-audio-meter"></p>
      </section>
      <p id="episode-audio-status" role="status"></p>
    </details>`
  }

  function clearPreview() {
    for (const id of ['dry','processed']) {
      const player = el(id)
      player.pause()
      player.removeAttribute('src')
      player.load()
    }
    for (const url of urls) URL.revokeObjectURL(url)
    urls = []
    el('players').hidden = true
  }

  function fields() { return el('settings').elements }

  function syncControls() {
    const inputs = fields()
    for (const field of el('settings').querySelectorAll('[data-audio-when]')) {
      const enabled = inputs[field.dataset.audioWhen].checked
      field.disabled = !enabled
      field.hidden = !enabled
    }
    const usable = Boolean(context && state && !request)
    el('settings').querySelector('button[type=submit]').disabled = !usable
    el('reset').disabled = !usable || !state?.settings
    el('audition').querySelector('button').disabled = !usable || !state?.program_samples
  }

  function setFields(settings, tracks, retain = false) {
    const form = el('settings')
    const inputs = fields()
    if (!retain) form.reset()
    const mix = settings?.mix || {}
    const dialogue = settings?.dialogue || {}
    for (const name of ['music','effects']) {
      const selected = retain ? inputs[name].value : mix[name]?.track
      inputs[name].replaceChildren(new Option('None',''), ...tracks.map(track => new Option(track.name,track.id)))
      if (selected && !tracks.some(track => track.id === selected)) inputs[name].add(new Option('Unavailable track',selected))
      inputs[name].value = selected || ''
    }
    if (!retain) {
      const set = (name,value) => { if (value !== undefined && value !== null) inputs[name].value = value }
      const setDynamics = (prefix,value) => {
        set(prefix+'threshold',value?.threshold_db); set(prefix+'ratio',value?.ratio)
        set(prefix+'attack',value?.attack_ms); set(prefix+'release',value?.release_ms)
      }
      inputs.noise.checked = Boolean(dialogue.noise)
      set('noise_threshold',dialogue.noise?.threshold_db); set('noise_amount',dialogue.noise?.reduction_db)
      inputs.level.checked = Boolean(dialogue.leveling)
      setDynamics('level_',dialogue.leveling?.dynamics); set('level_makeup',dialogue.leveling?.makeup_db)
      inputs.fade.checked = dialogue.fade_ms != null
      set('fade_ms',dialogue.fade_ms)
      set('dialogue_gain',mix.dialogue_gain_db); set('music_gain',mix.music?.gain_db); set('effects_gain',mix.effects?.gain_db)
      inputs.duck.checked = Boolean(mix.ducking)
      setDynamics('duck_',mix.ducking)
      set('loudness',mix.target_lufs); set('peak',mix.target_true_peak_dbtp)
    }
    syncControls()
  }

  function settings() {
    const input = fields()
    const value = name => input[name].valueAsNumber
    const dynamics = prefix => ({
      threshold_db:value(prefix+'threshold'),ratio:value(prefix+'ratio'),
      attack_ms:value(prefix+'attack'),release_ms:value(prefix+'release'),
    })
    const bed = name => input[name].value ? {track:input[name].value,gain_db:value(name+'_gain')} : null
    return {
      dialogue:{
        noise:input.noise.checked ? {threshold_db:value('noise_threshold'),reduction_db:value('noise_amount')} : null,
        leveling:input.level.checked ? {dynamics:dynamics('level_'),makeup_db:value('level_makeup')} : null,
        fade_ms:input.fade.checked ? value('fade_ms') : null,
      },
      mix:{
        dialogue_gain_db:value('dialogue_gain'),music:bed('music'),effects:bed('effects'),
        ducking:input.duck.checked ? dynamics('duck_') : null,
        target_lufs:value('loudness'),target_true_peak_dbtp:value('peak'),
      },
    }
  }

  async function execute(input) {
    if (!context || request) return
    const origin = context
    const operation = new AbortController()
    request = operation
    syncControls()
    el('status').textContent = input.action === 'preview' ? 'Preparing audio preview…' : ''
    try {
      const response = await fetch(`${origin.prefix}/episode-audio?revision=${origin.revision}`, {
        method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify(input),signal:operation.signal,
      })
      if (response.status === 409) await reloadState()
      const data = await jsonReply(response)
      if (request !== operation || context?.prefix !== origin.prefix) return
      if (input.action === 'preview') {
        clearPreview()
        for (const [id, wav] of [['dry',data.dry_wav],['processed',data.processed_wav]]) {
          const bytes = Uint8Array.from(atob(wav), char => char.charCodeAt(0))
          const url = URL.createObjectURL(new Blob([bytes],{type:'audio/wav'}))
          urls.push(url)
          el(id).src = url
        }
        const {integrated_lufs,true_peak_dbtp,clipped_samples,original_full_scale_samples,target_lufs,target_true_peak_dbtp} = data.report
        const loudness = integrated_lufs == null ? 'Integrated loudness unavailable' : `${integrated_lufs.toFixed(1)} LUFS`
        const peak = true_peak_dbtp == null ? 'Silence' : `${true_peak_dbtp.toFixed(1)} dBTP`
        const inputPeak = original_full_scale_samples ? ` · ${original_full_scale_samples} full-scale source samples` : ''
        el('meter').textContent = `${loudness} · target ${target_lufs} LUFS · ${peak} · peak target ${target_true_peak_dbtp} dBTP · ${clipped_samples} clipped samples${inputPeak}`
        el('players').hidden = false
        el('status').textContent = 'Audio preview ready.'
      } else {
        state = data
        if (input.action === 'save') {
          dirty = false
          clearPreview()
          await reloadState()
          el('status').textContent = input.settings ? 'Audio settings saved.' : 'Audio settings reset.'
        }
        setFields(data.settings,data.tracks,dirty)
      }
    } catch (error) {
      if (request === operation) el('status').textContent = error.message
    } finally {
      if (request === operation) {
        request = null
        syncControls()
        if (context?.revision !== origin.revision && el('panel').open && state?.revision !== context?.revision) {
          execute({action:'read'})
        }
      }
    }
  }

  function sync(next) {
    if (!next) {
      request?.abort()
      request = null
      context = null
      state = null
      dirty = false
      el('panel').open = false
      clearPreview()
      return
    }
    if (context?.prefix === next.prefix && context?.revision === next.revision) return
    if (context?.revision !== next.revision) clearPreview()
    context = next
    if (el('panel').open && state?.revision !== next.revision) execute({action:'read'})
  }

  function mount() {
    el('panel').addEventListener('toggle', () => {
      if (el('panel').open && context && state?.revision !== context.revision) execute({action:'read'})
    })
    el('settings').addEventListener('input', () => {
      dirty = true
      clearPreview()
      syncControls()
    })
    el('settings').addEventListener('submit', event => {
      event.preventDefault()
      execute({action:'save',settings:settings()})
    })
    el('reset').addEventListener('click', () => execute({action:'save',settings:null}))
    el('audition').addEventListener('submit', event => {
      event.preventDefault()
      if (!el('settings').reportValidity()) return
      const input = event.currentTarget.elements
      execute({action:'preview', first_sample:Math.round(input.seconds.valueAsNumber * state.sample_rate),
        duration_ms:input.duration.valueAsNumber, settings:settings()})
    })
    for (const id of ['dry','processed']) {
      el(id).addEventListener('play', () => el(id === 'dry' ? 'processed' : 'dry').pause())
    }
    syncControls()
  }

  return {markup,mount,sync}
})()
