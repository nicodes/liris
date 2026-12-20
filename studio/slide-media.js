const SlideMedia=(()=>{
  const q=id=>document.getElementById('slide-media-'+id)
  const form=(id,body,label)=>`<form id="slide-media-${id}">${body}<button type="submit">${label}</button></form>`
  const coords=(id,names,step)=>names.map((name,i)=>`<label>${name}<input id="slide-media-${id}-${i}" type="number" step="${step}"></label>`).join('')
  const markup=()=>`<dialog id="slide-media-dialog" aria-labelledby="slide-media-heading">
    <header class="master-editor-toolbar"><h2 id="slide-media-heading">Slide objects</h2><button id="slide-media-close">Close</button></header>
    <div class="master-editor-toolbar"><button id="slide-media-reload">Reload saved slide</button><button id="slide-media-undo">Undo</button><button id="slide-media-redo">Redo</button></div>
    <p id="slide-media-status" role="status"></p><p id="slide-media-error" role="alert" hidden></p>
    <div class="master-editor-grid"><section aria-label="Slide artwork">
      <img id="slide-media-preview" alt="Saved slide artwork" hidden>
      <p id="slide-media-preview-status" role="status" hidden></p>
      <label>Object stack<select id="slide-media-object"></select></label>
      <div class="master-editor-toolbar"><button id="slide-media-back">Send backward</button><button id="slide-media-front">Bring forward</button><button id="slide-media-remove">Remove selected</button></div>
    </section><section aria-label="Media controls">
      ${SlideArrange.markup()}
      <details open><summary>Pictures</summary>
      ${form('picture','<label>PNG or JPEG <input id="slide-media-file" type="file" accept=".png,.jpg,.jpeg,image/png,image/jpeg" required></label><label><input id="slide-media-replace" type="checkbox"> Replace selected picture</label>','Place picture')}
      </details><details open><summary>Selected object</summary>
      ${form('position',`<label>Name and alternative text<input id="slide-media-name" maxlength="256"></label>
        <div class="master-editor-fields">${coords('box',['Left (pt)','Top (pt)','Width (pt)','Height (pt)'],'any')}</div>
        <fieldset id="slide-media-crop"><legend>Picture crop fractions</legend><div class="master-editor-fields">${coords('crop',['Left','Top','Right','Bottom'],'any')}</div></fieldset>`,'Save object')}
      </details><details id="slide-media-table-panel"><summary>Slide tables</summary>
      <form id="slide-media-add-table">
        <div class="master-editor-fields">
          <label>Rows<input id="slide-media-table-rows" type="number" min="1" max="24" value="2" required></label>
          <label>Columns<input id="slide-media-table-columns" type="number" min="1" max="16" value="3" required></label>
        </div>
        <button type="submit" class="cta">Add table</button>
      </form>
      <div id="slide-media-table-settings" hidden>
        <form id="slide-media-table-style">
          <label>Table style<select id="slide-media-table-preset"><option value="accent1">Accent 1</option><option value="grid">Grid</option><option value="none">No style</option></select></label>
          <label><input id="slide-media-table-header" type="checkbox"> Header row</label>
          <label><input id="slide-media-table-bands" type="checkbox"> Band rows</label>
          <button type="submit">Save table style</button>
        </form>
        <form id="slide-media-table-cell">
          <div class="master-editor-fields">
            <label>Cell row<select id="slide-media-table-row"></select></label>
            <label>Cell column<select id="slide-media-table-column"></select></label>
          </div>
          <label>Cell text<textarea id="slide-media-cell-text" rows="3" maxlength="1024"></textarea></label>
          <div class="master-editor-fields">
            <label>Horizontal alignment<select id="slide-media-cell-align"><option>left</option><option>center</option><option>right</option></select></label>
            <label>Vertical alignment<select id="slide-media-cell-vertical"><option>top</option><option>middle</option><option>bottom</option></select></label>
          </div>
          <label><input id="slide-media-cell-custom-fill" type="checkbox"> Custom fill</label>
          <label>Cell fill<input id="slide-media-cell-fill" type="color"></label>
          <details>
            <summary>Cell text style</summary>
            <div class="master-editor-fields">
              <label>Font size (pt)<input id="slide-media-cell-size" type="number" min="6" max="72" step=".01" placeholder="Inherit"></label>
              <label>Weight<select id="slide-media-cell-bold"><option value="">Inherit</option><option value="true">Bold</option><option value="false">Regular</option></select></label>
              <label>Slant<select id="slide-media-cell-italic"><option value="">Inherit</option><option value="true">Italic</option><option value="false">Upright</option></select></label>
            </div>
            <label><input id="slide-media-cell-custom-text-color" type="checkbox"> Custom text color</label>
            <label>Text color<input id="slide-media-cell-text-color" type="color"></label>
          </details>
          <button type="submit" class="cta">Save cell</button>
        </form>
        <details><summary>Rows and columns</summary>
          <form id="slide-media-table-tracks">
            <label>Axis<select id="slide-media-track-axis"><option>row</option><option>column</option></select></label>
            <label>Track<select id="slide-media-track-index"></select></label>
            <label>Size (pt)<input type="number" id="slide-media-track-size" min="12" step="any" required></label>
            <label><input id="slide-media-track-total" type="checkbox"> Keep table width</label>
            <div class="master-editor-toolbar">
              <button type="submit">Resize track</button>
              <button type="button" id="slide-media-track-insert-before">Insert before</button>
              <button type="button" id="slide-media-track-insert">Insert after</button>
              <button type="button" id="slide-media-track-remove">Delete track</button>
            </div>
          </form>
          <div class="master-editor-fields">
            <label>First track<select id="slide-media-track-range-first"></select></label>
            <label>Last track<select id="slide-media-track-range-last"></select></label>
          </div>
          <button type="button" id="slide-media-track-distribute">Distribute tracks</button>
        </details>
      </div>
      </details><details><summary>Chart data</summary>
      ${form('chart',`<label>Chart type<select id="slide-media-kind"><option>column</option><option>bar</option><option>line</option><option>area</option></select></label>
      <label>Title <input id="slide-media-title" maxlength="256"></label><label>Legend<select id="slide-media-legend"><option>bottom</option><option>top</option><option>left</option><option>right</option><option>none</option></select></label>
      <label><input id="slide-media-grid" type="checkbox" checked> Gridlines</label><label><input id="slide-media-labels" type="checkbox"> Data labels</label>
      <label>Data table, comma or tab separated<textarea id="slide-media-data" rows="6" required placeholder="Month,North,South&#10;Mar,12,9&#10;Apr,18,11"></textarea></label>
      <p>Use one row per category. The first row names the series. Leave a value blank for a gap.</p>`,'Save chart')}
      </details>
    </section></div></dialog>`
  const table=chart=>[['Category',...chart.series.map(s=>s.name)],...chart.categories.map((name,i)=>[name,...chart.series.map(s=>s.values[i]??'')])].map(row=>row.map(v=>/[",\n\t]/.test(v)?'"'+String(v).replaceAll('"','""')+'"':v).join(',')).join('\n')
  function parse(input) {
    const separator=input.split('\n')[0].includes('\t')?'\t':','
    const rows=[]; let row=[],cell='',quoted=false
    for (let i=0;i<input.length;i++) {
      const ch=input[i]
      if (ch==='"') {
        if (quoted&&input[i+1]==='"') {cell+='"';i++} else quoted=!quoted
      } else if (!quoted&&(ch===separator||ch==='\n')) {
        row.push(cell);cell=''
        if (ch==='\n') {rows.push(row);row=[]}
      } else if (ch!=='\r') cell+=ch
    }
    if (quoted) throw Error('Close the quoted chart label.')
    row.push(cell)
    if (row.some(Boolean)||row.length>1) rows.push(row)
    const [header,...values]=rows
    if (!header||header.length<2||!values.length||values.some(row=>row.length!==header.length)) throw Error('Give each row a category and one value per series.')
    return {categories:values.map(row=>row[0]),series:header.slice(1).map((name,i)=>({name,values:values.map(row=>{
      const raw=row[i+1].trim()
      if (!raw) return null
      const number=Number(raw)
      if (!Number.isFinite(number)) throw Error('Use numbers or blank values in the chart table.')
      return number
    })}))}
  }
  function mount(api) {
    const dialog=q('dialog')
    let state, controller
    let tableCell=[0,0], trackIndex=0
    const el=(id,event,fn)=>q(id).addEventListener(event,fn)
    const value=id=>q(id).value
    const put=(id,value)=>{q(id).value=value??''}
    const stop=message=>{q('error').textContent=message||'';q('error').hidden=!message}
    const selected=()=>state?.objects?.find(o=>o.id===value('object'))
    const current=s=>dialog.open&&state===s&&api.prefix()===s.prefix
    const numbers=(id,count)=>Array.from({length:count},(_,i)=>value(id+'-'+i))
    const fill=(id,items)=>Array.from({length:4},(_,i)=>put(id+'-'+i,items?.[i]))
    const button=(id,enabled)=>{q(id).disabled=!enabled}
    const submit=(id,fn)=>el(id,'submit',event=>{event.preventDefault();if(state?.ready&&!state.busy) fn()})
    const newId=kind=>{
      let i=1;while(state.objects.some(x=>x.id===kind+'-'+i)) i++
      return kind+'-'+i
    }
    const tableObject=()=>selected()?.content.table
    const tableEdit=changes=>{
      const object=selected()
      if(object?.content.kind==='table') update(()=>({kind:'set-table',id:object.id,changes}))
    }
    function trackFields() {
      const table=tableObject()
      if(!table) return
      const axis=value('track-axis')
      const tracks=axis==='row' ? table.rows : table.columns
      trackIndex=Math.min(trackIndex,tracks.length-1)
      q('track-index').replaceChildren(...tracks.map((_,i)=>new Option(String(i+1),String(i))))
      put('track-index',trackIndex)
      put('track-size',tracks[trackIndex])
      q('track-total').disabled=axis!=='column'||trackIndex===tracks.length-1
      if(q('track-total').disabled) q('track-total').checked=false
      q('track-remove').disabled=tracks.length<=1
      const first=q('track-range-first'), last=q('track-range-last')
      if(first.options.length!==tracks.length) {
        for(const control of [first,last]) {
          control.replaceChildren(...tracks.map((_,i)=>new Option(String(i+1),String(i))))
        }
        put('track-range-first',0)
        put('track-range-last',tracks.length-1)
      }
      q('track-distribute').disabled=Number(first.value)>=Number(last.value)
    }
    function cellFields() {
      const table=tableObject()
      if(!table) return
      const [row,column]=tableCell
      const cell=table.cells[row][column]
      put('cell-text',cell.text)
      put('cell-align',cell.align)
      put('cell-vertical',cell.vertical)
      q('cell-custom-fill').checked=Boolean(cell.fill)
      put('cell-fill',cell.fill||'#ffffff')
      q('cell-fill').disabled=!cell.fill
      const style=cell.text_style || {}
      put('cell-size',style.size)
      put('cell-bold',style.bold==null?'':String(style.bold))
      put('cell-italic',style.italic==null?'':String(style.italic))
      q('cell-custom-text-color').checked=Boolean(style.color)
      put('cell-text-color',style.color||'#000000')
      q('cell-text-color').disabled=!style.color
    }
    function tableFields() {
      const table=tableObject()
      q('table-settings').hidden=!table
      if(!table) return
      for(const [axis,items,i] of [['row',table.rows,0],['column',table.columns,1]]) {
        tableCell[i]=Math.min(tableCell[i],items.length-1)
        q('table-'+axis).replaceChildren(...items.map((_,index)=>new Option(String(index+1),String(index))))
        put('table-'+axis,tableCell[i])
      }
      put('table-preset',table.style.preset||'accent1')
      q('table-header').checked=table.style.header_row
      q('table-bands').checked=table.style.banded_rows
      cellFields()
      trackFields()
    }
    function fields() {
      const object=selected(), content=object?.content, chart=content?.chart
      put('name',object?.name);fill('box',object?.bounds);fill('crop',content?.crop)
      q('crop').hidden=content?.kind!=='image'
      q('position').querySelector('button').disabled=!object
      q('replace').checked=false
      q('replace').disabled=content?.kind!=='image'
      put('kind',chart?.kind||'column');put('title',chart?.title);put('legend',chart?.legend||'bottom')
      q('grid').checked=chart?.gridlines??true;q('labels').checked=chart?.data_labels??false
      put('data',chart?table(chart):'')
      const index=state.objects.indexOf(object)
      button('back',index>0);button('front',index>=0&&index+1<state.objects.length);button('remove',index>=0)
      q('chart').querySelector('button').textContent=chart?'Save chart data':'Add new chart'
      tableFields()
    }
    const previewStatus=message=>{
      const status=q('preview-status')
      status.textContent=message
      status.hidden=!message
    }
    async function preview(active,signal) {
      const target=q('preview')
      const url=active.prefix+'/slide.png?'+new URLSearchParams({revision:active.revision,id:active.slide})
      try {
        await SlidePreviews.show(target,url,{signal,priority:2,retry:true})
        if (!current(active) || signal.aborted || api.snapshot().revision!==active.revision) return
        target.hidden=false
        previewStatus('')
      } catch(error) {
        if (current(active) && !signal.aborted && api.snapshot().revision===active.revision
          && error.name!=='AbortError') previewStatus(error.message)
      }
    }
    async function load(id) {
      controller?.abort();controller=new AbortController()
      const active={prefix:api.prefix(),slide:api.slide(),revision:api.snapshot().revision,objects:[]}
      state=active;arrange.sync(active);stop();q('status').textContent='Loading saved slide…'
      q('preview').hidden=true
      q('preview').removeAttribute('src')
      previewStatus('')
      const signal=controller.signal
      try {
        const query=new URLSearchParams({revision:active.revision,slide:active.slide})
        const read=await api.request(active.prefix+'/slide-media?'+query,{signal})
        if (!current(active)) return
        active.objects=read.objects;active.ready=true
        q('object').replaceChildren(new Option('New object',''),...active.objects.map(item=>new Option(item.name||item.id,item.id)))
        put('object',active.objects.some(item=>item.id===id)?id:'')
        q('status').textContent=`Revision ${read.revision} · ${read.objects.length} objects`
        fields()
        arrange.sync(active)
        if (api.snapshot().revision===active.revision) preview(active,signal)
        else previewStatus('The saved slide changed. Reload to see its preview.')
      } catch(error) {
        if (current(active)) {q('preview').hidden=true;q('status').textContent='Reload the saved slide to continue.';stop(error.message)}
      }
    }
    async function update(make,id=value('object')) {
      const active=state
      if (!active?.ready||active.busy||!current(active)) return
      active.busy=true;stop()
      try {
        const edit=await make()
        if (!current(active)||api.snapshot().revision!==active.revision) throw Error('The slide changed. Reload before saving.')
        const saved=typeof edit==='string'?await api.history(edit,active.revision,stop):await api.apply([{op:'edit_slide_media',edit:{...edit,slide:active.slide}}],active.revision,stop)
        if (saved&&current(active)) await load(id)
      } catch(error) {if(current(active)) stop(error.message)}
      finally {active.busy=false}
    }
    const arrange=SlideArrange.mount({api,current,reload:()=>load(value('object'))})
    const fileData=async file=>{
      if (!file||file.size>4*1024*1024) throw Error('Choose one PNG or JPEG of 4 MiB or less.')
      const reader=new FileReader()
      return await new Promise((resolve,reject)=>{
        reader.onload=()=>resolve(String(reader.result).split(',')[1])
        reader.onerror=()=>reject(Error('Could not read the selected picture.'))
        reader.readAsDataURL(file)
      })
    }
    document.getElementById('open-slide-media').addEventListener('click',()=>{if(api.slide()){dialog.showModal();load()}})
    el('close','click',()=>dialog.close())
    dialog.addEventListener('close',()=>{arrange.sync(undefined);controller?.abort();q('preview').removeAttribute('src');document.getElementById('open-slide-media').focus({preventScroll:true})})
    el('reload','click',async()=>{try{await api.reload();if(dialog.open) await load(value('object'))}catch(error){stop(error.message)}})
    el('object','change',()=>{tableCell=[0,0];trackIndex=0;fields()})
    for(const action of ['undo','redo']) el(action,'click',()=>update(()=>action))
    el('remove','click',()=>{if(selected()) update(()=>({kind:'remove-object',id:value('object')}),'')})
    for(const [button,offset] of [['back',-1],['front',1]]) el(button,'click',()=>{
      const item=selected()
      if(item) update(()=>({kind:'move-object',id:item.id,index:state.objects.indexOf(item)+offset}))
    })
    submit('position',()=>{
      const object=selected();if(!object)return
      const box=numbers('box',4)
      if(box.some(v=>v==='')){stop('Enter each frame coordinate.');return}
      const patch={kind:'set-object',id:object.id,name:value('name'),bounds:box.map(Number)}
      if(object.content.kind==='image') patch.crop=numbers('crop',4).map(Number)
      update(()=>patch)
    })
    submit('picture',()=>{
      const file=q('file').files[0]
      const replacing=q('replace').checked&&selected()?.content.kind==='image'
      const id=replacing?selected().id:newId('picture')
      update(async()=>{
        const data=await fileData(file)
        return replacing?{kind:'replace-image',id,data}:{kind:'place-image',id,data,name:file.name}
      },id)
    })
    submit('add-table',()=>{
      const id=newId('table')
      tableCell=[0,0];trackIndex=0
      update(()=>({kind:'add-table',id,name:'Table',bounds:[160,110,640,300],
        rows:Number(value('table-rows')),columns:Number(value('table-columns'))}),id)
    })
    submit('table-style',()=>tableEdit([{op:'set-style',preset:value('table-preset'),header_row:q('table-header').checked,banded_rows:q('table-bands').checked}]))
    for(const [axis,i] of [['row',0],['column',1]]) {
      el('table-'+axis,'change',()=>{tableCell[i]=Number(value('table-'+axis));cellFields()})
    }
    el('cell-custom-fill','change',()=>{q('cell-fill').disabled=!q('cell-custom-fill').checked})
    el('cell-custom-text-color','change',()=>{q('cell-text-color').disabled=!q('cell-custom-text-color').checked})
    submit('table-cell',()=>tableEdit([{op:'set-cells',cells:[{
      row:tableCell[0],column:tableCell[1],text:value('cell-text'),
      align:value('cell-align'),vertical:value('cell-vertical'),
      text_style:{
        ...(value('cell-size')?{size:Number(value('cell-size'))}:{}),
        ...(value('cell-bold')?{bold:value('cell-bold')==='true'}:{}),
        ...(value('cell-italic')?{italic:value('cell-italic')==='true'}:{}),
        ...(q('cell-custom-text-color').checked?{color:value('cell-text-color')}:{})
      },
      ...(q('cell-custom-fill').checked?{fill:value('cell-fill')}:{clear_fill:true})
    }]}]))
    el('track-axis','change',()=>{trackIndex=0;trackFields()})
    el('track-index','change',()=>{trackIndex=Number(value('track-index'));trackFields()})
    submit('table-tracks',()=>tableEdit([{op:'resize-track',axis:value('track-axis'),index:trackIndex,
      size:Number(value('track-size')),keep_total:!q('track-total').disabled&&q('track-total').checked}]))
    el('track-insert-before','click',()=>tableEdit([{op:'insert-track',axis:value('track-axis'),index:trackIndex,after:false}]))
    el('track-insert','click',()=>tableEdit([{op:'insert-track',axis:value('track-axis'),index:trackIndex,after:true}]))
    for(const key of ['track-range-first','track-range-last']) el(key,'change',trackFields)
    el('track-distribute','click',()=>tableEdit([{
      op:'distribute-tracks',axis:value('track-axis'),
      range:[Number(value('track-range-first')),Number(value('track-range-last'))]
    }]))
    el('track-remove','click',()=>tableEdit([{op:'remove-track',axis:value('track-axis'),index:trackIndex}]))
    submit('chart',()=>{
      const existing=selected()?.content.kind==='chart'?selected():null
      const id=existing?.id||newId('chart')
      update(()=>({kind:'set-chart',id,chart:{kind:value('kind'),title:value('title'),legend:value('legend'),gridlines:q('grid').checked,data_labels:q('labels').checked,...parse(value('data'))}}),id)
    })
    return {
      leave() { if (dialog.open) dialog.close() },
      syncPreview() {
        if (!state || !current(state) || api.snapshot().revision===state.revision) return
        q('preview').hidden=true
        q('preview').removeAttribute('src')
        previewStatus('The saved slide changed. Reload to see its preview.')
        arrange.invalidate()
      }
    }
  }
  return {mount,markup}
})()
