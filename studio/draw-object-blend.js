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
      <label id="object-blend-edit-label" hidden>Blend edit<select id="object-blend-edit"></select></label>
      <div id="object-blend-spine-fields" hidden>
        <label>Spine path<select id="object-blend-path"></select></label>
        <p>Choose one open path. The edit consumes it and moves the two shape centers to its ends. Undo restores the path and prior blend.</p>
      </div>
      <label id="object-blend-steps-label">Intermediate steps<input id="object-blend-steps" type="number" inputmode="numeric" min="1" max="32" step="1" value="3"></label>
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
    field('edit-label').hidden=!target
    const editOptions=[['set_steps','Change steps'],['replace_spine','Replace spine']]
    if (target?.object_blend.spine) editOptions.push(['reverse_spine','Reverse spine'],['clear_spine','Clear spine'])
    if (!editOptions.some(([id])=>id===session.action)) editOptions.push([session.action,'Unavailable edit'])
    options(field('edit'),editOptions,session.action)
    field('edit').disabled=blocked
    const replacing=Boolean(target) && session.action==='replace_spine'
    const paths=shapes.filter(shape=>shape.kind==='path').map(shape=>[shape.id,shape.name || shape.id])
    field('spine-fields').hidden=!replacing
    field('steps-label').hidden=Boolean(target) && session.action!=='set_steps'
    options(field('path'),[['','Choose an open path'],...paths],session.path)
    field('path').disabled=blocked
    field('target').disabled=blocked
    field('steps').disabled=blocked
    if (field('steps')!==document.activeElement) field('steps').value=session.steps
    const steps=Number(session.steps)
    const stepValid=Number.isInteger(steps) && steps>=1 && steps<=32
    const valid=target ? (
      replacing ? paths.some(([id])=>id===session.path)
      : session.action==='set_steps' ? stepValid
      : Boolean(target.object_blend.spine)
    ) : !session.target && stepValid && known.has(session.first)&&known.has(session.second)&&session.first!==session.second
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
    const edit=current.target?{action:current.action,id:current.target}
      :{action:'create',id:nextId(),members:[current.first,current.second]}
    if (['create','set_steps'].includes(edit.action)) edit.steps=Number(current.steps)
    if (edit.action==='replace_spine') edit.path=current.path
    const controller=current.pending=new AbortController()
    const revision=current.revision
    current.message='Rendering blend preview…'
    sync()
    try {
      const result=await hooks.request({revision,board:hooks.context().board,edit},controller.signal)
      if (session!==current || controller.signal.aborted || hooks.context().revision!==revision) return
      const [blend]=result.blends
      if (result.revision!==revision || blend?.id!==edit.id || (edit.steps!==undefined && blend.steps!==edit.steps))
        throw Error('Studio returned a different blend preview.')
      current.review=edit
      current.url=URL.createObjectURL(new Blob([result.svg],{type:'image/svg+xml'}))
      field('image').src=current.url
      field('summary').textContent=`${blend.steps} intermediate ${blend.steps===1?'step':'steps'} between ${blend.keys[0]} and ${blend.keys[1]}.`
      if (edit.action==='replace_spine') field('summary').textContent+=' The chosen path will be consumed.'
      if (edit.action==='reverse_spine') field('summary').textContent+=' The endpoint destinations are reversed.'
      if (edit.action==='clear_spine') field('summary').textContent+=' The endpoints keep their positions. Steps follow a straight line.'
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
    for (const id of ['target','first','second','steps','path','edit']) {
      field(id).addEventListener(id==='steps'?'input':'change',event=>{
        session[id==='edit'?'action':id]=event.target.value
        if (id==='target') {
          const group=artwork().blends.find(group=>group.id===session.target)
          session.steps=String(group?.object_blend.steps ?? 3)
          session.action='set_steps'
          session.path=''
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
      steps:String(persisted?.object_blend.steps ?? 3),message:'',action:'set_steps',path:'',
    }
    sync()
    field('dialog').showModal()
    field(persisted?'steps':'first').focus()
  }

  return {markup,setup,open,sync}
})()
