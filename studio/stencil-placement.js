const StencilPlacement = (() => {
  const markup = () => `
    <dialog id="stencil-placement-dialog" aria-labelledby="stencil-placement-title">
      <header class="between">
        <h2 id="stencil-placement-title">Place stencil copies</h2>
        <button id="stencil-placement-close" type="button">Close</button>
      </header>
      <form id="stencil-placement-form">
        <fieldset id="stencil-placement-options">
          <legend>Whole pieces</legend>
          <div id="stencil-placement-pieces"></div>
          <label for="stencil-placement-operation">Operation</label>
          <select id="stencil-placement-operation">
            <option value="horizontal">Array to the right</option>
            <option value="vertical">Array below</option>
            <option value="left">Mirror to the left</option>
            <option value="right">Mirror to the right</option>
            <option value="above">Mirror above</option>
            <option value="below">Mirror below</option>
          </select>
          <label for="stencil-placement-count" id="stencil-placement-count-label">Count including original</label>
          <input id="stencil-placement-count" type="number" min="2" max="32" value="2" step="1" required>
          <label for="stencil-placement-gap">Gap (mm)</label>
          <input id="stencil-placement-gap" type="number" min="0" max="10000" value="5" step="any" required>
          <p class="muted">The gap is measured between the selected group and its copies. New pieces use automatic stock.</p>
          <button type="submit" id="stencil-placement-review">Review placement</button>
        </fieldset>
      </form>
      <p id="stencil-placement-status" role="status"></p>
      <button type="button" id="stencil-placement-refresh" hidden>Review latest</button>
      <section id="stencil-placement-result" aria-label="Proposed copies" hidden>
        <svg id="stencil-placement-preview" role="img" aria-label="Original stencil and proposed outlines"></svg>
        <details><summary>Proposed piece IDs and bounds</summary><ul id="stencil-placement-rows"></ul></details>
        <button type="button" id="stencil-placement-apply" class="cta">Apply placement</button>
      </section>
    </dialog>`
  let onState

  function mount(api,read,selected,reloadStencil) {
    const get=id=>document.querySelector('#stencil-placement-'+id)
    const opener=get('open'),dialog=get('dialog'),form=get('form')
    const operation=get('operation'),count=get('count'),gap=get('gap'),status=get('status')
    const result=get('result'),apply=get('apply'),refresh=get('refresh'),preview=get('preview')
    const ns='http://www.w3.org/2000/svg'
    const number=value=>String(Number(value.toFixed(6)))
    let session

    function chosen() {
      return [...get('pieces').querySelectorAll('input:checked')].map(box=>box.value)
    }

    function resetPlan() {
      session.request?.abort()
      session.request=undefined
      session.plan=undefined
      result.hidden=true
    }

    function sync() {
      if(!session||!dialog.open)return
      const stale=session.prefix!==api.prefix()||session.revision!==api.snapshot()?.revision
      if(stale&&!session.saving) {
        resetPlan()
        status.textContent='The project changed. Review the latest stencil before applying.'
      }
      refresh.hidden=!stale||session.saving
      refresh.disabled=session.waiting
      const array=['horizontal','vertical'].includes(operation.value)
      count.hidden=get('count-label').hidden=!array
      count.disabled=!array
      const blocked=stale||session.saving||session.waiting||Boolean(session.request)
      get('options').disabled=blocked
      get('review').disabled=chosen().length===0||chosen().length>16
      get('close').disabled=session.saving
      apply.disabled=blocked||!session.plan
    }

    function showPieces(stencil,selection) {
      const list=get('pieces')
      list.replaceChildren(...stencil.shapes.map(shape=>{
        const item=document.createElement('label')
        const box=document.createElement('input')
        box.type='checkbox'
        box.value=shape.piece
        box.checked=selection.includes(shape.piece)
        item.append(box,`${shape.piece} · ${shape.contours.length} contour(s)`)
        return item
      }))
    }

    function showPlan(plan,stencil) {
      preview.setAttribute('viewBox',`0 0 ${stencil.width} ${stencil.height}`)
      preview.style.aspectRatio=`${stencil.width} / ${stencil.height}`
      preview.replaceChildren()
      const sourcePaths=new Map(stencil.shapes.map(shape=>[shape.piece,shape.contours.map(contour=>contour.d).join(' ')]))
      const path=(d,isCopy,transform)=>{
        const element=document.createElementNS(ns,'path')
        element.setAttribute('d',d)
        element.setAttribute('class',isCopy?'stencil-copy-proposed':'stencil-copy-source')
        if(transform)element.setAttribute('transform',`matrix(${transform.join(' ')})`)
        preview.append(element)
      }
      for(const d of sourcePaths.values())path(d,false)
      for(const copy of plan.copies)path(sourcePaths.get(copy.source),true,copy.transform)
      get('rows').replaceChildren(...plan.copies.map(copy=>{
        const item=document.createElement('li')
        const [x0,y0,x1,y1]=copy.bounds_mm.map(number)
        item.textContent=`${copy.id} from ${copy.source} · (${x0}, ${y0}) to (${x1}, ${y1}) mm`
        return item
      }))
      status.textContent=`${plan.added_pieces} new piece(s) · ${plan.added_contours} closed contour(s)`
      result.hidden=false
    }

    opener.addEventListener('click',()=>{
      const stencil=read()
      if(!stencil)return
      const initial=stencil.shapes.find(shape=>shape.contours.some(contour=>contour.id===selected())) ?? stencil.shapes[0]
      session={stencil,revision:stencil.revision,prefix:api.prefix()}
      showPieces(stencil,initial?[initial.piece]:[])
      status.textContent=''
      result.hidden=true
      dialog.showModal()
      sync()
      operation.focus()
    })
    form.addEventListener('input',()=>{
      if(!session)return
      resetPlan()
      status.textContent=''
      sync()
    })
    form.addEventListener('submit',async event=>{
      event.preventDefault()
      const current=session
      if(!current||get('options').disabled||get('review').disabled)return
      const array=['horizontal','vertical'].includes(operation.value)
      const mode=array?{mode:'array',axis:operation.value,count:count.valueAsNumber}:{mode:'mirror',side:operation.value}
      const change={op:'edit_stencil',edit:{kind:'place_copies',
        placement:{pieces:chosen(),gap_mm:gap.valueAsNumber,operation:mode}}}
      resetPlan()
      const controller=new AbortController()
      current.request=controller
      status.textContent='Checking placement…'
      sync()
      try {
        const plan=await api.request(current.prefix+'/preview-edit',{
          method:'POST',headers:{'Content-Type':'application/json'},signal:controller.signal,
          body:JSON.stringify({revision:current.revision,change}),
        })
        if(session!==current||controller.signal.aborted||plan.revision!==current.revision)return
        current.plan={plan,change}
        showPlan(plan,current.stencil)
      } catch(error) {
        if(session===current&&!controller.signal.aborted)status.textContent=error.message
      } finally {
        if(session===current) {
          if(current.request===controller)current.request=undefined
          sync()
          if(current.plan)apply.focus()
        }
      }
    })
    apply.addEventListener('click',async()=>{
      const current=session
      if(!current?.plan||apply.disabled||current.revision!==api.snapshot().revision)return
      current.saving=true
      sync()
      try {
        const saved=await api.commit([current.plan.change],current.revision,message=>{status.textContent=message})
        if(saved&&session===current) {
          await reloadStencil()
          if(session===current)dialog.close()
        }
      } catch(error) {
        status.textContent=error.message
      } finally {
        if(session===current) {
          current.saving=false
          sync()
        }
      }
    })
    refresh.addEventListener('click',async()=>{
      const current=session
      if(!current||current.prefix!==api.prefix())return
      current.waiting=true
      sync()
      try {
        await api.reload()
        const revision=api.snapshot().revision
        const stencil=await api.request(current.prefix+'/stencil?revision='+revision)
        if(session!==current)return
        current.revision=revision
        current.stencil=stencil
        showPieces(stencil,chosen())
        status.textContent='Latest stencil loaded. Review the placement again.'
      } catch(error) {
        if(session===current)status.textContent=error.message
      } finally {
        if(session===current) {
          current.waiting=false
          sync()
        }
      }
    })
    get('close').addEventListener('click',()=>dialog.close())
    dialog.addEventListener('cancel',event=>{if(session?.saving)event.preventDefault()})
    dialog.addEventListener('close',()=>{
      if(session)resetPlan()
      session=undefined
      opener.focus({preventScroll:true})
    })
    onState=sync
  }

  return {markup,mount,sync:()=>onState?.()}
})()
