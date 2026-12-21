const DocsFormatPainter = (() => {
  const marks = {bold:'Bold',italic:'Italic',underline:'Underline',strike:'Strikethrough'}
  const controls = () => `
    <button type="button" id="docs-painter-pick" disabled>Pick formatting</button>
    <button type="button" id="docs-painter-queue" hidden disabled>Add paint range</button>
    <button type="button" id="docs-painter-review" aria-haspopup="dialog" hidden disabled>Review formatting</button>
    <button type="button" id="docs-painter-clear" hidden>Clear painter</button>
    <span id="docs-painter-status" role="status" hidden></span>`
  const dialog = () => `
    <dialog id="docs-painter-dialog" aria-labelledby="docs-painter-title">
      <h2 id="docs-painter-title">Review character formatting</h2>
      <p id="docs-painter-source"></p>
      <p>Only direct bold, italic, underline and strikethrough are copied. Absent marks follow the target paragraph style.</p>
      <ul id="docs-painter-targets" aria-label="Formatting changes"></ul>
      <p id="docs-painter-review-status" role="status"></p>
      <div class="png-actions">
        <button type="button" id="docs-painter-close">Back to text</button>
        <button type="button" id="docs-painter-apply" class="cta" disabled>Apply formatting</button>
      </div>
    </dialog>`
  let sync

  function describe(style) {
    const states = Object.entries(marks).filter(([name])=>Object.hasOwn(style,name))
    return states.length ? states.map(([name,label])=>style[name] ? label : `${label} off`).join(', ') : 'No direct marks'
  }

  function mount(context) {
    const node = name=>document.getElementById('docs-painter-'+name)
    const review = node('dialog'), pick=node('pick'), queue=node('queue'), reviewButton=node('review'), clear=node('clear')
    const status = node('status'), apply = node('apply'), result=node('review-status')
    let brush, plan, pending=false
    let targets=[]
    const stillCurrent = state=>state?.revision===context.revision() && state?.scope===context.scope()
    const issue = message=>{
      status.textContent=message
      status.hidden=!message
    }
    const invalidate = message=>{
      brush=plan=undefined
      targets=[]
      issue(message)
    }
    const allSaved = ()=>brush && [brush.source,...targets].every(range=>context.editable(range.id))
    const canUse = ()=>Boolean(brush && stillCurrent(brush) && allSaved())
    sync = ()=>{
      if (brush && !stillCurrent(brush) && !pending) {
        invalidate('The project changed. Pick formatting again.')
        if (review.open) result.textContent='The project changed. Close this review and pick formatting again.'
      }
      const selection=context.selection()
      const ready=context.ready() && !pending
      pick.disabled=!(ready && selection && selection.start>=0 && context.editable(selection.id))
      queue.hidden=reviewButton.hidden=clear.hidden=!brush
      queue.disabled=!(ready && canUse() && selection && !selection.collapsed &&
        context.editable(selection.id) && targets.length<32)
      reviewButton.textContent=targets.length ? `Review formatting (${targets.length})` : 'Review formatting'
      reviewButton.disabled=!(ready && canUse() && targets.length)
      clear.disabled=pending
      apply.disabled=!(ready && canUse() && plan?.report.changed)
      node('close').disabled=pending
    }

    for (const control of [pick,queue]) control.addEventListener('mousedown',event=>event.preventDefault())
    pick.addEventListener('click',async()=>{
      const selected=context.selection()
      if (pick.disabled || !selected) return
      const {id,start,end,collapsed}=selected
      const source=collapsed ? {id,start} : {id,start,end}
      const revision=context.revision(), scope=context.scope()
      pending=true
      sync()
      try {
        const response=await context.preview({op:'paint_text_format',source},revision)
        if (!stillCurrent({revision,scope}) || !context.editable(id)) throw Error('The saved text changed. Pick formatting again.')
        brush={source,revision,scope}
        plan=undefined
        targets=[]
        issue(`Picked: ${describe(response.source.marks)}.${response.source.mixed ? ' The selection had mixed marks; used its first character.' : ''} Select text to add a paint range.`)
      } catch (error) {
        invalidate(error.message)
      } finally {
        pending=false
        sync()
      }
    })

    queue.addEventListener('click',()=>{
      const selected=context.selection()
      if (queue.disabled || !selected) return
      const {id,start,end}=selected
      if (targets.some(range=>range.id===id && range.start<end && start<range.end)) {
        issue('Choose a range that does not overlap an existing paint range.')
        return
      }
      targets.push({id,start,end})
      plan=undefined
      issue(`Added ${id}, characters ${start}–${end-1}. Select another range or review.`)
      sync()
    })

    reviewButton.addEventListener('click',async()=>{
      if (reviewButton.disabled) return
      const change={op:'paint_text_format',source:brush.source,targets:[...targets]}
      const revision=brush.revision
      pending=true
      sync()
      try {
        const report=await context.preview(change,revision)
        if (!canUse()) throw Error('The saved text changed. Pick formatting again.')
        plan={change,report}
        const source=report.source
        node('source').textContent=`Picked from ${source.id}: “${source.excerpt}”. ${describe(source.marks)}.`
        node('targets').replaceChildren(...report.targets.map(target=>{
          const li=document.createElement('li')
          const {id,start,end}=target.range
          const before=target.before.length ?
            target.before.map(run=>`${run.start}–${run.end-1}: ${describe(run)}`).join('; ') : 'No direct marks'
          const painted=target.after.length ? describe(target.after[0]) : 'No direct marks'
          li.textContent=`${id}, characters ${start}–${end-1} · “${target.excerpt}”. Before: ${before}. After: ${painted}.`
          return li
        }))
        result.textContent=report.changed ? 'Review the changes, then apply them in one edit.' : 'These targets already have the picked marks.'
        review.showModal()
        node('close').focus()
      } catch (error) {
        issue(error.message)
      } finally {
        pending=false
        sync()
      }
    })

    apply.addEventListener('click',async()=>{
      if (apply.disabled) return
      const next=plan, revision=brush.revision
      pending=true
      sync()
      try {
        const saved=await context.apply([next.change],revision,message=>result.textContent=message)
        if (saved) {
          invalidate('Formatting applied. Undo restores the previous marks.')
          review.close()
          pick.focus()
        } else if (!stillCurrent(brush)) {
          invalidate('The project changed. Pick formatting again.')
          result.textContent='The project changed. Close this review and pick formatting again.'
        }
      } finally {
        pending=false
        sync()
      }
    })
    clear.addEventListener('click',()=>{
      invalidate('Format painter cleared.')
      sync()
      pick.focus()
    })
    node('close').addEventListener('click',()=>review.close())
    review.addEventListener('cancel',event=>{if (pending) event.preventDefault()})
    review.addEventListener('close',()=>{
      if (!reviewButton.hidden) reviewButton.focus()
      else pick.focus()
    })
    sync()
  }

  return {controls,dialog,mount,sync:()=>sync?.()}
})()
