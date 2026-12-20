function canvasComponentMarkup() {
  return `<dialog id="canvas-components-dialog" aria-labelledby="canvas-components-title">
    <header><h2 id="canvas-components-title">Canvas components</h2>
      <button type="button" id="canvas-components-close">Close</button></header>
    <div class="canvas-component-tabs" role="group" aria-label="Component tools">
      <button type="button" data-component-tab="library" aria-pressed="true">Library</button>
      <button type="button" data-component-tab="instances" aria-pressed="false">Instances</button>
    </div>
    <p id="canvas-components-status" role="status" hidden></p>
    <p id="canvas-components-error" role="alert" hidden></p>
    <button type="button" id="canvas-components-review" hidden>Review latest revision</button>
    <section id="canvas-components-recover" aria-labelledby="canvas-components-recover-title" hidden>
      <h3 id="canvas-components-recover-title">Pending local edits</h3>
      <label>Draft <select id="canvas-components-draft"></select></label>
      <p id="canvas-components-draft-context"></p>
      <pre id="canvas-components-draft-values" tabindex="0"></pre>
      <div>
        <button type="button" id="canvas-components-restore">Restore selected draft</button>
        <button type="button" id="canvas-components-discard">Discard selected draft</button>
      </div>
    </section>
    <div id="canvas-components-body"></div>
  </dialog>`
}

function setupCanvasComponents(context) {
  const dialog = document.querySelector('#canvas-components-dialog')
  const $ = selector => dialog.querySelector(selector)
  const body = $('#canvas-components-body')
  const html = value => String(value ?? '').replaceAll('&','&amp;').replaceAll('<','&lt;')
    .replaceAll('>','&gt;').replaceAll('"','&quot;').replaceAll("'",'&#39;')
  const select = (key,label,choices,value='',required=true) => `<label>${label}<select name="${key}" ${required?'required':''}>
    ${choices.map(([id,label])=>`<option value="${html(id)}" ${id===value?'selected':''}>${html(label)}</option>`).join('')}
  </select></label>`
  const text = (key,label,value='',options='') => `<label>${label}<input name="${key}" value="${html(value)}" ${options}></label>`
  const number = (key,label,value,options='') => text(key,label,value,`type="number" step="any" ${options}`)
  const slug = (label,fallback) => {
    const base = label.toLowerCase().replace(/[^a-z0-9_-]+/g,'-').replace(/^-+|-+$/g,'').slice(0,55)
    return /^[a-z_]/.test(base) ? base : `${fallback}${base?'-'+base:''}`
  }
  const data = () => context.data() ?? {definitions:{},instances:[]}
  const definition = id => Object.hasOwn(data().definitions,id) ? data().definitions[id] : undefined
  const instance = id => data().instances.find(item=>item.id===id)
  const namedVariants = item => Object.entries(item.variants).map(([id,variant])=>[id,variant.name])
  let session

  function roots() {
    const used = new Set(Object.values(data().definitions).flatMap(item=>Object.values(item.variants).map(variant=>variant.root)))
    for (const item of data().instances) used.add(item.id)
    return context.artwork().filter(item=>!used.has(item.id)).map(item=>[item.id,item.name])
  }

  function library() {
    const model = data()
    const selected = definition(session.component)
    const choices = [['','New component'],...Object.entries(model.definitions).map(([id,item])=>[id,item.name])]
    const available = roots(), source = available.some(([id])=>id===session.source)?session.source:available[0]?.[0]
    const picker = select('component','Definition',choices,session.component,false)
    if (!selected) {
      if (!available.length) return `${picker}<p>Add top-level artwork on the canvas before creating a component.</p>`
      return `${picker}<form id="canvas-component-create"><fieldset class="canvas-component-fields">
        ${text('name','Component name','', 'required maxlength="120"')}
        ${select('root','Source artwork',available,source)}
        ${text('variant_name','First variant','Default','required maxlength="96"')}
        <button type="submit" class="cta" id="canvas-component-create-submit">Create component</button>
      </fieldset></form>`
    }
    const variants = namedVariants(selected)
    const choicesForPlacement = select('variant','Variant',variants,selected.default_variant)
    const board = context.board()
    const defaultPosition = Math.min(24,Math.floor(Math.min(board.width,board.height)/4))
    const layoutGroups = [['','Place on artboard'],...context.frames().map(item=>[item.id,item.name])]
    return `${picker}
      <p class="muted">${variants.length} ${variants.length===1?'variant':'variants'}. Edit source artwork on the canvas to update linked instances.</p>
      <form id="canvas-component-place"><fieldset class="canvas-component-fields">
        ${text('name','Instance name',selected.name,'required maxlength="120"')}
        ${choicesForPlacement}
        ${select('parent','Parent frame',layoutGroups,'',false)}
        ${number('x','X (px)',defaultPosition,'required')}
        ${number('y','Y (px)',defaultPosition,'required')}
        <button type="submit" class="cta" id="canvas-component-place-submit">Place instance</button>
      </fieldset></form>
      <details id="canvas-component-variant-options"><summary>Add a variant</summary>
        ${available.length?`<form id="canvas-component-add-variant"><fieldset class="canvas-component-fields">
          ${text('name','Variant name','', 'required maxlength="96"')}
          ${select('root','Matching source artwork',available,source)}
          <button type="submit" id="canvas-component-variant-submit">Add variant</button>
        </fieldset></form>`:'<p>Prepare top-level artwork with the same layer types and group structure as the default variant.</p>'}
      </details>`
  }

  function fieldSummary(values) {
    const parts=[]
    if (Object.hasOwn(values,'text')) parts.push(`Text “${values.text}”`)
    if (Object.hasOwn(values,'fill')) parts.push(`Fill ${values.fill}`)
    if (Object.hasOwn(values,'stroke')) parts.push(`Stroke ${values.stroke}`)
    if (Object.hasOwn(values,'visible')) parts.push(values.visible?'Visible':'Hidden')
    if (Object.hasOwn(values,'opacity')) parts.push(`${Math.round(values.opacity*100)}% opacity`)
    return parts.join(' · ')
  }

  function transferEditor(selected) {
    const canPreview=selected.roles.some(role=>role.override)
    const report=session.transfer?.report
    const describe = values => Object.entries(values).map(([field,value])=>
      `${field.replaceAll('_',' ')} ${typeof value==='object'?JSON.stringify(value):value}`).join(' · ')
    return `<details id="canvas-component-transfer" ${session.transferOpen?'open':''}>
      <summary>Reset or promote overrides</summary>
      <fieldset class="canvas-component-fields">
        ${select('transferScope','Roles',[['role','Selected artwork role'],['all','All roles with saved overrides']],session.transferScope ?? 'role')}
        ${select('transferField','Fields',[['','All saved fields'],['text','Text'],['fill','Fill'],['stroke','Stroke'],
          ['visible','Visibility'],['opacity','Opacity']],session.transferField ?? '',false)}
        <p class="canvas-component-full">Reset restores source values on this instance. Promote writes local values to the active variant source.</p>
        <button type="button" data-transfer-mode="reset" ${canPreview?'':'disabled'}>Preview reset</button>
        <button type="button" data-transfer-mode="promote" ${canPreview?'':'disabled'}>Preview promotion</button>
        ${report?`<div class="canvas-component-full canvas-component-transfer-report">
          <p><strong>${report.mode==='reset'?'Reset':'Promotion'}</strong> · Variant ${html(report.variant)} · ${report.affected_instances.length} linked instance(s) reviewed</p>
          ${report.roles.map(role=>`<details><summary>${html(role.role)} · ${html(role.fields.join(', '))}</summary>
            <p>Source ${html(role.source)}: ${html(describe(role.source_before))} → ${html(describe(role.source_after))}</p>
            <ul>${role.instances.map(item=>`<li>${html(context.nodeName(item.id) || item.id)} (${html(item.id)}):
              ${html(describe(item.before))} → ${html(describe(item.after))}
              ${item.retained_overrides.length?` · Kept local ${html(item.retained_overrides.join(', '))}`:''}</li>`).join('')}</ul>
          </details>`).join('')}
          ${report.bounds_changes.length?`<details><summary>Placement bounds change for ${report.bounds_changes.length} instance(s)</summary>
            <ul>${report.bounds_changes.map(item=>`<li>${html(item.id)}: ${html(JSON.stringify(item.before))} → ${html(JSON.stringify(item.after))}</li>`).join('')}</ul>
          </details>`:''}
          <button type="button" class="cta" id="canvas-component-transfer-apply">Apply ${report.mode==='reset'?'reset':'promotion'}</button>
        </div>`:''}
      </fieldset>
    </details>`
  }

  function transferDraft() {
    return [...session.drafts.keys()].some(key=>
      key===`canvas-component-switch/${session.instance}`||key.startsWith(`canvas-component-override/${session.instance}/`))
  }

  async function previewTransfer(mode) {
    const current=session
    if(!current||current.working||current.revision!==context.revision()||!context.ready())return
    current.transferOpen=true
    current.transfer=null
    current.error=current.status=''
    if(transferDraft()) {
      current.error='Save the local draft before reviewing saved overrides.'
      render(`[data-transfer-mode="${mode}"]`)
      return
    }
    const edit={action:'transfer_overrides',id:current.instance,mode}
    if(current.transferScope!=='all')edit.roles=[current.role]
    if(current.transferField)edit.fields=[current.transferField]
    current.working=true
    sync()
    let target=`[data-transfer-mode="${mode}"]`
    try {
      const report=await context.preview(edit,current.revision)
      if(session===current&&current.revision===context.revision()) {
        current.transfer={report,edit,revision:current.revision}
        target='#canvas-component-transfer-apply'
      }
    } catch(error) {
      current.error=error.message
    } finally {
      if(session===current) {
        current.working=false
        render(current.revision===context.revision()?target:'#canvas-components-review')
      }
    }
  }

  function instanceEditor() {
    const model=data()
    if (!model.instances.length) return '<p>Place a component from the library to edit an instance.</p>'
    const selected=instance(session.instance) ?? model.instances[0]
    session.instance=selected.id
    const component=definition(selected.component)
    const choices=model.instances.map(item=>[item.id,context.nodeName(item.id) || item.id])
    const role=selected.roles.find(item=>item.role===session.role) ?? selected.roles.find(item=>Object.hasOwn(item.source_values,'text')) ?? selected.roles[0]
    session.role=role.role
    const saved=role.override ?? {}
    const isText=Object.hasOwn(role.source_values,'text')
    const hasPaint=Object.hasOwn(role.source_values,'fill')
    const visibility=saved.visible===undefined?'':String(saved.visible)
    return `${select('instance','Linked instance',choices,selected.id)}
      <form id="canvas-component-switch"><fieldset class="canvas-component-fields">
        ${select('variant','Named variant',namedVariants(component),selected.variant)}
        <button type="submit" id="canvas-component-switch-submit">Switch variant</button>
      </fieldset></form>
      <div class="canvas-component-fields">${select('role','Artwork role',selected.roles.map(item=>[item.role,`${item.name} · ${item.role}`]),role.role)}</div>
      <div class="canvas-component-values" aria-live="polite">
        <p><strong>Source</strong> ${html(fieldSummary(role.source_values))}</p>
        <p><strong>Instance</strong> ${html(fieldSummary(role.effective_values))}</p>
      </div>
      <form id="canvas-component-override"><fieldset class="canvas-component-fields">
        ${isText?`<label class="canvas-component-full">Local text<textarea rows="2" name="text" placeholder="${html(role.source_values.text)}">${'\n'+html(saved.text ?? '')}</textarea></label>`:''}
        ${hasPaint?`${text('fill','Local fill',saved.fill ?? '',`placeholder="${html(role.source_values.fill)}"`)}
          ${text('stroke','Local stroke',saved.stroke ?? '',`placeholder="${html(role.source_values.stroke)}"`)}`:''}
        ${select('visible','Local visibility',[['','Use source'],['true','Visible'],['false','Hidden']],visibility,false)}
        ${number('opacity','Local opacity (0–1)',saved.opacity ?? '',`min="0" max="1" placeholder="${role.source_values.opacity}"`)}
        <button type="submit" class="cta" id="canvas-component-override-submit">Save overrides</button>
        <button type="button" id="canvas-component-clear" ${role.override?'':'disabled'}>Clear role overrides</button>
      </fieldset></form>
      ${transferEditor(selected)}
      <details><summary>Detach instance</summary><fieldset>
        <p>The current artwork and placement remain editable as an ordinary group.</p>
        <button type="button" id="canvas-component-detach">Detach instance</button>
      </fieldset></details>`
  }

  function draftScope(form) {
    const scope=form.id==='canvas-component-override'?[session.instance,session.role]:
      form.id==='canvas-component-switch'?[session.instance]:
      form.id==='canvas-component-create'?[]:[session.component]
    return [form.id,...scope].join('/')
  }

  function recordDraft(event) {
    const input=event.target, form=input.form
    if(!session||!form||!body.contains(form)||!input.name||session.working) return
    const key=draftScope(form)
    let draft=session.drafts.get(key)
    if(!draft) {
      draft={key,form:form.id,revision:session.revision,fields:new Map()}
      session.drafts.set(key,draft)
    }
    draft.fields.set(input.name,{
      label:input.closest('label')?.firstChild?.textContent.trim() || input.name,
      value:input.type==='checkbox'?input.checked:input.value,
    })
  }

  const pendingDraft = () => session.pending.find(draft=>String(draft.number)===$('#canvas-components-draft').value)

  function syncDraftRecovery(stale) {
    const section=$('#canvas-components-recover'),picker=$('#canvas-components-draft')
    section.hidden=stale||!session.pending.length
    if(section.hidden)return
    const previous=picker.value
    picker.replaceChildren(...session.pending.map(draft=>{
      const option=document.createElement('option')
      option.value=draft.number
      option.textContent=`Draft ${draft.number} · revision ${draft.revision}`
      return option
    }))
    picker.value=session.pending.some(draft=>String(draft.number)===previous)?previous:String(session.pending.at(-1).number)
    const draft=pendingDraft(), form=$('#'+draft.form)
    const matches=Boolean(form&&draft.key===draftScope(form))
    $('#canvas-components-draft-context').textContent=matches?
      'Compare this draft with the current saved fields below. Restoring fills in the form for review.':
      'Open the original component, instance, and role to restore this draft. You can copy its values here.'
    $('#canvas-components-draft-values').textContent=Array.from(draft.fields.values()).map(field=>`${field.label} · ${field.value===''?'[empty]':field.value}`).join('\n')
    $('#canvas-components-restore').disabled=!matches||session.working
    $('#canvas-components-discard').disabled=session.working
  }

  function dismissDraft(restore) {
    const draft=pendingDraft()
    if(!draft||session.working)return
    const form=$('#'+draft.form)
    if(restore) {
      if(!form||draft.key!==draftScope(form))return
      for(const [name,field] of draft.fields) {
        const input=form.elements.namedItem(name)
        if(!input)continue
        if(input.type==='checkbox')input.checked=field.value
        else input.value=field.value
      }
      session.drafts.set(draft.key,{...draft,revision:session.revision})
      context.focus(form.elements.namedItem(draft.fields.keys().next().value))
    }
    session.pending=session.pending.filter(item=>item!==draft)
    session.status=restore?'Draft restored to the form. Save to apply it.':'Draft discarded.'
    sync()
  }

  function sync() {
    if (!session) return
    const stale=context.revision()!==session.revision
    body.toggleAttribute('inert',session.working||stale)
    for (const tab of dialog.querySelectorAll('[data-component-tab]')) {
      tab.setAttribute('aria-pressed',String(tab.dataset.componentTab===session.tab))
      tab.disabled=session.working||stale
    }
    $('#canvas-components-review').hidden=!stale
    $('#canvas-components-review').disabled=session.working
    $('#canvas-components-close').disabled=session.working
    const error=$('#canvas-components-error'),status=$('#canvas-components-status')
    error.textContent=session.error || (stale?'The project changed. Review the latest revision before applying edits.':'')
    error.hidden=!error.textContent
    status.textContent=session.status || ''
    status.hidden=!status.textContent
    syncDraftRecovery(stale)
  }

  function render(target) {
    if (!session) return
    body.innerHTML=session.tab==='library'?library():instanceEditor()
    for(const form of body.querySelectorAll('form')) {
      const draft=session.drafts.get(draftScope(form))
      if(!draft)continue
      for(const [key,field] of draft.fields) {
        const input=form.elements.namedItem(key)
        if(input?.type==='checkbox')input.checked=field.value
        else if(input)input.value=field.value
      }
    }
    sync()
    if (target==='#canvas-component-variant-submit') $('#canvas-component-variant-options')?.setAttribute('open','')
    if(target)context.focus($(target))||context.focus($('[aria-pressed=true]'))
  }

  function open(control) {
    if(dialog.open||!context.ready())return
    const preferred=context.preferred()
    session={tab:preferred.instance?'instances':'library',role:preferred.role,source:preferred.source,
      instance:preferred.instance ?? '',component:'',revision:context.revision(),opener:control,
      drafts:new Map(),pending:[],draftNumber:0}
    context.beforeOpen()
    render()
    dialog.showModal()
    context.focus($('[aria-pressed=true]'))
  }

  function leave() {
    if(dialog.open&&!session?.working)dialog.close()
  }

  async function save(edit,message,target,onSaved=()=>{}) {
    const current=session
    if(!current||current.working||current.revision!==context.revision()||!context.ready())return
    const activeForm=document.activeElement?.form
    const appliedDraft=activeForm&&body.contains(activeForm)?draftScope(activeForm):null
    current.working=true
    current.error=current.status=''
    sync()
    try {
      const saved=await context.apply(Array.isArray(edit)?edit:[edit],current.revision,error=>{current.error=error})
      if(saved&&session===current) {
        current.revision=context.revision()
        current.transfer=null
        current.status=message
        if(appliedDraft)current.drafts.delete(appliedDraft)
        onSaved(current)
        render()
      }
    } finally {
      if(session===current) {
        current.working=false
        sync()
        context.focus($(target))||context.focus($('#canvas-components-review'))||context.focus($('#canvas-components-close'))
      }
    }
  }

  dialog.addEventListener('submit',event=>{
    event.preventDefault()
    if(!session)return
    const values=new FormData(event.target)
    const name=values.get('name')
    if(event.target.id==='canvas-component-create') {
      const base=slug(name,'component')
      const id=definition(base)?`${base}-${crypto.randomUUID().slice(0,8)}`:base
      const variant_name=values.get('variant_name')
      save({action:'create',id,name,root:values.get('root'),variant:slug(variant_name,'default'),variant_name},
        'Component created.','#canvas-component-place-submit',state=>{state.component=id})
    } else if(event.target.id==='canvas-component-add-variant') {
      const id=session.component,variant=slug(name,'variant')
      save({action:'add_variant',id,variant,name,root:values.get('root')},
        'Variant added.','#canvas-component-variant-submit')
    } else if(event.target.id==='canvas-component-place') {
      const id=`instance-${crypto.randomUUID().replaceAll('-','')}`
      const parent=values.get('parent')
      const board=context.board()
      const x=Number(values.get('x'))+(parent?0:board.x)
      const y=Number(values.get('y'))+(parent?0:board.y)
      save({action:'place',id,component:session.component,variant:values.get('variant'),name,x,y,...(parent?{parent}:{})},
        'Instance placed.','#canvas-component-switch-submit',state=>{state.tab='instances';state.instance=id;state.role=''})
    } else if(event.target.id==='canvas-component-switch') {
      save({action:'set_instance',id:session.instance,variant:values.get('variant')},
        'Instance variant changed.','#canvas-component-switch-submit')
    } else if(event.target.id==='canvas-component-override') {
      const fields={}
      for(const key of ['text','fill','stroke']) {
        const value=values.get(key)
        if(value)fields[key]=value
      }
      const visible=values.get('visible'),opacity=values.get('opacity')
      if(visible)fields.visible=visible==='true'
      if(opacity!=='')fields.opacity=Number(opacity)
      const current=instance(session.instance)?.roles.find(role=>role.role===session.role)?.override ?? {}
      const edits=[]
      if(Object.keys(fields).length) {
        edits.push({action:'set_override',id:session.instance,role:session.role,fields})
      }
      for(const field of Object.keys(current).filter(key=>!Object.hasOwn(fields,key))) {
        edits.push({action:'clear_override',id:session.instance,role:session.role,field})
      }
      if(!edits.length) {
        session.error='Enter a local value to override the source.'
        sync()
        return
      }
      save(edits,'Local overrides saved.','#canvas-component-override-submit')
    }
  })
  dialog.addEventListener('input',recordDraft)
  dialog.addEventListener('change',event=>{
    if(!session)return
    if(event.target.id==='canvas-components-draft') {
      syncDraftRecovery(false)
      return
    }
    if(event.target.form) {
      recordDraft(event)
      return
    }
    const key=event.target.name
    if(['component','instance','role','transferScope','transferField'].includes(key)) {
      if(key.startsWith('transfer'))session.transferOpen=true
      else if(key==='instance'||key==='role')session.transferOpen=false
      session.transfer=null
      session[key]=event.target.value
      if(key==='instance')session.role=''
      session.error=session.status=''
      render(`select[name="${key}"]`)
    }
  })
  dialog.addEventListener('click',event=>{
    if(event.target.dataset.transferMode)previewTransfer(event.target.dataset.transferMode)
    if(event.target.id==='canvas-component-transfer-apply'&&session?.transfer) {
      const {edit,revision}=session.transfer
      if(transferDraft()) {
        session.error='Save the local draft before applying changes to saved overrides.'
        sync()
      } else if(revision===session.revision&&revision===context.revision()) {
        save(edit,edit.mode==='reset'?'Saved overrides reset.':'Saved overrides promoted to the source.',
          `[data-transfer-mode="${edit.mode}"]`)
      }
    }
    const tab=event.target.closest('[data-component-tab]')
    if(tab&&session) {
      session.tab=tab.dataset.componentTab
      session.transfer=null
      session.error=session.status=''
      render(`[data-component-tab="${session.tab}"]`)
    }
    if(event.target.id==='canvas-component-clear') {
      save({action:'clear_override',id:session.instance,role:session.role},
        'Role overrides cleared.','#canvas-component-override-submit')
    }
    if(event.target.id==='canvas-component-detach') {
      save({action:'detach',id:session.instance},'Instance detached.','select[name="instance"]',
        state=>{state.instance='';state.role=''})
    }
  })
  $('#canvas-components-review').addEventListener('click',()=>{
    for(const draft of session.drafts.values())session.pending.push({...draft,number:++session.draftNumber})
    session.drafts.clear()
    session.revision=context.revision()
    session.transfer=null
    session.error=session.status=''
    render(session.pending.length?'#canvas-components-draft':'[aria-pressed=true]')
  })
  $('#canvas-components-restore').addEventListener('click',()=>dismissDraft(true))
  $('#canvas-components-discard').addEventListener('click',()=>dismissDraft(false))
  $('#canvas-components-close').addEventListener('click',()=>dialog.close())
  dialog.addEventListener('cancel',event=>{if(session?.working)event.preventDefault()})
  dialog.addEventListener('close',()=>{
    const opener=session?.opener
    session=undefined
    context.focus(opener)||context.restoreFocus()
  })

  return {open,leave,sync}
}
