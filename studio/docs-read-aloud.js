const DocsReadAloud = (() => {
  const get = name => document.getElementById('docs-reading-' + name)
  let sync = () => {}
  const markup = () => `
    <dialog id="docs-reading-dialog" aria-labelledby="docs-reading-title">
      <header class="report-top"><h2 id="docs-reading-title">Read aloud</h2>
        <button type="button" id="docs-reading-close">Close</button></header>
      <p>Read saved body text. Playback uses a voice the browser identifies as local.</p>
      <form id="docs-reading-form">
        <label>Start paragraph <select id="docs-reading-from"></select></label>
        <label>End paragraph <select id="docs-reading-through"></select></label>
        <label>Reading speed <input type="number" id="docs-reading-rate" min="0.5" max="3" step="any" value="1" required></label>
        <label><input type="checkbox" id="docs-reading-citations"> Include citations and bibliography</label>
        <button type="submit">Prepare reading script</button>
      </form>
      <label>Local voice <select id="docs-reading-voice"></select></label>
      <div class="report-actions" aria-label="Reading controls" role="group">
        <button type="button" id="docs-reading-play">Play</button>
        <button type="button" id="docs-reading-pause">Pause</button>
        <button type="button" id="docs-reading-stop">Stop</button>
        <button type="button" id="docs-reading-prev">Previous segment</button>
        <button type="button" id="docs-reading-next">Next segment</button>
      </div>
      <p id="docs-reading-voice-state"></p>
      <p id="docs-reading-status" role="status"></p>
      <p id="docs-reading-text"></p>
    </dialog>`

  function mount(api) {
    const modal = get('dialog')
    const synth = window.speechSynthesis
    const fields = ['from', 'through', 'rate', 'citations'].map(get)
    let active, plan, idx = 0, phase = 'stopped', pending, utterance, generation = 0
    let voices = [], enginePaused = false
    const soundAvailable = synth && typeof window.SpeechSynthesisUtterance === 'function'
    const status = text => { get('status').textContent = text }
    const current = session => modal.open && session && session === active && api.scope()?.revision === session.revision
    const selectedVoice = () => get('voice').value === '' ? null : voices[Number(get('voice').value)]
    const voiceKey = voice => `${voice.voiceURI}\u0000${voice.lang}\u0000${voice.name}`
    const validVoice = () => {
      const selected = selectedVoice()
      if (!selected) return null
      return synth.getVoices().find(v => v.localService === true && voiceKey(v) === voiceKey(selected)) || null
    }

    function render() {
      const item = plan?.units[idx]
      get('text').textContent = item?.text || ''
      get('play').disabled = !item || !selectedVoice() || phase !== 'stopped'
      get('pause').disabled = phase === 'stopped' || !utterance && phase !== 'paused'
      get('pause').textContent = phase === 'paused' ? 'Resume' : 'Pause'
      get('stop').disabled = phase === 'stopped'
      get('prev').disabled = !item || idx === 0
      get('next').disabled = !item || idx === plan.units.length - 1
    }

    function cancelVoice() {
      generation++
      const playing = utterance
      utterance = null
      if (playing) synth.cancel()
      if (enginePaused) {
        enginePaused = false
        synth.resume()
      }
    }

    function invalidate(message) {
      cancelVoice()
      pending?.abort()
      pending = null
      plan = null
      idx = 0
      phase = 'stopped'
      status(message)
      render()
    }

    function loadVoices() {
      const voice = get('voice'), selected = selectedVoice()
      voices = soundAvailable ? synth.getVoices().filter(v => v.localService === true) : []
      voice.replaceChildren(new Option('Choose a local voice', ''),
        ...voices.map((item, index) => new Option(`${item.name} (${item.lang})`, index)))
      const index = selected ? voices.findIndex(item => voiceKey(item) === voiceKey(selected)) : -1
      if (index >= 0) voice.value = String(index)
      voice.disabled = !voices.length
      get('voice-state').textContent = voices.length ? '' : 'No local voice is available. The reading script can still be prepared.'
      if (phase !== 'stopped' && index < 0) {
        cancelVoice()
        phase = 'stopped'
        status('The selected local voice is no longer available.')
      }
      render()
    }

    function populate(scope) {
      for (const [field, fallback] of [['from','First paragraph'], ['through','Last paragraph']]) {
        get(field).replaceChildren(new Option(fallback, ''), ...scope.paragraphs.map(item => {
          const start = [...item.text.trim()].slice(0,48).join('')
          return new Option(start ? `${item.id} · ${start}` : item.id, item.id)
        }))
      }
    }

    async function prepare() {
      const scope = api.scope()
      if (!scope) return
      if (!current(active)) {
        const selections = [get('from').value, get('through').value]
        populate(scope)
        for (const [index, name] of ['from','through'].entries()) {
          const field = get(name)
          if ([...field.options].some(option => option.value === selections[index])) field.value = selections[index]
        }
        active = {revision:scope.revision}
      }
      const session = active
      invalidate('Preparing reading script…')
      const controller = new AbortController()
      pending = controller
      const params = new URLSearchParams({revision:session.revision,rate:get('rate').value,
        include_citations:get('citations').checked})
      for (const name of ['from','through']) if (get(name).value) params.set(name,get(name).value)
      try {
        const value = await api.read(params,controller.signal)
        if (!controller.signal.aborted && current(session) && value.revision === session.revision) {
          plan = value.script
          status(plan.units.length ? `${plan.units.length} segments · Revision ${session.revision}` : 'No readable text in this range.')
          render()
        }
      } catch (error) {
        if (!controller.signal.aborted && modal.open) status(error.message)
      } finally {
        if (pending === controller) pending = null
      }
    }

    function position(prefix = '') {
      const item = plan?.units[idx]
      if (item) status(`${prefix}Segment ${idx + 1} of ${plan.units.length} · ${item.paragraph} · Revision ${active.revision}`)
    }

    async function startSegment() {
      const session = active, marker = generation
      const relevant = () => current(session) && generation === marker && phase === 'playing'
      try {
        if (!relevant() || !await api.fresh(session.revision, relevant) || !relevant()) return
        const voice = validVoice()
        if (!voice) throw Error('Choose an available local voice.')
        const item = plan.units[idx]
        const spoken = new SpeechSynthesisUtterance(item.text)
        spoken.voice = voice
        spoken.lang = voice.lang
        spoken.rate = plan.rate
        utterance = spoken
        spoken.onend = () => {
          if (!current(session) || generation !== marker || utterance !== spoken) return
          utterance = null
          if (idx + 1 === plan.units.length) {
            phase = 'stopped'
            status('Finished reading.')
            render()
          } else {
            idx++
            render()
            if (phase === 'playing') void startSegment()
            else position('Paused. ')
          }
        }
        spoken.onerror = () => {
          if (utterance !== spoken) return
          utterance = null
          phase = 'stopped'
          status('The browser could not play the selected local voice.')
          render()
        }
        synth.speak(spoken)
        position('Playing. ')
      } catch (error) {
        if (relevant()) {
          cancelVoice()
          phase = 'stopped'
          status(error.message)
        }
      } finally {
        render()
      }
    }

    function seek(delta) {
      cancelVoice()
      idx += delta
      position()
      render()
      if (phase === 'playing') void startSegment()
    }

    sync = () => {
      if (active && !current(active)) {
        active = null
        invalidate('The document changed. Prepare a new reading script.')
      }
    }

    get('open').addEventListener('click', () => {
      const scope = api.scope()
      if (!scope) return
      modal.showModal()
      active = {revision:scope.revision}
      invalidate('Prepare saved text before playing.')
      populate(scope)
      get('rate').value = '1'
      get('citations').checked = false
      loadVoices()
      get('from').focus()
    })
    get('close').addEventListener('click', () => modal.close())
    modal.addEventListener('close', () => {
      active = null
      invalidate('')
      api.restoreFocus()
    })
    get('form').addEventListener('submit', event => {
      event.preventDefault()
      void prepare()
    })
    for (const field of fields) field.addEventListener('input', () => invalidate('Prepare the updated reading script.'))
    get('voice').addEventListener('change', () => {
      cancelVoice()
      phase = 'stopped'
      render()
    })
    get('play').addEventListener('click', () => {
      phase = 'playing'
      render()
      void startSegment()
    })
    get('pause').addEventListener('click', async () => {
      if (phase === 'playing') {
        phase = 'paused'
        enginePaused = true
        synth.pause()
        position('Paused. ')
        render()
        return
      }
      const session = active, marker = generation
      const relevant = () => current(session) && generation === marker && phase === 'paused'
      try {
        if (!await api.fresh(session.revision, relevant) || !relevant()) return
        if (!validVoice()) throw Error('Choose an available local voice.')
        phase = 'playing'
        if (enginePaused) {
          enginePaused = false
          synth.resume()
        }
        if (utterance) position('Playing. ')
        else void startSegment()
      } catch (error) {
        if (relevant()) {
          cancelVoice()
          phase = 'stopped'
          status(error.message)
        }
      }
      render()
    })
    get('stop').addEventListener('click', () => {
      cancelVoice()
      phase = 'stopped'
      idx = 0
      position('Stopped. ')
      render()
    })
    get('prev').addEventListener('click', () => seek(-1))
    get('next').addEventListener('click', () => seek(1))
    synth?.addEventListener('voiceschanged', loadVoices)
    document.addEventListener('visibilitychange', () => {
      if (document.hidden && modal.open) invalidate('Reading stopped when the page was hidden.')
    })
    window.addEventListener('pagehide', cancelVoice)
  }

  return {markup, mount, sync: () => sync()}
})()
