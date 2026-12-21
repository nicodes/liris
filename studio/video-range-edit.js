const VideoRangeStudio = (() => {
  const q = id => document.getElementById('video-range-' + id)
  const markup = () => `
    <dialog id="video-range-dialog" aria-labelledby="video-range-title">
      <header class="line between"><h2 id="video-range-title">Lift or extract range</h2>
        <button type="button" id="video-range-close">Close</button>
      </header>
      <form>
        <label>Picture track <select name="track" required></select></label>
        <label>Range start frame <input type="number" name="start" min="0" step="1" required></label>
        <label>Range end (exclusive) <input type="number" name="end" min="1" step="1" required></label>
        <label>Operation <select name="operation"><option value="lift">Lift · leave a gap</option><option value="extract">Extract · close the gap</option></select></label>
        <label>Track scope <select name="scope"><option value="sync">Synchronized tracks</option><option value="track">Selected picture track and its linked audio</option></select></label>
        <div class="video-range-actions">
          <button type="submit" id="video-range-preview">Review range</button>
          <button type="button" id="video-range-apply" class="cta" disabled>Apply reviewed edit</button>
          <button type="button" id="video-range-undo" disabled>Undo range edit</button>
          <button type="button" id="video-range-reload">Review latest timeline</button>
        </div>
      </form>
      <p id="video-range-status" role="status"></p>
      <ul id="video-range-results" aria-label="Proposed range edit"></ul>
    </dialog>`
  let sync = () => {}
  function mount({scope, request, reload, apply, undo}) {
    const dialog = q('dialog'), form = dialog.querySelector('form'), fields = form.elements
    const status = q('status'), results = q('results')
    let session, reviewed, savedRevision, unlocked = false, busy = false, epoch = 0
    const same = active => dialog.open && session === active && active?.prefix === scope()?.prefix
    const fresh = () => same(session) && session.revision === scope()?.revision
    function controls() {
      q('preview').disabled = busy || !fresh() || !unlocked
      q('apply').disabled = busy || !fresh() || !reviewed
      q('undo').disabled = busy || !fresh() || savedRevision !== session?.revision
      q('reload').disabled = busy
    }
    function clear(message = '') {
      ++epoch
      reviewed = undefined
      results.replaceChildren()
      status.textContent = message
      controls()
    }
    const stale = 'The timeline changed. Review the latest timeline before applying.'
    sync = () => {
      if (dialog.open && session && !fresh()) clear(stale)
    }
    async function tracks(reset = false) {
      session = scope()
      if (!session || !dialog.open) return
      const active = session
      const previous = reset ? '' : fields.track.value
      unlocked = false
      clear('Reading saved tracks…')
      const ticket = epoch
      try {
        const lanes = await request(active.prefix + '/video-lanes?' + new URLSearchParams({revision:active.revision}))
        if (!same(active) || ticket !== epoch) return
        const rows = lanes.tracks?.video || []
        fields.track.replaceChildren(...rows.map(row=>{
          const option = new Option(row.name + (row.locked ? ' (locked)' : ''),row.id)
          option.disabled = row.locked
          return option
        }))
        if (rows.some(row=>row.id === previous && !row.locked)) fields.track.value = previous
        else fields.track.value = rows.find(row=>!row.locked)?.id || ''
        unlocked = Boolean(fields.track.value)
        fields.start.max = active.frames - 1
        fields.end.max = active.frames
        if (reset) {
          form.reset()
          fields.start.value = Math.min(active.frame, active.frames - 1)
          fields.end.value = Number(fields.start.value) + 1
          fields.track.value = rows.find(row=>!row.locked)?.id || ''
        }
        clear(unlocked ? '' : 'Save and unlock a picture track to review a range.')
      } catch (error) {
        if (same(active) && ticket === epoch) clear(error.message)
      }
    }
    q('open').addEventListener('click',()=>{
      if (!scope()) return
      dialog.showModal()
      fields.start.focus()
      tracks(true)
    })
    q('close').addEventListener('click',()=>dialog.close())
    dialog.addEventListener('close',()=>{
      session = savedRevision = undefined
      busy = false
      clear()
      q('open').focus()
    })
    q('reload').addEventListener('click',async()=>{
      try {
        await reload()
        if (dialog.open) await tracks()
      } catch (error) {
        if (dialog.open) clear(error.message)
      }
    })
    form.addEventListener('input',()=>clear(fresh() ? '' : stale))
    form.addEventListener('submit',async event=>{
      event.preventDefault()
      if (!fresh() || !unlocked) return
      const active = session
      const change = {op:'video_range_edit', track:fields.track.value, start:fields.start.valueAsNumber,
        end:fields.end.valueAsNumber, mode:fields.operation.value, scope:fields.scope.value}
      clear('Reviewing range…')
      const ticket = epoch
      try {
        const plan = await request(active.prefix + '/preview-edit',{
          method:'POST',headers:{'Content-Type':'application/json'},
          body:JSON.stringify({revision:active.revision,change}),
        })
        if (!same(active) || ticket !== epoch) return
        if (!fresh()) return clear(stale)
        reviewed = change
        const span = ({start,end}) => `[${start}, ${end})`
        const tail = plan.selected_track_tail_after.join(', ')
        const protectedTracks = [...plan.fixed_picture_tracks,...plan.fixed_audio_tracks]
        const pair = ([start,end]) => `[${start}, ${end})`
        const audio = item => `${item.id} · timeline samples ${pair(item.timeline)}, source samples ${pair(item.source)}`
        const lines = [`Timeline stays at ${plan.timeline_frames} frames. Selected track empty tail [${tail}).`]
        for (const row of plan.picture) {
          const kept = row.retained.map(item => `${item.id} ${span(item.timeline)}, source ${pair(item.source)}`).join('; ')
          const removed = row.removed ? `; remove ${span(row.removed)}` : ''
          lines.push(`${row.id} ${span(row.before)}${removed}. ${kept ? `Keep ${kept}.` : 'Remove the whole clip.'}`)
          if (row.linked_audio_removed) {
            lines.push(`${row.retained.length ? 'Remove linked sound' : 'Remove all linked sound'}: ${audio(row.linked_audio_removed)}.`)
          }
          for (const item of row.retained) {
            if (item.linked_audio) lines.push(`Keep linked sound: ${audio(item.linked_audio)}.`)
          }
        }
        lines.push(...plan.independent_audio.map(row=>`${row.id}: move sound to sample ${row.after.start}.`))
        if (protectedTracks.length) lines.push('Tracks with affected-time content held in place: ' + protectedTracks.join(', '))
        const fixed = plan.fixed_timing
        if (fixed.sequenced_audio) lines.push('Saved Beats/MIDI patterns and any placements stay at their saved times.')
        if (fixed.markers_after_start || fixed.caption_cues_after_start) {
          lines.push(`Markers held at their saved times: ${fixed.markers_after_start}. Caption cues held: ${fixed.caption_cues_after_start}. Counts include items at or extending beyond the range start.`)
        }
        if (plan.processed_audio_may_change) {
          lines.push('Retained source samples are preserved. Mixer automation stays at its saved times. Effects process the edited sound and the rendered mix can change.')
        }
        results.replaceChildren(...lines.map(line=>{
          const item = document.createElement('li')
          item.textContent = line
          return item
        }))
        status.textContent = 'Review proposed range edit.'
        controls()
      } catch (error) {
        if (same(active) && ticket === epoch) clear(fresh() ? error.message : stale)
      }
    })
    async function save(restore) {
      if (!fresh() || busy || (restore ? savedRevision !== session.revision : !reviewed)) return
      const active = session, change = reviewed
      busy = true
      clear(restore ? 'Undoing range edit…' : 'Applying range edit…')
      const report = message => { if (same(active)) status.textContent = message }
      try {
        const success = restore ? await undo(active.revision,report) : await apply([change],active.revision,report)
        if (!same(active)) return
        if (!success) {
          if (!fresh()) clear(stale)
          return
        }
        session = scope()
        savedRevision = !restore && session?.revision === active.revision + 1 ? session.revision : undefined
        clear(restore ? 'Range edit undone.' : 'Range edit saved.')
      } finally {
        if (dialog.open && active.prefix === scope()?.prefix) {
          busy = false
          controls()
        }
      }
    }
    q('apply').addEventListener('click',()=>save(false))
    q('undo').addEventListener('click',()=>save(true))
  }
  return {markup,mount,sync:()=>sync()}
})()
