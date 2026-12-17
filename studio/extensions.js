/* global $, mode, doc, busy, drag, importing, projectPrefix, request, reloadState, focusControl */
const ExtensionsStudio = (() => {
  const el=name=>$('#local-extension-'+name)
  const available=()=>mode==='draw'||mode==='canvas'
  const compact=256*1024
  let session
  const node=(tag,text)=>Object.assign(document.createElement(tag),{textContent:text})
  const post=(url,data)=>request(url,{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify(data)})

  function markup(){
    return `<dialog id="local-extension-dialog" aria-labelledby="local-extension-title">
      <header><h2 id="local-extension-title" tabindex="-1">Local extensions</h2><button id="local-extension-close" type="button">Close</button></header>
      <div class="local-extension-buttons" role="group" aria-label="Extension tools">
        <button id="local-extension-commands-tab" type="button" aria-pressed="true">Commands</button>
        <button id="local-extension-install-tab" type="button" aria-pressed="false">Install</button>
        <button id="local-extension-reload" type="button">Refresh list</button>
      </div>
      <section id="local-extension-commands">
        <div class="local-extension-buttons">
          <button id="local-extension-last" type="button">Use last command</button>
          <button id="local-extension-clear" type="button">Clear last command</button>
        </div>
        <p id="local-extension-empty" hidden>Choose a manifest to install local commands.</p>
        <form id="local-extension-form" hidden>
          <label>Extension<select id="local-extension-selected"></select></label>
          <label>Command<select id="local-extension-command"></select></label>
          <div id="local-extension-parameters"></div>
          <div id="local-extension-targets"></div>
          <p id="local-extension-preview-details"></p>
          <div class="local-extension-buttons">
            <button id="local-extension-preview" type="button">Preview command</button>
            <button id="local-extension-run" class="cta" type="button">Run command</button>
          </div>
          <button id="local-extension-uninstall" type="button">Uninstall extension…</button>
        </form>
      </section>
      <section id="local-extension-install" hidden>
        <label>Extension manifest<input id="local-extension-file" type="file" accept=".json,application/json"></label>
        <div id="local-extension-review" hidden>
          <h3 id="local-extension-review-name"></h3>
          <p id="local-extension-review-commands"></p>
          <p id="local-extension-review-digest"></p>
          <label class="local-extension-check"><input id="local-extension-grant" type="checkbox">Allow these commands to edit mapped artwork.</label>
          <label class="local-extension-check" id="local-extension-replace-label" hidden><input id="local-extension-replace" type="checkbox">Replace the installed version.</label>
          <button id="local-extension-install-button" class="cta" type="button">Install extension</button>
        </div>
      </section>
      <p id="local-extension-status" role="status"></p>
      <p id="local-extension-error" role="alert"></p>
    </dialog>`
  }

  function status(message='',error=''){
    el('status').textContent=message
    el('error').textContent=error
  }

  function selected(){
    const ext=session?.registry?.installed.find(item=>item.id===el('selected').value)
    const command=ext?.commands.find(item=>item.id===el('command').value)
    return {ext,command}
  }

  function validForm(){
    const form=el('form')
    const targets=[...el('targets').querySelectorAll('select')]
    const ids=targets.map(item=>item.value)
    return form.checkValidity() && ids.every(Boolean) && ids.length===new Set(ids).size
  }

  function sync(){
    const trigger=el('open')
    if(trigger) trigger.hidden=!available()
    if(!session)return
    const {ext}=selected()
    const disabled=session.pending||busy||drag||importing
    const ready=session.plan?.result.revision===doc.revision
    const replacement=session.registry?.installed.some(item=>item.id===session.review?.id)
    el('close').disabled=Boolean(session.mutating)
    el('reload').disabled=session.pending
    el('last').disabled=disabled||!session.registry?.last
    el('clear').disabled=disabled||!session.registry?.last
    el('uninstall').disabled=disabled||!ext
    for(const field of el('form').querySelectorAll('input,select')) field.disabled=Boolean(session.pending)
    el('preview').disabled=disabled||!ext||!validForm()
    el('run').disabled=el('preview').disabled||!ready
    el('install-button').disabled=disabled||!session.review||!el('grant').checked||(replacement&&!el('replace').checked)
    el('replace-label').hidden=!replacement
    el('file').disabled=session.pending
    if(session.plan&&!ready)el('status').textContent='The project changed. Preview the command again.'
  }

  function resetPlan(){
    session.plan=null
    el('preview-details').textContent=''
  }

  function showCommand(){
    resetPlan()
    const {command}=selected()
    const last=session.last?session.registry.last:null
    const needed=new Set(last?.required_text||[])
    el('parameters').replaceChildren(...Object.entries(command?.parameters||{}).map(([id,param])=>{
      const label=node('label',id)
      const input=document.createElement('input')
      input.dataset.parameter=id
      input.dataset.type=param.type
      const value=last?.parameters[id]??param.default
      input.dataset.previous=JSON.stringify(value)
      input.dataset.required=String(needed.has(id))
      if(param.type==='boolean'){
        input.type='checkbox'
        input.checked=value
      }else{
        input.type=param.type==='number'?'number':'text'
        if(param.type==='number')input.step='any'
        if(param.type==='color')input.pattern='#[0-9a-fA-F]{3}([0-9a-fA-F]{3})?'
        if(param.type==='text')input.maxLength=128
        input.value=needed.has(id)?'':value
        input.required=true
      }
      label.append(input)
      return label
    }))
    el('targets').replaceChildren(...(command?.recipe.targets||[]).map(id=>{
      const label=node('label',id)
      const select=document.createElement('select')
      select.dataset.target=id
      select.required=true
      select.append(new Option('Choose a layer',''),...doc.layers.map(layer=>new Option(layer.name||layer.id,layer.id)))
      label.append(select)
      return label
    }))
    sync()
  }

  function showExtension(preferred){
    const {ext}=selected()
    el('command').replaceChildren(...(ext?.commands||[]).map(command=>new Option(command.label,command.id)))
    if(ext?.commands.some(command=>command.id===preferred))el('command').value=preferred
    showCommand()
  }

  function showRegistry(registry){
    const was=selected()
    session.registry=registry
    session.last=false
    el('empty').hidden=Boolean(registry.installed.length)
    el('form').hidden=!registry.installed.length
    el('selected').replaceChildren(...registry.installed.map(ext=>new Option(`${ext.name} · ${ext.release}`,ext.id)))
    if(registry.installed.some(ext=>ext.id===was.ext?.id))el('selected').value=was.ext.id
    showExtension(was.command?.id)
  }

  function showTab(tab){
    for(const name of ['commands','install']){
      el(name).hidden=name!==tab
      el(name+'-tab').setAttribute('aria-pressed',String(name===tab))
    }
  }

  async function task(callback,mutating=false){
    const active=session
    if(!active||active.pending)return
    active.pending=true
    active.mutating=mutating
    status()
    sync()
    try{await callback(active)}
    catch(error){
      if(session===active){
        resetPlan()
        status('',error.message)
      }
    }
    finally{
      if(session===active){active.pending=active.mutating=false;sync()}
    }
  }

  function load(){
    return task(async active=>{
      const view=await request('/extensions')
      if(session!==active)return
      active.review=active.manifest=null
      el('file').value=''
      el('review').hidden=true
      showRegistry(view)
    })
  }

  function inspect(file){
    return task(async active=>{
      active.review=active.manifest=null
      el('review').hidden=true
      if(!file)return
      if(!file.size||file.size>compact)throw Error('Choose a JSON manifest up to 256 KiB.')
      const text=await file.text()
      const review=await request('/extensions/inspect',{method:'POST',headers:{'Content-Type':'application/json'},body:text})
      if(session!==active)return
      active.review=review
      active.manifest=JSON.parse(text)
      el('review-name').textContent=`${review.name} · ${review.release}`
      el('review-commands').textContent=review.commands.map(command=>command.label).join(' · ')
      el('review-digest').textContent=review.digest
      el('grant').checked=el('replace').checked=false
      el('review').hidden=false
    })
  }

  function run(preview){
    const {ext,command}=selected()
    const active=session
    if(!active||!ext||!command||el(preview?'preview':'run').disabled)return
    const parameters={}
    for(const input of el('parameters').querySelectorAll('input')){
      const value=input.dataset.type==='boolean'?input.checked:input.dataset.type==='number'?input.valueAsNumber:input.value
      if(input.dataset.required==='true'||JSON.stringify(value)!==input.dataset.previous)parameters[input.dataset.parameter]=value
    }
    const targets=Object.fromEntries([...el('targets').querySelectorAll('select')].map(input=>[input.dataset.target,input.value]))
    const endpoint=(preview?'preview':'run')+(active.last?'-last':'')
    return task(async state=>{
      const body={registry_revision:state.registry.revision,digest:ext.digest,revision:doc.revision,parameters,targets}
      if(!state.last)Object.assign(body,{extension:ext.id,command:command.id})
      const result=await post(`${projectPrefix}/extensions/${endpoint}`,body)
      if(session!==state)return
      if(preview){
        state.plan=result
        const map=Object.entries(result.result.mapping).map(([name,id])=>`${name} → ${id}`).join(' · ')
        el('preview-details').textContent=map||'Command validated.'
        status('Preview ready at the current revision.')
      }else{
        resetPlan()
        try{
          await reloadState()
          const registry=await request('/extensions')
          if(session===state)showRegistry(registry)
        }catch(error){
          status('The artwork edit was saved. Refresh the extension list.',error.message)
          return
        }
        status(result.remember_warning||'Command saved as one artwork edit.')
      }
    },!preview)
  }

  function mount(){
    const dialog=el('dialog')
    el('open').addEventListener('click',()=>{
      if(!available()||busy||drag||importing)return
      const menu=$('#project-menu')
      if(menu.matches(':popover-open'))menu.hidePopover()
      session={}
      el('form').hidden=true
      el('review').hidden=true
      showTab('commands')
      dialog.showModal()
      focusControl(el('title'))
      load()
    })
    el('close').addEventListener('click',()=>dialog.close())
    dialog.addEventListener('cancel',event=>{if(session?.mutating)event.preventDefault()})
    dialog.addEventListener('close',()=>{session=null;focusControl($('.project-name'))})
    el('reload').addEventListener('click',load)
    for(const name of ['commands','install'])el(name+'-tab').addEventListener('click',()=>showTab(name))
    el('file').addEventListener('change',event=>inspect(event.currentTarget.files[0]))
    for(const name of ['grant','replace'])el(name).addEventListener('change',sync)
    el('install-button').addEventListener('click',()=>task(async active=>{
      const review=active.review
      const view=await post('/extensions/install',{manifest:active.manifest,registry_revision:active.registry.revision,
        digest:review.digest,allow_edit:el('grant').checked,replace:el('replace').checked})
      if(session!==active)return
      active.review=active.manifest=null
      el('review').hidden=true
      el('file').value=''
      showRegistry(view)
      el('selected').value=review.id
      showExtension()
      showTab('commands')
      status('Extension installed for this local library.')
    },true))
    el('selected').addEventListener('change',()=>{session.last=false;showExtension()})
    el('command').addEventListener('change',()=>{session.last=false;showCommand()})
    el('form').addEventListener('submit',event=>event.preventDefault())
    el('form').addEventListener('input',()=>{resetPlan();sync()})
    el('last').addEventListener('click',()=>{
      const last=session.registry.last
      if(!last)return
      session.last=true
      el('selected').value=last.extension
      showExtension(last.command)
      status(last.required_text.length?'Enter fresh values for the previous text inputs.':'Review the last command and map its targets.')
    })
    el('clear').addEventListener('click',()=>task(async active=>{
      const view=await post('/extensions/clear-last',{registry_revision:active.registry.revision})
      if(session===active){showRegistry(view);status('Last command cleared.')}
    },true))
    el('uninstall').addEventListener('click',()=>{
      const {ext}=selected()
      if(!ext||!window.confirm(`Uninstall ${ext.name} from this library?`))return
      task(async active=>{
        const view=await post('/extensions/uninstall',{id:ext.id,digest:ext.digest,registry_revision:active.registry.revision})
        if(session===active){showRegistry(view);status('Extension uninstalled.')}
      },true)
    })
    el('preview').addEventListener('click',()=>run(true))
    el('run').addEventListener('click',()=>run(false))
  }
  return {markup,mount,sync}
})()
