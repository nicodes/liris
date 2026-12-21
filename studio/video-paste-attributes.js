/* global $, doc, mode, projectPrefix, busy, request, reloadState, focusControl, saveDownload */
const VideoPasteAttributes = (() => {
  const get = name => $('#video-paste-attributes-' + name)
  const usable = () => mode === 'video' && Boolean(doc?.timeline)
  const clips = () => doc.layers.filter(layer=>layer.raster && layer.span && !layer.guide)
  const groups = ['framing','opacity','blend','grade']
  let session
  const markup = () => `
    <dialog id="video-paste-attributes-dialog" aria-labelledby="video-paste-attributes-title">
      <header class="line between"><h2 id="video-paste-attributes-title">Paste picture attributes</h2>
        <button type="button" id="video-paste-attributes-close">Close</button></header>
      <label>Source picture<select id="video-paste-attributes-source"></select></label>
      <details id="video-paste-attributes-portable">
        <summary>Portable grade preset</summary>
        <label>Preset name<input id="video-paste-attributes-preset-name" maxlength="80" value="Clip grade"></label>
        <button type="button" id="video-paste-attributes-export">Download source grade</button>
        <label>Grade preset JSON<input id="video-paste-attributes-preset-file" type="file" accept=".json,application/json"></label>
        <button type="button" id="video-paste-attributes-use-clip" hidden>Use saved clip source</button>
        <p id="video-paste-attributes-preset-label"></p>
      </details>
      <fieldset id="video-paste-attributes-groups"><legend>Attributes to replace</legend>
        <label><input name="framing" type="checkbox"> Framing</label>
        <label><input name="opacity" type="checkbox"> Opacity</label>
        <label><input name="blend" type="checkbox"> Blend</label>
        <label><input name="grade" type="checkbox"> Grade</label>
      </fieldset>
      <fieldset id="video-paste-attributes-targets"><legend>Target pictures</legend>
        <ul id="video-paste-attributes-list"></ul>
      </fieldset>
      <p id="video-paste-attributes-status" role="status"></p>
      <div class="publication-actions">
        <button type="button" id="video-paste-attributes-review">Review attributes</button>
        <button type="button" id="video-paste-attributes-refresh" hidden>Review latest revision</button>
        <button type="button" id="video-paste-attributes-apply">Replace reviewed attributes</button>
      </div>
      <ul id="video-paste-attributes-changes"></ul>
      <div class="publication-actions" id="video-paste-attributes-proof-controls" hidden>
        <label>Proof target<select id="video-paste-attributes-proof-target"></select></label>
        <button type="button" id="video-paste-attributes-proof">Compare first frame</button>
      </div>
      <div id="video-paste-attributes-frames" hidden>
        <figure><img id="video-paste-attributes-before" alt="Before the reviewed paste"><figcaption>Before</figcaption></figure>
        <figure><img id="video-paste-attributes-after" alt="After the reviewed paste"><figcaption>After</figcaption></figure>
      </div>
    </dialog>`

  function selection() {
    const targets=[...get('list').querySelectorAll('input:checked')].map(input=>input.value)
    if (session?.presetMode) return {preset:session.preset, targets, groups:['grade']}
    return {
      source:get('source').value,
      targets,
      groups:groups.filter(group=>get('groups').querySelector(`[name="${group}"]`).checked),
    }
  }

  function clear() {
    session.plan = null
    get('changes').replaceChildren()
    get('frames').hidden = true
    for (const name of ['before','after']) get(name).removeAttribute('src')
  }

  function sync() {
    const state = session
    if (!state) return
    if (!usable() || state.prefix !== projectPrefix) {
      if (get('dialog').open) get('dialog').close()
      return
    }
    const stale = state.revision !== doc.revision
    if (stale && state.kind !== 'apply') {
      clear()
      state.message = 'The timeline changed. Review the latest revision before replacing attributes.'
    }
    const pending = Boolean(state.kind)
    const selected = selection()
    const locked = pending || stale || busy
    get('review').disabled = locked || (state.presetMode && !state.preset) || !selected.targets.length || selected.targets.length > 24 || !selected.groups.length
    get('apply').disabled = locked || !state.plan
    get('refresh').hidden = !stale
    get('refresh').disabled = pending
    get('source').disabled = pending || state.presetMode
    get('groups').disabled = pending || state.presetMode
    get('groups').hidden = state.presetMode
    get('preset-name').disabled = pending || state.presetMode
    get('preset-file').disabled = pending
    get('export').disabled = locked || state.presetMode || !selected.source
    get('use-clip').hidden = !state.presetMode
    get('use-clip').disabled = pending
    get('preset-label').textContent = state.preset ? `Loaded ${state.preset.name}. Only grade will be replaced.` : ''
    get('targets').disabled = pending
    get('close').disabled = state.kind === 'apply'
    get('proof-controls').hidden = !state.plan
    get('proof').disabled = locked
    get('status').textContent = state.message
  }

  function targets(remember=[]) {
    const source = session?.presetMode ? null : get('source').value
    get('list').replaceChildren(...clips().filter(layer=>layer.id!==source).map(layer=>{
      const li = document.createElement('li'), label = document.createElement('label'), checkbox = document.createElement('input')
      checkbox.type = 'checkbox'
      checkbox.value = layer.id
      checkbox.checked = remember.includes(layer.id)
      label.append(checkbox,document.createTextNode(` ${layer.name || layer.id} (${layer.id})`))
      li.append(label)
      return li
    }))
  }

  function populate(source,picks) {
    get('source').replaceChildren(...clips().map(layer=>new Option(`${layer.name || layer.id} (${layer.id})`,layer.id)))
    if (clips().some(layer=>layer.id===source)) get('source').value = source
    targets(picks)
  }

  function show(result) {
    const records = Object.entries(result.review.targets)
    get('changes').replaceChildren(...records.map(([id,row])=>{
      const line = document.createElement('li')
      const summary = [id,row.status,row.reason].filter(Boolean)
      for (const [group,data] of Object.entries(row.groups || {})) {
        const fmt = value => {
          if (group==='grade') return `${value.exposure} stops, ${value.contrast}% contrast, ${value.saturation}% saturation`
          return group==='framing' ? JSON.stringify(value) : String(value)
        }
        summary.push(data.reason ? `${group}: ${data.reason}` : `${group}: ${fmt(data.before)} → ${fmt(data.after)}`)
      }
      if (row.appearance_dependency) summary.push('Saved keys, masks or effects can still affect this shot')
      if (row.linked_audio) summary.push('Linked audio retained')
      line.textContent = summary.join(' · ')
      return line
    }))
    const previous = get('proof-target').value
    get('proof-target').replaceChildren(...records.map(([id])=>new Option(id,id)))
    if (records.some(([id])=>id===previous)) get('proof-target').value = previous
    if (result.proof) {
      for (const name of ['before','after']) get(name).src = 'data:image/png;base64,'+result.proof[name]
      get('frames').hidden = false
    }
    session.message = result.review.can_apply
      ? `${result.review.changed_targets} target pictures ready · Revision ${result.revision}`
      : `No applicable paste · Revision ${result.revision}. Review the selected groups and affected targets.`
    if (result.proof) session.message += ` · Composite frame ${result.proof.frame}`
  }

  async function call(kind) {
    const state = session
    if (!state || state.kind || state.revision !== doc.revision) return
    const applying = kind==='apply'
    const body = {revision:state.revision,spec:selection()}
    if (applying) body.plan = state.plan
    if (kind==='proof') body.proof = get('proof-target').value
    if (!applying && kind!=='proof') clear()
    const controller = new AbortController()
    state.controller = controller
    state.kind = kind
    state.message = applying ? 'Replacing reviewed attributes…' : 'Reviewing saved picture attributes…'
    sync()
    try {
      const result = await request(state.prefix+'/'+(applying?'paste-attributes':'preview-paste-attributes'),
        {method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify(body),signal:controller.signal})
      if (session!==state || controller.signal.aborted) return
      if (applying) {
        await reloadState()
        if (session!==state) return
        state.revision = doc.revision
        clear()
        state.message = `Attributes replaced · Revision ${doc.revision}. Use Undo to restore all target pictures.`
      } else if (result.revision===state.revision && doc.revision===state.revision) {
        state.plan = result.plan
        show(result)
      }
    } catch (error) {
      if (session===state && !controller.signal.aborted) {
        clear()
        state.message = error.message
        if (applying) await reloadState().catch(()=>{})
      }
    } finally {
      state.kind = null
      sync()
    }
  }

  async function readPreset() {
    const state=session, file=get('preset-file').files[0]
    if (!state || state.kind || !file) return
    const chosen=selection().targets
    state.presetMode=true
    state.preset=null
    clear()
    targets(chosen)
    if (!file.size || file.size > 8192) {
      state.message='Choose a nonempty clip grade JSON file of at most 8 KiB.'
      sync()
      return
    }
    const controller=new AbortController()
    state.controller=controller
    state.kind='preset'
    state.message='Validating portable grade settings…'
    sync()
    try {
      const preset=await request(state.prefix+'/read-clip-grade-preset',{
        method:'POST',headers:{'Content-Type':'application/json'},body:file,signal:controller.signal,
      })
      if (state===session && !controller.signal.aborted) {
        state.preset=preset
        state.message='Choose target pictures for the loaded grade.'
      }
    } catch(error) {
      if (state===session && !controller.signal.aborted) state.message=error.message
    } finally {
      state.kind=null
      sync()
    }
  }

  async function downloadPreset() {
    const state=session
    if (!state || state.kind || state.presetMode || state.revision!==doc.revision) return
    const controller=new AbortController()
    state.controller=controller
    state.kind='export'
    sync()
    try {
      const preset=await request(state.prefix+'/export-clip-grade',{
        method:'POST',headers:{'Content-Type':'application/json'},signal:controller.signal,
        body:JSON.stringify({revision:state.revision,id:get('source').value,name:get('preset-name').value.trim()}),
      })
      if (session!==state || controller.signal.aborted || state.revision!==doc.revision) return
      saveDownload(new Blob([JSON.stringify(preset,null,2)+'\n'],{type:'application/json'}),'clip-grade.json')
      state.message=`Exported ${preset.name} · Revision ${state.revision}`
    } catch(error) {
      if (state===session && !controller.signal.aborted) state.message=error.message
    } finally {
      state.kind=null
      sync()
    }
  }

  function mount() {
    get('open').addEventListener('click',()=>{
      if (!usable() || busy) return
      session = {prefix:projectPrefix,revision:doc.revision,message:'Choose a source, targets and attribute groups.'}
      get('preset-file').value=''
      get('preset-name').value='Clip grade'
      get('portable').open=false
      for (const input of get('groups').querySelectorAll('input')) input.checked = false
      populate(doc.selection,[])
      clear()
      get('dialog').showModal()
      sync()
    })
    get('dialog').addEventListener('cancel',event=>{if(session?.kind==='apply')event.preventDefault()})
    get('dialog').addEventListener('close',()=>{
      session?.controller?.abort()
      session = null
      focusControl(get('open'))
    })
    get('close').addEventListener('click',()=>get('dialog').close())
    for (const name of ['source','groups','targets']) get(name).addEventListener('change',()=>{
      if (name==='source') targets(selection().targets)
      clear()
      session.message = 'Review the updated selection.'
      sync()
    })
    get('preset-file').addEventListener('change',readPreset)
    get('export').addEventListener('click',downloadPreset)
    get('use-clip').addEventListener('click',()=>{
      const chosen=selection().targets
      session.presetMode=false
      session.preset=null
      get('preset-file').value=''
      targets(chosen)
      clear()
      session.message='Choose attributes to copy from the saved clip.'
      sync()
    })
    get('proof-target').addEventListener('change',()=>{get('frames').hidden=true})
    get('review').addEventListener('click',()=>call('review'))
    get('apply').addEventListener('click',()=>call('apply'))
    get('proof').addEventListener('click',()=>call('proof'))
    get('refresh').addEventListener('click',async()=>{
      const state=session, selected=selection()
      try {
        await reloadState()
        if (session!==state) return
        state.revision=doc.revision
        populate(selected.source || get('source').value,selected.targets)
        clear()
        state.message=`Revision ${doc.revision} loaded. Review the selection again.`
      } catch(error) {
        if (session===state) state.message=error.message
      }
      sync()
    })
  }
  return {markup,mount,sync}
})()
