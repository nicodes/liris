const DocsTextFragment = (() => {
  const controls=()=>'<button type="button" id="docs-fragment-open" aria-haspopup="dialog" disabled>Text fragment…</button>'
  const markup=()=>`
    <dialog id="docs-fragment-dialog" aria-labelledby="docs-fragment-title">
      <header class="between">
        <h2 id="docs-fragment-title">Copy or paste a text fragment</h2>
        <button type="button" id="docs-fragment-close">Close</button>
      </header>
      <p id="docs-fragment-target"></p>
      <p>Text fragments are local JSON files containing text and direct inline marks. Report notes and comments stay in their project.</p>
      <button type="button" id="docs-fragment-copy">Download selected text</button>
      <label>Text fragment file<input id="docs-fragment-file" type="file" accept=".json,application/json"></label>
      <label>Paste mode<select id="docs-fragment-mode"><option value="rich">Keep direct formatting</option><option value="plain">Text only</option></select></label>
      <div class="png-actions">
        <button type="button" id="docs-fragment-preview">Preview paste</button>
        <button type="button" id="docs-fragment-apply" class="cta">Paste fragment</button>
      </div>
      <p id="docs-fragment-review" hidden></p>
      <p id="docs-fragment-status" role="status"></p>
    </dialog>`
  let sync

  function mount(api) {
    const el=name=>document.getElementById('docs-fragment-'+name)
    const open=el('open'), dialog=el('dialog'), close=el('close'), file=el('file'), mode=el('mode')
    const copy=el('copy'), preview=el('preview'), apply=el('apply'), details=el('review')
    let session, pending=false, plan
    const state=()=>api.selection()
    const fresh=(state=session)=>dialog.open && state && state===session && state.scope===api.scope() && state.revision===api.revision() && api.editable(state.range.id)
    const status=message=>{el('status').textContent=message}
    function clearPlan() {
      plan=undefined
      details.hidden=true
      details.textContent=''
    }
    sync=()=>{
      const selection=state()
      open.disabled=!(api.ready() && !pending && selection && api.editable(selection.id))
      if (!dialog.open) return
      const current=fresh()
      if (!current && !pending) {
        clearPlan()
        status('The saved paragraph changed. Close and select the range again.')
      }
      close.disabled=pending
      copy.disabled=pending || !current || session.range.start===session.range.end
      file.disabled=mode.disabled=pending || !current
      preview.disabled=pending || !current || !file.files.length
      apply.disabled=pending || !current || !plan?.changed
    }
    open.addEventListener('mousedown',event=>event.preventDefault())
    open.addEventListener('click',()=>{
      const selection=state()
      if (open.disabled || !selection) return
      const {id,start,end}=selection
      session={range:{id,start,end},revision:api.revision(),scope:api.scope()}
      file.value=''
      mode.value='rich'
      clearPlan()
      status('')
      el('target').textContent=start===end
        ? `Paragraph ${id}, caret at character ${start}.`
        : `Paragraph ${id}, characters ${start}–${end-1} selected.`
      dialog.showModal()
      sync()
      const first=start===end ? file : copy
      first.focus()
    })
    copy.addEventListener('click',async()=>{
      if (copy.disabled) return
      const owner=session
      pending=true
      sync()
      try {
        const result=await api.preview({op:'copy_text_fragment',...owner.range},owner.revision,owner.scope)
        if (!fresh(owner) || result.revision!==owner.revision) return
        // Keep the source revision in the review response, outside the portable file.
        const {version,text,runs}=result
        api.download(new Blob([JSON.stringify({version,text,runs})],{type:'application/json'}),'text-fragment.json')
        status('Downloaded the selected text as a fragment.')
      } catch (error) {status(error.message)}
      finally {pending=false;sync()}
    })
    for (const field of [mode,file]) field.addEventListener('change',()=>{
      clearPlan()
      status('')
      sync()
    })
    preview.addEventListener('click',async()=>{
      if (preview.disabled) return
      const owner=session
      clearPlan()
      pending=true
      sync()
      try {
        const source=file.files[0]
        if (!source.size || source.size>64*1024) throw Error('Choose a nonempty text fragment JSON file up to 64 KiB.')
        const contents=await source.arrayBuffer()
        if (!fresh(owner)) return
        const fragment=new TextDecoder('utf-8',{fatal:true,ignoreBOM:true}).decode(contents)
        const change={op:'paste_text_fragment',target:owner.range,mode:mode.value,fragment}
        const report=await api.preview(change,owner.revision,owner.scope)
        if (!fresh(owner)) return
        plan={change,changed:report.changed}
        const excerpt=text=>[...text].slice(0,96).join('')+([...text].length>96?'…':'')
        const plainOrRich=report.mode==='plain'?'Text only':`${report.inserted_runs.length} direct formatting runs`
        details.textContent=`${report.removed ? `Replace “${excerpt(report.removed)}” with` : 'Insert'} “${excerpt(report.inserted)}”. ${plainOrRich}. Move ${report.shifted_comments} comment anchors and ${report.shifted_notes} note anchors.`
        details.hidden=false
        status(report.changed?'Review the insertion, then paste.':'The selected text and formatting already match.')
      } catch (error) {if (fresh(owner)) status(error.message)}
      finally {pending=false;sync()}
    })
    apply.addEventListener('click',async()=>{
      if (apply.disabled) return
      pending=true
      sync()
      try {
        if (await api.apply([plan.change],session.revision,status)) dialog.close()
        else clearPlan()
      } catch (error) {clearPlan();status(error.message)}
      finally {pending=false;sync()}
    })
    close.addEventListener('click',()=>dialog.close())
    dialog.addEventListener('cancel',event=>{if (pending) event.preventDefault()})
    dialog.addEventListener('close',()=>{
      session=undefined
      clearPlan()
      file.value=''
      if (!open.disabled) open.focus()
    })
    sync()
  }

  return {controls,markup,mount,sync:()=>sync?.()}
})()
