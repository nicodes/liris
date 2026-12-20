const DrawObjectBlend=(()=>{
  const field=id=>document.querySelector('#object-blend-'+id)
  let hooks,session

  function markup() {
    return `<dialog id="object-blend-dialog" aria-labelledby="object-blend-title">
      <h2 id="object-blend-title">Object blend</h2>
      <label>Blend<select id="object-blend-target"></select></label>
      <fieldset id="object-blend-sources">
        <legend>Endpoints</legend>
        <label>First shape<select id="object-blend-first"></select></label>
        <label>Second shape<select id="object-blend-second"></select></label>
        <p>Choose two adjacent, ungrouped shapes with solid fills. Their paint order determines which shape comes first.</p>
      </fieldset>
      <label>Intermediate steps<input id="object-blend-steps" type="number" inputmode="numeric" min="1" max="32" step="1" value="3"></label>
      <figure id="object-blend-result" hidden>
        <img id="object-blend-image" alt="Rendered Draw artwork with the proposed object blend">
        <figcaption id="object-blend-summary"></figcaption>
      </figure>
      <p id="object-blend-status" role="status" aria-live="polite"></p>
      <div class="photo-library-actions">
        <button id="object-blend-latest" type="button" hidden>Review latest artwork</button>
        <button id="object-blend-preview" type="button">Preview blend</button>
        <button id="object-blend-apply" type="button" class="cta" disabled>Apply blend</button>
        <button id="object-blend-release" type="button" hidden>Release originals</button>
        <button id="object-blend-expand" type="button" hidden>Expand to editable art</button>
        <button id="object-blend-close" type="button">Close</button>
      </div>
    </dialog>`
  }

  function options(select,items,value) {
    const key=JSON.stringify(items)
    if (select.dataset.key!==key) {
      select.dataset.key=key
      select.replaceChildren(...items.map(([id,label])=>new Option(label,id)))
    }
    select.value=value
  }

  function artwork() {
    const {layers,groups}=hooks.context()
    const nested=new Set(groups.flatMap(group=>group.members))
    const shapes=layers.filter(layer=>!nested.has(layer.id) && !layer.locked && layer.visible &&
      ['rectangle','ellipse','path'].includes(layer.kind))
    const blends=groups.filter(group=>group.object_blend)
    return {shapes,blends}
  }

  function resetPreview() {
    if (session.url) URL.revokeObjectURL(session.url)
    session.url=session.review=undefined
    field('image').removeAttribute('src')
    field('result').hidden=true
  }

  function sync() {
    if (!session) return
    const state=hooks.context()
    if (!state.allowed || state.project!==session.project) {
      field('dialog').close()
      return
    }
    const stale=state.revision!==session.revision
    if (stale) resetPreview()
    const blocked=stale || session.pending || session.saving
    const {shapes,blends}=artwork()
    const listed=shapes.map(shape=>[shape.id,`${shape.name || shape.id} · ${shape.id}`])
    const known=new Set(shapes.map(shape=>shape.id))
    const target=blends.find(group=>group.id===session.target)
    const items=[['','New blend'],...blends.map(group=>[group.id,`${group.name || group.id} · ${group.object_blend.steps} steps`])]
    if (session.target && !target) items.push([session.target,'Unavailable blend'])
    options(field('target'),items,session.target)
    for (const id of ['first','second']) {
      const choices=[['','Choose a shape'],...listed]
      if (session[id] && !known.has(session[id])) choices.push([session[id],'Unavailable shape'])
      options(field(id),choices,session[id])
      field(id).disabled=blocked
    }
    field('sources').hidden=Boolean(session.target)
    field('target').disabled=blocked
    field('steps').disabled=blocked
    if (field('steps')!==document.activeElement) field('steps').value=session.steps
    const steps=Number(session.steps)
    const valid=Number.isInteger(steps) && steps>=1 && steps<=32
      && (session.target?Boolean(target):known.has(session.first)&&known.has(session.second)&&session.first!==session.second)
    field('preview').disabled=blocked || !valid
    field('apply').disabled=blocked || !session.review
    field('latest').hidden=!stale
    field('latest').disabled=session.pending || session.saving
    for (const id of ['release','expand']) {
      field(id).hidden=!target
      field(id).disabled=blocked
    }
    field('close').disabled=session.saving
    field('status').textContent=stale?'The drawing changed. Review the latest artwork before applying.':session.message
  }

  function nextId() {
    const state=hooks.context()
    const ids=new Set([...state.layers,...state.groups].map(node=>node.id))
    let number=1
    while (ids.has('blend-'+number)) number++
    return 'blend-'+number
  }

  async function preview() {
    if (field('preview').disabled) return
    const current=session
    resetPreview()
    const edit=current.target?{action:'set_steps',id:current.target,steps:Number(current.steps)}
      :{action:'create',id:nextId(),members:[current.first,current.second],steps:Number(current.steps)}
    const controller=current.pending=new AbortController()
    const revision=current.revision
    current.message='Rendering blend preview…'
    sync()
    try {
      const result=await hooks.request({revision,board:hooks.context().board,edit},controller.signal)
      if (session!==current || controller.signal.aborted || hooks.context().revision!==revision) return
      const [blend]=result.blends
      if (result.revision!==revision || blend?.id!==edit.id || blend.steps!==edit.steps)
        throw Error('Studio returned a different blend preview.')
      current.review=edit
      current.url=URL.createObjectURL(new Blob([result.svg],{type:'image/svg+xml'}))
      field('image').src=current.url
      field('summary').textContent=`${blend.steps} intermediate ${blend.steps===1?'step':'steps'} between ${blend.keys[0]} and ${blend.keys[1]}.`
      field('result').hidden=false
      current.message='Review the proposed blend before applying.'
    } catch(error) {
      if (session===current && !controller.signal.aborted) current.message=error.message
    } finally {
      if (session===current) {
        current.pending=undefined
        sync()
      }
    }
  }

  async function save(action) {
    if (field(action==='apply'?'apply':action).disabled) return
    const current=session
    const edit=action==='apply'?current.review:{action,id:current.target}
    current.saving=true
    current.message='Saving object blend…'
    sync()
    try {
      const saved=await hooks.apply(edit,current.revision,error=>{current.message=error;sync()})
      if (saved) field('dialog').close()
      else if (current.message==='Saving object blend…') current.message='Studio is busy. Try again.'
    } finally {
      current.saving=false
      sync()
    }
  }

  function setup(options) {
    hooks=options
    const dialog=field('dialog')
    for (const id of ['target','first','second','steps']) {
      field(id).addEventListener(id==='steps'?'input':'change',event=>{
        session[id]=event.target.value
        if (id==='target') {
          const group=artwork().blends.find(group=>group.id===session.target)
          session.steps=String(group?.object_blend.steps ?? 3)
        }
        resetPreview()
        session.message=''
        sync()
      })
    }
    field('preview').onclick=preview
    for (const id of ['apply','release','expand']) field(id).onclick=()=>save(id)
    field('latest').onclick=()=>{
      session.revision=hooks.context().revision
      session.message='Preview the latest artwork again.'
      sync()
      field('preview').focus()
    }
    field('close').onclick=()=>dialog.close()
    dialog.addEventListener('cancel',event=>{if(session?.saving)event.preventDefault()})
    dialog.addEventListener('close',()=>{
      const opener=session?.opener
      session?.pending?.abort()
      if(session)resetPreview()
      session=undefined
      hooks.focus(opener) || hooks.focus(document.querySelector('[data-action="draw-object-blend-open"]'))
    })
  }

  function open(opener) {
    const state=hooks.context()
    if (!state.allowed || !state.canOpen || session) return
    const {shapes,blends}=artwork()
    const persisted=blends.find(group=>group.members.includes(state.selected))
    const known=new Set(shapes.map(item=>item.id))
    const picks=state.picks.filter(id=>known.has(id))
    session={
      opener,project:state.project,revision:state.revision,target:persisted?.id ?? '',
      first:picks[0] ?? (known.has(state.selected)?state.selected:''),second:picks[1] ?? '',
      steps:String(persisted?.object_blend.steps ?? 3),message:'',
    }
    sync()
    field('dialog').showModal()
    field(persisted?'steps':'first').focus()
  }

  return {markup,setup,open,sync}
})()
