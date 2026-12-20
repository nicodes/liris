/* global $, apply, doc, jsonReply, projectPrefix, reloadState, SculptAnimationStudio */
const SculptPhysicsStudio = (() => {
  const get = id => $('#sculpt-physics-' + id)
  let syncRevision, run = null
  const ids = () => doc.sculpt_scene?.objects || (doc.sculpt ? [{id:'object',name:'Mesh'}] : [])
  const defaults = () => ({gravity:[0,-9.81,0],substeps:4,end_frame:Math.min(doc.timeline?.frames ?? 48,48),bodies:{},cloths:{},colliders:[]})
  const current = () => structuredClone(doc.sculpt_physics?.settings || defaults())
  const message = text => { get('status').textContent=text || '' }

  function markup() {
    return `<section id="sculpt-physics-dialog" class="sculpt-camera-panel" popover role="dialog" aria-labelledby="sculpt-physics-title">
      <header class="sculpt-scene-heading"><h2 id="sculpt-physics-title">Sculpt physics</h2>
      <button type="button" popovertarget="sculpt-physics-dialog" popovertargetaction="hide">Close</button></header>
      <p id="sculpt-physics-timeline" hidden>Set a timeline in Animation to bake physics.</p>
      <p id="sculpt-physics-status" role="status"></p>
      <section id="sculpt-physics-controls" hidden>
        <form id="sculpt-physics-world">
          <fieldset><legend>Gravity (m/s²)</legend><div class="sculpt-scene-coordinates">
          <label>X<input name="gx" aria-label="Gravity X" type="number" step="any" required></label>
          <label>Y<input name="gy" aria-label="Gravity Y" type="number" step="any" required></label>
          <label>Z<input name="gz" aria-label="Gravity Z" type="number" step="any" required></label>
          </div></fieldset>
          <label>Substeps per frame<input name="substeps" type="number" min="1" max="16" step="1" required></label>
          <label>End frame (exclusive)<input name="end" type="number" min="1" max="240" step="1" required></label>
          <button type="submit">Save physics settings</button>
        </form>
        <form id="sculpt-physics-actor">
          <label>Scene object<select name="object"></select></label>
          <label>Physics role<select name="role">
            <option value="sphere">Rigid sphere</option><option value="box">Rigid box</option>
            <option value="cloth">Cloth</option><option value="collider">Static box collider</option>
            <option value="none">Remove from simulation</option>
          </select></label>
          <div id="sculpt-physics-rigid" class="sculpt-scene-coordinates">
            <label>Mass<input name="mass" type="number" min="0.0001" max="100000" step="any" value="1"></label>
            <label>Bounce<input name="bounce" type="number" min="0" max="1" step="any" value="0.2"></label>
            <label>Friction<input name="friction" type="number" min="0" max="1" step="any" value="0.3"></label>
          </div>
          <fieldset id="sculpt-physics-velocity"><legend>Initial velocity (m/s)</legend><div class="sculpt-scene-coordinates">
            <label>X<input name="vx" aria-label="Velocity X" type="number" step="any" value="0"></label>
            <label>Y<input name="vy" aria-label="Velocity Y" type="number" step="any" value="0"></label>
            <label>Z<input name="vz" aria-label="Velocity Z" type="number" step="any" value="0"></label>
          </div></fieldset>
          <div id="sculpt-physics-cloth" hidden>
            <label>Pinned vertex indices<input name="pins" placeholder="0, 8, 16"></label>
            <label>Stiffness<input name="stiffness" type="number" min="0" max="1" step="any" value="0.8"></label>
            <label>Damping<input name="damping" type="number" min="0" max="1" step="any" value="0.1"></label>
          </div>
          <button type="submit">Save object role</button>
        </form>
        <form id="sculpt-physics-floor">
          <label>Ground height (m)<input name="height" type="number" step="any" value="0" required></label>
          <div class="sculpt-camera-actions">
            <button type="submit">Set ground plane</button><button id="sculpt-physics-remove-floor" type="button">Remove ground plane</button>
          </div>
        </form>
        <div class="sculpt-camera-actions">
          <button id="sculpt-physics-bake" type="button">Bake physics</button>
          <button id="sculpt-physics-cancel" type="button" disabled>Cancel bake</button>
          <button id="sculpt-physics-clear" type="button">Clear physics</button>
        </div>
        <progress id="sculpt-physics-progress" aria-label="Physics bake progress" hidden></progress>
        <label>Preview baked frame<input id="sculpt-physics-frame" type="number" min="0" step="1" value="0"></label>
        <button id="sculpt-physics-preview" type="button">Preview physics</button>
      </section>
    </section>`
  }

  function roleFields() {
    const selection=get('actor').elements.role.value
    const rigid=['sphere','box'].includes(selection)
    get('rigid').hidden=get('velocity').hidden=!rigid
    get('cloth').hidden=selection!=='cloth'
  }

  function actor() {
    const config=current(), fields=get('actor').elements, id=fields.object.value
    const body=config.bodies[id], cloth=config.cloths[id]
    fields.role.value=body?.shape || (cloth?'cloth':config.colliders.some(item=>item.object===id)?'collider':'sphere')
    fields.mass.value=body?.mass ?? 1
    fields.bounce.value=body?.restitution ?? .2
    fields.friction.value=body?.friction ?? .3
    const velocity=body?.initial_velocity ?? [0,0,0]
    for(const [axis,index] of [['vx',0],['vy',1],['vz',2]]) fields[axis].value=velocity[index]
    fields.pins.value=cloth?.pin_vertices.join(', ') || ''
    fields.stiffness.value=cloth?.stiffness ?? .8
    fields.damping.value=cloth?.damping ?? .1
    roleFields()
  }

  function refresh() {
    get('timeline').hidden=Boolean(doc.timeline)
    get('controls').hidden=!doc.timeline
    const previous=get('actor').elements.object.value
    const available=ids()
    const select=get('actor').elements.object
    select.replaceChildren(...available.map(item=>new Option(item.name,item.id)))
    if(available.some(item=>item.id===previous)) select.value=previous
    const status=doc.sculpt_physics, config=current()
    const world=get('world').elements
    ;[world.gx.value,world.gy.value,world.gz.value]=config.gravity
    world.substeps.value=config.substeps
    world.end.value=config.end_frame
    world.end.max=Math.min(doc.timeline?.frames ?? 240,240)
    const floor=config.colliders.find(item=>item.id==='studio-ground')
    get('floor').elements.height.value=floor?.offset ?? 0
    get('remove-floor').disabled=!floor
    get('bake').disabled=!status?.settings || Boolean(run)
    get('clear').disabled=!status?.settings || Boolean(run)
    get('preview').disabled=status?.state!=='ready'
    get('frame').max=Math.max(0,(status?.baked_frames ?? 1)-1)
    if(!run){
      message(status?.state==='ready'?`${status.baked_frames} baked frames.`:status?.state==='stale'?
        `Stale bake. ${status.stale_reason}`:status?.state==='unbaked'?'Bake the simulation to preview it.':'')
    }
    actor()
  }

  function sync() {
    if(syncRevision===doc.revision) return
    syncRevision=doc.revision
    refresh()
  }

  async function save(settings) {
    if(run) return
    if(settings && !Object.keys(settings.bodies).length && !Object.keys(settings.cloths).length) {
      message('Add a rigid body or cloth object before saving the simulation.')
      return
    }
    if(await apply([{op:'sculpt_physics',settings}],doc.revision,message)) message(settings?'Physics settings saved.':'Physics cleared.')
  }

  function worldSettings(config) {
    const fields=get('world').elements
    config.gravity=['gx','gy','gz'].map(axis=>fields[axis].valueAsNumber)
    config.substeps=fields.substeps.valueAsNumber
    config.end_frame=fields.end.valueAsNumber
    return config
  }

  async function bake() {
    if(run) return
    const controller=new AbortController()
    run=controller
    const revision=doc.revision
    const url=projectPrefix+'/sculpt-physics?revision='+revision
    const progress=get('progress')
    progress.hidden=false
    progress.removeAttribute('value')
    get('bake').disabled=true
    get('cancel').disabled=false
    message('Baking physics…')
    let polling=false
    const timer=setInterval(async()=>{
      if(controller.signal.aborted || polling) return
      polling=true
      try {
        const state=await jsonReply(await fetch(url,{signal:controller.signal,cache:'no-store'}))
        if(state.progress?.total && run===controller) {
          progress.max=state.progress.total
          progress.value=state.progress.completed
          message(`${progress.value} of ${progress.max} frames baked.`)
        }
      }catch{}finally{polling=false}
    },300)
    let outcome
    try {
      const result=await jsonReply(await fetch(url,{method:'POST',headers:{'Content-Type':'application/json'},
        signal:controller.signal,body:'{}'}))
      await reloadState()
      outcome=`${result.physics.baked_frames} baked frames.`
    } catch (error) {
      outcome=controller.signal.aborted?'Bake cancelled. Previous frames retained.':error.message
    } finally {
      clearInterval(timer)
      run=null
      get('cancel').disabled=true
      progress.hidden=true
      refresh()
      message(outcome)
    }
  }

  function setup() {
    get('dialog').addEventListener('toggle',event=>{if(event.newState==='open')refresh()})
    get('world').addEventListener('submit',event=>{
      event.preventDefault();event.stopPropagation()
      save(worldSettings(current()))
    })
    get('actor').elements.object.addEventListener('change',actor)
    get('actor').elements.role.addEventListener('change',roleFields)
    get('actor').addEventListener('submit',event=>{
      event.preventDefault();event.stopPropagation()
      const fields=event.target.elements, id=fields.object.value, role=fields.role.value
      if(!id) return
      const config=worldSettings(current())
      delete config.bodies[id]
      delete config.cloths[id]
      config.colliders=config.colliders.filter(item=>item.object!==id)
      if(role==='sphere'||role==='box') config.bodies[id]={shape:role,mass:fields.mass.valueAsNumber,
        restitution:fields.bounce.valueAsNumber,friction:fields.friction.valueAsNumber,
        initial_velocity:['vx','vy','vz'].map(axis=>fields[axis].valueAsNumber)}
      if(role==='cloth') {
        const pins=fields.pins.value.trim()
        if(pins && !/^\d+(\s*,\s*\d+)*$/.test(pins)) {message('Enter comma-separated zero-based vertex indices.');return}
        config.cloths[id]={pin_vertices:pins?pins.split(',').map(Number):[],
          stiffness:fields.stiffness.valueAsNumber,damping:fields.damping.valueAsNumber}
      }
      if(role==='collider') config.colliders.push({kind:'box',id:'collider-'+crypto.randomUUID(),object:id})
      save(config)
    })
    get('floor').addEventListener('submit',event=>{
      event.preventDefault();event.stopPropagation()
      const config=current(), offset=event.target.elements.height.valueAsNumber
      config.colliders=config.colliders.filter(item=>item.id!=='studio-ground')
      config.colliders.push({kind:'plane',id:'studio-ground',normal:[0,1,0],offset})
      save(config)
    })
    get('remove-floor').addEventListener('click',()=>{
      const config=current()
      config.colliders=config.colliders.filter(item=>item.id!=='studio-ground')
      save(config)
    })
    get('clear').addEventListener('click',()=>save(null))
    get('bake').addEventListener('click',bake)
    get('cancel').addEventListener('click',()=>run?.abort())
    get('preview').addEventListener('click',()=>{
      const frame=get('frame').valueAsNumber
      if(!Number.isInteger(frame)||frame<0||frame>=doc.sculpt_physics.baked_frames){
        message('Choose a frame inside the baked range.')
        return
      }
      SculptAnimationStudio.previewFrame(frame)
      get('dialog').hidePopover()
    })
  }
  return {markup,setup,sync}
})()
