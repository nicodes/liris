'use strict'

const MaterialComments = (() => {
  const WIDTH=208, HEIGHT=104, EDGE=4096
  let api,panel,form,picker,board,status,reload,remove,save,session,gesture,suppress

  const markup=()=>`<details id="material-comments">
    <summary>Graph comments</summary>
    <div class="material-comment-toolbar">
      <label>Saved comment<select id="material-comment-choice"></select></label>
      <button id="material-comment-new" type="button">New comment</button>
    </div>
    <form id="material-comment-form">
      <label>Comment ID<input name="id" required maxlength="48" autocomplete="off"></label>
      <label>Comment text<textarea name="text" rows="3" maxlength="1200" required></textarea></label>
      <div class="material-comment-toolbar">
        <label>X position<input name="x" type="number" required min="-4096" max="4096" step="1"></label>
        <label>Y position<input name="y" type="number" required min="-4096" max="4096" step="1"></label>
      </div>
      <div class="material-tool-row">
        <button type="submit" id="material-comment-save">Save comment</button>
        <button type="button" id="material-comment-remove" hidden>Delete comment</button>
        <button type="button" id="material-comment-reload" hidden>Reload saved comment</button>
      </div>
    </form>
    <p id="material-comment-status" role="status" aria-live="polite"></p>
  </details>`

  const node=name=>document.getElementById('material-comment-'+name)
  const report=message=>{status.textContent=message}
  const comments=()=>api.snapshot()?.material_graph?.comments||[]
  const graph=()=>api.snapshot()?.material_graph
  const get=id=>comments().find(comment=>comment.id===id)
  const stale=()=>session?.revision!==api.snapshot()?.revision
  const coordinate=value=>Math.max(-EDGE,Math.min(EDGE,value))

  function controls() {
    const blocked=!session || session.saving || api.busy()
    save.disabled=blocked || stale()
    remove.disabled=blocked || stale()
    remove.hidden=!session?.id
    reload.hidden=!session || !stale()
    reload.disabled=blocked
  }

  function newId() {
    const ids=new Set(comments().map(note=>note.id))
    let next=1
    while(ids.has('note-'+next)) next++
    return 'note-'+next
  }

  function load(id,focus=false) {
    const note=get(id)
    session={project:api.prefix(),revision:api.snapshot().revision,id:note?.id,dirty:false}
    const fields=form.elements
    fields.id.value=note?.id||newId()
    fields.id.readOnly=!!note
    fields.text.value=note?.text||''
    const first=graph()?.nodes[0]?.at
    fields.x.value=note?.at[0]??coordinate(first?.[0]??28)
    fields.y.value=note?.at[1]??coordinate(first?first[1]-116:28)
    picker.value=note?.id||''
    report('')
    controls()
    if(focus) {
      panel.open=true
      fields.text.focus({preventScroll:true})
    }
    for(const card of board.querySelectorAll('[data-comment-id]')) {
      card.setAttribute('aria-pressed',String(note?.id===card.dataset.commentId))
    }
  }

  function sync() {
    if(!api?.snapshot()?.material_graph) return
    const saved=comments()
    const previous=session?.id
    picker.replaceChildren(new Option('New comment',''),...saved.map(note=>new Option(note.id,note.id)))
    if(!session || session.project!==api.prefix()) {
      load(saved[0]?.id)
    } else if(!session.dirty && !session.saving && stale()) {
      load(previous)
    } else {
      picker.value=previous||''
      if(session.dirty && stale() && !session.saving) report('The saved graph changed. Reload the comment before applying your edits.')
      controls()
    }
  }

  function reset() {
    session=null
    gesture=null
    suppress=null
    if(panel) panel.open=false
  }

  async function persist(edit,revision,id,message) {
    const local=session
    if(!local || local.saving || api.busy() || local.project!==api.prefix()) return
    if(revision!==api.snapshot()?.revision) {
      report('The saved graph changed. Reload the comment to move or edit it.')
      controls()
      return
    }
    local.saving=true
    local.dirty=true
    controls()
    report('Saving comment…')
    let failure=''
    const saved=await api.commit({action:'comments',edit},revision,error=>{failure=error})
    if(local!==session) return
    local.saving=false
    if(saved) {
      load(id)
      sync()
      report(message)
    } else {
      report(failure || 'The comment was not saved.')
      controls()
    }
  }

  function mount(hooks) {
    api=hooks
    panel=document.getElementById('material-comments')
    form=node('form')
    picker=node('choice')
    board=document.getElementById('material-comment-cards')
    status=node('status')
    reload=node('reload')
    remove=node('remove')
    save=node('save')
    picker.addEventListener('change',()=>load(picker.value))
    node('new').addEventListener('click',()=>load('',true))
    reload.addEventListener('click',()=>load(session?.id))
    form.addEventListener('input',()=>{if(session) session.dirty=true})
    form.addEventListener('submit',event=>{
      event.preventDefault()
      const s=session
      if(!s||save.disabled) return
      const fields=form.elements
      const id=fields.id.value.trim()
      if(!/^[A-Za-z_][A-Za-z0-9_.-]{0,47}$/.test(id)) return report('Use a comment ID of up to 48 letters, digits, periods, hyphens or underscores.')
      void persist({action:s.id?'set':'add',id,text:fields.text.value,at:[fields.x.valueAsNumber,fields.y.valueAsNumber]},
        s.revision,id,'Comment saved.')
    })
    remove.addEventListener('click',()=>{
      const s=session
      if(s?.id && !remove.disabled) void persist({action:'delete',id:s.id},s.revision,undefined,'Comment deleted. Undo restores it.')
    })
    board.addEventListener('click',event=>{
      const card=event.target.closest('[data-comment-id]')
      if(!card) return
      if(suppress===card.dataset.commentId && event.detail!==0) {
        suppress=null
        return
      }
      load(card.dataset.commentId,true)
    })
    board.addEventListener('pointerdown',event=>{
      const card=event.target.closest('[data-comment-id]')
      if(!card || event.button!==0 || session?.saving || session?.dirty || api.busy()) return
      const note=get(card.dataset.commentId)
      if(!note) return
      gesture={card,note,id:event.pointerId,x:event.clientX,y:event.clientY,revision:api.snapshot().revision}
      card.setPointerCapture(event.pointerId)
    })
    board.addEventListener('pointermove',event=>{
      const move=gesture
      if(!move || move.id!==event.pointerId) return
      move.dx=Math.round(event.clientX-move.x)
      move.dy=Math.round(event.clientY-move.y)
      if(move.moving || Math.abs(move.dx)+Math.abs(move.dy)>=5) {
        move.moving=true
        const [x,y]=move.note.at
        move.card.style.translate=`${coordinate(x+move.dx)-x}px ${coordinate(y+move.dy)-y}px`
      }
    })
    function finish(event) {
      const move=gesture
      if(!move || move.id!==event.pointerId) return
      gesture=null
      move.card.style.removeProperty('translate')
      if(event.type==='pointercancel'||!move.moving) return
      suppress=move.note.id
      setTimeout(()=>{if(suppress===move.note.id) suppress=null},0)
      const current=get(move.note.id)
      if(!current || api.snapshot().revision!==move.revision) {
        report('The saved graph changed. Review the current comment before moving it.')
        return
      }
      load(move.note.id)
      const at=move.note.at.map((value,i)=>coordinate(value+[move.dx,move.dy][i]))
      if(at.every((value,i)=>value===move.note.at[i])) return
      void persist({action:'set',id:move.note.id,at},move.revision,move.note.id,'Comment moved.')
    }
    board.addEventListener('pointerup',finish)
    board.addEventListener('pointercancel',finish)
  }

  function paint(position) {
    let width=0,height=0
    if(!board) return [width,height]
    const buttons=comments().map(note=>{
      const [x,y]=position(note)
      width=Math.max(width,x+WIDTH+12)
      height=Math.max(height,y+HEIGHT+12)
      const button=document.createElement('button')
      button.type='button'
      button.className='material-comment-card'
      button.dataset.commentId=note.id
      button.style.left=x+'px'
      button.style.top=y+'px'
      button.setAttribute('aria-label',`Edit comment ${note.id}`)
      button.setAttribute('aria-pressed',String(session?.id===note.id))
      const title=document.createElement('strong')
      title.textContent=note.id
      const description=document.createElement('span')
      description.textContent=note.text
      button.append(title,description)
      return button
    })
    board.replaceChildren(...buttons)
    return [width,height]
  }

  return {markup,mount,paint,sync,reset}
})()
