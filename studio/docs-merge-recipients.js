const DocsMergeRecipients = (() => {
  const operators = [
    ['equal','Equals'],['notEqual','Does not equal'],['less','Less than'],['greater','Greater than'],
    ['lessOrEqual','At most'],['greaterOrEqual','At least'],['blank','Is blank'],['notBlank','Is not blank'],
    ['contains','Contains'],['notContains','Does not contain'],
  ]
  const markup = () => `
    <dialog id="merge-recipients-dialog" aria-labelledby="merge-recipients-title">
      <header class="between">
        <h2 id="merge-recipients-title">Filter and sort recipients</h2>
        <button id="merge-recipients-close" type="button">Close</button>
      </header>
      <p>Review the recipients from the saved sheet. AND binds before OR. Rows with equal sort keys keep their sheet order.</p>
      <form id="merge-recipients-form">
        <fieldset><legend>Filter rules</legend>
          <div id="merge-recipients-rules" class="recipient-query-list"></div>
          <button type="button" id="merge-recipients-add-rule">Add rule</button>
        </fieldset>
        <fieldset><legend>Sort keys</legend>
          <div id="merge-recipients-sort" class="recipient-query-list"></div>
          <button type="button" id="merge-recipients-add-sort">Add sort key</button>
        </fieldset>
        <button type="submit" id="merge-recipients-preview">Preview recipients</button>
      </form>
      <p id="merge-recipients-status" role="status"></p>
      <section id="merge-recipients-reviewed" aria-labelledby="merge-recipients-reviewed-title" hidden>
        <h3 id="merge-recipients-reviewed-title">Reviewed order</h3>
        <p id="merge-recipients-rows"></p>
        <form id="merge-recipients-sample">
          <label>Sample record <input id="merge-recipients-record" type="number" min="1" step="1" required value="1"></label>
          <button type="submit">Show sample</button>
        </form>
        <article id="merge-recipients-letter" aria-label="Reviewed letter"></article>
        <form id="merge-recipients-export">
          <label>Format <select id="merge-recipients-format"><option value="docx">DOCX</option><option value="txt">Plain text</option><option value="md">Markdown</option></select></label>
          <label>Download <select id="merge-recipients-scope"><option value="all">All reviewed</option><option value="current">Sample record</option><option value="range">Reviewed range</option></select></label>
          <div id="merge-recipients-range" hidden>
            <label>First <input id="merge-recipients-from" type="number" min="1" step="1" value="1" required disabled></label>
            <label>Last <input id="merge-recipients-to" type="number" min="1" step="1" value="1" required disabled></label>
          </div>
          <button type="submit" class="cta" id="merge-recipients-download" disabled>Download reviewed letters</button>
        </form>
      </section>
    </dialog>`
  let syncState

  function mount(api) {
    const get = name => document.getElementById('merge-recipients-' + name)
    const opener=get('open'), dialog=get('dialog'), form=get('form'), status=get('status')
    const rules=get('rules'), sort=get('sort'), record=get('record'), preview=get('preview')
    const download=get('download')
    let target, fields=[], plan, controller
    const matches = (left,right) => left?.sheet===right?.sheet && left?.prefix===right?.prefix
    const current = scope => matches(scope,api.target()) && scope.revision===api.target()?.revision

    function invalidate() {
      controller?.abort()
      controller=undefined
      plan=undefined
      get('reviewed').hidden=true
      download.disabled=true
    }

    function options(payload, signal) {
      return {method:'POST',headers:{'Content-Type':'application/json'},cache:'no-store',
        signal,body:JSON.stringify(payload)}
    }

    function sync() {
      const next=api.target()
      opener.disabled=!next
      if (!dialog.open || !target) return
      if (!matches(target,next)) {
        invalidate()
        dialog.close()
      } else if (target.revision!==next.revision) {
        target=next
        invalidate()
        status.textContent='The project changed. Preview your criteria again against the saved sheet.'
      }
    }

    function select(items,className,label) {
      const control=document.createElement('select')
      control.className=className
      control.setAttribute('aria-label',label)
      control.append(...items.map(([value,text])=>new Option(text,value)))
      return control
    }

    function addRow(kind) {
      const parent=kind==='rule'?rules:sort
      const row=document.createElement('div')
      row.className='recipient-query-row'
      const field=select(fields.map(field=>[field,field]),'recipient-field','Field')
      const remove=document.createElement('button')
      remove.type='button'
      remove.className='recipient-rule-remove'
      remove.textContent=kind==='rule'?'Remove rule':'Remove sort key'
      if (kind==='rule') {
        const join=select([['and','AND'],['or','OR']],'recipient-join','Join')
        const op=select(operators,'recipient-op','Comparison')
        const value=document.createElement('input')
        value.className='recipient-value'
        value.placeholder='Value'
        value.setAttribute('aria-label','Comparison value')
        value.maxLength=1024
        row.append(join,field,op,value,remove)
      } else {
        row.append(field,select([['asc','Ascending'],['desc','Descending']],'recipient-direction','Direction'),remove)
      }
      remove.addEventListener('click',()=>{
        row.remove()
        changed()
        get(kind==='rule'?'add-rule':'add-sort').focus()
      })
      parent.append(row)
      changed()
      field.focus()
    }

    function changed() {
      invalidate()
      Array.from(rules.children).forEach((row,index)=>{
        row.querySelector('.recipient-join').hidden=index===0
        const blank=['blank','notBlank'].includes(row.querySelector('.recipient-op').value)
        const value=row.querySelector('.recipient-value')
        value.hidden=value.disabled=blank
        value.required=!blank
      })
      get('add-rule').disabled=!fields.length || rules.children.length>=12
      get('add-sort').disabled=!fields.length || sort.children.length>=3
      status.textContent='Preview to review the current recipient order.'
    }

    function query() {
      return {sheet:target.sheet,rules:Array.from(rules.children,(row,index)=>{
        const field=row.querySelector('.recipient-field').value
        const op=row.querySelector('.recipient-op').value
        const join=row.querySelector('.recipient-join').value
        const rule={field,op}
        if (index) rule.join=join
        if (!['blank','notBlank'].includes(op)) rule.value=row.querySelector('.recipient-value').value
        return rule
      }),sort:Array.from(sort.children,row=>({
        field:row.querySelector('.recipient-field').value,
        descending:row.querySelector('.recipient-direction').value==='desc',
      }))}
    }

    function show(report) {
      const value=report.sample
      get('reviewed').hidden=false
      get('sample').hidden=get('export').hidden=get('letter').hidden=!value
      const index=value?.record ?? 1
      const start=Math.floor((index-1)/20)*20
      const slice=report.source_rows.slice(start,start+20)
      get('rows').textContent=slice.length ?
        `Records ${start+1}–${start+slice.length} · Source sheet rows ${slice.join(', ')}` : 'No matching source rows.'
      for(const control of [record,get('from'),get('to')]) control.max=report.records
      if (record.valueAsNumber!==index) record.value=index
      const sheet=get('letter')
      sheet.replaceChildren(...(value?.paragraphs ?? []).map(item=>{
        const line=document.createElement('p')
        line.className='docs-line merge-line'
        line.dataset.style=item.style
        line.innerHTML=api.styled(item)
        return line
      }))
      status.textContent=`${report.records} of ${report.input_records} recipients · Revision ${report.revision}${value?` · Sample source row ${value.row}`:''}`
      download.disabled=!report.can_finalize
    }

    async function review(ordinal) {
      if (!target || !fields.length) return
      const scope=target, spec=query()
      const prior=ordinal===undefined?undefined:plan
      invalidate()
      const request=controller=new AbortController()
      preview.disabled=true
      try {
        status.textContent='Reviewing saved recipients…'
        const report=await api.request(scope.prefix+'/preview-merge-recipients',options({
          revision:scope.revision,spec,record:ordinal,
        },request.signal))
        if (controller!==request || !current(scope) || !dialog.open) return
        if (prior && prior.report.review!==report.review) throw Error('The reviewed recipients changed. Preview again.')
        plan={report,spec}
        if (!prior) {
          get('from').value=1
          get('to').value=report.records
        }
        show(report)
      } catch (error) {
        if (controller===request && !request.signal.aborted) status.textContent=error.message
      } finally {
        if (controller===request) controller=undefined
        preview.disabled=!fields.length
      }
    }

    opener.addEventListener('click',async()=>{
      target=api.target()
      if (!target) return
      invalidate()
      const scope=target
      fields=[]
      form.reset()
      rules.replaceChildren()
      sort.replaceChildren()
      preview.disabled=get('add-rule').disabled=get('add-sort').disabled=true
      status.textContent='Reading the saved worksheet fields…'
      dialog.showModal()
      const request=controller=new AbortController()
      try {
        const report=await api.request(scope.prefix+'/merge-recipient-fields',options({
          revision:scope.revision,sheet:scope.sheet,
        },request.signal))
        if (controller!==request || !current(scope) || !dialog.open) return
        fields=report.fields
        changed()
        preview.disabled=false
      } catch (error) {
        if (controller===request && !request.signal.aborted) status.textContent=error.message
      } finally {
        if (controller===request) controller=undefined
      }
    })
    form.addEventListener('input',changed)
    form.addEventListener('submit',event=>{event.preventDefault();review()})
    get('sample').addEventListener('submit',event=>{event.preventDefault();review(record.valueAsNumber)})
    get('add-rule').addEventListener('click',()=>addRow('rule'))
    get('add-sort').addEventListener('click',()=>addRow('sort'))
    get('close').addEventListener('click',()=>dialog.close())
    dialog.addEventListener('close',()=>{
      invalidate()
      target=undefined
      opener.focus({preventScroll:true})
    })

    get('scope').addEventListener('change',()=>{
      const range=get('scope').value==='range'
      get('range').hidden=!range
      get('from').disabled=get('to').disabled=!range
    })
    get('export').addEventListener('submit',async event=>{
      event.preventDefault()
      if (!plan || !target || !current(target) || download.disabled) return
      const scope=target, candidate=plan
      const format=get('format').value, range=get('scope').value
      const data={revision:scope.revision,spec:plan.spec,review:plan.report.review,format}
      if (range==='current') data.from=data.to=plan.report.sample.record
      if (range==='range') { data.from=get('from').valueAsNumber; data.to=get('to').valueAsNumber }
      const request=controller=new AbortController()
      download.disabled=true
      try {
        const response=await fetch(scope.prefix+'/merge-recipients',options(data,request.signal))
        if (!response.ok) throw Error((await response.json()).error)
        const blob=await response.blob()
        const active=()=>dialog.open && controller===request && plan===candidate && current(scope)
        if(await api.current(scope.revision,active)) {
          api.download(blob,'reviewed-recipients.'+format)
          status.textContent='Reviewed letters downloaded.'
        }
      } catch (error) {
        if (controller===request && !request.signal.aborted) status.textContent=error.message
      } finally {
        if (controller===request) {
          controller=undefined
          download.disabled=!plan?.report.can_finalize
        }
      }
    })
    syncState=sync
  }

  return {markup,mount,sync:()=>syncState?.()}
})()
