const AudioRoundtrip = (() => {
  const maxBytes = 4 * 1024 * 1024
  const markup = () => `
    <dialog id="audio-roundtrip-dialog" aria-labelledby="audio-roundtrip-title">
      <form>
        <h2 id="audio-roundtrip-title">Measure round-trip delay</h2>
        <p>Choose two WAVs from one clock. Sample frame zero in each file must represent the same instant. This measures relative signal delay without playing, recording or changing your project.</p>
        <fieldset>
          <legend>Signal pair</legend>
          <label class="roundtrip-field">Reference WAV<input name="reference" type="file" accept=".wav,audio/wav" required></label>
          <label class="roundtrip-field">Return WAV<input name="returned" type="file" accept=".wav,audio/wav" required></label>
          <label><input name="sameOrigin" type="checkbox" required> Both files share the same clock and frame-zero instant</label>
        </fieldset>
        <fieldset>
          <legend>Comparison</legend>
          <label class="roundtrip-field">Reference channel<select name="referenceChannel"><option value="0">0 · Mono or left</option><option value="1">1 · Right</option></select></label>
          <label class="roundtrip-field">Return channel<select name="returnChannel"><option value="0">0 · Mono or left</option><option value="1">1 · Right</option></select></label>
          <label class="roundtrip-field">Maximum delay (ms)<input type="number" name="maxDelay" min="4" max="500" value="100" required></label>
          <label class="roundtrip-field">Window length (ms)<input type="number" name="windowLength" min="64" max="250" value="125" required></label>
          <label class="roundtrip-field">Window starts (sample frames)<input name="starts" maxlength="96" placeholder="Automatic: three separated windows"></label>
        </fieldset>
        <p class="muted">Use mono or stereo 44.1 or 48 kHz WAVs up to 4 MiB each. Enter one to eight comma-separated starts for manual placement.</p>
        <div class="png-actions">
          <button type="submit" class="cta">Measure delay</button>
          <button type="button" data-close>Close</button>
        </div>
        <p role="status"></p>
        <ol aria-label="Window results"></ol>
      </form>
    </dialog>`
  let open
  const display = {
    'silent-reference':'Reference has no audible variation',
    'silent-return':'Return has no audible variation',
    'weak':'Weak match',
    'ambiguous':'Ambiguous or repeated signal',
    'no-distinct-candidate':'No distinct competing window',
  }

  function mount({request}) {
    const dialog = document.getElementById('audio-roundtrip-dialog')
    const form = dialog.querySelector('form')
    const submit = form.querySelector('[type=submit]')
    const status = form.querySelector('[role=status]')
    const list = form.querySelector('ol')
    let opener, active
    function clear() {
      active?.abort()
      active = undefined
      submit.disabled = false
      status.textContent = ''
      list.replaceChildren()
    }

    open = control => {
      if (dialog.open) return
      opener = control
      form.reset()
      clear()
      dialog.showModal()
    }
    dialog.querySelector('[data-close]').addEventListener('click',()=>dialog.close())
    dialog.addEventListener('close',()=>{
      clear()
      form.reset()
      opener?.focus({preventScroll:true})
    })
    form.addEventListener('input',clear)
    form.addEventListener('submit',async event=>{
      event.preventDefault()
      clear()
      const fields = form.elements
      const reference = fields.reference.files[0], returned = fields.returned.files[0]
      if (!fields.sameOrigin.checked || !reference || !returned) return
      if (reference.size > maxBytes || returned.size > maxBytes) {
        status.textContent = 'Choose two WAVs no larger than 4 MiB each.'
        return
      }
      const rawStarts = fields.starts.value.trim()
      if (rawStarts && !/^\d+(\s*,\s*\d+){0,7}$/.test(rawStarts)) {
        status.textContent = 'Enter up to eight comma-separated sample frame starts.'
        return
      }
      const options = new TextEncoder().encode(JSON.stringify({
        same_origin:true,reference_channel:Number(fields.referenceChannel.value),
        return_channel:Number(fields.returnChannel.value),max_delay_ms:fields.maxDelay.valueAsNumber,
        window_ms:fields.windowLength.valueAsNumber,starts:rawStarts ? rawStarts.split(',').map(Number) : null,
      }))
      const header = new DataView(new ArrayBuffer(8))
      header.setUint32(0,options.length)
      header.setUint32(4,reference.size)
      const body = new Blob([header.buffer,options,reference,returned],{type:'application/octet-stream'})
      const controller = new AbortController()
      active = controller
      submit.disabled = true
      status.textContent = 'Comparing the selected files…'
      try {
        const report = await request('/measure-roundtrip',{method:'POST',body,signal:controller.signal})
        if (active !== controller || !dialog.open) return
        status.textContent = report.status==='matched'
          ? `Delay: ${report.delay_frames} frames · ${report.delay_ms.toFixed(3)} ms at ${report.sample_rate} Hz.` +
            (report.windows.length===1 ? ' One window cannot check for drift.' : ' All windows agree.')
          : report.status==='inconsistent'
            ? `No single delay. Window delays differ by ${report.spread_frames} frames.`
            : 'No reliable delay. Review the signal quality and competing peaks.'
        for (const part of report.windows) {
          const row = document.createElement('li')
          const peak = part.best && ` · Candidate ${part.best.delay_frames} frames · r ${part.best.correlation.toFixed(3)}`
          const second = part.second && ` · Competing ${part.second.delay_frames} frames · r ${part.second.correlation.toFixed(3)}`
          row.textContent = `Start ${part.reference_start}` +
            (part.status==='matched'
              ? ` · ${part.best.delay_frames} frames · ${part.gain_db.toFixed(2)} dB · ${part.polarity} polarity`
              : ` · ${display[part.status]}${peak || ''}`) + (second || '')
          list.append(row)
        }
      } catch (error) {
        if (active===controller && dialog.open) status.textContent=error.message
      } finally {
        if (active===controller) {
          active=undefined
          submit.disabled=false
        }
      }
    })
  }
  return {markup,mount,open:control=>open?.(control)}
})()
