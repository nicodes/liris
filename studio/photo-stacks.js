const PhotoStacks=(()=>{
  const field=id=>document.querySelector('#photo-stack-'+id)
  let hooks,session

  function node(tag,text) {
    const element=document.createElement(tag)
    if (text!==undefined) element.textContent=text
    return element
  }

  function markup() {
    return `<dialog id="photo-stack-dialog" aria-labelledby="photo-stack-heading">
      <h2 id="photo-stack-heading">Photo stacks</h2>
      <label>Stack<select id="photo-stack-selection"></select></label>
      <fieldset id="photo-stack-editor">
        <legend>Stack details</legend>
        <label>Action<select id="photo-stack-action"></select></label>
        <div id="photo-stack-definition">
          <label>Name<input type="text" maxlength="320" id="photo-stack-name"></label>
          <label>Add photo<select id="photo-stack-add-photo"></select></label>
          <button type="button" id="photo-stack-add">Add to stack</button>
          <ol id="photo-stack-members" aria-label="Ordered stack members"></ol>
          <label id="photo-stack-start-state"><input type="checkbox" id="photo-stack-collapsed"> Start collapsed</label>
          <p class="muted">The first photo is the cover.</p>
        </div>
      </fieldset>
      <p id="photo-stack-status" role="status"></p>
      <div id="photo-stack-review" hidden>
        <p id="photo-stack-summary"></p>
        <ol id="photo-stack-result" aria-label="Preview stack members"></ol>
        <details id="photo-stack-previous" hidden>
          <summary>Current saved stack</summary>
          <ol id="photo-stack-before" aria-label="Current saved stack members"></ol>
        </details>
      </div>
      <div class="photo-library-actions">
        <button type="button" id="photo-stack-refresh" hidden>Review latest stacks</button>
        <button type="button" id="photo-stack-preview">Preview stack edit</button>
        <button class="cta" type="button" id="photo-stack-save" disabled>Apply stack edit</button>
        <button type="button" id="photo-stack-close">Close</button>
      </div>
    </dialog>`
  }

  function options(control,items,value) {
    const key=JSON.stringify(items)
    if (control.dataset.options!==key) {
      control.dataset.options=key
      control.replaceChildren(...items.map(([value,name])=>new Option(name,value)))
    }
    if (control.value!==value) control.value=value
  }

  function invalidate() {
    session.review=undefined
    field('status').textContent=''
    field('review').hidden=true
    sync()
  }

  function memberList(ids,state) {
    const list=field('members')
    const names=new Map(state.photos.map(photo=>[photo.id,photo.name]))
    const key=JSON.stringify(ids.map(id=>[id,names.get(id)]))
    if (session.memberKey===key) return
    session.memberKey=key
    list.replaceChildren(...ids.map((id,index)=>{
      const name=names.get(id) ?? id
      const row=node('li')
      const title=node('span',index===0?`${name} · Cover`:name)
      title.className='photo-stack-member-name'
      row.append(title)
      const actions=node('div')
      actions.className='photo-library-actions'
      const action=(label,selected,disabled=false)=>{
        const button=node('button',label)
        button.type='button'
        button.disabled=disabled
        button.setAttribute('aria-label',label+' '+name)
        button.dataset.member=id
        button.dataset.stackAction=label
        button.addEventListener('click',()=>{
          const members=session.members
          members.splice(index,1)
          if (selected!==null) members.splice(selected,0,id)
          invalidate()
          const next=list.querySelector(`button:enabled[data-member="${CSS.escape(id)}"][data-stack-action="${label}"]`)
            || list.querySelector(`button:enabled[data-member="${CSS.escape(id)}"]`)
          const target=next || field('add-photo')
          target.focus()
        })
        actions.append(button)
      }
      action('Move up',index-1,index===0)
      action('Move down',index+1,index===ids.length-1)
      action('Make cover',0,index===0)
      action('Remove',null)
      row.append(actions)
      return row
    }))
  }

  function load(id='') {
    const state=hooks.context()
    const stack=state.stacks.find(item=>item.id===id)
    session.id=id
    session.revision=state.revision
    session.stale=false
    session.action='definition'
    session.members=stack?[...stack.members]:state.selected && !state.stacks.some(item=>item.members.includes(state.selected))?[state.selected]:[]
    field('name').value=stack?.name ?? ''
    field('collapsed').checked=false
    invalidate()
  }

  function sync() {
    if (!session) return
    const state=hooks.context()
    if (!state.allowed || state.project!==session.project) {
      field('dialog').close()
      return
    }
    if (state.revision!==session.revision) session.stale=true
    const stack=state.stacks.find(item=>item.id===session.id)
    const missing=Boolean(session.id && !stack)
    options(field('selection'),[['','New stack'],...state.stacks.map(item=>[item.id,item.name]),
      ...(missing?[[session.id,'Removed stack']]:[])],session.id)
    options(field('action'),[['definition',stack?'Edit name and members':'Create stack'],
      ...(stack?[[stack.collapsed?'expand':'collapse',stack.collapsed?'Expand stack':'Collapse stack'],['unstack','Unstack'],
        ...(session.action==='expand' && !stack.collapsed?[['expand','Expand stack']]:[]),
        ...(session.action==='collapse' && stack.collapsed?[['collapse','Collapse stack']]:[])]:[])],session.action)
    field('action').hidden=!stack
    field('definition').hidden=session.action!=='definition'
    field('start-state').hidden=Boolean(stack)
    const unavailable=new Set(state.stacks.filter(item=>item.id!==session.id).flatMap(item=>item.members))
    const choices=state.photos.filter(item=>!unavailable.has(item.id) && !session.members.includes(item.id))
    const add=field('add-photo')
    options(add,[['','Choose photo'],...choices.map(item=>[item.id,`${item.name} (${item.id})`])],
      choices.some(photo=>photo.id===add.value)?add.value:'')
    field('add').disabled=!add.value || session.members.length>=32
    memberList(session.members,state)
    const blocked=session.busy || session.stale
    if (session.stale) session.review=undefined
    field('selection').disabled=session.busy
    field('editor').disabled=blocked || missing
    field('review').hidden=!session.review
    field('preview').disabled=blocked || missing
    field('save').disabled=blocked || !session.review
    field('refresh').hidden=!session.stale
    field('refresh').disabled=session.busy
    if (session.stale && !session.busy)
      field('status').textContent='The catalog changed. Review the latest stacks before applying the draft.'
  }

  async function preview() {
    const draft=session, state=hooks.context()
    const stack=state.stacks.find(item=>item.id===draft.id)
    let edit
    if (draft.action==='collapse' || draft.action==='expand')
      edit={action:'set_collapsed',id:draft.id,collapsed:draft.action==='collapse'}
    else if (draft.action==='unstack') edit={action:'unstack',id:draft.id}
    else {
      const name=field('name').value.trim()
      if (!name || draft.members.length<2) {
        field('status').textContent='Enter a name and add at least two photos.'
        return
      }
      edit={action:stack?'update':'create',id:draft.id || hooks.newId(state),name,members:[...draft.members]}
      if (!stack) edit.collapsed=field('collapsed').checked
    }
    invalidate()
    draft.busy=true
    sync()
    try {
      const response=await fetch(draft.project+'/preview-edit',{method:'POST',headers:{'Content-Type':'application/json'},
        body:JSON.stringify({revision:draft.revision,change:{op:'edit_photo_stack',edit}})})
      if (response.status===409) draft.stale=true
      const result=await response.json()
      if (!response.ok) throw new Error(result.error || 'Could not preview the stack.')
      if (session!==draft || draft.stale || hooks.context().revision!==result.revision) return
      draft.review={edit,revision:result.revision}
      const names=new Map(state.photos.map(photo=>[photo.id,photo.name]))
      const stack=result.after ?? result.before
      field('summary').textContent=result.after?
        `${stack.name} · ${stack.members.length} photos · ${stack.collapsed?'Collapsed':'Expanded'}`:
        `Unstack ${stack.name}? All ${stack.members.length} photos stay in the library.`
      field('result').replaceChildren(...stack.members.map((id,index)=>node('li',
        `${names.get(id) ?? id} (${id})${result.after && index===0?' · Cover':''}`)))
      field('previous').hidden=!result.before || !result.after
      field('previous').open=false
      field('before').replaceChildren(...(result.before?.members ?? []).map((id,index)=>node('li',
        `${names.get(id) ?? id} (${id})${index===0?' · Cover':''}`)))
      field('status').textContent='Stack edit ready to apply.'
    } catch (error) {
      if (session===draft) field('status').textContent=error.message
    } finally {
      draft.busy=false
      if (session===draft) sync()
    }
  }

  async function save() {
    const draft=session
    if (!draft.review || draft.busy || draft.stale) return
    const {edit,revision}=draft.review
    draft.busy=true
    sync()
    try {
      const saved=await hooks.apply(edit,revision,message=>{
        if (session===draft) field('status').textContent=message
      })
      if (saved && session===draft) {
        field('dialog').close()
        hooks.notify()
      }
    } finally {
      draft.busy=false
      if (session===draft) sync()
    }
  }

  function setup(api) {
    hooks=api
    document.body.insertAdjacentHTML('beforeend',markup())
    field('selection').addEventListener('change',event=>load(event.target.value))
    field('action').addEventListener('change',event=>{
      session.action=event.target.value
      invalidate()
    })
    field('name').addEventListener('input',invalidate)
    field('collapsed').addEventListener('change',invalidate)
    field('add-photo').addEventListener('change',sync)
    field('add').addEventListener('click',()=>{
      session.members.push(field('add-photo').value)
      invalidate()
      field('add-photo').focus()
    })
    field('preview').addEventListener('click',preview)
    field('save').addEventListener('click',save)
    field('close').addEventListener('click',()=>field('dialog').close())
    field('dialog').addEventListener('close',()=>{session=undefined})
    field('refresh').addEventListener('click',async()=>{
      const draft=session
      draft.busy=true
      sync()
      try {
        await hooks.refresh()
        if (session===draft) {
          const state=hooks.context()
          draft.revision=state.revision
          draft.stale=false
          if (!state.stacks.some(item=>item.id===draft.id)) draft.action='definition'
          invalidate()
        }
      } catch (error) {
        if (session===draft) field('status').textContent=error.message
      } finally {
        draft.busy=false
        if (session===draft) {
          sync()
          if (!draft.stale) field('preview').focus()
        }
      }
    })
    field('open').addEventListener('click',()=>{
      const state=hooks.context()
      if (!state.allowed || session) return
      session={project:state.project}
      load(state.stacks.find(item=>item.members.includes(state.selected))?.id)
      field('dialog').showModal()
      field('selection').focus()
    })
  }

  return {setup,sync}
})()
