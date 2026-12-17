const SlideMasters = (() => {
  const q = id => document.getElementById('master-editor-' + id)
  const fields = {
    kind: ['title', 'body', 'text'],
    font: ['sans', 'serif'],
    align: ['left', 'center', 'right'],
    vertical: ['top', 'middle', 'bottom'],
    visible: ['true', 'false'],
  }
  const options = values => '<option value="">Inherit</option>' + values.map(value => `<option value="${value}">${value}</option>`).join('')
  const markup = () => `<dialog id="slide-masters-dialog" aria-labelledby="master-editor-heading">
    <header class="master-editor-toolbar"><h2 id="master-editor-heading">Slide masters</h2><button id="master-editor-close" type="button">Close</button></header>
    <div class="master-editor-toolbar">
      <button type="button" id="master-editor-reload">Reload saved deck</button>
      <button type="button" id="master-editor-undo">Undo</button>
      <button type="button" id="master-editor-redo">Redo</button>
    </div>
    <p id="master-editor-status" role="status"></p>
    <p id="master-editor-error" role="alert" hidden></p>
    <div class="master-editor-grid">
      <section aria-label="Saved slide preview" class="master-editor-preview-panel">
        <label>Slide <select id="master-editor-slide"></select></label>
        <img id="master-editor-preview" alt="Saved slide preview" hidden>
        <form id="master-editor-attach-form">
          <label>Applied layout <select id="master-editor-attach"></select></label>
          <button type="submit">Apply layout</button>
        </form>
        <ul id="master-editor-effective" aria-label="Effective placeholders"></ul>
        <ul id="master-editor-warnings" aria-label="PowerPoint exchange notes"></ul>
      </section>
      <section aria-label="Master and layout definitions">
        <details open>
          <summary>Themes</summary>
          <form id="master-editor-theme-form">
            <label>Theme <select id="master-editor-theme-list"></select></label>
            <div class="master-editor-fields">
              <label>Theme ID <input id="master-editor-theme-id" required></label>
              <label>Theme name <input id="master-editor-theme-name" required></label>
              <label>Background <input id="master-editor-theme-background" type="color"></label>
              <label>Text color <input id="master-editor-theme-ink" type="color"></label>
              <label>Accent <input id="master-editor-theme-accent" type="color"></label>
            </div>
            <div class="master-editor-toolbar"><button type="submit">Save theme</button><button type="button" id="master-editor-theme-remove">Remove theme</button></div>
          </form>
        </details>
        <details>
          <summary>Masters</summary>
          <form id="master-editor-master-form">
            <label>Master <select id="master-editor-master-list"></select></label>
            <div class="master-editor-fields">
              <label>Master ID <input id="master-editor-master-id" required></label>
              <label>Master name <input id="master-editor-master-name" required></label>
              <label>Palette <select id="master-editor-master-theme"></select></label>
            </div>
            <div class="master-editor-toolbar"><button type="submit">Save master</button><button type="button" id="master-editor-master-remove">Remove master</button></div>
          </form>
        </details>
        <details>
          <summary>Layouts</summary>
          <form id="master-editor-layout-form">
            <label>Layout <select id="master-editor-layout-list"></select></label>
            <div class="master-editor-fields">
              <label>Layout ID <input id="master-editor-layout-id" required></label>
              <label>Layout name <input id="master-editor-layout-name" required></label>
              <label>Master <select id="master-editor-layout-master" required></select></label>
              <label>Background <input id="master-editor-layout-background" placeholder="Inherit"></label>
            </div>
            <div class="master-editor-toolbar"><button type="submit">Save layout</button><button type="button" id="master-editor-layout-remove">Remove layout</button></div>
          </form>
        </details>
        <details>
          <summary>Placeholders</summary>
          <form id="master-editor-slot-form">
            <label>Edit on <select id="master-editor-slot-level"><option value="master">Selected master</option><option value="layout">Selected layout</option><option value="slide">Selected slide</option></select></label>
            <label>Placeholder <select id="master-editor-slot-list"></select></label>
            <label>Placeholder ID <input id="master-editor-slot-id" required></label>
            <div class="master-editor-fields">
              ${['Left','Top','Width','Height'].map((label,index)=>`<label>${label} (pt) <input type="number" min="0" max="960" step="any" id="master-editor-slot-coordinate-${index}"></label>`).join('')}
              <label>Text size (pt) <input type="number" min="6" max="144" step="any" id="master-editor-slot-size" placeholder="Inherit"></label>
              <label>Color <input id="master-editor-slot-color" placeholder="Inherit"></label>
              ${Object.entries(fields).map(([key,values])=>`<label>${key[0].toUpperCase()+key.slice(1)} <select id="master-editor-slot-${key}">${options(values)}</select></label>`).join('')}
            </div>
            <label id="master-editor-slot-text-label" hidden>Slide text <textarea id="master-editor-slot-text" rows="3"></textarea></label>
            <div class="master-editor-toolbar"><button type="submit">Save placeholder</button><button type="button" id="master-editor-slot-reset">Reset override</button></div>
          </form>
          <form id="master-editor-background-form">
            <label>Slide background <input id="master-editor-background" placeholder="Inherit"></label>
            <button type="submit">Save slide background</button>
          </form>
        </details>
      </section>
    </div>
  </dialog>`

  function mount(api) {
    const dialog=document.getElementById('slide-masters-dialog')
    let session, lookup, loadController
    const empty=()=>({themes:{},masters:{},layouts:{},selected:null,exchange_warnings:[]})
    const available=active=>Boolean(active&&session===active&&dialog.open&&active.prefix===api.prefix())
    const value=id=>q(id).value
    const put=(id,value)=>{q(id).value=value??''}
    const opt=(id,choices,current,prompt)=>{
      const control=q(id)
      control.replaceChildren(...(prompt!==undefined?[new Option(prompt,'')]:[]),
        ...Object.entries(choices).map(([key,item])=>new Option(item.name??key,key)))
      if ([...control.options].some(option=>option.value===current)) control.value=current
    }
    const entry=(items,id)=>Object.hasOwn(items,id)?items[id]:undefined
    const problem=message=>{q('error').textContent=message||'';q('error').hidden=!message}
    const status=message=>{q('status').textContent=message}
    const on=(id,event,callback)=>q(id).addEventListener(event,callback)
    const save=(id,fn)=>on(id+'-form','submit',event=>{event.preventDefault();fn()})
    const view=()=>({theme:value('theme-list'),master:value('master-list'),layout:value('layout-list'),slide:value('slide'),
      level:value('slot-level'),slot:value('slot-list')})

    function displayTheme() {
      const id=value('theme-list'), theme=entry(lookup.themes,id)
      put('theme-id',id)
      put('theme-name',theme?.name)
      put('theme-background',theme?.background??'#f7f1e5')
      put('theme-ink',theme?.ink??'#26263f')
      put('theme-accent',theme?.accent??'#754a42')
      q('theme-id').readOnly=Boolean(id)
      q('theme-remove').disabled=!id
    }

    function displayMaster() {
      const id=value('master-list'), item=entry(lookup.masters,id)
      put('master-id',id)
      put('master-name',item?.name)
      opt('master-theme',lookup.themes,item?.theme??'','Deck theme')
      q('master-id').readOnly=Boolean(id)
      q('master-remove').disabled=!id
    }

    function displayLayout() {
      const id=value('layout-list'), item=entry(lookup.layouts,id)
      put('layout-id',id)
      put('layout-name',item?.name)
      put('layout-background',item?.background)
      opt('layout-master',lookup.masters,item?.master??value('master-list'),'Choose master')
      q('layout-id').readOnly=Boolean(id)
      q('layout-remove').disabled=!id
    }

    function slotOwner() {
      if (value('slot-level')==='master') return entry(lookup.masters,value('master-list'))
      if (value('slot-level')==='layout') return entry(lookup.layouts,value('layout-list'))
      return session.slides.find(slide=>slide.id===value('slide'))?.custom
    }

    function displaySlotList(selection) {
      const owner=slotOwner()
      const level=value('slot-level')
      const choices={...owner?.slots}
      if (level==='layout' && owner) Object.assign(choices,entry(lookup.masters,owner.master)?.slots,owner.slots)
      if (level==='slide' && lookup.selected?.layout===owner?.layout) Object.assign(choices,lookup.selected?.slots)
      opt('slot-list',choices,selection,level==='slide'?'Choose placeholder':'New placeholder')
      displaySlot()
    }

    function displaySlot() {
      const id=value('slot-list'), level=value('slot-level'), owner=slotOwner(), patch=owner&&entry(owner.slots??{},id)
      put('slot-id',id)
      q('slot-id').readOnly=Boolean(id)||level==='slide'
      q('slot-kind').disabled=level==='slide'
      q('slot-reset').disabled=!patch
      q('slot-reset').textContent=level==='master'?'Remove placeholder':'Reset override'
      q('slot-text-label').hidden=level!=='slide'
      for (const key of [...Object.keys(fields),'size','color']) put('slot-'+key,patch?.[key]??'')
      for (let index=0;index<4;index++) put('slot-coordinate-'+index,patch?.bounds?.[index])
      const slide=session.slides.find(slide=>slide.id===value('slide'))
      const text=['title','body','secondary'].includes(id)?slide?.[id]:slide?.custom?.text?.[id]
      put('slot-text',text)
      q('slot-form').querySelector('button[type=submit]').disabled=!owner
    }

    function displaySlide() {
      const selected=session.slides.find(slide=>slide.id===value('slide'))
      opt('attach',lookup.layouts,selected?.custom?.layout??'','Built-in layout')
      q('attach-form').querySelector('button').disabled=!selected
      q('background-form').querySelector('button').disabled=!selected?.custom
      put('background',selected?.custom?.background)
      q('preview').hidden=!selected
      if (selected) q('preview').src=session.prefix+'/slide.png?'+new URLSearchParams({revision:session.revision,id:selected.id})
    }

    function showRead(read) {
      q('warnings').replaceChildren(...(read.exchange_warnings??[]).map(message=>{
        const row=document.createElement('li');row.textContent=message;return row
      }))
      q('effective').replaceChildren(...Object.entries(read.selected?.slots??{}).map(([id,slot])=>{
        const row=document.createElement('li')
        const origin=slot.local_override?'local':slot.layout_override?'layout':'master'
        row.textContent=`${id} · ${slot.bounds.join(', ')} pt · ${slot.visible?origin:'hidden'}`
        return row
      }))
    }

    async function load(selections={}) {
      loadController?.abort()
      const snapshot=api.snapshot()
      const deck=snapshot?.docs?.deck
      const previous=session
      const active={prefix:api.prefix(),revision:snapshot.revision,slides:deck?.slides??[]}
      const requested=selections.slide||api.slide()
      active.slide=active.slides.find(item=>item.id===requested)?.id??active.slides[0]?.id
      session=active
      problem('')
      status('Loading saved slide masters…')
      const controller=new AbortController()
      loadController=controller
      try {
        lookup=empty()
        if (deck) {
          const fields=new URLSearchParams({revision:active.revision})
          if (active.slide) fields.set('slide',active.slide)
          const read=await api.request(active.prefix+'/slide-masters?'+fields,{signal:controller.signal})
          if (!available(active)||controller.signal.aborted) return
          lookup=read
        }
        opt('slide',Object.fromEntries(active.slides.map((slide,index)=>[slide.id,{name:`${index+1} · ${slide.title||slide.id}`}])),
          active.slide)
        opt('theme-list',lookup.themes,selections.theme,'New theme')
        opt('master-list',lookup.masters,selections.master,'New master')
        opt('layout-list',lookup.layouts,selections.layout,'New layout')
        put('slot-level',selections.level||'master')
        displayTheme()
        displayMaster()
        displayLayout()
        displaySlide()
        displaySlotList(selections.slot)
        showRead(lookup)
        active.ready=true
        status(`Revision ${active.revision}`)
      } catch(error) {
        if (available(active)&&!controller.signal.aborted) {
          if (previous?.prefix===active.prefix) put('slide',previous.slide)
          q('preview').hidden=true
          q('effective').replaceChildren()
          q('warnings').replaceChildren()
          status('Reload the saved deck to continue.')
          problem(error.message)
        }
      }
    }

    async function update(operation,selections=view()) {
      const active=session
      if (!available(active)||!active.ready||active.busy) return
      active.busy=true
      problem('')
      try {
        const ok=await operation(active.revision,message=>{if (available(active)) problem(message)})
        if (ok&&available(active)) await load(selections)
      } finally {active.busy=false}
    }
    const commit=(edit,selections)=>update((revision,report)=>api.apply([{op:'edit_slide_master',edit}],revision,report),selections)
    const current=(kind)=>value(kind+'-list')
    document.getElementById('open-slide-masters').addEventListener('click',()=>{dialog.showModal();load()})
    on('close','click',()=>dialog.close())
    on('reload','click',async()=>{
      try {
        await api.reload()
        if (dialog.open) await load(view())
      } catch(error) {problem(error.message)}
    })
    dialog.addEventListener('close',()=>{
      loadController?.abort()
      q('preview').removeAttribute('src')
      document.getElementById('open-slide-masters').focus({preventScroll:true})
    })
    for (const action of ['undo','redo']) on(action,'click',()=>update((revision,report)=>api.history(action,revision,report)))
    on('preview','error',()=>{if (dialog.open&&!q('preview').hidden) problem('Saved slide preview is unavailable for this revision.')})
    on('slide','change',()=>load(view()))
    on('theme-list','change',displayTheme)
    on('master-list','change',()=>{displayMaster();displaySlotList()})
    on('layout-list','change',()=>{displayLayout();displaySlotList()})
    on('slot-level','change',()=>displaySlotList())
    on('slot-list','change',displaySlot)
    for (const kind of ['theme','master','layout']) on(kind+'-remove','click',()=>{
      if (current(kind)) commit({kind:'remove-'+kind,id:current(kind)},{...view(),[kind]:''})
    })
    save('theme',()=>{
      const id=value('theme-id')
      commit({kind:'set-theme',id,theme:{name:value('theme-name'),background:value('theme-background'),ink:value('theme-ink'),accent:value('theme-accent')}},{...view(),theme:id})
    })
    save('master',()=>{
      const id=value('master-id')
      commit({kind:'set-master',id,name:value('master-name'),theme:value('master-theme')||null},{...view(),master:id})
    })
    save('layout',()=>{
      const id=value('layout-id')
      commit({kind:'set-layout',id,name:value('layout-name'),master:value('layout-master'),background:value('layout-background')||null},{...view(),layout:id})
    })
    save('attach',()=>commit({kind:'use-layout',slide:value('slide'),layout:value('attach')||null}))
    save('background',()=>commit({kind:'set-slide-background',slide:value('slide'),background:value('background')||null}))
    save('slot',()=>{
      const level=value('slot-level'), id=value('slot-id'), patch={}
      for (const field of ['kind','font','color','align','vertical']) if (value('slot-'+field)&&!(level==='slide'&&field==='kind')) patch[field]=value('slot-'+field)
      if (value('slot-visible')) patch.visible=value('slot-visible')==='true'
      if (value('slot-size')) patch.size=Number(value('slot-size'))
      const coords=[0,1,2,3].map(index=>value('slot-coordinate-'+index))
      if (coords.some(Boolean)) {
        if (!coords.every(Boolean)) {problem('Enter all four placeholder bounds.');return}
        patch.bounds=coords.map(Number)
      }
      const state={...view(),slot:id}
      if (level==='master') {
        if (!patch.bounds) {problem('A master placeholder needs all four bounds.');return}
        commit({kind:'set-master-placeholder',master:current('master'),id,slot:patch},state)
      } else if (level==='layout') commit({kind:'set-layout-placeholder',layout:current('layout'),id,patch},state)
      else commit({kind:'set-slide-placeholder',slide:value('slide'),id,patch,text:value('slot-text')},state)
    })
    on('slot-reset','click',()=>{
      const level=value('slot-level'), id=value('slot-list')
      if (level==='master') commit({kind:'remove-master-placeholder',master:current('master'),id})
      else if (level==='layout') commit({kind:'reset-layout-placeholder',layout:current('layout'),id})
      else commit({kind:'reset-slide-placeholder',slide:value('slide'),id})
    })
  }
  return {markup,mount}
})()
