const EpisodeCaptionEditor=(()=>{
  const field=id=>document.querySelector('#episode-caption-'+id)
  const pass=id=>document.querySelector('#episode-publication-pass-'+id)
  const PAGE=12, MAX=512, JSON_LIMIT=300000, UNDO=32
  const projects=new Map()
  let drafts=new Map(), current, notify

  function markup() {
    return `<section id="episode-caption-editor" aria-label="Visual caption cue editor" hidden>
      <div class="episode-actions" id="episode-caption-draft-actions">
        <button id="episode-caption-latest" type="button" hidden>Review latest clip timing</button>
        <button id="episode-caption-undo" type="button">Undo local edit</button>
        <button id="episode-caption-discard" type="button">Discard local edits</button>
        <button id="episode-caption-confirm-discard" type="button" hidden>Discard this draft</button>
        <button id="episode-caption-cancel-discard" type="button" hidden>Keep draft</button>
      </div>
      <p id="episode-caption-message" role="status"></p>
      <div class="episode-caption-picker">
        <label>Find cues<input id="episode-caption-find" type="search" placeholder="Words, cue ID or time"></label>
        <div class="episode-actions">
          <button id="episode-caption-prev" type="button">Previous cue</button>
          <button id="episode-caption-next" type="button">Next cue</button>
        </div>
        <p id="episode-caption-count" aria-live="polite"></p>
        <ol id="episode-caption-list" aria-label="Caption cues"></ol>
        <div class="episode-actions">
          <button id="episode-caption-earlier" type="button">Previous 12</button>
          <button id="episode-caption-later" type="button">Next 12</button>
        </div>
      </div>
      <fieldset id="episode-caption-detail">
        <legend id="episode-caption-heading">Selected cue</legend>
        <label>Cue wording<textarea id="episode-caption-text" rows="2"></textarea></label>
        <div class="episode-caption-timing">
          <label>Clip start (seconds)<input id="episode-caption-start" type="text" inputmode="decimal" maxlength="24"></label>
          <label>Clip end (seconds)<input id="episode-caption-end" type="text" inputmode="decimal" maxlength="24"></label>
        </div>
        <p id="episode-caption-program"></p>
        <ul id="episode-caption-warnings" aria-label="Selected cue guidance"></ul>
        <div class="episode-actions">
          <button id="episode-caption-add" type="button">Add cue after</button>
          <button id="episode-caption-merge" type="button">Merge with next</button>
          <button id="episode-caption-remove" type="button">Remove cue</button>
        </div>
        <div class="episode-caption-split">
          <label>Split at clip seconds<input id="episode-caption-split-time" type="text" inputmode="decimal" maxlength="24"></label>
          <button id="episode-caption-split" type="button">Split cue</button>
          <p>Place the wording cursor where the second cue should begin.</p>
        </div>
      </fieldset>
    </section>
    <details id="episode-caption-advanced" hidden>
      <summary>Advanced JSON</summary>
      <label for="episode-publication-pass-cues">Caption cues JSON</label>
      <textarea id="episode-publication-pass-cues" rows="8" spellcheck="false" maxlength="${JSON_LIMIT}"></textarea>
      <div class="episode-actions">
        <button id="episode-caption-use-json" type="button">Use JSON in cue editor</button>
        <button id="episode-caption-download" type="button">Download cue JSON</button>
        <button id="episode-caption-choose" type="button">Load cue JSON file</button>
        <input id="episode-caption-file" type="file" accept=".json,application/json" hidden>
      </div>
      <p>JSON uses integer microseconds relative to the approved clip. It can be previewed here or loaded into the visual editor.</p>
    </details>`
  }

  function seconds(us) {
    if (!Number.isSafeInteger(us) || us<0) return '—'
    const whole=Math.floor(us/1000000)
    return whole+'.'+String(us%1000000).padStart(6,'0')
  }

  function parseTime(text) {
    const value=text.trim()
    if (!/^\d+(?:\.\d{0,6})?$/.test(value) || value.length>24) return null
    const [whole,fraction='']=value.split('.')
    const us=BigInt(whole)*1000000n+BigInt(fraction.padEnd(6,'0'))
    return us<=BigInt(Number.MAX_SAFE_INTEGER)?Number(us):null
  }

  const copy=cue=>({id:cue.id,start_us:cue.start_us,end_us:cue.end_us,text:cue.text})
  const from=info=>info.saved?.cues.map(copy) ?? info.generated.map((cue,index)=>({...copy(cue),id:'cue-'+(index+1)}))
  const state=draft=>({
    cues:draft.cues,raw:draft.raw,index:draft.index,
    allow:draft.allow,ack:draft.ack
  })

  function fresh(info,revision) {
    const cues=from(info), allow=Boolean(info.saved?.allow_uncovered)
    return {
      info,revision,latest:{info,revision},cues,baseline:cues,index:0,raw:null,allow,baselineAllow:allow,
      ack:false,undo:[],query:'',offset:0,message:'',dirty:false,
    }
  }

  function load(info,revision,project) {
    if (!projects.has(project)) projects.set(project,new Map())
    drafts=projects.get(project)
    current=drafts.get(info.clip)
    if (!current || !current.dirty) {
      current=fresh(info,revision)
    } else {
      current.latest={info,revision}
    }
    field('find').value=current.query
    field('advanced').hidden=false
    field('advanced').open=current.raw!==null
    render(true)
  }

  function close() {
    current=undefined
    field('editor').hidden=true
    field('advanced').hidden=true
    pass('cues').readOnly=true
  }

  function saved(clip) {
    drafts.delete(clip)
    if (current?.info.clip===clip) current.dirty=false
  }

  function sync(revision,pending) {
    if (!current) return
    current.activeRevision=revision
    current.pending=pending
    render()
  }

  const stale=()=>current.activeRevision!==undefined && current.activeRevision!==current.revision
  const blocked=()=>!current || current.pending || stale()
  const selected=()=>current.cues[current.index]
  const ready=()=>!!current && !blocked()
  const revision=()=>current?.revision
  const status=text=>{if(current){current.message=text;render()}}

  function getValue(cue,key) {
    return cue?.[key+'Input'] ?? seconds(cue?.[key+'_us'])
  }

  function jsonText() {
    if (current.raw!==null) return current.raw
    if (current.cues.some(cue=>cue.start_us===null || cue.end_us===null))
      throw Error('Correct incomplete clip times before converting the visual draft to JSON.')
    return JSON.stringify(current.cues.map(copy),null,2)
  }

  function spec() {
    if (!ready()) return
    const cues=current.raw===null
      ? current.cues.map(copy)
      : JSON.parse(current.raw)
    if (!Array.isArray(cues)) throw Error('Enter a JSON array of caption cues.')
    if (current.raw===null && cues.some(cue=>cue.start_us===null || cue.end_us===null))
      throw Error('Enter complete clip times with up to six decimal places before previewing.')
    return {
      clip:current.info.clip,cues,allow_uncovered:current.allow,
      acknowledge_corrections:current.ack ? current.info.hidden_corrections.map(item=>item.id) : [],
    }
  }

  function record(group) {
    if (!group || current.gesture!==group) {
      const previous=state(current)
      if (previous.raw!==null) current.undo=current.undo.filter(item=>item.raw===null)
      current.undo.push(previous)
      if (current.undo.length>UNDO) current.undo.shift()
    }
    current.gesture=group
  }

  function change(update,group) {
    if (blocked()) return
    record(group)
    update(current)
    current.dirty=true
    current.message=''
    current.confirmDiscard=false
    drafts.set(current.info.clip,current)
    notify()
    render()
  }

  function replace(cue) {
    current.cues=current.cues.map((item,i)=>i===current.index?cue:item)
  }

  function focusCue(index,focus) {
    current.gesture=undefined
    if (index!==current.index) {
      current.index=index
      current.splitFor=undefined
    }
    const match=matches().indexOf(index)
    if (match>=0) current.offset=Math.floor(match/PAGE)*PAGE
    render()
    if (focus) field('list').querySelector('[aria-current=true]')?.focus()
  }

  function matches() {
    const query=current.query.trim().toLocaleLowerCase()
    return current.cues.flatMap((cue,index)=>{
      const start=seconds(cue.start_us)
      const program=seconds(cue.start_us===null?null:cue.start_us+current.info.start_us)
      const label=`${cue.id} ${cue.text} ${start} ${program}`.toLocaleLowerCase()
      return !query || label.includes(query)?[index]:[]
    })
  }

  function warnings(cue) {
    if (!cue) return []
    const messages=[], {start_us:start,end_us:end,text}=cue, duration=end-start
    const previous=current.cues[current.index-1], next=current.cues[current.index+1]
    if (start===null || end===null) messages.push('Use seconds with up to six decimal places.')
    else if (end<=start) messages.push('End must be after start.')
    else {
      if (end>current.info.duration_us) messages.push('Cue extends beyond the approved clip.')
      if (duration<500000) messages.push('Short cue · less than 0.5 seconds.')
      if (duration>7000000) messages.push('Long cue · more than 7 seconds.')
      if (previous?.end_us>start || (next?.start_us!==null && next?.start_us<end)) messages.push('Overlaps an adjacent cue.')
      const count=[...text.replaceAll('\n','')].length
      if (count*1000000>20*duration) messages.push('Fast reading pace · more than 20 characters per second.')
    }
    const lines=text.split('\n')
    if (!text.trim() || lines.length>2 || lines.some(line=>[...line].length>42) || text.endsWith('\n'))
      messages.push('Use one or two lines of up to 42 characters. The native preview checks the complete pass.')
    return messages
  }

  function node(tag,text) {
    const el=document.createElement(tag)
    el.textContent=text
    return el
  }

  function render(force=false) {
    if (!current) return
    const cue=selected(), invalid=blocked(), raw=current.raw!==null, editing=invalid || raw
    field('editor').hidden=false
    field('latest').hidden=!stale()
    field('latest').disabled=current.pending || current.latest.revision!==current.activeRevision
    field('message').textContent=stale()
      ?'The project changed. Your draft is kept. Review the latest clip timing before previewing.'
      :current.message || (raw?'Advanced JSON has unapplied edits. Preview it directly or load it into the cue editor.':'')
    field('undo').disabled=current.pending || !current.undo.length
    field('discard').disabled=current.pending || !current.dirty
    field('confirm-discard').hidden=!current.confirmDiscard
    field('cancel-discard').hidden=!current.confirmDiscard
    pass('uncovered').checked=current.allow
    pass('ack').checked=current.ack
    pass('ack-label').hidden=!current.info.hidden_corrections.length
    pass('uncovered').disabled=invalid
    pass('ack').disabled=invalid
    pass('cues').readOnly=invalid
    field('use-json').disabled=invalid || !raw
    field('choose').disabled=invalid
    const syncJSON=force || (field('advanced').open && document.activeElement!==pass('cues'))
    if (syncJSON) {
      try {pass('cues').value=jsonText()}
      catch {pass('cues').value='';pass('cues').readOnly=true}
    }

    const found=matches()
    current.offset=Math.min(current.offset,Math.max(0,Math.floor((found.length-1)/PAGE)*PAGE))
    const page=found.slice(current.offset,current.offset+PAGE)
    const matched=found.indexOf(current.index)
    field('count').textContent=found.length
      ?`Showing ${current.offset+1}–${current.offset+page.length} of ${found.length} ${current.query?'matches':'cues'}`
      :current.query?'No matching cues.':'No cues. Add one to start.'
    const list=field('list')
    const listKey=JSON.stringify(page.map(i=>[i,current.cues[i],i===current.index]))
    if (list.dataset.key!==listKey) {
      const focus=list.contains(document.activeElement)?document.activeElement.dataset.cue:undefined
      list.dataset.key=listKey
      list.replaceChildren(...page.map(i=>{
        const item=current.cues[i], li=node('li',''), button=node('button','')
        button.type='button';button.dataset.cue=String(i)
        if (i===current.index) button.setAttribute('aria-current','true')
        const number=node('strong',String(i+1));number.setAttribute('aria-hidden','true')
        const body=node('span','')
        body.append(node('small',`${seconds(item.start_us)}–${seconds(item.end_us)} clip seconds`),
          node('span',item.text.replaceAll('\n',' ') || 'Empty cue'))
        button.append(number,body)
        button.setAttribute('aria-label',`Cue ${i+1}: ${item.text.replaceAll('\n',' ') || 'Empty cue'}`)
        li.append(button)
        return li
      }))
      if (focus!==undefined) list.querySelector(`[data-cue="${focus}"]`)?.focus({preventScroll:true})
    }
    field('prev').disabled=!found.length || matched===0
    field('next').disabled=!found.length || matched===found.length-1
    field('earlier').disabled=current.offset===0
    field('later').disabled=current.offset+PAGE>=found.length
    field('heading').textContent=cue?`Cue ${current.index+1} of ${current.cues.length} · ${cue.id}`:'Selected cue'
    for (const [id,value] of [
      ['text',cue?.text ?? ''],['start',cue?getValue(cue,'start'):''],['end',cue?getValue(cue,'end'):'']
    ]) {
      const input=field(id)
      if ((force || document.activeElement!==input) && input.value!==value) input.value=value
      input.disabled=editing || !cue
    }
    const offset=current.info.start_us
    field('program').textContent=cue && cue.start_us!==null && cue.end_us!==null
      ?`Program ${seconds(offset+cue.start_us)}–${seconds(offset+cue.end_us)} s`:''
    const messages=warnings(cue), following=current.cues[current.index+1]
    if (cue && following && cue.end_us!==null && following.start_us>cue.end_us)
      messages.push(`Merging with the next cue spans a ${seconds(following.start_us-cue.end_us)} s gap.`)
    field('warnings').replaceChildren(...messages.map(text=>node('li',text)))
    field('add').disabled=editing || current.cues.length>=MAX
    field('merge').disabled=editing || !following || !cue
    field('remove').disabled=editing || !cue
    field('split-time').disabled=field('split').disabled=editing || !cue || current.cues.length>=MAX
    if (current.splitFor!==cue?.id) {
      current.splitFor=cue?.id
      field('split-time').value=cue && cue.start_us!==null && cue.end_us!==null
        ?seconds(cue.start_us+Math.floor((cue.end_us-cue.start_us)/2)):''
      current.caret=undefined
    }
  }

  function newId(cues) {
    const known=new Set(cues.map(cue=>cue.id))
    let index=1
    while (known.has('cue-'+index)) index++
    return 'cue-'+index
  }

  function structure(action) {
    if (blocked() || current.raw!==null) return
    const cue=selected(), next=current.cues[current.index+1]
    let cues=current.cues.slice(), index=current.index
    if (action==='add') {
      if (cue && cue.end_us===null || next?.start_us===null) return status('Correct the neighboring cue times before inserting.')
      const start=cue?.end_us ?? 0, limit=next?.start_us ?? current.info.duration_us
      const end=Math.min(start+2000000,limit,current.info.duration_us)
      if (end<=start) return status('There is no free interval after this cue. Adjust a boundary or split an existing cue.')
      if (cue) index++
      cues.splice(index,0,{id:newId(cues),start_us:start,end_us:end,text:''})
    } else if (action==='remove') {
      cues.splice(index,1)
      index=Math.max(0,Math.min(index,cues.length-1))
    } else if (action==='merge') {
      if (cue.start_us===null || next.end_us===null || next.end_us<=cue.start_us)
        return status('Correct the selected cue times before merging.')
      cues.splice(index,2,{id:cue.id,start_us:cue.start_us,end_us:next.end_us,text:[cue.text,next.text].filter(Boolean).join('\n')})
    } else {
      const at=parseTime(field('split-time').value), cursor=current.caret
      if (at===null || cue.start_us===null || cue.end_us===null || at<=cue.start_us || at>=cue.end_us)
        return status('Enter a split time inside the selected cue (clip seconds).')
      const boundary=cursor>0 && cursor<cue.text.length
        && [...new Intl.Segmenter().segment(cue.text)].some(part=>part.index===cursor)
      if (!boundary || !cue.text.slice(0,cursor).trim() || !cue.text.slice(cursor).trim())
        return status('Place the wording cursor between the two parts of the cue.')
      cues.splice(index,1,{id:cue.id,start_us:cue.start_us,end_us:at,text:cue.text.slice(0,cursor).trimEnd()},
        {id:newId(cues),start_us:at,end_us:cue.end_us,text:cue.text.slice(cursor).trimStart()})
      index++
    }
    change(draft=>{draft.cues=cues;draft.index=index;draft.query='';draft.offset=Math.floor(index/PAGE)*PAGE;draft.splitFor=undefined})
    field('find').value=''
    render(true)
    if (action!=='remove' && selected()) field('text').focus()
  }

  function importJSON() {
    try {
      const cues=JSON.parse(current.raw)
      if (!Array.isArray(cues) || cues.length>MAX || cues.some(cue=>
        !cue || typeof cue!=='object' || Array.isArray(cue) || Object.keys(cue).length!==4
        || typeof cue.id!=='string' || typeof cue.text!=='string'
        || ![cue.start_us,cue.end_us].every(value=>Number.isSafeInteger(value) && value>=0)))
        throw Error('The cue editor needs an array of up to 512 cues with id, text, start_us and end_us fields.')
      change(draft=>{draft.cues=cues.map(copy);draft.raw=null;draft.index=0;draft.offset=0;draft.query='';draft.splitFor=undefined})
      field('find').value=''
      field('advanced').open=false
      if (selected()) field('text').focus()
    } catch(error) {status(error.message)}
  }

  function mount(onChange) {
    notify=onChange
    window.addEventListener('beforeunload',event=>{
      if (![...projects.values()].some(project=>project.size)) return
      event.preventDefault()
      event.returnValue=''
    })
    field('find').oninput=event=>{
      if (!current) return
      current.query=event.target.value;current.offset=0
      const first=matches()[0]
      if (first===undefined) render()
      else focusCue(first)
    }
    field('list').onclick=event=>{
      const button=event.target.closest('[data-cue]')
      if (button && current) focusCue(Number(button.dataset.cue),true)
    }
    for (const [id,direction] of [['prev',-1],['next',1]]) field(id).onclick=()=>{
      const found=matches(), pos=found.indexOf(current.index)
      const choice=found[pos<0?(direction<0?found.length-1:0):pos+direction]
      if (choice!==undefined) focusCue(choice)
    }
    for (const [id,direction] of [['earlier',-1],['later',1]]) field(id).onclick=()=>{
      const offset=current.offset+PAGE*direction
      const target=matches()[offset]
      if (target!==undefined) focusCue(target)
    }
    for (const id of ['add','split','merge','remove']) field(id).onclick=()=>structure(id)
    for (const id of ['text','start','end']) {
      const input=field(id)
      input.oninput=()=>{
        const value=input.value
        change(()=>{
          const cue={...selected()}
          if (id==='text') {cue.text=value;current.caret=input.selectionStart}
          else {cue[id+'_us']=parseTime(value);cue[id+'Input']=value}
          replace(cue)
        },id)
      }
      input.onblur=()=>{if(current)current.gesture=undefined}
    }
    const wording=field('text')
    for (const type of ['select','keyup','pointerup','blur'])
      wording.addEventListener(type,()=>{if(current)current.caret=wording.selectionStart})
    pass('uncovered').oninput=event=>change(draft=>{draft.allow=event.target.checked})
    pass('ack').oninput=event=>change(draft=>{draft.ack=event.target.checked})
    pass('cues').oninput=event=>change(draft=>{draft.raw=event.target.value},'json')
    pass('cues').onblur=()=>{if(current)current.gesture=undefined}
    field('advanced').ontoggle=()=>{if (current && field('advanced').open)render(true)}
    field('use-json').onclick=importJSON
    field('download').onclick=()=>{
      try {
        const url=URL.createObjectURL(new Blob([jsonText()],{type:'application/json'}))
        const link=node('a','');link.href=url;link.download='caption-cues.json';link.click()
        setTimeout(()=>URL.revokeObjectURL(url),1000)
      } catch(error){status(error.message)}
    }
    field('choose').onclick=()=>field('file').click()
    field('file').onchange=async event=>{
      const file=event.target.files[0], draft=current
      event.target.value=''
      if (!file || blocked()) return
      try {
        if (file.size>JSON_LIMIT) throw Error('Choose a cue JSON file of at most 300,000 bytes.')
        const text=new TextDecoder('utf-8',{fatal:true}).decode(await file.arrayBuffer())
        if (current!==draft || blocked()) return
        change(value=>{value.raw=text})
        render(true)
      } catch(error){if(current===draft)status(error.message)}
    }
    field('undo').onclick=()=>{
      const previous=current.undo.pop()
      if (!previous) return
      Object.assign(current,previous,{gesture:undefined,splitFor:undefined,message:'Local edit undone.',confirmDiscard:false})
      current.dirty=current.cues!==current.baseline || current.raw!==null || current.allow!==current.baselineAllow || current.ack
      if (!current.dirty) drafts.delete(current.info.clip)
      notify();render(true)
    }
    field('discard').onclick=()=>{current.confirmDiscard=true;current.message='Discard all local edits for this clip?';render();field('cancel-discard').focus()}
    field('cancel-discard').onclick=()=>{current.confirmDiscard=false;current.message='';render();field('discard').focus()}
    field('confirm-discard').onclick=()=>{
      const {info,revision}=current.latest
      drafts.delete(info.clip)
      current=fresh(info,revision)
      field('find').value=''
      notify();render(true)
      pass('preview').focus()
    }
    field('latest').onclick=()=>{
      const {info,revision}=current.latest
      current.info=info;current.revision=revision;current.ack=false;current.gesture=undefined
      for (const previous of current.undo) previous.ack=false
      current.message='Draft kept at its clip-relative times. Review its updated program times and preview again.'
      notify();render(true);pass('preview').focus()
    }
  }

  return {markup,mount,load,close,saved,sync,ready,revision,spec,status,seconds}
})()
