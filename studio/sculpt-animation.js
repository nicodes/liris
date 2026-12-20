/* global $, apply, doc, sculptCameraPose, sculptDraft, syncSculptStage */
const SculptAnimationStudio = (() => {
  const get = id => $('#sculpt-animation-' + id)
  let sampled = null, camera = '', revision, saving = false
  const axes = ['x','y','z']
  const componentFields = (group,label,values) => `<div class="sculpt-scene-coordinates">${values.map((value,i) =>
    `<label>${[...axes,'w'][i].toUpperCase()}<input aria-label="${label} ${[...axes,'w'][i].toUpperCase()}" name="${group}${i}" type="number" step="any" value="${value}" required></label>`).join('')}</div>`
  const trackOptions = '<option value="linear">Linear</option><option value="hold">Hold</option>'

  function markup() {
    return `<section id="sculpt-animation-dialog" class="sculpt-camera-panel" popover role="dialog" aria-labelledby="sculpt-animation-title">
      <header class="sculpt-scene-heading"><h2 id="sculpt-animation-title">Sculpt animation</h2>
      <button type="button" popovertarget="sculpt-animation-dialog" popovertargetaction="hide">Close</button></header>
      <form id="sculpt-animation-timeline">
        <label>Frame rate<input name="fps" value="24" required></label>
        <label>Frame count<input name="frames" type="number" min="1" max="1000000" step="1" value="48" required></label>
        <button type="submit">Save timeline</button>
      </form>
      <section id="sculpt-animation-tracks" hidden>
        <label>Keyframe<input id="sculpt-animation-frame" type="number" min="0" step="1" value="0"></label>
        <button type="button" id="sculpt-animation-preview">Preview frame</button>
        <form id="sculpt-animation-object">
          <h3>Object transform</h3>
          <label>Object<select name="object"></select></label>
          <fieldset><legend>Local translation (m)</legend>${componentFields('position','Translation',[0,0,0])}</fieldset>
          <fieldset><legend>Local rotation (XYZW)</legend>${componentFields('rotation','Quaternion',[0,0,0,1])}</fieldset>
          <fieldset><legend>Local scale</legend>${componentFields('scale','Scale',[1,1,1])}</fieldset>
          <label>Object interpolation<select name="interpolation">${trackOptions}</select></label>
          <div class="sculpt-camera-actions">
            <button type="submit">Set object key</button>
            <button type="button" id="sculpt-animation-remove-object">Remove object key</button>
          </div>
        </form>
        <form id="sculpt-animation-camera">
          <h3>Saved camera</h3>
          <label>Camera to key<select name="camera"></select></label>
          <label>Camera interpolation<select name="interpolation">${trackOptions}</select></label>
          <div class="sculpt-camera-actions">
            <button type="submit">Key viewport camera</button>
            <button type="button" id="sculpt-animation-remove-camera">Remove camera key</button>
          </div>
        </form>
        <label>Preview camera<select id="sculpt-animation-view-camera"></select></label>
      </section>
      <p id="sculpt-animation-status" role="status"></p>
    </section>`
  }

  function transport() {
    return `<div id="sculpt-animation-transport" hidden>
      <label for="sculpt-animation-scrub">Frame</label>
      <input id="sculpt-animation-scrub" type="range" min="0" max="1" step="1" value="0">
      <output id="sculpt-animation-time"></output>
      <button id="sculpt-animation-base" type="button">Base pose</button>
    </div>`
  }

  const frame = () => get('frame').valueAsNumber
  const notice = message => { get('status').textContent = message || '' }
  const timeline = () => doc.timeline
  const scene = () => doc.sculpt_scene || (doc.sculpt ? {
    active:'object',objects:[{id:'object',name:'Mesh',local:[[1,0,0,0],[0,1,0,0],[0,0,1,0]]}],
  } : {active:'',objects:[]})
  const select = (field, values, current = field.value) => {
    field.replaceChildren(...values.map(([name,value])=>new Option(name,value)))
    if(values.some(([,value])=>value===current)) field.value=current
  }
  function localPose(object) {
    const matrix=object.local
    const scale=[0,1,2].map(column=>Math.hypot(...matrix.map(row=>row[column])))
    const [a,b,c]=matrix.map(row=>row.map((value,i)=>i<3?value/scale[i]:value))
    const scores=[1+a[0]-b[1]-c[2],1-a[0]+b[1]-c[2],1-a[0]-b[1]+c[2],1+a[0]+b[1]+c[2]]
    const i=scores.indexOf(Math.max(...scores))
    const v=Math.sqrt(scores[i])*2
    const quaternion=[
      [v/4,(a[1]+b[0])/v,(a[2]+c[0])/v,(c[1]-b[2])/v],
      [(a[1]+b[0])/v,v/4,(b[2]+c[1])/v,(a[2]-c[0])/v],
      [(a[2]+c[0])/v,(b[2]+c[1])/v,v/4,(b[0]-a[1])/v],
      [(c[1]-b[2])/v,(a[2]-c[0])/v,(b[0]-a[1])/v,v/4],
    ][i]
    return {translation:matrix.map(row=>row[3]),rotation_xyzw:quaternion,scale}
  }

  function syncKeys() {
    const objectFields=get('object').elements, cameraFields=get('camera').elements
    const current=scene().objects.find(item=>item.id===objectFields.object.value)
    const key=doc.sculpt_animation?.objects?.[current?.id]?.find(item=>item.frame===frame())
    const cameraKey=doc.sculpt_animation?.cameras?.[cameraFields.camera.value]?.find(item=>item.frame===frame())
    if (current) {
      const pose=key?.pose || localPose(current)
      for (const [name,values] of [['position',pose.translation],['rotation',pose.rotation_xyzw],['scale',pose.scale]]) {
        for(const [i,value] of values.entries()) objectFields[name+i].value=value
      }
      objectFields.interpolation.value=key?.interpolation || 'linear'
    }
    cameraFields.interpolation.value=cameraKey?.interpolation || 'linear'
    get('remove-object').disabled=!key
    get('remove-camera').disabled=!cameraKey
  }

  function syncPreview() {
    const visible=sampled!==null && Boolean(timeline())
    get('transport').hidden=!visible
    if (!visible) return
    const clock=doc.timeline_clock
    get('scrub').max=timeline().frames-1
    get('scrub').value=sampled
    const seconds=clock ? sampled*clock.denominator/clock.numerator : sampled/timeline().fps
    get('time').textContent=`${sampled} · ${seconds.toFixed(3)} s`
  }

  function sync() {
    if(revision===doc.revision) return
    revision=doc.revision
    const saved=timeline()
    get('tracks').hidden=!saved
    if(saved) {
      const fields=get('timeline').elements
      const clock=doc.timeline_clock
      fields.fps.value=clock && clock.denominator!==1 ? `${clock.numerator}/${clock.denominator}` : saved.fps
      fields.frames.value=saved.frames
      get('frame').max=saved.frames-1
      get('frame').value=Math.min(frame()||0,saved.frames-1)
      if(sampled!==null) sampled=Math.min(sampled,saved.frames-1)
    } else sampled=null
    const objects=scene()
    get('object').hidden=!objects.objects.length
    const objectSelect=get('object').elements.object
    select(objectSelect,objects.objects.map(object=>[object.name,object.id]),objectSelect.value||objects.active)
    const cameras=doc.sculpt_cameras||[]
    get('camera').hidden=!cameras.length
    select(get('camera').elements.camera,cameras.map(camera=>[camera.name,camera.name]))
    if(!cameras.some(item=>item.name===camera)) camera=''
    select(get('view-camera'),[['Viewport camera',''],...cameras.map(camera=>[camera.name,camera.name])],camera)
    syncKeys()
    syncPreview()
  }

  function sample(value) {
    if(sculptDraft) { notice('Apply or discard the mesh transform before previewing animation.'); return }
    if(!timeline() || !Number.isInteger(value) || value<0 || value>=timeline().frames) {
      notice('Choose a frame inside the saved timeline.')
      return
    }
    sampled=value
    get('frame').value=value
    syncKeys()
    syncPreview()
    syncSculptStage()
  }

  async function submit(changes) {
    if(saving) return
    saving=true
    notice()
    try {
      if(await apply(changes,doc.revision,notice)) notice('Animation saved.')
    } finally { saving=false }
  }

  const change = operation => submit([{op:'sculpt_animation',edit:{operations:[operation]}}])
  function setup() {
    get('timeline').addEventListener('submit',event=>{
      event.preventDefault(); event.stopPropagation()
      const fields=event.target.elements
      submit([{op:'set_timeline',fps:fields.fps.value,frames:fields.frames.valueAsNumber}])
    })
    get('object').addEventListener('submit',event=>{
      event.preventDefault(); event.stopPropagation()
      const fields=event.target.elements
      const values=(name,length)=>Array.from({length},(_,i)=>fields[name+i].valueAsNumber)
      const pose={translation:values('position',3),rotation_xyzw:values('rotation',4),scale:values('scale',3)}
      change({action:'set_object_key',object:fields.object.value,key:{frame:frame(),pose,interpolation:fields.interpolation.value}})
    })
    get('camera').addEventListener('submit',event=>{
      event.preventDefault(); event.stopPropagation()
      const fields=event.target.elements
      change({action:'set_camera_key',camera:fields.camera.value,key:{frame:frame(),pose:sculptCameraPose(),interpolation:fields.interpolation.value}})
    })
    get('remove-object').addEventListener('click',()=>change({action:'remove_object_key',object:get('object').elements.object.value,frame:frame()}))
    get('remove-camera').addEventListener('click',()=>change({action:'remove_camera_key',camera:get('camera').elements.camera.value,frame:frame()}))
    get('object').elements.object.addEventListener('change',syncKeys)
    get('camera').elements.camera.addEventListener('change',syncKeys)
    get('frame').addEventListener('change',syncKeys)
    get('preview').addEventListener('click',()=>{
      sample(frame())
      if(sampled!==null) get('dialog').hidePopover()
    })
    get('scrub').addEventListener('input',event=>sample(event.target.valueAsNumber))
    get('base').addEventListener('click',()=>{sampled=null;syncPreview();syncSculptStage()})
    get('view-camera').addEventListener('change',event=>{camera=event.target.value;syncSculptStage()})
  }

  const frameOptions = () => sampled===null ? {} : {frame:sampled}
  const cameraOptions = () => sampled===null || !camera ? {} : {camera}
  return {markup,transport,setup,sync,frameOptions,cameraOptions,active:()=>sampled!==null}
})()
