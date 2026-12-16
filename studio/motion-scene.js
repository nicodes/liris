/* global $, doc, mode, videoFrame, projectPrefix, busy, playback, apply, request, reloadState, focusControl, stopVideo, seekVideo, activeBoard, draw, svgEl, escape, itemLocked, say */
const MotionStudio = (() => {
  const el = suffix => $('#motion-scene-' + suffix)
  const enabled = () => mode === 'video' && Boolean(doc?.timeline)
  const stale = () => session?.revision !== doc.revision
  const names = {mask:'Layer mask',matte:'Track matte',depth:'Layer depth',camera:'Stage camera',light:'Ambient light'}
  const matteModes = {alpha:'Alpha',alpha_inverted:'Alpha inverted',luma:'Luma',luma_inverted:'Luma inverted'}
  const layerChannels = new Set(['mask','matte','depth'])
  const marks = {linear:'Linear',hold:'Hold'}
  let session, view, nextView, pending

  function candidates() {
    const grouped = new Set((doc.groups || []).flatMap(group=>group.members))
    const multicam = new Set([doc.multicam?.id,...(doc.multicam?.angles || []).map(angle=>angle.id)])
    return doc.layers.filter(layer=>!grouped.has(layer.id) && !multicam.has(layer.id) && !layer.instance)
  }

  function option(value, title, chosen='') {
    return `<option value="${escape(value)}" ${value===chosen?'selected':''}>${escape(title)}</option>`
  }

  function number(label, name, value, options='') {
    return `<label>${label}<input name="${name}" type="number" step="any" value="${value}" ${options} required></label>`
  }

  function hex(color) {
    return '#' + color.map(channel=>Math.round(channel*255).toString(16).padStart(2,'0')).join('')
  }

  function report(message) {el('error').textContent=message || ''}

  function fields(channel, value, interpolation) {
    const ease = `<label>Interpolation<select name="interpolation">${Object.entries(marks).map(([id,title])=>option(id,title,interpolation)).join('')}</select></label>`
    if (channel === 'matte') {
      const sources = candidates().filter(layer=>layer.id!==session.layer)
      return `<label>Matte source<select name="source">${option('','No matte',value?.source)}
        ${sources.map(layer=>option(layer.id,layer.name||layer.id,value?.source)).join('')}</select></label>
        <label>Matte mode<select name="mode">${Object.entries(matteModes).map(([id,title])=>option(id,title,value?.mode)).join('')}</select></label>
        <small>The source shapes the target's transparency. It is hidden from the rendered picture while linked.</small>`
    }
    if (channel==='mask') {
      return `<div class="motion-scene-fields">
        ${number('Left (px)','x',value.x)}
        ${number('Top (px)','y',value.y)}
        ${number('Width (px)','width',value.width,'min="0" max="16384"')}
        ${number('Height (px)','height',value.height,'min="0" max="16384"')}
        ${number('Opacity (%)','opacity',value.opacity*100,'min="0" max="100"')}
        </div>${ease}`
    }
    if (channel==='depth') return number('Depth (px)','z',value) + ease +
      '<small>Layers with depth keys follow the stage camera and ambient light.</small>'
    if (channel==='camera') {
      return `<div class="motion-scene-fields">
        ${number('Center X (px)','x',value.x)}
        ${number('Center Y (px)','y',value.y)}
        ${number('Zoom (px)','zoom',value.zoom,'min="1" max="8192"')}
        ${number('Distance (px)','distance',value.distance,'min="1" max="8192"')}
        </div>${ease}`
    }
    return `<div class="motion-scene-fields">
      ${number('Intensity (%)','intensity',value.intensity*100,'min="0" max="400"')}
      <label>Light color<input name="color" type="color" value="${hex(value.color)}"></label>
      </div>${ease}`
  }

  function controlValue(channel, picture) {
    const sample = session.sample
    const board = activeBoard()
    if (channel==='mask') return sample?.layers?.[picture.id]?.mask ||
      {x:0,y:0,width:picture.width,height:picture.height,opacity:1}
    if (channel==='depth') return sample?.layers?.[picture.id]?.depth ?? 0
    const distance=Math.min(8192,Math.max(1,board.height))
    if (channel==='camera') return sample?.camera ||
      {x:board.x+board.width/2,y:board.y+board.height/2,zoom:distance,distance}
    if (channel==='light') return sample?.light || {intensity:1,color:[1,1,1]}
    return doc.motion_scene?.layers?.[picture.id]?.matte
  }

  function render() {
    if (!session) return
    const focused = el('fields').contains(document.activeElement) ? document.activeElement.name : ''
    const options=candidates()
    if (!options.some(layer=>layer.id===session.layer)) session.layer=options[0]?.id || ''
    el('layer').innerHTML=options.map(layer=>option(layer.id,layer.name||layer.id,session.layer)).join('')
    const channel=session.channel
    const picture=options.find(layer=>layer.id===session.layer)
    const keys=layerChannels.has(channel) ? doc.motion_scene?.layers?.[session.layer]?.[channel]
      : doc.motion_scene?.[channel]
    const key=Array.isArray(keys) && keys.find(item=>item.frame===videoFrame)
    const layerNeeded=layerChannels.has(channel)
    el('layer-label').hidden=!layerNeeded
    el('fields').innerHTML=!picture && layerNeeded ? '<p>Place or create a top-level picture layer first.</p>'
      : fields(channel,controlValue(channel,picture),key?.interpolation || 'linear')
    el('key-list').innerHTML=Array.isArray(keys) ? keys.map(item=>`<li><button type="button"
      data-motion-seek="${item.frame}" aria-current="${item.frame===videoFrame?'true':'false'}">
      Frame ${item.frame}</button><span>${marks[item.interpolation] || 'Linear'}</span></li>`).join('') : ''
    el('key-list').parentElement.hidden=!el('key-list').children.length
    el('remove-key').hidden=!key
    el('save').textContent=channel==='matte'?'Save matte':'Save key'
    el('save').disabled=layerNeeded && (!picture || itemLocked(picture))
    el('frame').value=videoFrame
    el('frame').max=doc.timeline.frames-1
    for (const [name,value] of Object.entries(session.draft)) {
      const field=el('form').elements[name]
      if (field) field.value=value
    }
    sync()
    if (focused) focusControl(el('form').elements[focused])
  }

  function sync() {
    const button=el('open')
    if (button) button.hidden=!enabled()
    if (!session || !el('dialog').open) return
    if (!enabled()) {el('dialog').close();return}
    const readonly=stale()
    el('controls').disabled=readonly || session.working || busy
    el('review').hidden=!readonly
    el('review').disabled=session.working
    el('status').textContent=readonly ? `Project changed to revision ${doc.revision}. Review before editing.` : session.message || ''
  }

  async function readSample() {
    const current=session
    if (!current || stale()) return
    const serial=++current.read
    const frame=videoFrame
    try {
      const target=projectPrefix+'/motion?'+new URLSearchParams({revision:current.revision,frame})
      const result=await request(target)
      if (session!==current || current.read!==serial || stale()) return
      current.sample=result.motion.sample
      render()
    } catch (error) {
      if (session===current && current.read===serial) report(error.message)
    }
  }

  async function save(change) {
    if (!session || stale() || busy || session.working) return
    const current=session
    current.working=true
    current.message=''
    report('')
    sync()
    try {
      if (await apply([{op:'edit_motion',edit:change}],current.revision,report) && session===current) {
        current.revision=doc.revision
        current.draft={}
        current.message='Motion edit saved.'
        await readSample()
      }
    } finally {
      current.working=false
      sync()
    }
  }

  async function review() {
    if (!session) return
    const editedLayer=session.layer
    try {
      await reloadState()
      if (!session) return
      session.revision=doc.revision
      session.message=`Reviewed revision ${doc.revision}. The pending controls are ready to apply.`
      report('')
      if (editedLayer && layerChannels.has(session.channel) && !candidates().some(layer=>layer.id===editedLayer)) {
        session.draft={}
        session.message=`Reviewed revision ${doc.revision}. The edited layer is unavailable. Choose a picture layer.`
      }
      await readSample()
    } catch (error) {
      report(error.message)
    }
    sync()
  }

  function submit(event) {
    event.preventDefault()
    const channel=session.channel
    const f=event.currentTarget.elements
    if (!event.currentTarget.reportValidity()) return
    if (channel==='matte') {
      return save({kind:'set_matte',layer:session.layer,matte:f.source.value ? {source:f.source.value,mode:f.mode.value} : null})
    }
    const read=(...keys)=>Object.fromEntries(keys.map(key=>[key,f[key].valueAsNumber]))
    const values={
      mask:()=>({...read('x','y','width','height'),opacity:f.opacity.valueAsNumber/100}),
      depth:()=>f.z.valueAsNumber,
      camera:()=>read('x','y','zoom','distance'),
      light:()=>({intensity:f.intensity.valueAsNumber/100,color:f.color.value.slice(1).match(/../g).map(byte=>parseInt(byte,16)/255)}),
    }
    return save({kind:`set_${channel}_key`,...(layerChannels.has(channel)?{layer:session.layer}:{}),
      key:{frame:videoFrame,value:values[channel](),interpolation:f.interpolation.value}})
  }

  function chooseFrame(frame) {
    if (!Number.isFinite(frame)) return
    seekVideo(frame)
    session.draft={}
    session.sample=null
    report('')
    render()
    void readSample()
  }

  function open() {
    if (!enabled() || busy || el('dialog').open) return
    stopVideo()
    session={revision:doc.revision,channel:'mask',layer:doc.selection,read:0,draft:{},sample:null}
    el('channel').value=session.channel
    report('')
    el('dialog').showModal()
    render()
    void readSample()
  }

  function bind() {
    document.body.insertAdjacentHTML('beforeend',`<dialog id="motion-scene-dialog" aria-labelledby="motion-scene-title">
      <header><h2 id="motion-scene-title">Motion effects</h2><button type="button" id="motion-scene-close">Close</button></header>
      <p id="motion-scene-status" role="status"></p>
      <button id="motion-scene-review" type="button" hidden>Review latest</button>
      <p id="motion-scene-error" role="alert"></p>
      <fieldset id="motion-scene-controls">
        <div class="motion-scene-fields">
          <label>Control<select id="motion-scene-channel">${Object.entries(names).map(([id,title])=>option(id,title)).join('')}</select></label>
          <label id="motion-scene-layer-label">Picture layer<select id="motion-scene-layer"></select></label>
          <label>Timeline frame<input id="motion-scene-frame" type="number" min="0" step="1"></label>
        </div>
        <details open><summary>Saved keys</summary><ul id="motion-scene-key-list"></ul></details>
        <form id="motion-scene-form">
          <div id="motion-scene-fields"></div>
          <div class="motion-scene-actions">
            <button type="submit" id="motion-scene-save" class="cta">Save key</button>
            <button type="button" id="motion-scene-remove-key" hidden>Remove key at this frame</button>
          </div>
        </form>
      </fieldset>
    </dialog>`)
    el('open').addEventListener('click', open)
    el('review').addEventListener('click',review)
    el('close').addEventListener('click',()=>{if(!session?.working) el('dialog').close()})
    el('dialog').addEventListener('cancel',event=>{if(session?.working)event.preventDefault()})
    el('dialog').addEventListener('close',()=>{session=null;focusControl(el('open'))})
    el('frame').addEventListener('change',event=>chooseFrame(event.target.valueAsNumber))
    el('key-list').addEventListener('click',event=>{
      const button=event.target.closest('button[data-motion-seek]')
      if (button) chooseFrame(Number(button.dataset.motionSeek))
    })
    el('layer').addEventListener('change',event=>{session.layer=event.target.value;session.draft={};render()})
    el('channel').addEventListener('change',event=>{session.channel=event.target.value;session.draft={};render()})
    el('form').addEventListener('submit',submit)
    el('form').addEventListener('input',event=>{if(event.target.name)session.draft[event.target.name]=event.target.value})
    el('remove-key').addEventListener('click',()=>{
      const channel=session.channel
      void save({kind:'remove_key',channel,frame:videoFrame,...(layerChannels.has(channel)?{layer:session.layer}:{})})
    })
  }

  async function loadView() {
    if (pending || !nextView) return
    const shot=nextView
    pending=shot
    let url
    try {
      const response=await fetch(shot.href)
      if (!response.ok) throw Error('Motion frame request failed.')
      url=URL.createObjectURL(await response.blob())
      const image=new Image()
      image.src=url
      await image.decode()
      if (!nextView || shot.prefix!==nextView.prefix || shot.revision!==nextView.revision) return
      if (view) URL.revokeObjectURL(view.url)
      view={...shot,url}
      url=null
      if (enabled() && (doc.motion_scene || doc.expressions)) draw()
    } catch {
      if (nextView===shot && !playback) say('Could not load the motion preview.',true)
    } finally {
      if (url) URL.revokeObjectURL(url)
      pending=null
      if (nextView && nextView!==shot) void loadView()
    }
  }

  function paint(art,board) {
    if (!enabled() || !(doc.motion_scene || doc.expressions)) {
      if (view) URL.revokeObjectURL(view.url)
      nextView=view=null
      return false
    }
    const href=projectPrefix+'/motion.png?'+new URLSearchParams({revision:doc.revision,frame:videoFrame})
    if (nextView?.href!==href) {
      nextView={href,revision:doc.revision,prefix:projectPrefix,frame:videoFrame}
      void loadView()
    }
    const current=view?.prefix===projectPrefix && view?.revision===doc.revision ? view : null
    const frame=current ? svgEl('image',{
      href:current.url,x:board.x,y:board.y,width:board.width,height:board.height,
      preserveAspectRatio:'none','data-motion-frame':current.frame,
    }) : null
    art.replaceChildren(...(frame?[frame]:[]))
    return true
  }

  return {bind,sync,paint}
})()
