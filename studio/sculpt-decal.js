'use strict'

const SculptDecal = (() => {
  const $ = id => document.getElementById('sculpt-decal-' + id)
  const axes = ['X','Y','Z']
  const vectors = [['center','Center'],['normal','Normal'],['up','Up']]
  let host, draft

  function vector(key,label) {
    return `<fieldset><legend>${label}</legend><div class="sculpt-decal-vector">${axes.map((axis,index)=>
      `<label>${axis}<input id="sculpt-decal-${key}-${index}" type="number" step="any"
        aria-label="${label} ${axis}" required></label>`).join('')}</div></fieldset>`
  }

  function markup() {
    return `<dialog id="sculpt-decal-dialog" aria-labelledby="sculpt-decal-title">
      <h2 id="sculpt-decal-title">Planar image decal</h2>
      <p id="sculpt-decal-slot"></p>
      <div class="sculpt-decal-scroll">
        <form id="sculpt-decal-form">
          <label>Decal<select id="sculpt-decal-select"></select></label>
          <label>Name<input id="sculpt-decal-name" maxlength="128" required></label>
          <label>Source PNG<input id="sculpt-decal-file" type="file" accept=".png,image/png"></label>
          ${vectors.map(([key,label])=>vector(key,label)).join('')}
          <div class="sculpt-decal-vector">
            <label>Width<input id="sculpt-decal-width" type="number" step="any" min="0.000001" required></label>
            <label>Height<input id="sculpt-decal-height" type="number" step="any" min="0.000001" required></label>
            <label>Roll (°)<input id="sculpt-decal-roll" type="number" step="any" min="-360" max="360" required></label>
          </div>
          <label>Depth slab (full thickness)<input id="sculpt-decal-depth" type="number" step="any" min="0.000001" required></label>
          <p class="muted">The projector uses base-mesh coordinates. Surface occlusion is not tested. Narrow the depth slab to limit which front-facing surfaces can receive the image.</p>
          <button type="submit" id="sculpt-decal-preview">Preview placement</button>
          <button type="button" id="sculpt-decal-remove" hidden>Preview removal</button>
        </form>
        <p id="sculpt-decal-status" role="status"></p>
        <div id="sculpt-decal-results" hidden>
          <figure><img id="sculpt-decal-uv" alt="Composited UV tile after the proposed decal edit"><figcaption>UV tile</figcaption></figure>
          <figure><img id="sculpt-decal-model" alt="Model color preview after the proposed decal edit"><figcaption>Model</figcaption></figure>
        </div>
      </div>
      <div class="sculpt-decal-actions">
        <button type="button" id="sculpt-decal-close">Close</button>
        <button type="button" class="cta" id="sculpt-decal-apply" disabled>Apply reviewed placement</button>
      </div>
    </dialog>`
  }

  const decals = scope => (scope?.texture.layers ?? []).filter(layer=>layer.decal)
  const selected = scope => decals(scope).find(layer=>layer.id===$('select').value)
  const value = key => $(key).valueAsNumber
  const fields = () => [...$('form').querySelectorAll('input,select')]
  const same = scope => scope && draft && scope.prefix===draft.prefix && scope.asset===draft.asset &&
    scope.object===draft.object && scope.material===draft.material && scope.tile===draft.tile

  function clearReview(cancel = true) {
    if (!draft) return
    if (cancel) draft.request?.abort()
    for (const key of ['uv','model']) {
      const url=$(key).getAttribute('src')
      if (url) URL.revokeObjectURL(url)
      $(key).removeAttribute('src')
    }
    draft.review=null
    $('results').hidden=true
  }

  function sync() {
    if (!draft) return
    const scope=host.scope()
    const stale=draft.review && draft.review.revision!==scope?.revision
    if (stale || !same(scope)) {
      clearReview()
      draft.message=stale?'The project changed. Preview again before applying.':'The target changed. Close and choose the texture again.'
    }
    const working=Boolean(draft.request || draft.saving)
    const blocked=working || !same(scope) || scope?.blocked
    for (const control of fields()) control.disabled=Boolean(blocked)
    $('preview').disabled=Boolean(blocked)
    $('remove').hidden=!selected(scope)
    $('remove').disabled=Boolean(blocked)
    $('close').disabled=Boolean(draft.saving)
    $('apply').disabled=Boolean(blocked || !draft.review)
    $('apply').textContent=draft.review?.edit.action==='remove'?'Apply reviewed removal':'Apply reviewed placement'
    $('status').textContent=draft.message || ''
  }

  function load(scope) {
    clearReview()
    const layer=selected(scope)
    const bounds=scope.bounds ?? {min:[-1,-1,-1],max:[1,1,1]}
    const span=Math.max(...bounds.max.map((max,i)=>max-bounds.min[i]),0.1)
    const projector=layer?.decal.projector ?? {
      center:bounds.max.map((max,i)=>(max+bounds.min[i])/2), normal:[0,0,1],up:[0,1,0],
      size:[span*.45,span*.45],roll:0,depth:span*.15
    }
    for (const [key] of vectors) projector[key].forEach((number,index)=>{$(key+'-'+index).value=number})
    $('width').value=projector.size[0]
    $('height').value=projector.size[1]
    $('depth').value=projector.depth
    $('roll').value=projector.roll
    $('name').value=layer?.name ?? 'Image decal'
    $('file').value=''
    draft.message=layer?'Choose a new PNG only to replace the saved source.':'Choose a local PNG to add a decal.'
    sync()
  }

  function open() {
    const scope=host.scope()
    if (!scope || scope.blocked || draft || $('dialog').open) return
    draft={...scope,message:''}
    const items=decals(scope).map(layer=>new Option(layer.name,layer.id))
    $('select').replaceChildren(new Option('New decal',''),...items)
    $('select').value=items[0]?.value || ''
    $('slot').textContent=`${scope.material} · tile ${scope.tile}`
    load(scope)
    $('dialog').showModal()
    $('select').focus()
  }

  function edited(scope, removing) {
    const selection=selected(scope)
    const action=removing?'remove':selection?'set':'add'
    let layer=selection?.id
    if (!layer) {
      const existing=new Set((scope.texture.layers ?? []).map(layer=>layer.id))
      let suffix=1
      while (existing.has('decal-'+suffix)) suffix++
      layer='decal-'+suffix
    }
    const details={action,material:scope.material,tile:scope.tile,layer}
    if (removing) return details
    const name=$('name').value.trim()
    if (!name) throw Error('Enter a name for the decal.')
    const projector=Object.fromEntries(vectors.map(([key])=>[key,axes.map((_,i)=>value(key+'-'+i))]))
    return {...details,name,projector:{...projector,size:[value('width'),value('height')],roll:value('roll'),depth:value('depth')}}
  }

  async function preview(event, removing=false) {
    event.preventDefault()
    const scope=host.scope()
    if (!same(scope) || scope.blocked || draft.request || draft.saving ||
        removing && !selected(scope) || !removing && !$('form').reportValidity()) return
    const current=draft, revision=scope.revision
    clearReview()
    const controller=current.request=new AbortController()
    current.message='Rendering decal previews…'
    sync()
    try {
      const edit=edited(scope,removing)
      if (!removing) {
        const file=$('file').files[0]
        if (file) {
          if (!file.size || file.size>8*1024*1024 || !/\.png$/i.test(file.name))
            throw Error('Choose a nonempty PNG of at most 8 MiB.')
          edit.source_png=await host.bytes(file)
        } else if (edit.action==='add') {
          throw Error('Choose a PNG for the decal.')
        }
      }
      const images={}
      let coverage
      for (const view of ['uv','model']) {
        const response=await fetch(`${scope.prefix}/sculpt-decal?revision=${revision}`,{
          method:'POST',headers:{'Content-Type':'application/json'},signal:controller.signal,
          body:JSON.stringify({edit,view})
        })
        if (response.status===409) {
          await host.latest()
          throw Error('The project changed. Preview again before applying.')
        }
        if (!response.ok) await host.reply(response)
        if (response.headers.get('Content-Type')?.split(';')[0]!=='image/png') throw Error('Studio did not return a preview PNG.')
        if (view==='uv') coverage=JSON.parse(response.headers.get('X-Liris-Decal-Coverage') ?? 'null')
        images[view]=await response.blob()
      }
      const now=host.scope()
      if (draft!==current || controller.signal.aborted || !same(now) || now.revision!==revision) return
      for (const view of ['uv','model']) $(view).src=URL.createObjectURL(images[view])
      $('results').hidden=false
      current.review={edit,revision}
      current.message=coverage
        ? `${coverage.painted_texels.toLocaleString()} painted texels.${coverage.skipped_degenerate ? ` ${coverage.skipped_degenerate} degenerate faces skipped.` : ''}`
        : 'Review the tile and model without this decal.'
    } catch (error) {
      if (draft===current && !controller.signal.aborted) current.message=error.message || 'Could not preview the decal.'
    } finally {
      if (draft===current) {
        current.request=null
        sync()
      }
    }
  }

  async function applyReview() {
    const scope=host.scope()
    if (!same(scope) || scope.blocked || !draft.review || draft.review.revision!==scope.revision || draft.request || draft.saving) return
    const current=draft, review=current.review
    current.saving=true
    current.message='Saving decal…'
    sync()
    try {
      if (await host.save(review.edit,review.revision,message=>{current.message=message})) {
        $('dialog').close()
      } else {
        clearReview()
        current.message='The edit was not saved. '+(current.message || 'Preview the latest revision.')
      }
    } finally {
      if (current===draft) { current.saving=false; sync() }
    }
  }

  function setup(api) {
    host=api
    $('form').addEventListener('submit',preview)
    $('select').addEventListener('change',()=>{const scope=host.scope();if(same(scope))load(scope)})
    $('form').addEventListener('input',event=>{
      if (!draft || event.target===$('select')) return
      clearReview()
      draft.message='Preview the changed placement.'
      sync()
    })
    $('remove').addEventListener('click',event=>preview(event,true))
    $('apply').addEventListener('click',applyReview)
    $('close').addEventListener('click',()=>$('dialog').close())
    $('dialog').addEventListener('cancel',event=>{if(draft?.saving)event.preventDefault()})
    $('dialog').addEventListener('close',()=>{
      clearReview()
      draft=null
      $('file').value=''
      $('open')?.focus()
    })
  }

  return {markup,setup,open,sync}
})()
