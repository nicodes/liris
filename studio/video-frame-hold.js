const VideoFrameHoldStudio = (() => {
  const q = key => document.getElementById('video-frame-hold-' + key)
  const markup = () => `
    <dialog id="video-frame-hold-dialog" aria-labelledby="video-frame-hold-title">
      <header class="line between"><h2 id="video-frame-hold-title">Frame hold</h2>
        <button type="button" id="video-frame-hold-close">Close</button></header>
      <p id="video-frame-hold-clip"></p>
      <div class="line video-frame-hold-actions">
        <button type="button" id="video-frame-hold-reload">Reload saved hold</button>
        <button type="button" id="video-frame-hold-undo">Undo</button>
      </div>
      <form id="video-frame-hold-form">
        <label>Picture <select id="video-frame-hold-choice">
          <option value="first">First visible frame</option>
          <option value="last">Last visible frame</option>
          <option value="timeline">Timeline frame</option>
          <option value="source">Original source frame</option>
          <option value="off">Turn off hold</option>
        </select></label>
        <label id="video-frame-hold-number-label" hidden><span id="video-frame-hold-number-caption">Frame</span>
          <input type="number" id="video-frame-hold-number" min="0" step="1" disabled>
        </label>
        <div class="line video-frame-hold-actions">
          <button type="submit" id="video-frame-hold-preview">Review hold</button>
          <button type="button" id="video-frame-hold-apply" class="cta" disabled>Apply frame hold</button>
        </div>
      </form>
      <figure id="video-frame-hold-image" hidden>
        <img id="video-frame-hold-sample" alt="Stored source frame before effects">
        <figcaption id="video-frame-hold-caption"></figcaption>
      </figure>
      <p id="video-frame-hold-status" role="status"></p>
    </dialog>`
  let openDialog
  function mount({scope, request, reload, apply, undo}) {
    const dialog = q('dialog'), selectors = q('choice'), frame = q('number'), status = q('status')
    const submit = q('preview'), save = q('apply')
    let session, saved, draft, generation = 0, opener
    const same = active => dialog.open && active === session && scope()?.prefix === active.prefix
    const fresh = active => same(active) && scope()?.revision === active.revision
    const endpoint = (active, hold) => active.prefix + '/video-frame-hold?' + new URLSearchParams(
      hold ? {revision:active.revision,id:active.id,hold:JSON.stringify(hold)} : {revision:active.revision,id:active.id}
    )
    function invalidate() {
      generation++
      draft = undefined
      save.disabled = true
      status.textContent = ''
    }
    function picture(review) {
      if (!/^[a-f0-9]{64}$/.test(review.sample_asset)) return
      const image = q('sample')
      image.src = session.prefix + '/assets/' + review.sample_asset + '.png'
      q('image').hidden = false
      q('caption').textContent = `Source frame ${review.source_frame} · Stored picture before effects`
    }
    function fields() {
      const kind = selectors.value
      const specific = kind === 'source' || kind === 'timeline'
      frame.required = specific
      frame.disabled = !specific
      q('number-label').hidden = !specific
      if (!saved || !specific) return
      const source = kind === 'source'
      q('number-caption').textContent = source ? 'Zero-based source frame' : 'Absolute timeline frame'
      frame.min = source ? 0 : saved.start
      frame.max = source ? saved.source_frames - 1 : saved.end - 1
      frame.value = source ? saved.source_frame : Math.min(saved.end-1, Math.max(saved.start, scope().frame))
    }
    async function load(id) {
      const active = scope()
      if (!active || !id) return
      session = {...active,id}
      const pinned = session
      saved = undefined
      invalidate()
      submit.disabled = true
      q('image').hidden = true
      q('sample').removeAttribute('src')
      status.textContent = 'Loading the saved clip…'
      try {
        const result = await request(endpoint(pinned))
        if (!same(pinned)) return
        saved = result.review
        selectors.querySelector('[value="off"]').disabled = !saved.enabled
        selectors.value = saved.enabled ? 'off' : 'first'
        fields()
        q('clip').textContent = `${saved.id} · Timeline [${saved.start}, ${saved.end})`
        picture(saved)
        status.textContent = saved.enabled ? `Holding source frame ${saved.source_frame}.` : 'Moving picture playback.'
        submit.disabled = !fresh(pinned)
      } catch (error) {
        if (same(pinned)) status.textContent = error.message
      }
    }
    openDialog = (control, id) => {
      if (!scope() || !id || dialog.open) return
      opener = control
      dialog.showModal()
      load(id)
    }
    q('close').addEventListener('click', () => dialog.close())
    dialog.addEventListener('close', () => {
      session = saved = undefined
      invalidate()
      q('sample').removeAttribute('src')
      if (opener?.isConnected) opener.focus()
      else document.querySelector('[data-action="video-frame-hold-open"]')?.focus()
    })
    q('reload').addEventListener('click', async () => {
      const id = session?.id
      await reload()
      if (dialog.open) await load(id)
    })
    q('undo').addEventListener('click', async () => {
      const active = session
      if (!active || !fresh(active)) return
      const changed = await undo(active.revision, message => { if (same(active)) status.textContent = message })
      if (changed && same(active)) await load(active.id)
    })
    selectors.addEventListener('change', () => { invalidate(); fields(); if (saved) picture(saved) })
    frame.addEventListener('input', () => { invalidate(); if (saved) picture(saved) })
    q('form').addEventListener('submit', async event => {
      event.preventDefault()
      const active = session
      if (!active || !fresh(active) || !saved) { invalidate(); status.textContent = 'Reload the saved clip before reviewing.'; return }
      const hold = {at:selectors.value}
      if (!frame.disabled) hold.frame = frame.valueAsNumber
      invalidate()
      const ticket = generation
      status.textContent = 'Reviewing stored picture…'
      try {
        const {review} = await request(endpoint(active,hold))
        if (!same(active) || ticket !== generation) return
        if (!fresh(active)) {status.textContent = 'Reload the saved clip before reviewing.'; return}
        picture(review)
        const audio = review.linked_audio
        status.textContent = (review.enabled ? `Review hold on source frame ${review.source_frame}.` :
          'Review restored moving picture playback.') +
          (audio ? ` Linked audio: [${audio.start_sample}, ${audio.end_sample}) samples, unchanged.` : '')
        draft = hold
        save.disabled = false
      } catch (error) {
        if (same(active) && ticket === generation) status.textContent = error.message
      }
    })
    save.addEventListener('click', async () => {
      const active = session, hold = draft
      if (!active || !fresh(active) || !hold) {invalidate();status.textContent='Reload the saved clip and review the hold again.';return}
      invalidate()
      const changed = await apply([{op:'set_frame_hold',id:active.id,hold}],active.revision,message => {
        if (same(active)) status.textContent = message
      })
      if (changed && same(active)) await load(active.id)
    })
  }
  return {markup,mount,open:(control,id)=>openDialog?.(control,id)}
})()
