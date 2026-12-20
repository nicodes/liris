const StencilRegistration = (() => {
  const markup = () => `
    <dialog id="stencil-registration-dialog" aria-labelledby="stencil-registration-title">
      <header class="between">
        <h2 id="stencil-registration-title">Manual registration</h2>
        <button id="stencil-registration-close" type="button">Close</button>
      </header>
      <p>Print the original outlines and three manual alignment marks at actual size (100%). Use Prepare sheets for kerf, placement and cutting.</p>
      <p id="stencil-registration-status" role="status"></p>
      <img id="stencil-registration-preview" alt="Original stencil and three manual alignment marks" hidden>
      <div class="stencil-fields">
        <button id="stencil-registration-refresh" type="button">Refresh preview</button>
        <button id="stencil-registration-download" type="button" disabled>Download registration SVG</button>
      </div>
    </dialog>`
  let stateSync

  function mount(api) {
    const get = id => document.querySelector('#stencil-registration-' + id)
    const opener = get('open'), dialog = get('dialog'), preview = get('preview')
    const download = get('download'), refresh = get('refresh'), status = get('status')
    const number = value => String(Number(value.toFixed(6)))
    let session

    function clear() {
      if(session) {
        session.controller.abort()
        if(session.url)URL.revokeObjectURL(session.url)
        session=undefined
      }
      preview.hidden=true
      preview.removeAttribute('src')
      download.disabled=true
      refresh.disabled=false
    }

    function sync() {
      if(!session||!dialog.open)return
      if(session.prefix!==api.prefix()||session.revision!==api.snapshot()?.revision) {
        clear()
        status.textContent='The project changed. Refresh the registration preview.'
      }
    }

    async function load() {
      clear()
      const snapshot=api.snapshot()
      if(!dialog.open||!snapshot?.stencil) {
        status.textContent='Import and save a stencil to review its registration sheet.'
        return
      }
      const current={prefix:api.prefix(),revision:snapshot.revision,controller:new AbortController()}
      session=current
      refresh.disabled=true
      status.textContent='Reviewing the original stencil…'
      const endpoint=kind=>`${current.prefix}/stencil-registration${kind}?revision=${current.revision}`
      const options={signal:current.controller.signal,cache:'no-store'}
      try {
        const [plan,response]=await Promise.all([
          api.request(endpoint(''),options),fetch(endpoint('.svg'),options),
        ])
        if(!response.ok)throw new Error((await response.json()).error)
        const blob=await response.blob()
        if(session!==current||!dialog.open)return
        sync()
        if(session!==current||plan.revision!==current.revision)return
        current.blob=blob
        current.url=URL.createObjectURL(blob)
        preview.src=current.url
        preview.hidden=false
        download.disabled=false
        status.textContent=`${plan.paper_size_mm.map(number).join(' × ')} mm · ${plan.registration_marks_mm.length} marks · 12 mm inset`
      } catch(error) {
        if(session===current&&!current.controller.signal.aborted) {
          clear()
          status.textContent=error.message
        }
      } finally {
        if(session===current)refresh.disabled=false
      }
    }

    opener.addEventListener('click',()=>{
      dialog.showModal()
      load()
    })
    get('close').addEventListener('click',()=>dialog.close())
    dialog.addEventListener('close',()=>{clear();opener.focus({preventScroll:true})})
    refresh.addEventListener('click',async()=>{
      refresh.disabled=true
      try {
        await api.reload()
        if(dialog.open)await load()
      } catch(error) {
        status.textContent=error.message
        refresh.disabled=false
      }
    })
    download.addEventListener('click',async()=>{
      const current=session
      if(!current?.blob||download.disabled)return
      download.disabled=true
      try {
        if(await api.isCurrent(current.revision,()=>dialog.open&&session===current&&api.prefix()===current.prefix)) {
          api.download(current.blob,'stencil-manual-registration.svg')
        }
      } catch(error) {
        if(session===current) {
          clear()
          status.textContent=error.message
        }
      } finally {
        if(session===current)download.disabled=false
      }
    })
    stateSync=sync
  }

  return {markup,mount,sync:()=>stateSync?.()}
})()
