const SlidePlayback = (() => {
  const field = id => document.getElementById('slide-playback-' + id)
  const options = (values) => values.map(([value,label])=>`<option value="${value}">${label}</option>`).join('')
  const effects=[['appear','Appear'],['fade-in','Fade in'],['fade-out','Fade out'],['pulse','Pulse']]
  const transitions=[['none','None'],['fade','Fade'],['wipe-left','Wipe left'],['wipe-right','Wipe right']]
  const starts=[['on-click','On click'],['with-previous','With previous'],['after-previous','After previous']]
  const markup=()=>`<dialog id="slide-playback-dialog" aria-labelledby="slide-playback-heading">
  <header class="master-editor-toolbar"><h2 id="slide-playback-heading">Slide playback</h2><button id="slide-playback-close">Close</button></header>
  <p id="slide-playback-status" role="status"></p>
  <div class="master-editor-toolbar"><button id="slide-playback-reload">Reload saved slide</button><button id="slide-playback-undo">Undo</button><button id="slide-playback-redo">Redo</button></div>
  <div class="master-editor-grid">
  <section><h3>Transition and advance</h3><form id="slide-playback-transition">
    <label>Transition<select id="slide-playback-kind">${options(transitions)}</select></label>
    <label>Duration (ms)<input id="slide-playback-duration" type="number" min="0" max="10000" required></label>
    <label><span><input id="slide-playback-click" type="checkbox"> Advance by click</span></label>
    <label>Timed advance (ms)<input id="slide-playback-after" type="number" min="100" max="600000" placeholder="Off"></label>
    <button>Save transition</button></form>
  <h3>Local audio and video</h3><ul id="slide-playback-clips"></ul>
  <form id="slide-playback-upload"><label>16-bit PCM WAV or VP8/VP9 WebM (up to 4 MiB)<input type="file" id="slide-playback-file" accept=".wav,.webm,audio/wav,video/webm" required></label>
    <button>Attach clip</button></form>
  </section>
  <section><h3>Object effects</h3><button type="button" id="slide-timing-open" aria-haspopup="dialog" disabled>Copy or clear timing…</button><ol id="slide-playback-effects"></ol><form id="slide-playback-effect">
    <label>Slide object<select id="slide-playback-object" required></select></label>
    <label>Effect<select id="slide-playback-effect-kind">${options(effects)}</select></label>
    <label>Start<select id="slide-playback-start">${options(starts)}</select></label>
    <label>Duration (ms)<input id="slide-playback-effect-duration" type="number" min="0" max="10000" value="400"></label>
    <label>Delay (ms)<input id="slide-playback-delay" type="number" min="0" max="10000" value="0"></label>
    <button>Add effect</button></form></section>
  </div></dialog>
  ${SlideTiming.markup()}`

  function mount(api) {
    const dialog=field('dialog')
    let edit
    const setStatus=message=>{field('status').textContent=message}
    const live=active=>dialog.open&&edit===active&&active.prefix===api.prefix()
    const target=()=>({slide:api.slide(),revision:api.snapshot().revision,prefix:api.prefix()})
    const request=(active,endpoint)=>api.request(active.prefix+'/'+endpoint+'?'+new URLSearchParams({slide:active.slide,revision:active.revision}))
    const button=(label,fn)=>{
      const el=document.createElement('button')
      el.type='button';el.textContent=label;el.addEventListener('click',fn)
      return el
    }
    function render(active) {
      const {playback,clips}=active.plan, t=playback.transition
      document.getElementById('slide-timing-open').disabled=!playback.effects.length
      field('kind').value=t.kind;field('duration').value=t.duration_ms
      field('click').checked=t.on_click;field('after').value=t.advance_after_ms??''
      const objectName=id=>active.objects.find(obj=>obj.id===id)?.name||id
      field('object').replaceChildren(...active.objects.map(obj=>new Option(obj.name||obj.id,obj.id)))
      field('effect').querySelector('button').disabled=active.objects.length===0
      field('effects').replaceChildren(...playback.effects.map((effect,index)=>{
        const row=document.createElement('li')
        const text=document.createElement('span')
        text.textContent=`${objectName(effect.object)} · ${effect.kind} · ${effect.start} · ${effect.duration_ms} ms`
        const change=offset=>{
          const updated=playback.effects.slice(), [item]=updated.splice(index,1)
          if(offset) updated.splice(index+offset,0,item)
          return commit({...playback,effects:updated})
        }
        const up=button('Earlier',()=>change(-1)),down=button('Later',()=>change(1))
        up.disabled=index===0;down.disabled=index+1===playback.effects.length
        row.append(text,up,down,button('Remove',()=>change(0)))
        return row
      }))
      field('clips').replaceChildren(...clips.map(clip=>{
        const row=document.createElement('li')
        row.append(clip.name||clip.id,button('Remove',()=>save(()=>({op:'edit_slide_av',edit:{kind:'remove',slide:active.slide,id:clip.id}}))))
        return row
      }))
    }
    async function load() {
      const active=target()
      edit=active
      document.getElementById('slide-timing-open').disabled=true
      setStatus('Loading playback…')
      try {
        const [plan,media]=await Promise.all([request(active,'slide-playback'),request(active,'slide-media')])
        if(!live(active)) return
        active.plan=plan;active.objects=media.objects
        render(active)
        setStatus(`Revision ${active.revision}`)
      } catch(error) {
        if(live(active)) setStatus(error.message)
      }
    }
    async function save(operation,report=setStatus) {
      const active=edit
      if(!active?.plan||active.busy||!live(active)) return
      active.busy=true
      try {
        const change=await operation()
        if(!live(active))return
        if(api.snapshot().revision!==active.revision) throw Error('The project changed. Reload the saved slide.')
        const saved=await api.apply([change],active.revision,report)
        if(saved&&live(active)) await load()
        return saved
      } catch(error) { if(live(active))report(error.message) }
      finally { active.busy=false }
    }
    function commit(playback) {
      return save(()=>({op:'set_slide_playback',id:edit.slide,playback}))
    }
    SlideTiming.mount({
      active:()=>edit?.plan&&live(edit)?edit:null,
      current:()=>({slide:api.slide(),revision:api.snapshot().revision,prefix:api.prefix()}),
      request:api.request,save:(change,report)=>save(()=>change,report),
    })
    document.getElementById('open-slide-playback').addEventListener('click',()=>{
      if(api.slide()){dialog.showModal();load()}
    })
    field('close').addEventListener('click',()=>dialog.close())
    dialog.addEventListener('close',()=>{
      edit=undefined
      document.getElementById('open-slide-playback').focus()
    })
    field('reload').addEventListener('click',async()=>{try {await api.reload();if(dialog.open)load()}catch(error){setStatus(error.message)}})
    for (const action of ['undo','redo']) field(action).addEventListener('click',async()=>{
      const active=edit
      if(active?.plan&&!active.busy&&live(active)){
        active.busy=true
        if(await api.history(action,active.revision,setStatus)&&live(active)) await load()
        active.busy=false
      }
    })
    field('kind').addEventListener('change',()=>{
      field('duration').value=field('kind').value==='none'?0:500
    })
    field('transition').addEventListener('submit',event=>{
      event.preventDefault()
      if(!edit?.plan)return
      commit({...edit.plan.playback,transition:{
        kind:field('kind').value,duration_ms:Number(field('duration').value),on_click:field('click').checked,
        advance_after_ms:field('after').value===''?null:Number(field('after').value),
      }})
    })
    field('effect').addEventListener('submit',event=>{
      event.preventDefault()
      if(!edit?.plan)return
      const kind=field('effect-kind').value
      const effect={object:field('object').value,kind,start:field('start').value,
        duration_ms:kind==='appear'?0:Number(field('effect-duration').value),delay_ms:Number(field('delay').value)}
      commit({...edit.plan.playback,effects:[...edit.plan.playback.effects,effect]})
    })
    field('upload').addEventListener('submit',event=>{
      event.preventDefault()
      save(async()=>{
        const current=edit,file=field('file').files[0]
        if(!file||file.size>4*1024*1024)throw Error('Choose a local WAV or WebM of 4 MiB or less.')
        const reader=new FileReader()
        const data=await new Promise((resolve,reject)=>{
          reader.onload=()=>resolve(String(reader.result).split(',')[1])
          reader.onerror=()=>reject(Error('Cannot read the selected clip.'))
          reader.readAsDataURL(file)
        })
        let next=1
        while(current.plan.clips.some(clip=>clip.id==='clip-'+next))next++
        return {op:'edit_slide_av',edit:{kind:'place',slide:current.slide,id:'clip-'+next,name:file.name,data}}
      })
    })
  }

  function presentation(api) {
    const art=document.getElementById('slides-present-artwork')
    const dialog=document.getElementById('slides-present-dialog')
    const controls=document.getElementById('slides-present-clips')
    const links=document.getElementById('slides-present-links')
    const timings=document.getElementById('slides-present-timed')
    const status=document.getElementById('slides-present-status')
    let state, frame
    const adjacent = step => {
      for (let index=state.index+step;index>=0&&index<state.slides.length;index+=step) {
        if (!state.slides[index].hidden) return index
      }
      return -1
    }
    const active=current=>frame===current&&dialog.open&&state?.prefix===api.prefix()
    function cleanup(freeze=false) {
      if(frame) {
        frame.abort.abort()
        frame.timers.forEach(clearTimeout)
        frame.animations.forEach(animation=>{
          if(freeze) animation.commitStyles()
          animation.cancel()
        })
        frame.transition?.finish()
        for(const media of frame.media) {
          media.pause();media.removeAttribute('src');media.load()
        }
      }
      frame=undefined
      controls.replaceChildren()
      links.replaceChildren()
      links.hidden=true
    }
    function schedule(current,callback,delay) {
      current.timers.push(setTimeout(()=>{if(active(current))callback()},delay))
    }
    function events(current, group) {
      current.animations.forEach(animation=>{
        if(animation.playState==='running') animation.finish()
      })
      current.group=group
      for(const event of current.plan.events.filter(event=>event.group===group)) {
        const object=current.objects.get(event.object)
        if(!object)continue
        const frames=event.kind==='pulse'?[{transform:'scale(1)'},{transform:'scale(1.1)'},{transform:'scale(1)'}]:
          event.kind==='fade-out'?[{opacity:1},{opacity:0}]:[{opacity:0},{opacity:1}]
        current.animations.push(object.animate(frames,{duration:event.duration_ms,delay:event.at_ms,fill:'forwards',easing:'linear'}))
      }
      const groups=current.plan.group_duration_ms
      const canAdvance=current.plan.playback.transition.on_click&&adjacent(1)>=0
      document.getElementById('slides-present-next').disabled=group+1>=groups.length&&!canAdvance
      status.textContent=groups.length>1?`Build ${group} / ${groups.length-1}`:''
    }
    function timed(current) {
      current.timers.forEach(clearTimeout);current.timers.length=0
      if(!timings.checked||!current.plan) return
      const groups=current.plan.group_duration_ms
      let elapsed=groups[current.group]
      for(let group=current.group+1;group<groups.length;group++) {
        elapsed+=250
        schedule(current,()=>events(current,group),elapsed)
        elapsed+=groups[group]
      }
      const advance=current.plan.playback.transition.advance_after_ms
      const next=adjacent(1)
      if(advance!==null && next>=0) {
        schedule(current,()=>show(next),Math.max(advance,elapsed))
      }
    }
    function image(url,alt='') {
      const node=new Image()
      node.dataset.slidePreview=url;node.alt=alt
      return node
    }
    function url(current,endpoint,fields={}) {
      return state.prefix+'/'+endpoint+'?'+new URLSearchParams({revision:state.revision,slide:current.slide.id,...fields})
    }
    function animateTransition(next,kind,duration) {
      const timing={duration,fill:'both'}
      if(kind==='fade') {
        const frames=Array.from({length:21},(_,index)=>{
          const t=index/20
          return {opacity:t*t*(3-2*t)}
        })
        return next.animate(frames,timing)
      }
      const travel=1.89, feather=0.8, span=1+travel
      const opaque=(travel-feather)/span*100, clear=travel/span*100
      const left=kind==='wipe-left'
      next.style.maskImage=`linear-gradient(to ${left?'left':'right'}, #000 ${opaque}%, transparent ${clear}%)`
      next.style.maskSize=`${span*100}% 100%`
      next.style.maskRepeat='no-repeat'
      const positions=left?['0%','100%']:['100%','0%']
      return next.animate(positions.map(maskPosition=>({maskPosition})),timing)
    }
    async function show(index, record=true) {
      if (!state || index<0 || index>=state.slides.length) return
      if (record && index!==state.index) {
        if (state.history.length===512) state.history.shift()
        state.history.push(state.index)
      }
      const prior=art.firstElementChild?.lastElementChild
      cleanup(true)
      if(!state)return
      state.index=index
      const slide=state.slides[state.index]
      const current=frame={slide,abort:new AbortController(),timers:[],animations:[],media:[],objects:new Map(),group:0}
      const visible=state.slides.filter(item=>!item.hidden)
      api.count(visible.indexOf(slide),visible.length,adjacent(-1)>=0,adjacent(1)>=0,state.history.length>0,slide.hidden?index+1:0)
      status.textContent='Loading saved slide…'
      try {
        const signal=current.abort.signal
        const checkRevision=()=>{
          if (state.revision!==api.revision()) throw new Error('The saved deck changed. Reopen the presenter.')
        }
        checkRevision()
        current.plan=await api.request(url(current,'slide-playback'),{signal})
        if(!active(current))return
        const scene=document.createElement('div'), next=document.createElement('div')
        scene.className='slides-playback-scene';next.className='slides-playback-layer'
        if(current.plan.events.length) {
          const {objects}=await api.request(url(current,'slide-media'),{signal})
          if(!active(current))return
          const base=image(url(current,'slide-layer.png'),slide.title||'Slide')
          next.append(base)
          for (const object of objects) {
            const node=image(url(current,'slide-layer.png',{object:object.id}))
            const [x,y,w,h]=object.bounds
            node.style.transformOrigin=`${(x+w/2)/9.6}% ${(y+h/2)/5.4}%`
            const first=current.plan.events.find(event=>event.object===object.id&&event.kind!=='pulse')
            if(first&&['appear','fade-in'].includes(first.kind))node.style.opacity='0'
            current.objects.set(object.id,node)
            next.append(node)
          }
        } else {
          next.innerHTML=api.art(slide,state)
        }
        // Keep the visible frame until its entire replacement has decoded.
        await Promise.all([...next.querySelectorAll('img[data-slide-preview]')].map(node=>
          SlidePreviews.show(node,node.dataset.slidePreview,{signal,priority:2,retry:true})))
        if(!active(current))return
        checkRevision()
        const transition=current.plan.playback.transition
        const duration=matchMedia('(prefers-reduced-motion: reduce)').matches?0:transition.duration_ms
        if(prior&&duration)scene.append(prior)
        scene.append(next)
        art.replaceChildren(scene)
        if(prior&&duration) {
          const animation=animateTransition(next,transition.kind,duration)
          animation.onfinish=()=>prior.remove()
          current.transition=animation
        }
        for(const clip of current.plan.clips) {
          const kind=clip.media_type.startsWith('video')?'video':'audio'
          const player=document.createElement(kind)
          player.preload='none';player.controls=true;player.setAttribute('aria-label',clip.name||kind)
          player.src=url(current,'slide-clip',{clip:clip.id})
          current.media.push(player)
          if(kind==='video') {
            const [x,y,w,h]=clip.bounds
            if(clip.has_poster)player.poster=url(current,'slide-clip-poster',{clip:clip.id})
            player.style.cssText=`left:${x/9.6}%;top:${y/5.4}%;width:${w/9.6}%;height:${h/5.4}%`
            player.className='slides-playback-video';player.playsInline=true
            next.append(player)
          } else {
            const label=document.createElement('span')
            label.textContent=clip.name||'Audio'
            controls.append(label,player)
          }
        }
        if(slide.links?.length) {
          const view=await api.request(url(current,'slide-links'),{signal})
          if(!active(current))return
          SlideLinks.playback(links,view, id=>{
            if(!active(current))return
            const target=state.slides.findIndex(item=>item.id===id)
            if(target!==state.index && target>=0) {
              show(target)
              art.focus()
            }
          })
        }
        events(current,0)
        timed(current)
      }catch(error) {
        if(active(current)) {
          current.abort.abort()
          art.replaceChildren()
          status.textContent=error.name==='AbortError'?'The saved deck changed. Reopen the presenter.':error.message
        }
      }
    }
    function start(config) {
      state={...config,history:[]}
      timings.checked=false
      show(config.index,false)
    }
    function navigate(step,skip=false) {
      if(!state)return
      if(step===-512){show(state.slides.findIndex(slide=>!slide.hidden));return}
      if(step===512){show(state.slides.findLastIndex(slide=>!slide.hidden));return}
      if(step<0||skip){show(adjacent(step));return}
      if(!frame?.plan)return
      const groups=frame.plan.group_duration_ms
      if(frame.group+1<groups.length){events(frame,frame.group+1);timed(frame);return}
      if(frame.plan.playback.transition.on_click)show(adjacent(1))
    }
    timings.addEventListener('change',()=>{if(frame)timed(frame)})
    art.addEventListener('click',event=>{
      if(!event.target.closest('video,audio,button'))navigate(1)
    })
    function back() { if(state?.history.length) show(state.history.pop(),false) }
    function stop() {
      cleanup()
      state=undefined
      art.replaceChildren()
    }
    function sync() {
      if (!state || state.revision===api.revision()) return
      stop()
      api.count(-1,0,false,false,false,false)
      status.textContent='The saved deck changed. Reopen the presenter.'
    }
    return {start,navigate,back,stop,sync}
  }
  return {markup,mount,presentation}
})()
