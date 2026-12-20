/* global $, doc, jsonReply, mode, projectPrefix, reloadState */
const EpisodeRenderStudio = (() => {
  const el = name => $('#episode-render-' + name)
  let session
  let pending
  let timer
  let signature
  let listedJobs = []
  let retryRevision
  let packageJob
  let packageRevision
  let thumbnailProjects = []
  let thumbnailSelection
  let thumbnailRead

  function dialog() {
    return `<dialog id="episode-render-dialog" aria-labelledby="episode-render-title">
      <header class="video-track-heading"><h2 id="episode-render-title">Episode renders</h2>
        <form method="dialog"><button type="submit">Close</button></form>
      </header>
      <form id="episode-render-form" class="episode-actions">
        <label>MP4 filename<input name="filename" maxlength="96" value="episode.mp4" required></label>
        <label class="episode-render-caption-toggle"><input name="burn" type="checkbox">Burn captions</label>
        <label class="episode-render-caption-toggle"><input name="master" type="checkbox" aria-describedby="episode-render-mastering-hint">Master full-program audio</label>
        <label>Maximum makeup gain (dB)<input name="makeup" type="number" value="24" min="0" max="30" step="any" required disabled></label>
        <label>AAC headroom (dB)<input name="headroom" type="number" value="0.5" min="0.5" max="6" step="any" required disabled aria-describedby="episode-render-mastering-hint"></label>
        <label class="episode-render-caption-toggle"><input name="recovery" type="checkbox" disabled aria-describedby="episode-render-mastering-hint">Recover loudness lost to limiting</label>
        <p id="episode-render-mastering-hint">Uses the saved loudness and true-peak targets on the complete mix. The result can fall short when the gain limit or peak protection applies. Recovery measures extra gain within the same makeup limit. More AAC headroom lowers the PCM peak ceiling. Verify the encoded MP4 separately.</p>
        <button type="submit">Queue approved cut</button>
      </form>
      <div id="episode-render-jobs" aria-label="Render jobs"></div>
      <section id="episode-render-delivery" aria-labelledby="episode-render-delivery-title" hidden>
        <h3 id="episode-render-delivery-title">Delivery verification</h3>
        <div id="episode-render-checks"></div>
      </section>
      <section id="episode-render-package" aria-labelledby="episode-render-package-title" hidden>
        <h3 id="episode-render-package-title">Local delivery folder</h3>
        <p id="episode-render-package-revision"></p>
        <form id="episode-render-package-form" class="episode-actions">
          <label>New folder name<input name="folder" value="episode-review" maxlength="80" pattern="[A-Za-z0-9_-]+" required></label>
          <details id="episode-render-package-thumbnail">
            <summary>Include an approved thumbnail</summary>
            <label>Thumbnail project<select name="thumbnail"><option value="">No thumbnail</option></select></label>
            <p id="episode-render-thumbnail-status" role="status"></p>
          </details>
          <button type="submit" value="inspect">Inspect package</button>
          <button type="submit" value="export">Export package</button>
        </form>
        <div id="episode-render-package-report" role="status"></div>
      </section>
      <p id="episode-render-status" role="status"></p>
    </dialog>`
  }

  function node(tag, text) {
    const element = document.createElement(tag)
    if (text !== undefined) element.textContent = text
    return element
  }

  function masteringText(card, job) {
    if (!job.mastering) return
    card.append(node('p',`Full-program PCM mastering · maximum +${job.mastering.max_makeup_db} dB`))
    if (job.mastering_active) card.append(node('p','Mastering the mixed PCM…'))
    const report=job.pcm_mastering
    if (!report) return
    const unit=(value,suffix)=>value==null?'unavailable':`${value.toFixed(1)} ${suffix}`
    card.append(node('p',`PCM before AAC: ${unit(report.before_lufs,'LUFS')} → ${unit(report.after_lufs,'LUFS')} · target ${report.target_lufs} LUFS`),
      node('p',`PCM true peak ${unit(report.after_true_peak_dbtp,'dBTP')} · PCM ceiling ${report.pcm_ceiling_dbtp} dBTP (${report.aac_headroom_db ?? 0.5} dB AAC headroom)`),
      node('p',`Gain ${report.applied_gain_db.toFixed(1)} dB · limiter up to ${report.maximum_limiter_reduction_db.toFixed(1)} dB · final peak trim ${report.ceiling_trim_db.toFixed(2)} dB`))
    if (report.gain_capped) card.append(node('p','Requested makeup exceeded the selected limit.'))
    if (report.limiter_recovery) {
      const recovery = report.limiter_recovery
      const result = {
        unmeasurable:'Integrated loudness was unavailable.',
        target_met:'The mastered PCM is within the loudness target.',
        makeup_limit:'The makeup limit prevented reaching the target.',
        target_unmet:'The bounded recovery pass did not reach the target.',
      }[recovery.status]
      card.append(node('p',`Limiter recovery · +${recovery.additional_gain_db.toFixed(2)} dB additional gain · ${recovery.dry_measurements} dry measurements. ${result}`))
    }
    if (report.loudness_target_met===false) card.append(node('p','The mastered PCM remains outside the loudness target tolerance.'))
    if (report.loudness_target_met===null) card.append(node('p','Integrated loudness is unavailable for this program. Only peak protection was applied.'))
    if (report.input_full_scale_samples) card.append(node('p',`Postmix PCM already had ${report.input_full_scale_samples} full-scale samples. Check the mix for existing clipping.`))
    card.append(node('p','Verify delivery separately to inspect the encoded movie.'))
  }

  function render(jobs) {
    const serialized = JSON.stringify(jobs)
    if (signature === serialized) return
    signature = serialized
    listedJobs = jobs
    const focused = document.activeElement?.dataset.episodeJobButton
    const current = el('jobs')
    current.replaceChildren()
    if (!jobs.length) current.append(node('p','No queued episode renders.'))
    const active = jobs.some(job => job.status === 'running' || job.status === 'cancelling')
    for (const job of jobs) {
      const card = node('section')
      const title = node('h3',job.filename)
      const progress = node('progress')
      progress.max = job.frames
      progress.value = job.frames_done
      progress.setAttribute('aria-label','Verified picture frames')
      card.append(title, node('p',`Revision ${job.revision} · ${job.status}`), progress,
        node('p',`${job.frames_done} / ${job.frames} frames · ${job.samples_done} / ${job.samples} audio samples`))
      if (job.video_cache_notice) card.append(node('p',job.video_cache_notice))
      masteringText(card,job)
      if (job.error) card.append(node('p',job.error))
      if (job.inspection) {
        const media = job.inspection
        card.append(node('p',`${media.width} × ${media.height} · ${media.clock.numerator}/${media.clock.denominator} fps · H.264 and AAC`),
          node('p','MP4 saved beside this project.'))
      }
      const actions = node('div')
      actions.className = 'episode-actions'
      const button = (label, action, disabled=false) => {
        const item = node('button',label)
        item.type = 'button'
        item.disabled = disabled
        item.dataset.episodeJobButton = job.id+'-'+action
        item.addEventListener('click',()=>request({action,id:job.id}))
        return item
      }
      if (job.status==='queued' || job.status==='cancelled' || job.status==='failed') {
        actions.append(button(job.status==='queued'?'Render':'Resume','run',active))
      }
      if (job.status==='queued' || job.status==='running') actions.append(button('Cancel','cancel'))
      if (job.status==='cancelled' || job.status==='failed' || job.status==='done') actions.append(button('Remove job','remove'))
      if (job.status==='done') {
        const link = node('a','Download MP4')
        link.href = `${session.prefix}/episode-delivery/${encodeURIComponent(job.id)}`
        link.download = job.filename
        const packageButton = node('button','Package locally')
        packageButton.type = 'button'
        packageButton.dataset.episodeJobButton = job.id + '-package'
        packageButton.addEventListener('click',()=>selectPackage(job))
        actions.append(button('Verify delivery','verify'),link,packageButton)
      }
      card.append(actions)
      current.append(card)
    }
    if (focused) [...current.querySelectorAll('[data-episode-job-button]')]
      .find(button=>button.dataset.episodeJobButton===focused)?.focus({preventScroll:true})
    if (packageJob && !jobs.some(job=>job.id===packageJob && job.status==='done')) {
      packageJob = null
      el('package').hidden = true
    }
  }

  function selectPackage(job) {
    packageJob = job.id
    packageRevision = job.revision
    thumbnailSelection = null
    thumbnailRead = null
    el('package-form').elements.thumbnail.value = ''
    el('package-thumbnail').open = false
    el('thumbnail-status').textContent = ''
    el('package-revision').textContent = `Use render revision ${job.revision}. The folder is saved beside this project.`
      + (job.pcm_mastering ? ' The manifest distinguishes pre-encode PCM mastering from encoded delivery checks.' : '')
    el('package-report').replaceChildren()
    el('package').hidden = false
    el('package-form').elements.folder.focus()
  }

  async function listThumbnails() {
    const origin = session
    const select = el('package-form').elements.thumbnail
    if (!origin || !el('package-thumbnail').open) return
    try {
      const projects = (await jsonReply(await fetch('/projects'))).filter(item=>item.id)
      if (origin !== session || !el('package-thumbnail').open) return
      const previous = select.value
      thumbnailProjects = projects
      select.replaceChildren(new Option('No thumbnail',''), ...projects.map(item=>new Option(item.name,item.id)))
      if (projects.some(item=>item.id===previous)) select.value = previous
      else thumbnailSelection = null
    } catch (error) {
      if (origin === session) el('thumbnail-status').textContent = error.message
    }
  }

  async function chooseThumbnail() {
    const project = el('package-form').elements.thumbnail.value
    const item = thumbnailProjects.find(item=>item.id===project)
    const status = el('thumbnail-status')
    const ticket = Symbol()
    thumbnailRead = ticket
    thumbnailSelection = null
    status.textContent = item ? 'Checking the saved thumbnail…' : ''
    if (!item) return
    try {
      const data = await jsonReply(await fetch(`${item.url}state`))
      if (thumbnailRead !== ticket || !session) return
      if (data.episode?.thumbnail?.frame?.episode_revision !== packageRevision) {
        status.textContent = 'Choose a saved thumbnail from this exact episode render revision.'
        return
      }
      thumbnailSelection = {project, revision:data.revision}
      status.textContent = `Selected saved thumbnail revision ${data.revision}.`
    } catch (error) {
      if (thumbnailRead === ticket) status.textContent = error.message
    }
  }

  function audioMeter(data) {
    if (!data) return []
    const format = (reading,unit) => reading==null ? 'Unavailable' : `${reading.toFixed(1)} ${unit}`
    const rows = [
      data.status==='silent' ? 'Encoded audio is silent.'
        : `Encoded audio · ${format(data.integrated_lufs,'LUFS')} integrated · ${format(data.true_peak_dbtp,'dBTP')} true peak`,
    ]
    if (data.target_lufs!=null && data.target_true_peak_dbtp!=null) {
      const delta = data.loudness_delta_lu
      const difference = delta==null ? '' : ` · ${delta>=0?'+' : ''}${delta.toFixed(1)} LU`
      rows.push(`Meter references · ${format(data.target_lufs,'LUFS')} · ${format(data.target_true_peak_dbtp,'dBTP')}${difference}`)
    }
    return [...rows,...data.warnings.map(warning=>warning.detail)].map(text=>node('p',text))
  }

  function packageReport(data) {
    const status = data.exported ? `Package saved in ${data.folder}.`
      : data.ready ? `Ready to export revision ${data.revision} to ${data.folder}.`
      : 'Resolve the listed issues before exporting.'
    const list = node('ul')
    const entries = [
      ...data.files.map(file=>file.name),
      ...(data.exported ? [] : [data.manifest]),
      ...data.blockers,
      ...data.omitted.map(item=>`${item.items.join(', ')} · ${item.reason}`),
      ...data.warnings,
    ]
    list.append(...entries.map(text=>node('li',text)))
    el('package-report').replaceChildren(node('p',status),...audioMeter(data.audio_meter),list)
  }

  function verification(data) {
    const content = el('checks')
    const checks = [...data.checks,...(data.decode?.checks ?? [])]
    const result = node('p', data.ready ? `Verified master from revision ${data.revision}.`
      : `A delivery check failed for revision ${data.revision}.`)
    const list = node('ul')
    list.append(...checks.map(check=>node('li',`${check.passed?'Passed':'Failed'} · ${check.detail}`)))
    content.replaceChildren(result,...audioMeter(data.audio_meter),list,...data.warnings.map(warning=>node('p',warning)))
    const audio = data.audio_meter
    if (data.ready && audio?.warnings.some(warning=>warning.id==='true_peak_above_reference')) {
      const retry = node('button','Prepare a retry with more AAC headroom')
      retry.type = 'button'
      retry.addEventListener('click',()=>prepareRetry(data))
      content.append(retry)
    }
    el('delivery').hidden = false
  }

  function prepareRetry(data) {
    if (data.revision !== doc.revision || data.revision !== data.project_revision) {
      el('status').textContent = 'The saved revision has changed since this delivery. Review the current approved cut before retrying.'
      return
    }
    const job = listedJobs.find(job=>job.id===data.job)
    if (!job) return
    const prior = job.mastering?.aac_headroom_db ?? 0.5
    if (prior >= 6) {
      el('status').textContent = 'This render already uses 6 dB of AAC headroom. Review a lower saved true-peak target before retrying.'
      return
    }
    const overshoot = data.audio_meter.true_peak_dbtp-data.audio_meter.target_true_peak_dbtp
    const fields = el('form').elements
    retryRevision = data.revision
    fields.filename.value = ''
    fields.burn.checked = job.burn_captions
    fields.master.checked = true
    fields.makeup.disabled = false
    fields.makeup.value = job.mastering?.max_makeup_db ?? 24
    fields.headroom.disabled = false
    fields.recovery.disabled = false
    fields.recovery.checked = job.mastering?.recover_limiter_loss ?? false
    fields.headroom.value = Math.min(6, Math.ceil((prior + overshoot + 0.5) * 2) / 2)
    fields.filename.focus()
    el('status').textContent = 'Enter a new MP4 filename, review the settings, then queue the retry.'
  }

  async function request(input) {
    if (!session) return
    if (pending && (pending.action!=='list' || input.action==='list')) {
      if (input.package) el('package-report').textContent = 'The render panel is busy. Try the package action again.'
      else if (input.action!=='list') el('status').textContent = 'The render panel is busy. Try the action again.'
      return
    }
    if (mode!=='video' || projectPrefix!==session.prefix) {
      el('dialog').close()
      return
    }
    const origin = session
    const operation = {action:input.action}
    pending = operation
    if (input.action!=='list') el('status').textContent = ''
    try {
      const send = (body, endpoint='episode-render') => fetch(`${origin.prefix}/${endpoint}`,{
        method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify(body),
      })
      const checking = input.action==='verify'
      if (input.package) {
        const revision = doc.revision
        const report = el('package-report')
        report.textContent = input.action === 'export' ? 'Verifying and exporting the local package…' : 'Checking the prospective package…'
        const response = await send({
          action:input.action,id:input.id,folder:input.folder,thumbnail:input.thumbnail,
        },`episode-package?revision=${revision}`)
        if (response.status === 409) await reloadState()
        const data = await jsonReply(response)
        if (session === origin && input.id === packageJob) packageReport(data)
        return
      }
      if (checking) el('status').textContent = 'Decoding the finished movie…'
      const response = await (checking ? send({id:input.id},'episode-delivery') : send(input))
      if (response.status===409) await reloadState()
      const data = await jsonReply(response)
      if (checking) {
        if (session===origin) {
          el('status').textContent = ''
          verification(data)
        }
        return
      }
      const list = input.action==='list' ? data : await jsonReply(await send({action:'list'}))
      if (session===origin && pending===operation) {
        render(list.jobs)
        if (input.action==='queue') retryRevision = undefined
        if (input.action==='queue' && input.mastering) {
          el('form').elements.master.checked=false
          el('form').elements.makeup.disabled=true
          el('form').elements.headroom.disabled=true
          el('form').elements.recovery.disabled=true
          el('form').elements.recovery.checked=false
        }
      }
    } catch (error) {
      if (session===origin && pending===operation) {
        if (input.package && input.id === packageJob) el('package-report').textContent = error.message
        else if (!input.package) el('status').textContent = error.message
      }
    } finally {
      if (pending===operation) pending = null
    }
  }

  function mount() {
    el('open').addEventListener('click',()=>{
      session = {prefix:projectPrefix}
      signature = null
      listedJobs = []
      retryRevision = undefined
      el('status').textContent = ''
      el('delivery').hidden = true
      el('package').hidden = true
      el('package-form').reset()
      el('form').reset()
      el('form').elements.makeup.disabled=true
      el('form').elements.headroom.disabled=true
      el('form').elements.recovery.disabled=true
      packageJob = null
      el('jobs').replaceChildren()
      el('dialog').showModal()
      request({action:'list'})
      timer = setInterval(()=>request({action:'list'}),750)
    })
    el('form').elements.master.addEventListener('change',event=>{
      el('form').elements.makeup.disabled=!event.target.checked
      el('form').elements.headroom.disabled=!event.target.checked
      el('form').elements.recovery.disabled=!event.target.checked
    })
    el('form').addEventListener('submit',event=>{
      event.preventDefault()
      const fields = event.currentTarget.elements
      const input={action:'queue',revision:retryRevision ?? doc.revision,filename:fields.filename.value.trim(),burn_captions:fields.burn.checked}
      if (fields.master.checked) {
        input.mastering={max_makeup_db:fields.makeup.valueAsNumber}
        if (fields.headroom.valueAsNumber !== 0.5) input.mastering.aac_headroom_db=fields.headroom.valueAsNumber
        if (fields.recovery.checked) input.mastering.recover_limiter_loss=true
      }
      request(input)
    })
    el('package-thumbnail').addEventListener('toggle',listThumbnails)
    el('package-form').elements.thumbnail.addEventListener('change',chooseThumbnail)
    el('package-form').addEventListener('submit',event=>{
      event.preventDefault()
      if (!packageJob) return
      const fields = event.currentTarget.elements
      const project = fields.thumbnail.value
      if (project && thumbnailSelection?.project !== project) {
        el('package-report').textContent = 'Choose a thumbnail saved from this render revision, or select No thumbnail.'
        return
      }
      request({package:true,action:event.submitter?.value ?? 'inspect',id:packageJob,
        folder:fields.folder.value,thumbnail:project ? thumbnailSelection : null})
    })
    el('dialog').addEventListener('close',()=>{
      clearInterval(timer)
      session = null
      pending = null
      thumbnailRead = null
      el('open').focus()
    })
  }

  return {dialog,mount}
})()
