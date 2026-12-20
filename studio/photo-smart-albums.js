const PhotoSmartAlbums=(()=>{
  const field=id=>document.querySelector('#photo-smart-album-'+id)
  const kindNames={all:'Match all',any:'Match any',not:'Exclude a condition',rating:'Rating',flag:'Flag',
    label:'Color label',name:'Photo name',title:'Title',caption:'Caption',creator:'Creator',copyright:'Copyright',keyword:'Keyword'}
  const operators={'at-least':'At least','exactly':'Exactly','at-most':'At most'}
  const flags={none:'Unflagged',pick:'Picked',reject:'Rejected'}
  const labels={none:'No color',red:'Red',yellow:'Yellow',green:'Green',blue:'Blue',purple:'Purple'}
  const defaultRule=()=>({kind:'rating',op:'at-least',value:4})
  let hooks,session

  function node(tag,text) {
    const element=document.createElement(tag)
    if (text!==undefined) element.textContent=text
    return element
  }

  function markup() {
    return `<dialog id="photo-smart-album-dialog" aria-labelledby="photo-smart-album-heading">
      <h2 id="photo-smart-album-heading">Smart albums</h2>
      <p class="muted">Smart albums update from saved ratings, flags, labels and catalog text.</p>
      <label>Album<select id="photo-smart-album-selection"></select></label>
      <fieldset id="photo-smart-album-edit">
        <legend>Album rules</legend>
        <label>Name<input type="text" id="photo-smart-album-name" maxlength="320"></label>
        <div id="photo-smart-album-rules"></div>
      </fieldset>
      <p id="photo-smart-album-status" role="status"></p>
      <ul id="photo-smart-album-matches" aria-label="Matching photos" hidden></ul>
      <div class="photo-library-actions">
        <button type="button" id="photo-smart-album-refresh" hidden>Review latest catalog</button>
        <button type="button" id="photo-smart-album-preview">Preview matches</button>
        <button type="button" id="photo-smart-album-remove">Preview removal</button>
        <button type="button" id="photo-smart-album-save" class="cta" disabled>Save smart album</button>
        <button type="button" id="photo-smart-album-close">Close</button>
      </div>
    </dialog>`
  }

  function select(options,value) {
    const input=node('select')
    input.replaceChildren(...Object.entries(options).map(([key,name])=>new Option(name,key)))
    input.value=value
    return input
  }

  function control(label,input,title,fieldName,path) {
    const wrapper=node('label')
    wrapper.append(node('span',label),input)
    input.setAttribute('aria-label',title+' '+label.toLowerCase())
    input.dataset.smartControl=path+':'+fieldName
    return wrapper
  }

  function newRule(kind) {
    if (kind==='all' || kind==='any') return {kind,rules:[defaultRule()]}
    if (kind==='not') return {kind,rule:{kind:'flag',value:'reject'}}
    if (kind==='rating') return defaultRule()
    if (kind==='flag' || kind==='label') return {kind,value:'none'}
    return {kind:'text',field:kind,value:''}
  }

  function size(rule) {
    return 1+(rule.rules?.reduce((sum,child)=>sum+size(child),0) ?? (rule.rule ? size(rule.rule) : 0))
  }

  function invalidate() {
    session.review=undefined
    field('matches').replaceChildren()
    field('matches').hidden=true
    field('status').textContent=''
    sync()
  }

  function renderRules(focus) {
    const container=field('rules')
    const total=size(session.rule)
    const render=(rule,replace,remove,path,depth)=>{
      const group=node('div'), title=path==='1'?'Root condition':'Condition '+path
      group.className='photo-smart-album-condition'
      const kind=rule.kind==='text'?rule.field:rule.kind
      const kinds=Object.fromEntries(Object.entries(kindNames).filter(([key])=>
        key===kind || ((!['all','any','not'].includes(key) || depth<6) &&
          total-size(rule)+( ['all','any','not'].includes(key) ? 2 : 1)<=32)))
      const type=select(kinds,kind)
      type.addEventListener('change',()=>{
        replace(newRule(type.value))
        invalidate()
        renderRules(path+':type')
      })
      group.append(control('Type',type,title,'type',path))
      const action=(label,key,click,disabled=false)=>{
        const button=node('button',label)
        button.type='button'
        button.disabled=disabled
        button.dataset.smartControl=path+':'+key
        button.setAttribute('aria-label',label+' for '+title.toLowerCase())
        button.addEventListener('click',click)
        return button
      }
      if (rule.rules) {
        const children=node('div')
        children.className='photo-smart-album-children'
        rule.rules.forEach((child,index)=>children.append(render(child,updated=>{rule.rules[index]=updated},
          rule.rules.length>1?()=>{
            rule.rules.splice(index,1)
            invalidate()
            renderRules(path+':add')
          }:null,path+'.'+(index+1),depth+1)))
        group.append(children,action('Add condition','add',()=>{
          rule.rules.push(defaultRule())
          invalidate()
          renderRules(path+'.'+rule.rules.length+':type')
        },depth>=6 || total>=32))
      } else if (rule.rule) {
        const children=node('div')
        children.className='photo-smart-album-children'
        children.append(render(rule.rule,updated=>{rule.rule=updated},null,path+'.1',depth+1))
        group.append(children)
      } else {
        if (kind==='rating') {
          const op=select(operators,rule.op)
          op.addEventListener('change',()=>{rule.op=op.value;invalidate()})
          group.append(control('Comparison',op,title,'comparison',path))
        }
        const value=kind==='flag'?select(flags,rule.value):
          kind==='label'?select(labels,rule.value):kind==='rating'?
          select({0:'0 · Unrated',1:'1 star',2:'2 stars',3:'3 stars',4:'4 stars',5:'5 stars'},String(rule.value)):node('input')
        if (rule.kind==='text') {
          value.type='text'
          value.maxLength=160
          value.value=rule.value
        }
        value.addEventListener(rule.kind==='text'?'input':'change',()=>{
          rule.value=kind==='rating'?Number(value.value):value.value
          invalidate()
        })
        group.append(control(rule.kind==='text'?'Contains':'Value',value,title,'value',path))
      }
      if (remove) group.append(action('Remove condition','remove',remove))
      return group
    }
    container.replaceChildren(render(session.rule,rule=>{session.rule=rule},null,'1',1))
    if (focus) {
      const control=container.querySelector(`[data-smart-control="${CSS.escape(focus)}"]`)
      if (!control?.disabled) control?.focus()
      else container.querySelector(`[data-smart-control="${CSS.escape(focus.replace(/:add$/,':type'))}"]`)?.focus()
    }
  }

  function load(id='') {
    const state=hooks.context()
    const album=state.albums.find(item=>item.id===id)
    session.id=id
    session.revision=state.revision
    session.stale=false
    session.rule=album?structuredClone(album.rule):{kind:'all',rules:[defaultRule()]}
    field('name').value=album?.name ?? ''
    invalidate()
    renderRules()
  }

  function sync() {
    if (!session) return
    const state=hooks.context()
    if (!state.allowed || state.project!==session.project) {
      field('dialog').close()
      return
    }
    if (state.revision!==session.revision) session.stale=true
    if (session.stale) {
      session.review=undefined
      field('matches').hidden=true
    }
    const selection=field('selection')
    const options=[['','New smart album'],...state.albums.map(item=>[item.id,item.name])]
    const missing=Boolean(session.id && !state.albums.some(item=>item.id===session.id))
    if (missing) options.push([session.id,'Removed album'])
    const key=JSON.stringify(options)
    if (session.options!==key) {
      session.options=key
      selection.replaceChildren(...options.map(([id,name])=>new Option(name,id)))
    }
    selection.value=session.id
    const blocked=session.busy || session.stale
    field('edit').disabled=blocked
    selection.disabled=session.busy
    field('preview').disabled=blocked || missing || (!session.id && state.albums.length>=32)
    field('remove').hidden=!session.id || missing
    field('remove').disabled=blocked
    field('save').disabled=blocked || !session.review
    field('save').textContent=session.review?.edit.action==='remove'?'Remove smart album':'Save smart album'
    field('refresh').hidden=!session.stale
    field('refresh').disabled=session.busy
    if (session.stale && !session.busy)
      field('status').textContent='The catalog changed. Review the latest catalog to keep editing this draft.'
  }

  async function preview(remove) {
    const draft=session
    const state=hooks.context()
    const name=field('name').value.trim()
    if (!remove && !name) {
      field('status').textContent='Enter a name for the smart album.'
      field('name').focus()
      return
    }
    const id=draft.id || hooks.newId(state)
    const edit=remove?{action:'remove',id}:
      {action:draft.id?'update':'create',id,name,rule:structuredClone(draft.rule)}
    invalidate()
    draft.busy=true
    sync()
    try {
      const response=await fetch(draft.project+'/preview-edit',{method:'POST',headers:{'Content-Type':'application/json'},
        body:JSON.stringify({revision:draft.revision,change:{op:'edit_photo_smart_album',edit}})})
      if (response.status===409) draft.stale=true
      const result=await response.json()
      if (!response.ok) throw new Error(result.error || 'Could not preview the smart album.')
      if (session!==draft || hooks.context().revision!==draft.revision || draft.stale) return
      draft.review={edit,revision:result.revision}
      field('status').textContent=remove?
        `Remove “${result.album.name}”? The ${result.count} matching photos stay in the catalog.`:
        `${result.count} matching ${result.count===1?'photo':'photos'}`
      const names=new Map(state.photos.map(photo=>[photo.id,photo.name]))
      field('matches').replaceChildren(...result.photo_ids.map(id=>node('li',`${names.get(id) ?? id} (${id})`)))
      field('matches').hidden=!result.count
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
      if (await hooks.apply(edit,revision,message=>{
        if (session===draft) field('status').textContent=message
      }) && session===draft) {
        field('dialog').close()
        hooks.notify(edit)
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
    field('name').addEventListener('input',invalidate)
    field('preview').addEventListener('click',()=>preview(false))
    field('remove').addEventListener('click',()=>preview(true))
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
          draft.revision=hooks.context().revision
          draft.stale=false
          invalidate()
          field('preview').focus()
        }
      } catch (error) {
        if (session===draft) field('status').textContent=error.message
      } finally {
        draft.busy=false
        if (session===draft) sync()
      }
    })
    document.querySelector('#photo-library-smart-open').addEventListener('click',()=>{
      const state=hooks.context()
      if (!state.allowed || session) return
      session={project:state.project}
      load(state.selected && state.albums.some(item=>item.id===state.selected)?state.selected:'')
      field('dialog').showModal()
      field('selection').focus()
    })
  }

  return {setup,sync}
})()
