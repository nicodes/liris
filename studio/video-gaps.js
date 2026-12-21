const VideoGapsStudio = (() => {
  const q = key => document.getElementById('video-gaps-' + key)
  const markup = () => `
    <dialog id="video-gaps-dialog" aria-labelledby="video-gaps-title">
      <header class="line between"><h2 id="video-gaps-title">Timeline gaps</h2>
        <button type="button" id="video-gaps-close">Close</button></header>
      <label>Picture track <select id="video-gaps-track"><option value="">All picture tracks</option></select></label>
      <div class="line video-gap-actions">
        <button type="button" id="video-gaps-previous">Previous gap</button>
        <button type="button" id="video-gaps-next">Next gap</button>
        <button type="button" id="video-gaps-reload">Reload timeline</button>
        <button type="button" id="video-gaps-undo">Undo</button>
      </div>
      <label>Gap <select id="video-gaps-selection"></select></label>
      <label>Close with <select id="video-gaps-scope">
        <option value="sync">Synchronized tracks</option>
        <option value="track">Selected track and its linked audio only</option>
      </select></label>
      <div class="line video-gap-actions">
        <button type="button" id="video-gaps-jump">Go to selected gap</button>
        <button type="button" id="video-gaps-preview">Review close gap</button>
        <button type="button" id="video-gaps-apply" class="cta">Close reviewed gap</button>
      </div>
      <p id="video-gaps-status" role="status"></p>
      <ul id="video-gaps-result" aria-label="Proposed timeline changes"></ul>
    </dialog>`
  function mount({scope, request, reload, seek, apply, undo}) {
    const dialog = q('dialog'), track = q('track'), select = q('selection')
    const status = q('status'), list = q('result'), gapScope = q('scope')
    let session, report, draft, preferred, lastClosed, version = 0, saving = false
    const same = active => dialog.open && session === active && active?.prefix === scope()?.prefix
    const fresh = () => same(session) && session?.revision === scope()?.revision
    const selected = () => report?.gaps[Number(select.value)]
    const key = gap => gap && JSON.stringify([gap.track,gap.start,gap.end])
    const path = params => session.prefix + '/video-gaps?' + new URLSearchParams({revision:session.revision,...params})
    const buttons = () => {
      const ready = !saving && fresh() && report, gap = selected()
      for (const control of [track, select, gapScope, q('reload')]) control.disabled = saving
      q('previous').disabled = !ready || !report.previous
      q('next').disabled = !ready || !report.next
      q('jump').disabled = !ready || !gap
      q('preview').disabled = !ready || !gap?.can_review_close
      q('apply').disabled = !ready || !draft
      q('undo').disabled = !ready || lastClosed?.revision !== session.revision || lastClosed.prefix !== session.prefix
    }
    function invalidate(message = '') {
      version++
      draft = undefined
      list.replaceChildren()
      status.textContent = message
      buttons()
    }
    function choose() {
      const gap = selected()
      preferred = key(gap)
      invalidate(gap && !gap.right ? 'Trailing padding. No following clip to move.' :
        gap && !gap.can_review_close ? 'Save and unlock the track and clip to review closing this gap.' : '')
    }
    async function read(collect = false) {
      session = scope()
      if (!session || !dialog.open) return
      const active = session
      report = undefined
      invalidate('Finding gaps…')
      const ticket = version
      try {
        const params = {frame:active.frame}
        if (!collect && track.value) params.track = track.value
        const result = await request(path(params))
        if (!same(active) || ticket !== version) return
        report = result.report
        if (collect) {
          track.replaceChildren(new Option('All picture tracks',''),...[...new Set(report.gaps.map(gap=>gap.track))].map(id=>new Option(id,id)))
        }
        select.replaceChildren(...report.gaps.map((gap,index)=>new Option(
          `${gap.track} · [${gap.start}, ${gap.end})${gap.right?'':' · trailing padding'}`,String(index))))
        const index = report.gaps.findIndex(gap=>key(gap)===(preferred ?? key(report.current)))
        select.value = index >= 0 ? String(index) : report.gaps.length ? '0' : ''
        if (report.gaps.length) choose()
        else invalidate('No gaps on this picture track.')
      } catch (error) {
        if (same(active) && ticket === version) invalidate(error.message)
      }
    }
    q('close').addEventListener('click', () => dialog.close())
    q('reload').addEventListener('click', async () => { await reload(); await read(true) })
    document.getElementById('video-gaps-open').addEventListener('click', () => {
      if (!scope()) return
      preferred = undefined
      gapScope.value = 'sync'
      dialog.showModal()
      read(true)
    })
    dialog.addEventListener('close', () => {
      session = report = lastClosed = undefined
      invalidate()
      document.getElementById('video-gaps-open')?.focus()
    })
    track.addEventListener('change', () => { preferred = undefined; read() })
    select.addEventListener('change', choose)
    gapScope.addEventListener('change', choose)
    for (const direction of ['previous','next']) {
      q(direction).addEventListener('click', () => {
        if (!fresh() || !report?.[direction]) return
        const gap = report[direction]
        preferred = key(gap)
        seek(gap.start)
        read()
      })
    }
    q('jump').addEventListener('click', () => {
      const gap = selected()
      if (!fresh() || !gap) return
      seek(Math.min(gap.start,report.frames-1))
      read()
    })
    q('preview').addEventListener('click', async () => {
      const gap = selected(), active = session
      if (!fresh() || !gap?.can_review_close) return
      invalidate('Reviewing gap close…')
      const ticket = version
      const edit = {track:gap.track,start:gap.start,end:gap.end,scope:gapScope.value}
      try {
        const {plan} = await request(path(edit))
        if (!same(active) || ticket !== version) return
        if (!fresh()) return invalidate('The timeline changed. Reload and review again.')
        draft = edit
        const lines = [
          `${plan.picture.length} picture clips and ${plan.audio_samples.length} audio clips move. Timeline: ${plan.frames_before} → ${plan.frames_after} frames.`,
          ...plan.picture.map(clip => `${clip.id}: [${clip.before.join(', ')}) → [${clip.after.join(', ')}) frames`),
          ...plan.audio_samples.map(clip => `${clip.id}: [${clip.before.join(', ')}) → [${clip.after.join(', ')}) samples`),
        ]
        if (plan.fixed_picture.length || plan.fixed_audio.length) {
          lines.push('Held fixed: ' + [...plan.fixed_picture,...plan.fixed_audio].join(', '))
        }
        list.replaceChildren(...lines.map(text=>{
          const item = document.createElement('li')
          item.textContent = text
          return item
        }))
        status.textContent = 'Review proposed clip positions.'
        buttons()
      } catch (error) {
        if (same(active) && ticket === version) invalidate(error.message)
      }
    })
    async function save(restore) {
      const active = session, edit = draft, previous = lastClosed
      if (saving) return
      if (!fresh()) return invalidate('The timeline changed. Reload and review again.')
      if (restore ? previous?.revision !== active.revision || previous.prefix !== active.prefix : !edit) return
      saving = true
      invalidate(restore ? 'Undoing gap close…' : 'Closing gap…')
      const notify = message => { if (same(active)) status.textContent = message }
      try {
        const saved = restore
          ? await undo(active.revision, notify)
          : await apply([{op:'close_video_gap',...edit}],active.revision,notify)
        if (!saved || !same(active)) return
        const revision = active.revision + 1
        if (scope().revision !== revision) return invalidate('The timeline changed. Reload and review again.')
        lastClosed = restore ? undefined : {prefix:active.prefix,revision,key:key(edit),track:track.value}
        preferred = restore ? previous.key : undefined
        if (restore) track.value = previous.track
        await read()
        if (dialog.open && fresh() && report && session.revision === revision) {
          status.textContent = restore ? 'Gap edit undone.' : 'Gap closed.'
        }
      } catch (error) {
        notify(error.message)
      } finally {
        saving = false
        buttons()
      }
    }
    q('apply').addEventListener('click', () => save(false))
    q('undo').addEventListener('click', () => save(true))
  }
  return {markup,mount}
})()
