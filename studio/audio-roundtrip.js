const AudioRoundtrip = (() => {
  const maxBytes = 4 * 1024 * 1024
  const markup = () => `
    <dialog id="audio-roundtrip-dialog" aria-labelledby="audio-roundtrip-title">
      <h2 id="audio-roundtrip-title">Measure round-trip delay</h2>
        <p>Choose two WAVs from one clock. Sample frame zero in each file must represent the same instant. This measures relative signal delay without playing, recording or changing your project.</p>
        <details id="audio-return-test">
          <summary>Prepare a return test</summary>
          <p>Download a quiet reference WAV and its matching settings for a later return test.</p>
          <ol>
            <li>Place the original reference at sample zero. Record the return in the same transport pass with a shared sample clock.</li>
            <li>Start with low playback volume and mute input monitoring on the return track to avoid feedback.</li>
            <li>Export the return from the same sample-zero instant. Keep the original rate and leading and trailing silence.</li>
          </ol>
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
          <p>Keep the reference, settings and return together. Compare the delay, gain and polarity across the three windows. To measure again in Studio, regenerate at the saved sample rate and maximum delay.</p>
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
        <details id="audio-take-timing" hidden>
          <summary>Correct a recorded take</summary>
          <fieldset>
            <legend>Take timing correction</legend>
            <p>Use a prepared reference, the matching calibration return and an intact PCM take recorded at the project rate. This edit moves the take earlier. It keeps its recorded samples and settings.</p>
            <label class="roundtrip-field">Recorded take <select name="correctionClip"></select></label>
            <label><input name="samePath" type="checkbox"> The selected take used the same signal path as this calibration return</label>
            <div class="png-actions">
              <button type="button" data-correction-preview>Preview take correction</button>
              <button type="button" data-correction-apply>Apply take correction</button>
            </div>
            <p data-correction-status role="status"></p>
          </fieldset>
        </details>
      </form>
    </dialog>`
  let open, checkSource
  const display = {
    'silent-reference':'Reference has no audible variation',
    'silent-return':'Return has no audible variation',
    'weak':'Weak match',
    'ambiguous':'Ambiguous or repeated signal',
    'no-distinct-candidate':'No distinct competing window',
  }

  function mount({request,download,scope,reload}) {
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
    const correction = dialog.querySelector('#audio-take-timing')
    const correctionStatus = correction.querySelector('[data-correction-status]')
    const correctionPreview = correction.querySelector('[data-correction-preview]')
    const correctionApply = correction.querySelector('[data-correction-apply]')
    let opener, active, preparing, prepared, usingGenerated, timingPlan, timingRequest
    const sameScope = source => {
      const current = scope()
      return current && source.prefix===current.prefix && source.revision===current.revision
    }
    function syncCorrection() {
      const current = scope()
      correction.hidden = !current
      const ready = current && usingGenerated && fields.returned.files[0] &&
        fields.sameOrigin.checked && fields.samePath.checked && fields.correctionClip.value &&
        !current.draft(fields.correctionClip.value)
      correctionPreview.disabled = !ready || Boolean(timingRequest)
      correctionApply.disabled = correctionPreview.disabled || !timingPlan || !sameScope(timingPlan.source)
    }
    function clearCorrection(message='') {
      timingRequest?.abort()
      timingRequest = timingPlan = undefined
      correctionStatus.textContent = message
      syncCorrection()
    }
    function fillTakes() {
      const current = scope()
      const selected = fields.correctionClip.value || current?.selected
      fields.correctionClip.replaceChildren(new Option('Choose a recorded take',''))
      for (const clip of current?.clips ?? []) {
        if (clip.recorded_take?.id !== clip.id) continue
        const timing = clip.recorded_take
        const reason = timing.corrected_by ? 'already corrected' :
          timing.input_rate !== current.rate ? 'resampled' :
          clip.locked || clip.track_locked || clip.linked_layer ? 'locked or linked' :
          clip.offset || clip.length !== clip.source_frames ? 'trimmed' : ''
        const option = new Option(reason ? `${clip.id} · ${reason}` : clip.id,clip.id)
        option.disabled = Boolean(reason)
        fields.correctionClip.add(option)
        if (selected===clip.id && !reason) fields.correctionClip.value=selected
      }
      syncCorrection()
    }
    checkSource = () => {
      if (!dialog.open) return
      if (timingPlan && !timingRequest && !sameScope(timingPlan.source)) {
        clearCorrection('The project changed. Preview the take correction again.')
        fillTakes()
      } else syncCorrection()
    }
    function syncPreparation() {
      testButton('generate').disabled = Boolean(preparing)
      for (const name of ['wav','settings','use']) testButton(name).disabled = !prepared || Boolean(preparing)
      for (const name of ['referenceChannel','maxDelay','windowLength','starts']) fields[name].disabled = Boolean(usingGenerated)
      fields.reference.required = !usingGenerated
      referenceUsed.hidden = !usingGenerated
      referenceUsed.textContent = usingGenerated ? `Using the generated ${usingGenerated.settings.sample_rate} Hz reference.` : ''
      syncCorrection()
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
      clearCorrection()
    }

    open = control => {
      if (dialog.open) return
      opener = control
      form.reset()
      clear()
      clearPreparation()
      testRate.value = String(scope()?.rate ?? 48000)
      testDelay.value = '100'
      test.open = false
      correction.open = false
      fillTakes()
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
      if (event.target===fields.reference || event.target===fields.returned) {
        fields.sameOrigin.checked = false
        fields.samePath.checked = false
      }
      if (event.target===fields.correctionClip) fields.samePath.checked = false
      clear()
    })
    test.addEventListener('input',()=>{
      clearPreparation()
      fields.sameOrigin.checked = false
      fields.samePath.checked = false
      clear()
    })
    testButton('generate').addEventListener('click',async()=>{
      if (!testDelay.reportValidity()) return
      clear()
      clearPreparation()
      fields.sameOrigin.checked = false
      fields.samePath.checked = false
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
      fields.samePath.checked = false
      fields.referenceChannel.value = '0'
      fields.maxDelay.value = prepared.settings.max_delay_ms
      fields.windowLength.value = prepared.settings.window_ms
      fields.starts.value = prepared.settings.starts.join(', ')
      syncPreparation()
      clear()
      prepStatus.textContent = 'Using the generated reference. Choose the recorded return and confirm shared timing.'
    })
    async function correct(apply) {
      if ((apply ? correctionApply : correctionPreview).disabled) return
      const source = apply ? timingPlan.source : scope()
      const options = {
        clip: fields.correctionClip.value, settings: usingGenerated.settings,
        return_channel: Number(fields.returnChannel.value), same_origin: fields.sameOrigin.checked,
        same_path: fields.samePath.checked,
      }
      const data = {revision:source.revision,options}
      if (apply) data.review = timingPlan.report.review
      const file = fields.returned.files[0]
      if (!file?.size || file.size>maxBytes) {
        clearCorrection('Choose a calibration WAV no larger than 4 MiB.')
        return
      }
      const json = new TextEncoder().encode(JSON.stringify(data))
      const header = new DataView(new ArrayBuffer(4))
      header.setUint32(0,json.length)
      const body = new Blob([header.buffer,json,file],{type:'application/octet-stream'})
      timingPlan = undefined
      const controller = timingRequest = new AbortController()
      correctionStatus.textContent = apply ? 'Applying the reviewed correction…' : 'Measuring the calibration and reviewing placement…'
      syncCorrection()
      try {
        const route = apply ? '/correct-take-timing' : '/preview-take-timing'
        const report = await request(source.prefix+route,{method:'POST',body,signal:controller.signal})
        if (timingRequest !== controller || !dialog.open) return
        if (apply) {
          await reload()
          if (timingRequest !== controller || !dialog.open) return
          fillTakes()
          correctionStatus.textContent = `Moved ${report.clip} earlier by ${report.delay_frames} samples. Undo restores its previous timing.`
        } else if (sameScope(source)) {
          timingPlan = {source,report}
          correctionStatus.textContent = `Advance ${report.clip} by ${report.delay_frames} samples at ${report.sample_rate} Hz. Start ${report.before.start} → ${report.after.start}; end ${report.before.end} → ${report.after.end} (exclusive).`
        } else {
          correctionStatus.textContent = 'The project changed. Preview the take correction again.'
        }
      } catch (error) {
        if (timingRequest === controller && dialog.open) correctionStatus.textContent = error.message
      } finally {
        if (timingRequest === controller) {
          timingRequest = undefined
          syncCorrection()
        }
      }
    }
    correctionPreview.addEventListener('click',()=>correct(false))
    correctionApply.addEventListener('click',()=>correct(true))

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
  return {markup,mount,open:control=>open?.(control),checkSource:()=>checkSource?.()}
})()
