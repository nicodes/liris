/* global $, doc, jsonReply, mode, projectPrefix, reloadState */
const EpisodeRenderStudio = (() => {
  const el = name => $('#episode-render-' + name)
  let session
  let pending
  let timer
  let signature

  function dialog() {
    return `<dialog id="episode-render-dialog" aria-labelledby="episode-render-title">
      <header class="video-track-heading"><h2 id="episode-render-title">Episode renders</h2>
        <form method="dialog"><button type="submit">Close</button></form>
      </header>
      <form id="episode-render-form" class="episode-actions">
        <label>MP4 filename<input name="filename" maxlength="96" value="episode.mp4" required></label>
        <button type="submit">Queue approved cut</button>
      </form>
      <div id="episode-render-jobs" aria-label="Render jobs"></div>
      <p id="episode-render-status" role="status"></p>
    </dialog>`
  }

  function node(tag, text) {
    const element = document.createElement(tag)
    if (text !== undefined) element.textContent = text
    return element
  }

  function render(jobs) {
    const serialized = JSON.stringify(jobs)
    if (signature === serialized) return
    signature = serialized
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
      card.append(actions)
      current.append(card)
    }
    if (focused) [...current.querySelectorAll('[data-episode-job-button]')]
      .find(button=>button.dataset.episodeJobButton===focused)?.focus({preventScroll:true})
  }

  async function request(input) {
    if (!session || pending) return
    if (mode!=='video' || projectPrefix!==session.prefix) {
      el('dialog').close()
      return
    }
    const origin = session
    pending = origin
    if (input.action!=='list') el('status').textContent = ''
    try {
      const send = body => fetch(`${origin.prefix}/episode-render`,{
        method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify(body),
      })
      const response = await send(input)
      if (response.status===409) await reloadState()
      const data = await jsonReply(response)
      const list = input.action==='list' ? data : await jsonReply(await send({action:'list'}))
      if (session===origin) render(list.jobs)
    } catch (error) {
      if (session===origin) el('status').textContent = error.message
    } finally {
      if (pending===origin) pending = null
    }
  }

  function mount() {
    el('open').addEventListener('click',()=>{
      session = {prefix:projectPrefix}
      signature = null
      el('status').textContent = ''
      el('jobs').replaceChildren()
      el('dialog').showModal()
      request({action:'list'})
      timer = setInterval(()=>request({action:'list'}),750)
    })
    el('form').addEventListener('submit',event=>{
      event.preventDefault()
      request({action:'queue',revision:doc.revision,filename:event.currentTarget.elements.filename.value.trim()})
    })
    el('dialog').addEventListener('close',()=>{
      clearInterval(timer)
      session = null
      pending = null
      el('open').focus()
    })
  }

  return {dialog,mount}
})()
