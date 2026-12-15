const compoundModes = [['add','Add'], ['subtract','Subtract'], ['intersect','Intersect'], ['exclude','Exclude']]
const pathfinderActions = {
  create:['Live compound','Create compound','The original shapes remain editable.'],
  divide:['Divide','Divide shapes','Creates separate paths where the filled regions meet.'],
  trim:['Trim','Trim shapes','Keeps only the visible portions and removes strokes.'],
  crop:['Crop','Crop shapes','Uses the front layer as a stencil and removes strokes.'],
}

function drawCompoundMarkup() {
  const options = compoundModes.map(([value, label]) => `<option value="${value}">${label}</option>`).join('')
  return `<dialog id="draw-compound-dialog" aria-labelledby="draw-compound-heading">
    <div class="between"><h2 id="draw-compound-heading">Compounds and Pathfinder</h2>
      <button type="button" id="draw-compound-close">Close</button></div>
    <section id="draw-compound-build" aria-labelledby="draw-compound-build-heading" hidden>
      <h3 id="draw-compound-build-heading">Selected shapes</h3>
      <ol id="draw-compound-inputs"></ol>
      <form id="draw-compound-build-form">
        <label>Operation<select id="draw-compound-operation">
          ${Object.entries(pathfinderActions).map(([value,[label]])=>`<option value="${value}">${label}</option>`).join('')}
        </select></label>
        <label id="draw-compound-name-label">Name<input id="draw-compound-name" maxlength="80" autocomplete="off"></label>
        <label id="draw-compound-initial-mode-label">Shape mode<select id="draw-compound-initial-mode">${options}</select></label>
        <p id="draw-compound-operation-detail" class="muted"></p>
        <button type="submit" id="draw-compound-create" class="cta">Create compound</button>
      </form>
    </section>
    <section id="draw-compound-manage" aria-labelledby="draw-compound-manage-heading" hidden>
      <h3 id="draw-compound-manage-heading">Live compounds</h3>
      <label>Compound<select id="draw-compound-target"></select></label>
      <p id="draw-compound-result" class="muted"></p>
      <label>Member<select id="draw-compound-member"></select></label>
      <p id="draw-compound-member-status" class="muted"></p>
      <div class="compound-action-row">
        <button type="button" id="draw-compound-edit-member">Edit member</button>
        <button type="button" id="draw-compound-send-back">Move back</button>
        <button type="button" id="draw-compound-bring-front">Move forward</button>
      </div>
      <form id="draw-compound-mode-form">
        <label>Shape mode<select id="draw-compound-mode">${options}</select></label>
        <button type="submit" id="draw-compound-save-mode" class="cta">Apply mode</button>
      </form>
      <div class="compound-action-row">
        <button type="button" id="draw-compound-release">Release members</button>
        <button type="button" id="draw-compound-expand">Expand result</button>
      </div>
      <p class="muted">Release restores the member layers. Expand replaces them with the current path.</p>
    </section>
    <p id="draw-compound-empty" class="muted" hidden>Select two to eight sibling shapes in Layers to create a compound or use Pathfinder.</p>
    <p id="draw-compound-status" role="status"></p>
    <p id="draw-compound-error" role="alert" hidden></p>
    <button type="button" id="draw-compound-review" hidden>Review current revision</button>
  </dialog>`
}

function setupDrawCompounds(context) {
  const dialog = document.querySelector('#draw-compound-dialog')
  const $ = name => dialog.querySelector('#draw-compound-' + name)
  let session

  function resources() {
    const id = $('target').value
    const active = context.records().find(compound => compound.id === id)
    const member = active?.members.find(member => member.id === $('member').value)
    return {active, member}
  }

  function options(node, choices, selected = node.value) {
    const stamp = JSON.stringify(choices)
    if (node.dataset.choices !== stamp) {
      node.replaceChildren(...choices.map(([id, label]) => new Option(label, id)))
      node.dataset.choices = stamp
      if (choices.some(([id]) => id === selected)) node.value = selected
    }
  }

  function resourcesChanged(resetMode = false) {
    if (!session) return
    const data = context.records()
    options($('target'), data.map(item => [item.id,item.name]), session.preferred)
    if (session.preferred && data.some(item => item.id === session.preferred)) $('target').value = session.preferred
    session.preferred = undefined
    const active = data.find(item => item.id === $('target').value)
    options($('member'), (active?.members || []).map((member,index) => [
      member.id, `${index + 1}. ${member.name} · ${compoundModes.find(([mode])=>mode===member.mode)?.[1] || 'Add'}`,
    ]), resetMode && session.preferredMember ? session.preferredMember : $('member').value)
    if (resetMode && session.preferredMember && active?.members.some(item => item.id === session.preferredMember)) {
      $('member').value = session.preferredMember
    }
    session.preferredMember = undefined
    const selected = active?.members.find(member => member.id === $('member').value)
    const scope = `${active?.id}/${selected?.id}`
    if (resetMode || session.scope !== scope) {
      if (selected) $('mode').value = selected.mode
      session.scope = scope
    }
    return {active, member:selected}
  }

  function sync(resetMode = false) {
    if (!session) return
    const {active,member} = resourcesChanged(resetMode)
    const stale = session.revision !== context.revision()
    const canEdit = !session.saving && !stale
    const [operation, button, help] = pathfinderActions[$('operation').value]
    const live = operation === 'Live compound'
    const inputs = context.validate(session.ids)
    const missing = session.ids.length && inputs.problem
    $('build').hidden = !session.ids.length
    $('manage').hidden = !active
    $('empty').hidden = Boolean(session.ids.length || active)
    $('create').textContent = button
    $('create').disabled = !canEdit || Boolean(missing)
    $('operation-detail').textContent = missing || help
    $('name-label').hidden = $('initial-mode-label').hidden = !live
    $('review').hidden = !stale
    $('review').disabled = Boolean(session.saving)
    $('close').disabled = Boolean(session.saving)
    $('target').disabled = $('member').disabled = Boolean(session.saving)
    const error = session.error || (stale ? 'The project changed. Review the current revision before applying your choices.' : '')
    $('error').hidden = !error
    if ($('error').textContent !== error) $('error').textContent = error
    const idx = active?.members.findIndex(item => item.id === member?.id) ?? -1
    const locked = active?.members.some(item => item.locked)
    const visible = member?.visible
    $('result').textContent = active ? (active.empty ? 'The current operations leave an empty result.' : `${active.members.length} members, ordered from back to front.`) : ''
    $('member-status').textContent = !member ? '' : [
      idx === 0 ? 'The backmost member starts the shape.' : 'Its mode combines with the members behind it.',
      member.locked ? 'Locked.' : '', visible === false ? 'Hidden from the result.' : ''
    ].filter(Boolean).join(' ')
    $('edit-member').disabled = !member || session.saving
    $('send-back').disabled = !canEdit || locked || idx < 1
    $('bring-front').disabled = !canEdit || locked || idx < 0 || idx >= active.members.length - 1
    $('save-mode').disabled = !canEdit || idx < 1 || Boolean(member?.locked)
    $('mode').disabled = $('save-mode').disabled
    $('release').disabled = !canEdit || !active || locked
    $('expand').disabled = !canEdit || !active || locked || active.empty
    for (const field of ['operation','name','initial-mode']) $(field).disabled = Boolean(session.saving)
  }

  function open(control, id) {
    if (!context.ready() || dialog.open) return
    const picked = context.picks()
    const thing = id || (picked.length < 2 ? context.current() : null)
    session = {revision:context.revision(), ids:thing ? [] : picked, opener:control,
      preferred:thing, preferredMember:context.member()}
    $('operation').value = 'create'
    $('initial-mode').value = 'add'
    $('name').value = ''
    $('status').textContent = ''
    $('inputs').replaceChildren(...context.validate(session.ids).rows.map(row => {
      const item = document.createElement('li')
      item.textContent = row.name
      return item
    }))
    context.beforeOpen()
    sync(true)
    dialog.showModal()
    context.focus(! $('build').hidden ? $('operation') : ! $('manage').hidden ? $('target') : $('close'))
  }

  async function apply(change, selection, close = false) {
    const current = session
    if (!current || current.saving || current.revision !== context.revision() || !context.ready()) return
    current.saving = true
    current.error = ''
    $('status').textContent = 'Saving…'
    sync()
    const saved = await context.apply(change, current.revision, message=>{ current.error = message })
    if (session !== current) return
    current.saving = false
    $('status').textContent = saved ? 'Saved.' : ''
    if (saved) {
      current.revision = context.revision()
      current.preferred = selection?.id
      current.preferredMember = selection?.member
      if (close) {
        current.nextFocus = selection?.focus
        dialog.close()
        return
      }
    }
    sync(saved)
  }

  $('build-form').addEventListener('submit', event => {
    event.preventDefault()
    if ($('create').disabled) return
    const action = $('operation').value
    const id = context.uniqueId(action === 'create' ? 'compound' : action)
    const members = context.validate(session.ids).rows.map(member=>member.id)
    const change = action === 'create'
      ? {action,id,members,mode:$('initial-mode').value,name:$('name').value.trim() || null}
      : {action:'pathfinder',mode:action,id,members}
    apply(change, {focus:()=>context.created(id)}, true)
  })

  $('mode-form').addEventListener('submit', event => {
    event.preventDefault()
    const {active,member} = resources()
    if (!$('save-mode').disabled) apply({action:'set_mode',id:active.id,member:member.id,mode:$('mode').value}, {
      id:active.id, member:member.id,
    })
  })

  for (const [name, delta] of [['send-back',-1], ['bring-front',1]]) {
    $(name).addEventListener('click', () => {
      const {active,member} = resources()
      if ($(name).disabled) return
      apply({action:'move_member',id:active.id,member:member.id,at:active.members.findIndex(item=>item.id===member.id)+1+delta}, {
        id:active.id,member:member.id,
      })
    })
  }
  for (const action of ['release','expand']) $(action).addEventListener('click', () => {
    const {active} = resources()
    if (!$(action).disabled) apply({action,id:active.id},{focus:context.focusSelection},true)
  })
  $('edit-member').addEventListener('click', () => {
    const {member} = resources()
    if (!$('edit-member').disabled) {
      session.nextFocus = () => context.editMember(member.id)
      dialog.close()
    }
  })
  for (const name of ['target','member']) $(name).addEventListener('change', () => sync(true))
  $('operation').addEventListener('change', () => sync())
  $('review').addEventListener('click', () => {
    session.error = ''
    session.revision = context.revision()
    sync()
    $('status').textContent = 'Reviewed current revision. Pending choices are still available.'
    context.focus($('mode')) || context.focus($('operation')) || context.focus($('close'))
  })
  $('close').addEventListener('click', () => dialog.close())
  dialog.addEventListener('cancel', event=>{ if (session?.saving) event.preventDefault() })
  dialog.addEventListener('close', () => {
    const closed = session
    session = undefined
    if (closed?.nextFocus) closed.nextFocus()
    else if (!context.focus(closed?.opener)) context.restoreFocus()
  })

  return {open,sync:()=>sync(),leave:()=>{ if (dialog.open && !session?.saving) dialog.close() }}
}
