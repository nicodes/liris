/* global $, doc, jsonReply, mode, projectPrefix, reloadState */
const SculptRig = (() => {
  const el = name => $('#sculpt-rig-' + name)
  const axes = ['x','y','z']
  const objects = () => doc?.sculpt_scene?.objects ?? (doc?.sculpt ? [{id:'object',name:'Mesh'}] : [])
  const point = (label,prefix,initial=[0,0,0]) => `<fieldset class="sculpt-rig-point"><legend>${label}</legend>${axes.map((axis,i)=>
    `<label>${axis.toUpperCase()}<input type="number" aria-label="${label} ${axis.toUpperCase()}" name="${prefix}_${axis}" step="any" value="${initial[i]}" required></label>`
  ).join('')}</fieldset>`
  const actions = label => `<div class="sculpt-rig-actions">
    <button type="submit" value="preview">Preview ${label}</button><button type="submit" value="apply">Save ${label}</button>
  </div>`
  let session, state, pending
  const make = (tag,text) => {
    const item = document.createElement(tag)
    if (text !== undefined) item.textContent = text
    return item
  }

  function markup() {
    return `<dialog id="sculpt-rig-dialog" aria-labelledby="sculpt-rig-title">
      <header class="line between"><h2 id="sculpt-rig-title">Rigging</h2>
        <form method="dialog"><button type="submit">Close</button></form>
      </header>
      <div class="sculpt-rig-actions">
        <label>Object<select id="sculpt-rig-object" aria-label="Rig object"></select></label>
        <button type="button" id="sculpt-rig-read">Read saved rig</button>
      </div>
      <p id="sculpt-rig-status" role="status"></p>
      <div class="sculpt-rig-workbench">
        <div>
          <section aria-labelledby="sculpt-rig-joint-title">
            <h3 id="sculpt-rig-joint-title">Joint hierarchy</h3>
            <ol id="sculpt-rig-joints"></ol>
            <button type="button" id="sculpt-rig-template">Create two-bone chain</button>
          </section>
          <details open>
            <summary>Rest bones and binding</summary>
            <form id="sculpt-rig-bone">
              <div class="sculpt-rig-fields">
                <label>Bone ID<input name="id" value="root" maxlength="64" required></label>
                <label>Bone name<input name="label" value="Root" maxlength="128" required></label>
                <label>Parent bone<select name="parent"></select></label>
                <label>Length (m)<input name="bone_length" type="number" min="0.000001" step="any" value="1" required></label>
              </div>
              ${point('Rest offset (m)','rest')}${actions('bone')}
              <button type="button" id="sculpt-rig-remove-bone">Remove bone</button>
            </form>
            <form id="sculpt-rig-bind" class="sculpt-rig-actions">
              <label>Automatic skin weights<select name="automatic"><option value="nearest">Nearest two bones</option><option value="root">Root bone</option></select></label>
              <button type="submit" value="bind">Bind mesh</button>
              <button type="submit" value="unbind">Unbind mesh</button>
              <button type="submit" value="detach">Detach rig</button>
            </form>
          </details>
          <details>
            <summary>Pose and rotation limits</summary>
            <form id="sculpt-rig-pose">
              <label>Pose bone<select name="bone" required></select></label>
              ${point('Rotation (degrees)','rotation')}${point('Pose offset (m)','offset')}${actions('pose')}
              <button type="button" id="sculpt-rig-clear">Clear local pose</button>
            </form>
            <form id="sculpt-rig-limit">
              <label>Limited bone<select name="bone" required></select></label>
              ${point('Minimum angles (degrees)','min',[-180,-180,-180])}${point('Maximum angles (degrees)','max',[180,180,180])}
              ${actions('limit')}
              <button type="button" id="sculpt-rig-remove-limit">Remove limit</button>
            </form>
          </details>
          <details>
            <summary>Inverse kinematics</summary>
            <form id="sculpt-rig-ik">
              <div class="sculpt-rig-fields">
                <label>Saved chain<select name="saved"><option value="">New chain</option></select></label>
                <label>IK ID<input name="id" value="limb" maxlength="64" required></label>
                <label>Upper bone<select name="upper" required></select></label>
                <label>Lower bone<select name="lower" required></select></label>
                <label>Minimum flexion (degrees)<input name="flex_min" type="number" min="0" max="180" step="any" value="0" required></label>
                <label>Maximum flexion (degrees)<input name="flex_max" type="number" min="0" max="180" step="any" value="180" required></label>
              </div>
              ${point('Target (m)','target',[0.5,1.5,0])}${point('Pole (m)','pole',[0,0,1])}
              <label class="sculpt-rig-check"><input name="enabled" type="checkbox" checked>Enable IK</label>${actions('IK chain')}
              <button type="button" id="sculpt-rig-remove-ik">Remove IK chain</button>
            </form>
          </details>
          <details>
            <summary>Skin weights</summary>
            <form id="sculpt-rig-weights">
              <label>Welded vertex ID<input name="vertex" type="number" min="0" step="1" value="0" required></label>
              <button type="button" id="sculpt-rig-vertex">Read vertex weights</button>
              <div id="sculpt-rig-influences" class="sculpt-rig-fields"></div>
              ${actions('weights')}
              <button type="button" id="sculpt-rig-auto">Use automatic weights for vertex</button>
            </form>
          </details>
        </div>
        <section aria-labelledby="sculpt-rig-preview-title">
          <h3 id="sculpt-rig-preview-title">Posed mesh preview</h3>
          <img id="sculpt-rig-proof" alt="Native Sculpt render of the posed mesh" hidden>
          <p id="sculpt-rig-details"></p>
        </section>
      </div>
    </dialog>`
  }

  function note(message = '') { el('status').textContent = message }
  function clearPreview() {
    el('proof').hidden = true
    el('proof').removeAttribute('src')
    el('details').textContent = ''
  }

  function readiness() {
    const ready = Boolean(state && state.revision === doc.revision && !pending)
    for (const name of ['bone','bind','pose','limit','ik','weights']) {
      for (const button of el(name).querySelectorAll('button')) button.disabled = !ready
    }
    if (ready) {
      const bound = Boolean(state.rig.automatic_weights)
      for (const button of el('bone').querySelectorAll('button')) button.disabled = bound
      for (const button of el('weights').querySelectorAll('button')) button.disabled = !bound
      el('bind').querySelector('[value="bind"]').disabled = bound || !state.rig.joints.length
      el('bind').querySelector('[value="unbind"]').disabled = !bound
      const empty = !state.rig.joints.length
      for (const name of ['pose','limit','ik']) {
        for (const button of el(name).querySelectorAll('button')) button.disabled = empty
      }
      el('bind').querySelector('[value="detach"]').disabled = empty
    }
    el('object').disabled = Boolean(pending)
    el('read').disabled = Boolean(pending)
    el('template').disabled = !ready || Boolean(state?.rig.joints.length)
  }

  function options(select,items,empty) {
    const chosen=select.value
    const rows=items.map(item=>new Option(item.bone.name,item.bone.id))
    select.replaceChildren(...(empty ? [new Option(empty,'')] : []), ...rows)
    if (items.some(item=>item.bone.id===chosen)) select.value=chosen
  }

  function numbers(form,prefix) {
    return axes.map(axis=>form.elements[`${prefix}_${axis}`].valueAsNumber)
  }

  function writePoint(form,prefix,values) {
    axes.forEach((axis,i)=>form.elements[`${prefix}_${axis}`].value=values[i])
  }

  function quaternion(angles) {
    const [a,b,c]=angles.map(deg=>deg*Math.PI/360)
    const [sx,sy,sz]=[a,b,c].map(Math.sin), [cx,cy,cz]=[a,b,c].map(Math.cos)
    return [sx*cy*cz-cx*sy*sz,cx*sy*cz+sx*cy*sz,cx*cy*sz-sx*sy*cz,cx*cy*cz+sx*sy*sz]
  }

  function euler([x,y,z,w]) {
    return [Math.atan2(2*(w*x+y*z),1-2*(x*x+y*y)),
      Math.asin(Math.max(-1,Math.min(1,2*(w*y-z*x)))),
      Math.atan2(2*(w*z+x*y),1-2*(y*y+z*z))].map(angle=>Number((angle*180/Math.PI).toPrecision(8)))
  }

  function showBone(joint) {
    if (!joint) return
    const {bone,pose,limit}=joint
    const fields=el('bone').elements
    fields.id.value=bone.id
    fields.label.value=bone.name
    fields.parent.value=bone.parent ?? ''
    fields.bone_length.value=bone.length
    writePoint(el('bone'),'rest',bone.rest.translation)
    el('pose').elements.bone.value=bone.id
    writePoint(el('pose'),'rotation',euler(pose.rotation_xyzw))
    writePoint(el('pose'),'offset',pose.translation)
    el('limit').elements.bone.value=bone.id
    writePoint(el('limit'),'min',limit?.minimum_degrees ?? [-180,-180,-180])
    writePoint(el('limit'),'max',limit?.maximum_degrees ?? [180,180,180])
  }

  function pointText(values) {return values.map(value=>Number(value.toPrecision(4))).join(', ')}

  function summary(rig) {
    const lines = [`Rest bounds ${pointText(rig.rest_bounds.min)} to ${pointText(rig.rest_bounds.max)} m.`,
      `Posed bounds ${pointText(rig.posed_bounds.min)} to ${pointText(rig.posed_bounds.max)} m.`]
    lines.push(...rig.ik.map(item=>`${item.id}: ${item.reached ? 'Target reached' : 'Target beyond its allowed reach'}.`))
    el('details').textContent=lines.join(' ')
  }

  function render() {
    if (!state) return
    const rig=state.rig, joints=rig.joints
    const list=el('joints')
    list.replaceChildren()
    for (const joint of joints) {
      const item=make('li'), button=make('button',`${joint.bone.name} (${joint.bone.id})`)
      button.type='button'
      button.onclick=()=>showBone(joint)
      item.append(button,make('span',joint.bone.parent ? ` Parent ${joint.bone.parent}` : ' Root'))
      list.append(item)
    }
    if (!joints.length) list.append(make('li','No saved bones.'))
    options(el('bone').elements.parent,joints,'No parent')
    options(el('pose').elements.bone,joints)
    options(el('limit').elements.bone,joints)
    options(el('ik').elements.upper,joints)
    options(el('ik').elements.lower,joints)
    const saved=el('ik').elements.saved
    const prior=saved.value
    saved.replaceChildren(new Option('New chain',''),...rig.constraints.map(item=>new Option(item.id,item.id)))
    if (rig.constraints.some(item=>item.id===prior)) saved.value=prior
    if (rig.automatic_weights) el('weights').elements.vertex.max=rig.vertex_count-1
    weightRows(rig.vertices[0]?.weights ?? [])
    summary(rig)
    readiness()
  }

  function weightRows(weights) {
    const parent=el('influences')
    parent.replaceChildren()
    for(let i=0;i<4;i++){
      const row=make('div'), label=make('label',`Influence ${i+1}`), number=make('label','Weight')
      const bone=make('select'), weight=make('input')
      bone.name=`bone_${i}`
      options(bone,state.rig.joints,'None')
      bone.value=weights[i]?.bone ?? ''
      Object.assign(weight,{name:`weight_${i}`, type:'number',min:0,max:1,step:'any',value:weights[i]?.weight ?? 0,required:true})
      label.append(bone)
      number.append(weight)
      row.append(label,number)
      parent.append(row)
    }
  }

  async function fetchRig(body,revision,done) {
    if (!session || pending) return
    const origin=session, controller=new AbortController()
    pending=controller
    readiness()
    try {
      const response=await fetch(`${origin.prefix}/sculpt-rig?revision=${revision}`,{
        method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify(body),signal:controller.signal,
      })
      if(response.status===409) await reloadState()
      const data=await jsonReply(response)
      if(session===origin && pending===controller) await done(data)
    }catch(error){if(session===origin && pending===controller) note(error.message)}
    finally {if(pending===controller){pending=null;readiness()}}
  }

  function read(vertices=[]) {
    clearPreview()
    const selected=el('object').value
    if(!selected)return
    const revision=doc.revision
    fetchRig({action:'read',object:selected,vertices},revision,data=>{
      if(data.revision!==doc.revision)return
      state=data
      render()
      note(vertices.length ? `Read weights for vertex ${vertices[0]}.` : `Rig at revision ${data.revision}.`)
    })
  }

  function update(operation,action='apply') {
    if(!state || state.revision!==doc.revision)return
    clearPreview()
    const edit={object:state.rig.object,expected_asset:state.rig.asset,operations:Array.isArray(operation)?operation:[operation]}
    const origin=session
    fetchRig({action,edit},state.revision,async data=>{
      if(action==='preview'){
        if(data.revision!==doc.revision)return
        el('proof').src=`data:image/png;base64,${data.png}`
        el('proof').hidden=false
        summary(data.rig)
        note('Posed mesh preview ready.')
        return
      }
      await reloadState()
      if(session!==origin)return
      state=data
      render()
      note('Rig edit saved.')
    })
  }

  function mount(){
    el('open').addEventListener('click',()=>{
      session={prefix:projectPrefix}
      state=null
      clearPreview()
      note()
      const select=el('object')
      select.replaceChildren(...objects().map(item=>new Option(item.name,item.id)))
      select.value=doc.sculpt_scene?.active ?? 'object'
      el('dialog').showModal()
      read()
    })
    el('dialog').addEventListener('close',()=>{
      pending?.abort()
      pending=null
      session=null
    })
    el('read').onclick=()=>read()
    el('object').onchange=()=>read()
    el('template').onclick=()=>{
      const {min,max}=state.rig.rest_bounds
      const length=Math.max((max[1]-min[1])/2,0.001)
      const translation=[(min[0]+max[0])/2,min[1],(min[2]+max[2])/2]
      const rest=translation=>({translation,rotation_xyzw:[0,0,0,1],scale:[1,1,1]})
      update([
        {action:'set_bone',bone:{id:'upper',name:'Upper',length,rest:rest(translation)}},
        {action:'set_bone',bone:{id:'lower',name:'Lower',parent:'upper',length,rest:rest([0,length,0])}},
        {action:'bind',automatic:{kind:'nearest'}},
      ])
    }
    const on = (name,operation) => el(name).addEventListener('submit',event=>{
      event.preventDefault()
      const form=event.currentTarget
      update(operation(form.elements,form),event.submitter?.value ?? 'apply')
    })
    on('bone',(fields,form)=>{
      const existing=state.rig.joints.find(item=>item.bone.id===fields.id.value)?.bone
      return {action:'set_bone',bone:{id:fields.id.value,name:fields.label.value,parent:fields.parent.value || null,
        length:fields.bone_length.valueAsNumber,rest:{translation:numbers(form,'rest'),
          rotation_xyzw:existing?.rest.rotation_xyzw ?? [0,0,0,1],scale:[1,1,1]}}}
    })
    el('remove-bone').onclick=()=>update({action:'remove_bone',bone:el('bone').elements.id.value})
    el('bind').addEventListener('submit',event=>{
      event.preventDefault()
      const action=event.submitter?.value ?? 'bind'
      const kind=event.currentTarget.elements.automatic.value
      update(action==='bind' ? {action,automatic:kind==='root' ?
        {kind,bone:state.rig.joints.find(item=>!item.bone.parent)?.bone.id} : {kind}} : {action})
    })
    on('pose',(fields,form)=>({action:'set_pose',bone:fields.bone.value,pose:{
      translation:numbers(form,'offset'),rotation_xyzw:quaternion(numbers(form,'rotation')),scale:[1,1,1],
    }}))
    el('pose').elements.bone.onchange=event=>showBone(state.rig.joints.find(item=>item.bone.id===event.target.value))
    el('limit').elements.bone.onchange=event=>showBone(state.rig.joints.find(item=>item.bone.id===event.target.value))
    el('clear').onclick=()=>update({action:'clear_pose'})
    on('limit',(fields,form)=>({action:'set_limit',bone:fields.bone.value,limit:{
      minimum_degrees:numbers(form,'min'),maximum_degrees:numbers(form,'max'),
    }}))
    el('remove-limit').onclick=()=>update({action:'set_limit',bone:el('limit').elements.bone.value,limit:null})
    on('ik',(fields,form)=>({action:'set_ik',constraint:{
      id:fields.id.value,upper:fields.upper.value,lower:fields.lower.value,
      target:numbers(form,'target'),pole:numbers(form,'pole'),enabled:fields.enabled.checked,
      flexion_degrees:[fields.flex_min.valueAsNumber,fields.flex_max.valueAsNumber],
    }}))
    el('ik').elements.saved.onchange=event=>{
      const found=state.rig.constraints.find(item=>item.id===event.target.value)
      if(!found)return
      const form=el('ik'), fields=form.elements
      fields.id.value=found.id
      fields.upper.value=found.upper
      fields.lower.value=found.lower
      fields.enabled.checked=found.enabled
      const [min,max]=found.flexion_degrees ?? [0,180]
      fields.flex_min.value=min
      fields.flex_max.value=max
      writePoint(form,'target',found.target)
      writePoint(form,'pole',found.pole)
    }
    el('remove-ik').onclick=()=>update({action:'remove_ik',id:el('ik').elements.id.value})
    const vertex=()=>el('weights').elements.vertex.valueAsNumber
    el('vertex').onclick=()=>{if(Number.isSafeInteger(vertex()))read([vertex()])}
    el('auto').onclick=()=>update({action:'set_weights',rows:[{vertex:vertex(),influences:[]}]})
    on('weights',fields=>({action:'set_weights',rows:[{vertex:vertex(),
      influences:Array.from({length:4},(_,index)=>({
        bone:fields[`bone_${index}`].value,weight:fields[`weight_${index}`].valueAsNumber,
      })).filter(row=>row.bone && row.weight>0)}]}))
  }

  function sync(){
    el('open').disabled=!objects().length
    if(!session)return
    if(mode!=='sculpt'||projectPrefix!==session.prefix){el('dialog').close();return}
    if(state && state.revision!==doc.revision){clearPreview();note('Project changed. Read the saved rig before continuing.')}
    readiness()
  }
  return {markup,mount,sync}
})()
