const PublicationDuplicateStudio = (() => {
  const markup = () => `
    <dialog id="publication-duplicate-dialog" aria-labelledby="publication-duplicate-title">
      <header class="between">
        <h2 id="publication-duplicate-title">Duplicate publication pages</h2>
        <button id="publication-duplicate-close" type="button">Close</button>
      </header>
      <p id="publication-duplicate-source"></p>
      <form id="publication-duplicate-form">
        <label>Duplicate
          <select id="publication-duplicate-scope">
            <option value="page">Selected page</option>
            <option value="spread">Whole spread</option>
          </select>
        </label>
        <label>Insert
          <select id="publication-duplicate-insert">
            <option value="next">After the source</option>
            <option value="end">At the end</option>
            <option value="position">At a page position</option>
          </select>
        </label>
        <label id="publication-duplicate-at-label" hidden>Page position
          <input id="publication-duplicate-at" type="number" min="1" step="1" disabled required>
        </label>
        <div class="publication-copy-buttons">
          <button id="publication-duplicate-preview" type="submit">Preview copies</button>
          <button id="publication-duplicate-apply" type="button" class="cta" disabled>Duplicate pages</button>
        </div>
      </form>
      <p id="publication-duplicate-status" role="status"></p>
      <section id="publication-duplicate-review" aria-labelledby="publication-duplicate-review-title" hidden>
        <h3 id="publication-duplicate-review-title">Resulting order</h3>
        <p id="publication-duplicate-impact"></p>
        <ol id="publication-duplicate-pages"></ol>
      </section>
    </dialog>`
  let controls

  function mount(api) {
    const get = id => document.getElementById('publication-duplicate-' + id)
    const dialog=get('dialog'), form=get('form')
    const mode=get('scope'), insert=get('insert'), position=get('at')
    const preview=get('preview'), apply=get('apply'), status=get('status')
    let open, request, review, saving=false

    const current=()=>{
      const next=api.current()
      return Boolean(open && next && open.prefix===next.prefix && open.revision===next.revision && open.page.id===next.page.id)
    }

    function invalidate() {
      request?.abort()
      request=review=undefined
      get('review').hidden=true
      apply.disabled=true
    }

    function sync() {
      if (!dialog.open || saving || current()) return
      invalidate()
      preview.disabled=true
      status.textContent='The saved publication changed. Close and reopen to review the latest pages.'
    }

    function formState() {
      const at=insert.value==='position'
      get('at-label').hidden=!at
      position.disabled=!at
      preview.disabled=!current() || Boolean(request)
    }

    function show(plan) {
      const pageById=new Map(open.pages.map(page=>[page.id,page]))
      get('pages').replaceChildren(...plan.page_order.map(page=>{
        const row=document.createElement('li')
        const source=pageById.get(page.id)
        const changed=source && page.side!==source.side
        const parent=page.parent?' · '+(open.parents.find(parent=>parent.id===page.parent)?.name ?? page.parent):''
        row.textContent=`${page.name} · ${page.id} · ${page.side}${page.number==null?'':` · Folio ${page.number}`}${parent}${page.copied?' · New copy':changed?' · Side changes':''}`
        if (page.copied) row.dataset.copied=''
        return row
      }))
      const items=Object.keys(plan.object_ids).length, frames=Object.keys(plan.text.frames).length
      const shifted=plan.original_page_shifts.filter(item=>item.side_changed).length
      get('impact').textContent=`${plan.copy_pages.length} new pages · ${items} copied artwork objects · ${frames} copied story frames. ${shifted?`${shifted} existing pages change facing side. `:''}${plan.index_refresh?'Review and refresh the index after repagination.':''}`
      get('review').hidden=false
      apply.disabled=false
      status.textContent=`Revision ${plan.revision} · Insert at page ${plan.insert_at}`
    }

    function openDialog(opener) {
      const snapshot=api.current()
      if (!snapshot) return
      invalidate()
      open={...snapshot,opener}
      form.reset()
      const spread=open.spreads.find(ids=>ids.includes(open.page.id))
      const canSpread=spread?.length===2
      mode.querySelector('[value=spread]').disabled=!canSpread
      position.max=open.pages.length+1
      position.value=open.page.index+1
      get('source').textContent=`${open.page.name} · Page ${open.page.index}${canSpread?' · Two-page spread':''}`
      status.textContent='Preview to review the new pages and updated order.'
      dialog.showModal()
      formState()
    }

    form.addEventListener('input',()=>{
      if (!current() || saving) return
      invalidate()
      status.textContent='Preview to review the selected placement.'
      formState()
    })
    get('close').addEventListener('click',()=>{if(!saving)dialog.close()})
    dialog.addEventListener('cancel',event=>{if(saving)event.preventDefault()})
    dialog.addEventListener('close',()=>{
      const opener=open?.opener
      invalidate()
      open=undefined
      api.focus(opener)
    })

    form.addEventListener('submit',async event=>{
      event.preventDefault()
      if (!current() || preview.disabled || saving) return
      const spec={page:open.page.id,scope:mode.value}
      if (insert.value==='position') spec.at=position.valueAsNumber
      if (insert.value==='end') spec.at_end=true
      const snapshot=open
      invalidate()
      const controller=request=new AbortController()
      formState()
      status.textContent='Reviewing publication copies…'
      try {
        const plan=await api.request(open.prefix+'/preview-publication-duplicate',{
          method:'POST',headers:{'Content-Type':'application/json'},signal:controller.signal,
          body:JSON.stringify({revision:open.revision,spec}),
        })
        if (request!==controller || open!==snapshot || !dialog.open || !current()) return
        review={plan,spec}
        show(plan)
      } catch (error) {
        if (request===controller&&!controller.signal.aborted) status.textContent=error.message
      } finally {
        if (request===controller) request=undefined
        if (dialog.open) formState()
      }
    })

    apply.addEventListener('click',async()=>{
      if (!current() || !review || saving) {sync();return}
      const target=review.plan.copy_pages[0]
      saving=true
      form.inert=true
      get('close').disabled=true
      const report=message=>{status.textContent=message}
      report('Saving the reviewed pages…')
      try {
        if(await api.apply([{op:'publication_duplicate',edit:review.spec}],open.revision,report)) {
          dialog.close()
          api.openPage(target)
        }
      } catch (error) {
        report(error.message)
      } finally {
        saving=false
        form.inert=false
        get('close').disabled=false
        if (dialog.open) {invalidate();sync();formState()}
      }
    })
    controls={open:openDialog,sync}
  }

  return {markup,mount,open:(opener)=>controls?.open(opener),sync:()=>controls?.sync()}
})()
