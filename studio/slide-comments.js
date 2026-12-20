const SlideComments = (() => {
  const field = name => document.getElementById('slide-comments-' + name)
  const markup = () => `
    <dialog id="slide-comments-dialog" aria-labelledby="slide-comments-title">
      <header class="master-editor-toolbar">
        <h2 id="slide-comments-title">Slide comments</h2>
        <button type="button" id="slide-comments-close">Close</button>
      </header>
      <p>Review notes stay in the project. Presentation previews and rendered exports omit them.</p>
      <div class="master-editor-toolbar">
        <button type="button" id="slide-comments-reload">Reload saved comments</button>
        <button type="button" id="slide-comments-undo">Undo</button>
      </div>
      <p id="slide-comments-status" role="status"></p>
      <label>Review slide <select id="slide-comments-slide"></select></label>
      <div class="master-editor-toolbar">
        <button type="button" id="slide-comments-previous">Previous comment</button>
        <button type="button" id="slide-comments-next">Next comment</button>
        <button type="button" id="slide-comments-jump">Go to reviewed slide</button>
      </div>
      <div id="slide-comments-art">
        <img id="slide-comments-preview" width="960" height="540" alt="Review slide preview">
        <span id="slide-comments-pin" aria-hidden="true"></span>
      </div>
      <label>Thread <select id="slide-comments-thread"></select></label>
      <section id="slide-comments-discussion" aria-label="Selected comment thread" hidden>
        <p id="slide-comments-message"></p>
        <ol id="slide-comments-replies" aria-label="Replies"></ol>
        <div class="master-editor-toolbar">
          <button type="button" id="slide-comments-resolve">Resolve thread</button>
          <button type="button" id="slide-comments-move">Move pin to coordinates</button>
        </div>
        <details id="slide-comments-removal"><summary>Remove thread</summary>
          <p>Remove this comment and its replies from the current deck. Undo can restore them.</p>
          <button type="button" id="slide-comments-remove">Remove comment and replies</button>
        </details>
      </section>
      <form id="slide-comments-form">
        <div class="slide-link-range-fields">
          <label>Pin X (pt) <input id="slide-comments-x" type="number" min="0" max="960" step="any" required></label>
          <label>Pin Y (pt) <input id="slide-comments-y" type="number" min="0" max="540" step="any" required></label>
        </div>
        <label>Review author <input id="slide-comments-author" maxlength="96" required></label>
        <label>New comment or reply <textarea id="slide-comments-text" maxlength="2048" rows="3" required></textarea></label>
        <div class="master-editor-toolbar">
          <button type="submit" id="slide-comments-add">Add pinned comment</button>
          <button type="submit" id="slide-comments-reply" hidden>Post reply</button>
          <button type="button" id="slide-comments-clear" hidden>Discard comment draft</button>
        </div>
      </form>
    </dialog>`

  function mount(api) {
    const dialog = field('dialog'), opener = document.getElementById('open-slide-comments')
    let active
    const live = session => Boolean(session && active===session && dialog.open && session.prefix===api.prefix())
    const status = message => {field('status').textContent=message}
    const threads = () => active?.result?.threads ?? []
    const item = () => threads().find(thread=>thread.id===active.selected)
    const coordinates = () => [field('x').valueAsNumber,field('y').valueAsNumber]
    function setPoint([x,y]) {
      field('x').value=x
      field('y').value=y
      moveMarker()
    }
    function moveMarker() {
      const [x,y] = coordinates()
      field('pin').hidden = !Number.isFinite(x) || !Number.isFinite(y) || x<0 || x>960 || y<0 || y>540
      if (!field('pin').hidden) {
        field('pin').style.left=(100*x/960)+'%'
        field('pin').style.top=(100*y/540)+'%'
      }
    }
    function optionLabel(slide) {
      return `Slide ${slide.number} · ${slide.title || 'Untitled'}${slide.hidden ? ' (hidden)' : ''}`
    }
    function readOptions() {
      const slides = active.result?.slides ?? []
      if (!slides.some(slide=>slide.id===active.slide)) active.slide=slides[0]?.id
      const selected = item()
      if (selected) active.slide=selected.slide
      field('slide').replaceChildren(...slides.map(slide=>new Option(optionLabel(slide),slide.id)))
      field('slide').value=active.slide ?? ''
      const options = threads().filter(thread=>thread.slide===active.slide)
      field('thread').replaceChildren(new Option('New comment',''),...options.map(thread=>
        new Option(`${thread.resolved?'Resolved · ':''}${thread.author} · ${thread.text.slice(0,64)}`,thread.id)))
      field('thread').value=selected?.id ?? ''
      field('discussion').hidden=!selected
      field('add').hidden=Boolean(selected)
      field('reply').hidden=!selected || selected.resolved
      if (selected) {
        field('message').textContent=`${selected.author} · ${selected.resolved?'Resolved':'Open'}\n${selected.text}`
        field('replies').replaceChildren(...(selected.replies ?? []).map(reply=>{
          const row=document.createElement('li')
          row.textContent=`${reply.author}: ${reply.text}`
          return row
        }))
        field('resolve').textContent=selected.resolved?'Reopen thread':'Resolve thread'
      }
      const source = active.slide && active.result ?
        active.prefix+'/slide.png?'+new URLSearchParams({revision:active.revision,id:active.slide}) : ''
      if (source && field('preview').dataset.source!==source) {
        field('preview').dataset.source=source
        field('preview').src=source
      }
      field('art').hidden=!source
      sync()
    }
    function sync() {
      if (!active) return
      const ready=active.result && !active.busy && !active.stale
      const slide=Boolean(active.slide), selected=item()
      const index=threads().findIndex(thread=>thread.id===selected?.id)
      const draft=Boolean(field('text').value)
      field('clear').hidden=!draft
      field('previous').disabled=!ready || draft || !threads().length || index===0
      field('next').disabled=!ready || draft || !threads().length || index===threads().length-1
      for (const name of ['slide','thread','undo','jump']) field(name).disabled=!ready || !slide || draft
      field('add').disabled=!ready || !slide
      for (const name of ['move','resolve','remove']) field(name).disabled=!ready || !selected || draft
      field('reply').disabled=!ready || !selected || selected.resolved
      field('reload').disabled=active.busy
    }
    async function load(session, reload=false) {
      if (!live(session) || session.busy) return
      session.busy=true
      sync()
      status('Loading saved comments…')
      try {
        if (reload) await api.reload()
        const revision=api.snapshot().revision
        const result=await api.request(session.prefix+'/slide-comments?'+new URLSearchParams({revision}))
        if (!live(session)) return
        session.result=result
        session.revision=revision
        session.stale=false
        if (session.selected && !item()) {
          session.selected=''
          if (field('text').value) {
            session.stale=true
            readOptions()
            status('This thread no longer exists. Discard the reply draft before starting a new comment.')
            return
          }
        }
        readOptions()
        status(`${result.threads.length} review threads · Revision ${revision}`)
      } catch (error) {
        if (live(session)) {
          session.stale=true
          status(error.message)
        }
      } finally {
        if (live(session)) {
          session.busy=false
          sync()
        }
      }
    }
    function choose(thread) {
      if (!active || active.busy || active.stale) return
      active.selected=thread?.id ?? ''
      field('removal').open=false
      if (thread) setPoint(thread.point)
      readOptions()
      if (thread) status(field('slide').selectedOptions[0]?.textContent ?? '')
    }
    function navigate(forward) {
      const index=threads().findIndex(thread=>thread.id===active?.selected)
      const target=index===-1 ? (forward?threads()[0]:threads().at(-1)) : threads()[index+(forward?1:-1)]
      if (target) choose(target)
    }
    async function mutate(change, next=active?.selected, clearText=false) {
      const session=active
      if (!live(session) || session.busy || session.stale || !session.result) return
      session.busy=true
      sync()
      let saved=false
      const report=error=>{
        if (!live(session)) return
        session.stale=/revision conflict/i.test(error)
        status(error)
      }
      try {
        saved=change ? await api.apply([{op:'edit_slide_comments',edit:change}],session.revision,report) :
          await api.history('undo',session.revision,report)
        if (!live(session) || !saved) return
        session.selected=next
        if (clearText) field('text').value=''
        field('removal').open=false
      } catch (error) {
        report(error.message)
      } finally {
        if (live(session)) {
          session.busy=false
          sync()
          if (saved) {
            await load(session)
            if (live(session) && item()) setPoint(item().point)
          }
        }
      }
    }
    opener.addEventListener('click',()=>{
      active={prefix:api.prefix(),slide:api.slide(),selected:'',busy:false,stale:false}
      field('author').value=''
      field('text').value=''
      field('removal').open=false
      field('preview').removeAttribute('src')
      field('preview').dataset.source=''
      readOptions()
      setPoint([480,270])
      dialog.showModal()
      load(active)
    })
    field('close').onclick=()=>dialog.close()
    dialog.addEventListener('close',()=>{
      active=undefined
      field('preview').removeAttribute('src')
      opener.focus({preventScroll:true})
    })
    field('reload').onclick=()=>load(active,true)
    field('text').addEventListener('input',sync)
    field('clear').onclick=()=>{field('text').value='';sync();field('text').focus()}
    field('undo').onclick=()=>mutate(null)
    field('next').onclick=()=>navigate(true)
    field('previous').onclick=()=>navigate(false)
    field('slide').onchange=()=>{active.slide=field('slide').value;choose(undefined)}
    field('thread').onchange=()=>choose(threads().find(thread=>thread.id===field('thread').value))
    field('jump').onclick=()=>{
      if (!active?.slide) return
      const id=active.slide
      dialog.close()
      api.jump(id)
    }
    field('art').addEventListener('click',event=>{
      if (!active?.result || active.busy || active.stale) return
      const box=field('preview').getBoundingClientRect()
      if (!box.width || !box.height) return
      const axis=(coordinate,origin,size,extent)=>Math.round(Math.max(0,Math.min(extent,(coordinate-origin)*extent/size))*10)/10
      setPoint([axis(event.clientX,box.left,box.width,960),axis(event.clientY,box.top,box.height,540)])
    })
    field('preview').addEventListener('error',()=>{
      if (active?.result && field('preview').getAttribute('src')) status('The saved slide could not be rendered. Reload saved comments.')
    })
    for (const axis of ['x','y']) field(axis).addEventListener('input',moveMarker)
    field('resolve').onclick=()=>{const thread=item();if(thread) mutate({action:'set-resolved',id:thread.id,resolved:!thread.resolved})}
    field('remove').onclick=()=>{const thread=item();if(thread) mutate({action:'remove',id:thread.id},'')}
    field('move').onclick=()=>{
      const thread=item(), x=field('x'), y=field('y')
      if (thread && x.reportValidity() && y.reportValidity()) mutate({action:'move-pin',id:thread.id,point:coordinates()})
    }
    field('form').addEventListener('submit',event=>{
      event.preventDefault()
      const author=field('author').value.trim(), text=field('text').value
      if (event.submitter===field('reply')) {
        const thread=item()
        if (thread) mutate({action:'reply',id:thread.id,author,text},thread.id,true)
      } else {
        const id='comment-'+crypto.randomUUID()
        mutate({action:'add',id,slide:active.slide,point:coordinates(),author,text},id,true)
      }
    })
  }

  return {markup,mount}
})()
