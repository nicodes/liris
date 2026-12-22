/* global $, apply, canEditPhotoMask, doc, displayedLayer, focusControl, mode, projectPrefix, reloadState, request, say */
const PhotoMaskRefine = (() => {
  const get = id => $('#photo-mask-refine-' + id)
  let session

  function markup() {
    return `<dialog id="photo-mask-refine-dialog" aria-labelledby="photo-mask-refine-title">
      <header class="line between"><h2 id="photo-mask-refine-title">Refine layer mask</h2>
        <button type="button" id="photo-mask-refine-close">Close</button></header>
      <p id="photo-mask-refine-layer"></p>
      <p>Review stored coverage in native pixels. White reveals, black hides, and gray partially reveals. Space outside the mask is transparent.</p>
      <form id="photo-mask-refine-form">
        <fieldset id="photo-mask-refine-options">
          <legend>Refinement</legend>
          <label>Operation<select id="photo-mask-refine-kind">
            <option value="expand">Expand</option><option value="contract">Contract</option>
            <option value="border">Border</option><option value="invert">Invert</option>
          </select></label>
          <div id="photo-mask-refine-geometry">
            <label>Footprint<select id="photo-mask-refine-footprint">
              <option value="square">Square</option><option value="round">Round with soft edge</option>
            </select></label>
            <label>Radius in native pixels<input type="number" id="photo-mask-refine-radius" min="1" max="256" step="1" value="1"></label>
          </div>
          <p id="photo-mask-refine-definition"></p>
          <button type="submit">Preview mask</button>
        </fieldset>
      </form>
      <div class="photo-mask-refine-proof" id="photo-mask-refine-proof" hidden>
        <figure><img id="photo-mask-refine-before" alt="Stored coverage before refinement"><figcaption>Before</figcaption></figure>
        <figure><img id="photo-mask-refine-after" alt="Proposed mask coverage"><figcaption>After</figcaption></figure>
      </div>
      <p id="photo-mask-refine-status" role="status"></p>
      <div class="publication-actions">
        <button type="button" id="photo-mask-refine-refresh" hidden>Review latest revision</button>
        <button type="button" id="photo-mask-refine-apply" class="cta" disabled>Apply reviewed mask</button>
      </div>
    </dialog>`
  }

  const layer = state => doc?.layers.find(item=>item.id===state.id)
  const fresh = state => state.prefix===projectPrefix && state.revision===doc?.revision

  function sync() {
    const state=session
    if (!state) return
    if (state.prefix!==projectPrefix || mode!=='photo') {
      get('dialog').close()
      return
    }
    const stale=!fresh(state)
    if (stale && !state.saving) {
      state.controller?.abort()
      state.review=null
      state.message='The project changed. Review the latest revision to continue.'
    }
    const mask=layer(state)?.raster?.mask
    const canEdit=Boolean(mask && canEditPhotoMask(layer(state)))
    const pending=Boolean(state.pending || state.saving)
    get('options').disabled=stale || pending || !canEdit
    get('refresh').hidden=!stale
    get('refresh').disabled=pending
    get('close').disabled=Boolean(state.saving)
    get('apply').disabled=stale || pending || !canEdit || !state.review?.result.changed
    get('proof').hidden=stale || !state.review
    get('status').textContent=state.message
    const kind=get('kind').value
    get('geometry').hidden=kind==='invert'
    get('radius').disabled=kind==='invert'
    get('radius').max=get('footprint').value==='round'?8:256
    get('definition').textContent={
      expand:'Higher coverage grows into neighboring pixels.',
      contract:'Lower coverage shrinks the covered area.',
      border:'The border is expanded coverage minus contracted coverage.',
      invert:'Every coverage value is replaced by its complement.',
    }[kind]
  }

  function open(opener) {
    const item=displayedLayer()
    if (!item?.raster?.mask || !canEditPhotoMask(item)) return
    session={id:item.id,prefix:projectPrefix,revision:doc.revision,opener,
      message:'Feather, density and enabled settings will be kept.'}
    get('layer').textContent=item.name||item.id
    get('kind').value='expand'
    get('footprint').value='square'
    get('radius').value=1
    get('dialog').showModal()
    sync()
    focusControl(get('kind'))
  }

  async function review(event) {
    event.preventDefault()
    const state=session
    if (!state || !fresh(state) || state.pending || state.saving || !canEditPhotoMask(layer(state))) return
    const kind=get('kind').value
    const operation=kind==='invert'?{kind}:{kind,radius:get('radius').valueAsNumber,footprint:get('footprint').value}
    const controller=new AbortController()
    state.controller=controller
    state.pending=true
    state.review=null
    state.message='Preparing stored mask coverage…'
    sync()
    try {
      const result=await request(state.prefix+'/preview-mask-refinement',{
        method:'POST',headers:{'Content-Type':'application/json'},signal:controller.signal,
        body:JSON.stringify({id:state.id,revision:state.revision,operation}),
      })
      if (state!==session || controller.signal.aborted || !fresh(state)) return
      state.review={result,operation}
      get('before').src='data:image/png;base64,'+result.before_png
      get('after').src='data:image/png;base64,'+result.after_png
      const count=result.report.changed_pixels
      state.message=count?`${count.toLocaleString()} mask pixels change. Review before applying.`:'The stored mask coverage would stay the same.'
    } catch (error) {
      if (state===session && !controller.signal.aborted) state.message=error.message
    } finally {
      if (state===session && controller===state.controller) {
        state.pending=false
        sync()
      }
    }
  }

  async function save() {
    const state=session
    if (!state || get('apply').disabled || !fresh(state)) return
    const operation=state.review.operation
    state.saving=true
    state.message='Saving the refined mask…'
    sync()
    try {
      const saved=await apply([{op:'refine_mask',id:state.id,operation}],state.revision,message=>{
        if (session===state) state.message=message
      })
      if (session===state && saved) {
        get('dialog').close()
        say('Layer mask refined. Undo restores the previous coverage.')
      }
    } catch(error) {
      if (session===state) state.message=error.message
    } finally {
      if (session===state) {
        state.saving=false
        sync()
      }
    }
  }

  function bind() {
    get('dialog').addEventListener('cancel',event=>{if(session?.saving)event.preventDefault()})
    get('dialog').addEventListener('close',()=>{
      const state=session
      state?.controller?.abort()
      session=null
      for (const side of ['before','after']) get(side).removeAttribute('src')
      if (state) focusControl(state.opener)||focusControl($('[data-action=photo-mask-refine]'))
    })
    get('close').addEventListener('click',()=>get('dialog').close())
    get('form').addEventListener('submit',review)
    get('options').addEventListener('input',()=>{
      if (!session) return
      session.review=null
      session.message='Preview the revised operation before applying.'
      sync()
    })
    get('apply').addEventListener('click',save)
    get('refresh').addEventListener('click',async()=>{
      const state=session
      if (!state || state.pending || state.saving) return
      state.pending=true
      sync()
      try {
        await reloadState()
        if (session!==state || state.prefix!==projectPrefix) return
        state.revision=doc.revision
        state.review=null
        state.message=layer(state)?.raster?.mask?'Preview this mask at the latest revision.':'This layer no longer has a mask.'
      } catch(error) {
        if (session===state) state.message=error.message
      } finally {
        if (session===state) {
          state.pending=false
          sync()
        }
      }
    })
  }

  return {markup,open,bind,sync}
})()
