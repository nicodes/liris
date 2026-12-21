const PasteBoardsStudio = (() => {
  let controls
  const markup = () => `
    <dialog id="paste-boards-dialog" aria-labelledby="paste-boards-title">
      <header class="between"><h2 id="paste-boards-title">Paste artwork to artboards</h2>
        <button type="button" id="paste-boards-close">Close</button></header>
      <p id="paste-boards-selection"></p>
      <form id="paste-boards-form">
        <label>Source artboard <select id="paste-boards-source"></select></label>
        <label>Destination scope <select id="paste-boards-scope">
          <option value="others">Every other artboard</option>
          <option value="all">All artboards, including the source</option>
          <option value="boards">Choose artboards</option>
        </select></label>
        <fieldset id="paste-boards-picker" hidden><legend>Choose destinations</legend></fieldset>
        <div class="paste-board-actions">
          <button type="submit" id="paste-boards-review">Preview artboard copies</button>
          <button type="button" class="cta" id="paste-boards-apply" disabled>Paste artwork</button>
        </div>
      </form>
      <p id="paste-boards-status" role="status"></p>
      <ul id="paste-boards-result" aria-label="Destination copies"></ul>
    </dialog>`

  function mount(api) {
    const get=id=>document.getElementById('paste-boards-'+id)
    const dialog=get('dialog'), form=get('form'), source=get('source'), scope=get('scope')
    const picker=get('picker'), preview=get('review'), apply=get('apply'), status=get('status'), result=get('result')
    let session, reviewed, pending, saving=false

    const same=()=>{
      const current=api.current()
      return session && current && session.revision===current.revision && session.project===current.project
    }
    function clear(message='') {
      pending?.abort()
      pending=reviewed=undefined
      result.replaceChildren()
      status.textContent=message
      apply.disabled=true
      preview.disabled=!same()
    }
    function sync() {
      if (dialog.open && session && !saving && !same()) clear('The saved artwork changed. Close and reopen this review.')
    }
    function open(opener) {
      const current=api.current()
      if (!current?.ids.length) return
      session={...current,opener}
      get('selection').textContent=current.ids.join(', ')
      source.replaceChildren(...current.boards.map(board=>new Option(board.name,board.id)))
      source.value=current.board
      scope.value='others'
      picker.hidden=true
      picker.querySelectorAll('label').forEach(label=>label.remove())
      for (const board of current.boards) {
        const label=document.createElement('label'), checkbox=document.createElement('input')
        checkbox.type='checkbox'
        checkbox.value=board.id
        label.append(checkbox,document.createTextNode(board.name))
        picker.append(label)
      }
      clear()
      dialog.showModal()
      source.focus()
    }

    form.addEventListener('change',()=>{
      picker.hidden=scope.value!=='boards'
      clear()
    })
    form.addEventListener('submit',async event=>{
      event.preventDefault()
      if (!same() || saving || pending) return
      const destinations=scope.value==='boards'
        ? {boards:[...picker.querySelectorAll('input:checked')].map(check=>check.value)} : scope.value
      if (destinations.boards?.length===0) {
        clear('Choose at least one destination artboard.')
        return
      }
      const spec={source:source.value,ids:session.ids,destinations}
      const ticket=pending=new AbortController()
      clearResult()
      preview.disabled=true
      status.textContent='Planning artboard copies…'
      try {
        const plan=await api.request(session.project+'/preview-paste-to-artboards',{
          method:'POST',headers:{'Content-Type':'application/json'},
          body:JSON.stringify({revision:session.revision,spec}),signal:ticket.signal
        })
        if (pending!==ticket || !dialog.open || !same()) return
        reviewed={spec,plan}
        status.textContent=`${plan.copy_count} editable copies on ${plan.destinations.length} artboard(s). The saved artwork is unchanged.`
        for (const destination of plan.destinations) {
          const item=document.createElement('li')
          const copies=destination.copies.map(copy=>`${copy.name} (${copy.id})`).join(', ')
          item.textContent=`${destination.name} [${destination.board}] · offset ${destination.delta.join(', ')} · ${copies}`
          result.append(item)
        }
        apply.disabled=false
      } catch (error) {
        if (!ticket.signal.aborted && dialog.open) status.textContent=error.message
      } finally {
        if (pending===ticket) {
          pending=undefined
          preview.disabled=!same()
        }
      }
    })
    function clearResult() {
      reviewed=undefined
      result.replaceChildren()
      apply.disabled=true
    }
    apply.addEventListener('click',async()=>{
      if (!same() || !reviewed || saving) return
      saving=true
      apply.disabled=preview.disabled=true
      const expected=reviewed
      try {
        if (await api.apply([{op:'paste_to_artboards',spec:expected.spec}],session.revision,
          message=>{status.textContent=message})) {
          clearResult()
          status.textContent=`Pasted ${expected.plan.copy_count} editable copies. Undo restores the previous artwork.`
        }
      } finally {
        saving=false
        if (reviewed && !same()) sync()
        else preview.disabled=!same()
      }
    })
    get('close').addEventListener('click',()=>dialog.close())
    dialog.addEventListener('close',()=>{
      const opener=session?.opener
      session=undefined
      clear()
      api.focus(opener)
    })
    controls={open,sync}
  }

  return {markup,mount,open:button=>controls.open(button),sync:()=>controls?.sync()}
})()
