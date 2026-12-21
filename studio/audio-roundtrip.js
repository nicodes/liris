const AudioRoundtrip = (() => {
  const maxBytes = 4 * 1024 * 1024
  const markup = () => `
    <dialog id="audio-roundtrip-dialog" aria-labelledby="audio-roundtrip-title">
      <h2 id="audio-roundtrip-title">Measure round-trip delay</h2>
        <p>Choose two WAVs from one clock. Sample frame zero in each file must represent the same instant. This measures relative signal delay without playing, recording or changing your project.</p>
        <details id="audio-return-test">
          <summary>Prepare a return test</summary>
          <p>Generate a quiet reference with three separated test packets. This panel does not play the reference or open recording devices. Record the return in a setup that preserves the same clock and sample-zero instant.</p>
          <label class="roundtrip-field">Reference sample rate<select name="testRate">
            <option value="48000">48 kHz</option><option value="44100">44.1 kHz</option>
          </select></label>
          <label class="roundtrip-field">Test maximum delay (ms)<input type="number" name="testDelay" min="4" max="500" value="100" required></label>
          <div class="png-actions">
            <button type="button" data-test-generate>Generate quiet reference</button>
            <button type="button" data-test-wav disabled>Download reference WAV</button>
            <button type="button" data-test-settings disabled>Download test settings</button>
            <button type="button" data-test-use disabled>Use generated reference</button>
          </div>
          <p id="audio-return-status" role="status"></p>
        </details>
      <form>
        <fieldset>
          <legend>Signal pair</legend>
          <p id="audio-roundtrip-reference-used" aria-live="polite" hidden></p>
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
        <p id="audio-roundtrip-status" role="status"></p>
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

  function mount({request,download}) {
    const dialog = document.getElementById('audio-roundtrip-dialog')
    const form = dialog.querySelector('form')
    const submit = form.querySelector('[type=submit]')
    const status = form.querySelector('#audio-roundtrip-status')
    const list = form.querySelector('ol')
    const fields = form.elements
    const test = dialog.querySelector('#audio-return-test')
    const testRate = test.querySelector('[name=testRate]')
    const testDelay = test.querySelector('[name=testDelay]')
    const referenceUsed = dialog.querySelector('#audio-roundtrip-reference-used')
    const prepStatus = test.querySelector('[role=status]')
    const testButton = name => test.querySelector('[data-test-'+name+']')
    let opener, active, preparing, prepared, usingGenerated
    function syncPreparation() {
      testButton('generate').disabled = Boolean(preparing)
      for (const name of ['wav','settings','use']) testButton(name).disabled = !prepared || Boolean(preparing)
      for (const name of ['referenceChannel','maxDelay','windowLength','starts']) fields[name].disabled = Boolean(usingGenerated)
      fields.reference.required = !usingGenerated
      referenceUsed.hidden = !usingGenerated
      referenceUsed.textContent = usingGenerated ? `Using the generated ${usingGenerated.settings.sample_rate} Hz reference.` : ''
    }
    function clearPreparation() {
      preparing?.abort()
      preparing = prepared = usingGenerated = undefined
      prepStatus.textContent = ''
      syncPreparation()
    }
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
      clearPreparation()
      testRate.value = '48000'
      testDelay.value = '100'
      test.open = false
      dialog.showModal()
    }
    dialog.querySelector('[data-close]').addEventListener('click',()=>dialog.close())
    dialog.addEventListener('close',()=>{
      clear()
      form.reset()
      clearPreparation()
      opener?.focus({preventScroll:true})
    })
    form.addEventListener('input',event=>{
      if (event.target===fields.reference) {
        usingGenerated = undefined
        syncPreparation()
      }
      if (event.target===fields.reference || event.target===fields.returned) fields.sameOrigin.checked = false
      clear()
    })
    test.addEventListener('input',()=>{
      clearPreparation()
      fields.sameOrigin.checked = false
      clear()
    })
    testButton('generate').addEventListener('click',async()=>{
      if (!testDelay.reportValidity()) return
      clear()
      clearPreparation()
      fields.sameOrigin.checked = false
      const controller = preparing = new AbortController()
      syncPreparation()
      prepStatus.textContent = 'Preparing the reference…'
      try {
        const query = new URLSearchParams({sample_rate:testRate.value,max_delay_ms:testDelay.value})
        const settings = await request('/return-test?'+query,{signal:controller.signal})
        const response = await fetch('/return-test.wav?'+query,{signal:controller.signal})
        if (!response.ok) throw Error((await response.json()).error || 'Could not generate the reference WAV')
        const wav = await response.blob()
        if (preparing !== controller || !dialog.open) return
        prepared = {wav,settings}
        prepStatus.textContent = `Ready: 2.5 seconds, ${settings.sample_rate} Hz, three quiet packets. Return needs at least ${settings.minimum_return_frames} frames.`
      } catch (error) {
        if (preparing === controller && dialog.open) prepStatus.textContent = error.message
      } finally {
        if (preparing === controller) {
          preparing = undefined
          syncPreparation()
        }
      }
    })
    testButton('wav').addEventListener('click',()=>{
      if (prepared) download(prepared.wav,'return-reference.wav')
    })
    testButton('settings').addEventListener('click',()=>{
      if (prepared) download(new Blob([JSON.stringify(prepared.settings,null,2)+'\n'],{type:'application/json'}),'return-settings.json')
    })
    testButton('use').addEventListener('click',()=>{
      if (!prepared) return
      usingGenerated = prepared
      fields.reference.value = ''
      fields.sameOrigin.checked = false
      fields.referenceChannel.value = '0'
      fields.maxDelay.value = prepared.settings.max_delay_ms
      fields.windowLength.value = prepared.settings.window_ms
      fields.starts.value = prepared.settings.starts.join(', ')
      syncPreparation()
      clear()
      prepStatus.textContent = 'Using the generated reference. Choose the recorded return and confirm shared timing.'
    })
    form.addEventListener('submit',async event=>{
      event.preventDefault()
      clear()
      const reference = usingGenerated?.wav ?? fields.reference.files[0], returned = fields.returned.files[0]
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
      const options = new TextEncoder().encode(JSON.stringify(usingGenerated ? {
        test_settings:usingGenerated.settings,return_channel:Number(fields.returnChannel.value),same_origin:true,
      } : {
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
        if (usingGenerated && report.first_to_last_change_frames) {
          status.textContent += ` Last window delay changed by ${report.first_to_last_change_frames} frames from the first.`
        }
        if (usingGenerated && new Set(report.windows.map(window=>window.polarity).filter(Boolean)).size>1) {
          status.textContent += ' Polarity varies between windows. Review the signal path.'
        }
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
