/* global $, doc, mode, videoFrame, projectPrefix, busy, apply, edit, request, reloadState, focusControl */
const DrawSceneCamera = (() => {
  const get = name => $('#draw-camera-' + name)
  const enabled = () => mode === 'draw' && Boolean(doc?.timeline)
  let session
  const markup = () => `
    <dialog id="draw-camera-dialog" aria-labelledby="draw-camera-title">
      <header class="report-top"><h2 id="draw-camera-title">Scene camera</h2>
        <button type="button" id="draw-camera-close">Close</button></header>
      <label>Global frame <input type="number" id="draw-camera-frame" min="0" step="1" required></label>
      <p id="draw-camera-status" role="status"></p>
      <p id="draw-camera-error" role="alert"></p>
      <div class="motion-scene-actions">
        <button type="button" id="draw-camera-read">Review frame</button>
        <button type="button" id="draw-camera-reload" hidden>Review latest revision</button>
        <button type="button" id="draw-camera-add">Add scene camera</button>
        <button type="button" id="draw-camera-undo">Undo</button>
      </div>
      <img id="draw-camera-preview" alt="Native camera frame preview" hidden>
      <fieldset id="draw-camera-controls" hidden>
        <legend>Framing key</legend>
        <form id="draw-camera-form">
          <div class="motion-scene-fields">
            <label>Center X (px)<input type="number" name="x" min="-16384" max="16384" step="any" required></label>
            <label>Center Y (px)<input type="number" name="y" min="-16384" max="16384" step="any" required></label>
            <label>Zoom (%)<input type="number" name="zoom" min="5" max="2000" step="any" required></label>
            <label>Interpolation<select name="interpolation"><option value="linear">Linear</option><option value="hold">Hold</option></select></label>
          </div>
          <div class="motion-scene-actions">
            <button type="submit">Save framing key</button>
            <button type="button" id="draw-camera-remove-key">Remove this key</button>
            <button type="button" id="draw-camera-remove">Remove scene camera</button>
          </div>
        </form>
        <label>Saved camera keys <select id="draw-camera-keys"></select></label>
      </fieldset>
    </dialog>`

  function sync() {
    const button = get('open')
    if (button) button.hidden = !enabled()
    if (!session) return
    if (!enabled() && get('dialog').open) {
      get('dialog').close()
      return
    }
    const stale = session.revision !== doc.revision
    const locked = stale || session.working || session.loading || busy
    const ready = Boolean(session.state) && !locked
    get('reload').hidden = !stale
    get('controls').hidden = !session.state?.camera
    get('controls').disabled = !ready || session.frame !== get('frame').valueAsNumber
    get('read').disabled = locked
    get('frame').disabled = locked
    get('add').disabled = !ready || !session.state.available
    get('undo').disabled = locked
    get('remove-key').disabled = !session.state?.keys.some(key => key.frame === session.frame)
    if (stale) {
      get('preview').hidden = true
      get('status').textContent = `Project changed to revision ${doc.revision}. Review the latest revision before editing.`
    }
  }

  async function read() {
    const current = session
    const frame = get('frame').valueAsNumber
    if (!current || current.loading || !get('frame').reportValidity() || current.revision !== doc.revision) return
    const fields = new URLSearchParams({revision:current.revision,frame})
    current.loading = true
    sync()
    get('error').textContent = ''
    get('status').textContent = 'Rendering saved frame…'
    get('preview').hidden = true
    try {
      const [response, image] = await Promise.all([
        request(projectPrefix+'/motion?'+fields),
        fetch(projectPrefix+'/motion.png?'+fields),
      ])
      if (!image.ok) throw Error('Could not render the saved camera frame.')
      const bytes = await image.blob()
      if (session !== current || current.revision !== doc.revision) return
      current.frame = frame
      current.state = response.stage_camera
      const state = current.state
      const form = get('form')
      if (state.camera) {
        form.elements.x.value = state.camera.x
        form.elements.y.value = state.camera.y
        form.elements.zoom.value = state.camera.zoom_percent
        form.elements.interpolation.value = state.keys.find(key=>key.frame===frame)?.interpolation || 'linear'
      }
      get('keys').replaceChildren(new Option('Choose a key', ''),
        ...state.keys.map(key => new Option(`Frame ${key.frame} · ${key.zoom_percent}%`, key.frame)))
      if (state.keys.some(key => key.frame === frame)) get('keys').value = String(frame)
      if (current.image) URL.revokeObjectURL(current.image)
      current.image = URL.createObjectURL(bytes)
      get('preview').src = current.image
      get('preview').hidden = false
      const digits = value => Number(value.toFixed(3))
      const {x,y,width,height} = state.bounds
      const framing = state.camera ? `${digits(state.camera.zoom_percent)}% · Stage bounds ${[x,y,width,height].map(digits).join(', ')}`
        : state.available ? 'Unframed stage' : 'Whole-stage camera unavailable for this document'
      get('status').textContent = `Frame ${frame} · ${framing} · Revision ${current.revision}`
    } catch (error) {
      if (session === current) {
        current.state = null
        get('error').textContent = error.message
        get('status').textContent = ''
      }
    } finally {
      current.loading = false
      sync()
    }
  }

  async function save(change) {
    const current = session
    if (!current || current.revision !== doc.revision || current.working || current.loading || busy) return
    current.working = true
    sync()
    const report = message => {if (session === current) get('error').textContent = message}
    report('')
    try {
      const saved = change ? await apply([{op:'edit_motion',edit:change}],current.revision,report)
        : await edit('undo',undefined,current.revision,report)
      if (saved && current === session) {
        current.revision = doc.revision
        get('frame').max = doc.timeline.frames - 1
        get('frame').value = Math.min(doc.timeline.frames - 1,get('frame').valueAsNumber)
        await read()
      }
    } finally {
      current.working = false
      sync()
    }
  }

  function bind() {
    get('open').addEventListener('click', () => {
      if (!enabled() || busy) return
      session = {revision:doc.revision}
      get('frame').max = doc.timeline.frames - 1
      get('frame').value = Math.min(doc.timeline.frames - 1,videoFrame)
      get('dialog').showModal()
      void read()
    })
    get('close').addEventListener('click',()=>get('dialog').close())
    get('dialog').addEventListener('close',()=>{
      if (session?.image) URL.revokeObjectURL(session.image)
      session = null
      get('preview').hidden = true
      focusControl(get('open'))
    })
    get('read').addEventListener('click',read)
    get('frame').addEventListener('input',sync)
    get('frame').addEventListener('keydown',event=>{
      if (event.key !== 'Enter') return
      event.preventDefault()
      void read()
    })
    get('reload').addEventListener('click', async ()=>{
      const current = session
      try {
        await reloadState()
        if (session !== current || !enabled()) return
        current.revision = doc.revision
        get('frame').max = doc.timeline.frames - 1
        get('frame').value = Math.min(doc.timeline.frames - 1,get('frame').valueAsNumber)
        await read()
      } catch (error) {
        if (session === current) get('error').textContent = error.message
      }
    })
    get('add').addEventListener('click',()=>save({kind:'add_stage_camera'}))
    get('remove').addEventListener('click',()=>save({kind:'remove_stage_camera'}))
    get('remove-key').addEventListener('click',()=>save({kind:'remove_stage_camera',frame:session.frame}))
    get('undo').addEventListener('click',()=>save(null))
    get('keys').addEventListener('change',()=>{
      if (!get('keys').value) return
      get('frame').value = get('keys').value
      void read()
    })
    get('form').addEventListener('submit',event=>{
      event.preventDefault()
      const f=event.currentTarget.elements
      if (session.frame !== get('frame').valueAsNumber) return
      void save({kind:'set_stage_camera',frame:session.frame,x:f.x.valueAsNumber,y:f.y.valueAsNumber,
        zoom:f.zoom.valueAsNumber,interpolation:f.interpolation.value})
    })
  }
  return {markup,bind,sync}
})()
