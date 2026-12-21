const VideoThroughEdits = (() => {
  const field = name => document.getElementById('through-edits-' + name)
  const markup = () => `
    <dialog id="through-edits-dialog" aria-labelledby="through-edits-title">
      <header class="video-cut-header">
        <h2 id="through-edits-title">Through edits</h2>
        <button type="button" id="through-edits-close">Close</button>
      </header>
      <p>Join a continuous shot while preserving all timeline frames and linked sound samples.</p>
      <label>Cut <select id="through-edits-cut"></select></label>
      <p id="through-edits-status" role="status"></p>
      <dl id="through-edits-plan" hidden></dl>
      <footer class="video-cut-actions">
        <button type="button" id="through-edits-reload">Review latest timeline</button>
        <button type="button" id="through-edits-preview" disabled>Preview join</button>
        <button type="button" id="through-edits-apply" class="cta" disabled>Join the cut</button>
      </footer>
    </dialog>`

  function mount(api) {
    const dialog = field('dialog')
    const option = field('cut')
    let current
    const status = text => {field('status').textContent=text}
    const live = session => Boolean(session && current===session && dialog.open && api.prefix()===session.prefix)
    const selected = () => option.value==='' ? undefined : current?.choices?.[Number(option.value)]
    function synchronize(session) {
      if (!live(session)) return
      const cut=selected()
      const unavailable = session.revision!==api.revision() || session.stale || session.busy
      option.disabled = unavailable || !session.choices?.length
      field('reload').disabled = session.busy
      field('preview').disabled = unavailable || !cut?.joinable
      field('apply').disabled = unavailable || !session.plan || !cut?.joinable || Boolean(api.draft(cut))
    }
    function clearPlan(session) {
      session.plan=undefined
      field('plan').hidden=true
      field('plan').replaceChildren()
    }
    function choose() {
      if (!current) return
      clearPlan(current)
      const cut=selected()
      status(cut ? cut.joinable ? 'Preview the cut before joining.' : cut.reason : 'No continuous source cuts were found.')
      synchronize(current)
    }
    async function refresh(session, reload) {
      if (!live(session) || session.busy) return
      const selectedCut=selected()
      clearPlan(session)
      session.busy=true
      status('Checking the saved timeline…')
      synchronize(session)
      try {
        if (reload) await api.reload()
        const revision=api.revision()
        const result=await api.request(session.prefix+'/through-edits?'+new URLSearchParams({revision}))
        if (!live(session)) return
        session.revision=revision
        session.stale=false
        session.choices=result.candidates
        option.replaceChildren(...result.candidates.map((cut,index)=>new Option(
          `Frame ${cut.frame} · ${api.label(cut.left)} → ${api.label(cut.right)}${cut.joinable?'':' · unavailable'}`,
          String(index))))
        if (selectedCut) {
          const index=result.candidates.findIndex(cut=>cut.left===selectedCut.left && cut.right===selectedCut.right)
          if (index!==-1) option.value=String(index)
        }
        choose()
      } catch (error) {
        if (live(session)) { session.stale=true;status(error.message) }
      } finally {
        if (live(session)) { session.busy=false;synchronize(session) }
      }
    }
    function render(plan) {
      const range=span=>`${span.start}–${span.end-1}`
      const rows=[
        ['Picture', `${range(plan.before[0])} and ${range(plan.before[1])} become ${range(plan.after)}`],
        ['Keep clip',api.label(plan.kept)],
        ['Remove cut clip',api.label(plan.removed)],
      ]
      if (plan.linked_audio) {
        const sound=plan.linked_audio
        rows.push(['Linked sound',`${sound.after.length} samples at ${sound.sample_rate} Hz · keeps ${sound.keep}`])
      }
      field('plan').replaceChildren(...rows.flatMap(([key,value])=>{
        const label=document.createElement('dt'), text=document.createElement('dd')
        label.textContent=key
        text.textContent=value
        return [label,text]
      }))
      field('plan').hidden=false
    }
    async function work(save) {
      const session=current, cut=selected()
      if (!live(session) || !cut?.joinable || session.stale || session.busy) return
      if (session.revision!==api.revision()) {
        clearPlan(session)
        status('The timeline changed. Review the latest timeline before joining.')
        return synchronize(session)
      }
      const draft=api.draft(cut)
      if (draft) { status(draft);return }
      const change={op:'join_through_edit',left:cut.left,right:cut.right}
      if (save && !session.plan) return
      session.busy=true
      synchronize(session)
      try {
        if (save) {
          let problem
          const saved=await api.apply([change],session.revision,error=>{problem=error})
          if (!live(session)) return
          if (!saved && problem) throw Error(problem)
          if (saved) {
            status('Cut joined without shifting the timeline.')
            clearPlan(session)
            session.busy=false
            await refresh(session,false)
          }
        } else {
          const plan=await api.request(session.prefix+'/preview-edit',{
            method:'POST',headers:{'Content-Type':'application/json'},
            body:JSON.stringify({change,revision:session.revision})
          })
          if (!live(session)) return
          if (session.revision!==api.revision() || plan.revision!==session.revision) {
            clearPlan(session)
            status('The timeline changed. Review the latest timeline before joining.')
            return
          }
          session.plan=plan
          render(plan)
          status('Join preview is ready.')
        }
      } catch (error) {
        if (live(session)) {
          session.stale=/revision conflict/i.test(error.message)
          clearPlan(session)
          status(error.message)
        }
      } finally {
        if (live(session)) {session.busy=false;synchronize(session)}
      }
    }
    function open() {
      if (!api.canOpen() || dialog.open) return
      current={prefix:api.prefix(),revision:api.revision(),busy:false}
      option.replaceChildren()
      clearPlan(current)
      api.pause()
      dialog.showModal()
      refresh(current,false)
    }
    option.addEventListener('change',choose)
    field('preview').onclick=()=>work(false)
    field('apply').onclick=()=>work(true)
    field('reload').onclick=()=>refresh(current,true)
    field('close').onclick=()=>dialog.close()
    dialog.addEventListener('close',()=>{
      current=undefined
      document.getElementById('video-through-edits-open')?.focus({preventScroll:true})
    })
    return {open}
  }
  return {markup,mount}
})()
