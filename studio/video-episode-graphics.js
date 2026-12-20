/* global $, doc, jsonReply, projectPrefix, reloadState */
const EpisodeGraphicsStudio = (()=>{
  const el=name=>$('#episode-graphics-'+name)
  let program,items=[],revision,pending=false

  function markup(){
    return `<details id="episode-graphics-panel" hidden>
      <summary>Graphics and diagrams</summary>
      <p id="episode-graphics-status" role="status"></p>
      <form id="episode-graphics-create" class="episode-actions">
        <label>Graphic type<select name="kind"><option value="title">Title</option><option value="lower_third">Lower third</option><option value="diagram">Diagram</option><option value="callout">Callout</option></select></label>
        <label id="episode-graphics-brand-field" hidden><input type="checkbox" name="brand">Use channel style</label>
        <label id="episode-graphics-layout-field" hidden>Brand layout<select name="layout"></select></label>
        <button type="submit">Start new graphic</button>
      </form>
      <label for="episode-graphics-list">Saved graphic</label><select id="episode-graphics-list"></select>
      <ul id="episode-graphics-diagnostics" aria-label="Placement diagnostics"></ul>
      <form id="episode-graphics-edit">
        <label>Graphic settings (JSON)<textarea name="spec" rows="9" required spellcheck="false"></textarea></label>
        <div class="episode-actions"><button type="submit">Save editable graphic</button>
          <button type="button" id="episode-graphics-pin">Pin current time</button>
          <button type="button" id="episode-graphics-remove">Remove graphic</button></div>
      </form>
      <form id="episode-graphics-preview" class="episode-actions">
        <label>Episode frame<input name="frame" type="number" min="0" step="1" value="0" required></label>
        <label><input type="checkbox" name="source"> Preview over footage</label>
        <button type="submit">Preview graphics frame</button>
      </form>
      <img id="episode-graphics-picture" alt="Graphics at the chosen episode frame" hidden>
    </details>`
  }

  const selected=()=>items.find(item=>item.item.spec.id===el('list').value)

  function inspect(loadSpec){
    const item=selected(), diagnostics=el('diagnostics')
    diagnostics.replaceChildren()
    if(item){
      const messages=item.range?[`Frames ${item.range.start_frame}–${item.range.end_frame-1}`,...item.diagnostics]:item.diagnostics
      const brand=item.resolved_brand
      if(brand)messages.unshift(`${brand.kit_id} · v${brand.version}${brand.layout?' · '+brand.layout:''}`)
      diagnostics.append(...messages.map(text=>{const li=document.createElement('li');li.textContent=text;return li}))
      if(loadSpec){
        el('edit').elements.spec.value=JSON.stringify(item.item.spec,null,2)
        if(item.range)el('preview').elements.frame.value=item.range.start_frame
      }
    }
    el('pin').textContent=item?.item.pin?'Follow original anchor':'Pin current time'
    el('pin').disabled=!item || (!item.range && !item.item.pin)
    el('remove').disabled=!item
  }

  function setBrand(brand){
    const fields=el('create').elements
    const wasHidden=el('brand-field').hidden
    const layout=fields.layout.value
    el('brand-field').hidden=!brand
    if(!brand)fields.brand.checked=false
    else if(wasHidden)fields.brand.checked=true
    fields.layout.replaceChildren(new Option('Match graphic type',''),...(brand?.layouts??[]).map(item=>new Option(item.id,item.id)))
    if([...fields.layout.options].some(option=>option.value===layout))fields.layout.value=layout
    el('layout-field').hidden=!brand || !fields.brand.checked
  }

  async function request(body){
    if(pending || !program || !el('panel').open)return
    const prefix=projectPrefix,expected=doc.revision
    pending=true
    el('panel').setAttribute('aria-busy','true')
    el('status').textContent='Working…'
    try{
      const response=await fetch(`${prefix}/episode-graphics?revision=${expected}`,{
        method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify(body),
      })
      if(response.status===409)await reloadState()
      const result=await jsonReply(response)
      if(prefix!==projectPrefix || !el('panel').open)return
      if(body.action==='preview'){
        el('picture').src=`data:image/png;base64,${result.png}`
        el('picture').hidden=false
        el('status').textContent=result.active.length?`Graphics at frame ${result.frame}`:`No graphics at frame ${result.frame}.`
      }else{
        revision=result.revision;items=result.graphics
        setBrand(result.brand)
        const list=el('list'),prior=body.edit?.spec?.id??list.value
        list.replaceChildren(new Option('New graphic',''),...items.map(row=>new Option(row.item.spec.id,row.item.spec.id)))
        if(items.some(row=>row.item.spec.id===prior))list.value=prior
        inspect(Boolean(list.value))
        el('status').textContent=body.action==='edit'?'Graphic edit saved.':''
        if(body.action==='edit')await reloadState()
      }
    }catch(error){ if(prefix===projectPrefix)el('status').textContent=error.message }
    finally{pending=false;el('panel').setAttribute('aria-busy','false')}
  }

  function sync(value){
    program=value
    el('panel').hidden=!program
    if(!program){el('panel').open=false;revision=undefined;items=[];return}
    el('preview').elements.frame.max=program.frame_count-1
    if(el('panel').open && revision!==doc.revision)request({action:'read'})
  }

  function mount(){
    el('panel').addEventListener('toggle',()=>{
      if(el('panel').open)request({action:'read'})
      else el('picture').hidden=true
    })
    el('list').onchange=()=>inspect(true)
    el('create').elements.brand.onchange=event=>{el('layout-field').hidden=!event.currentTarget.checked}
    el('create').onsubmit=event=>{
      event.preventDefault()
      const fields=event.currentTarget.elements
      const kind=fields.kind.value
      let n=1
      while(items.some(item=>item.item.spec.id===`${kind}-${n}`))n++
      const defaults={title:{title:'Episode title',subtitle:null},lower_third:{name:'Name',role:null},
        diagram:{nodes:[{id:'one',label:'First step',x:250,y:500,reveal:0},{id:'two',label:'Next step',x:750,y:500,reveal:500}],links:[{from:'one',to:'two'}]},
        callout:{label:'Point of interest',target_x:670,target_y:550}}
      const spec={id:`${kind}-${n}`,content:{kind,...defaults[kind]},anchor:{kind:'output',start_frame:0,end_frame:Math.min(program.frame_count,90)},
        keys:[{at:0,opacity:0},{at:150,opacity:1000},{at:850,opacity:1000},{at:1000,opacity:0}]}
      if(fields.brand.checked)spec.brand=fields.layout.value?{layout:fields.layout.value}:{}
      el('list').value=''
      inspect(false)
      el('edit').elements.spec.value=JSON.stringify(spec,null,2)
      el('edit').elements.spec.focus()
    }
    el('edit').onsubmit=event=>{
      event.preventDefault()
      try{
        const spec=JSON.parse(event.currentTarget.elements.spec.value)
        request({action:'edit',edit:{action:'set',spec,replace:selected()?.item.spec.id===spec.id}})
      }catch{el('status').textContent='Enter valid JSON graphic settings.'}
    }
    el('pin').onclick=()=>{const item=selected();if(item)request({action:'edit',edit:{action:'pin',id:item.item.spec.id,pinned:!item.item.pin}})}
    el('remove').onclick=()=>{const item=selected();if(item)request({action:'edit',edit:{action:'remove',id:item.item.spec.id}})}
    el('preview').onsubmit=event=>{
      event.preventDefault()
      const fields=event.currentTarget.elements
      request({action:'preview',frame:fields.frame.valueAsNumber,width:640,height:360,source:fields.source.checked})
    }
  }

  return {markup,mount,sync}
})()
