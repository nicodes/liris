/* global $, busy, doc, drag, focusControl, hasMediaImportDrafts, importing, project, projectPrefix, reloadState, request, say */
const OrganizationStudio = (() => {
  const el = id => $('#organization-'+id)
  const item = (text,value) => new Option(text,value)
  let inventory, reviewed, pending = false, auditCursor = 0

  function markup() {
    return `<dialog id="organization-dialog" aria-labelledby="organization-title">
      <header><h2 id="organization-title" tabindex="-1">Organization projects</h2><button id="organization-close" type="button">Close</button></header>
      <p id="organization-demo" hidden>Same-UID demo. Use distinct operating-system identities for access isolation.</p>
      <label>Shared project<select id="organization-project"></select></label>
      <div class="organization-actions">
        <button id="organization-compare" type="button">Compare</button><button id="organization-refresh" type="button">Refresh projects</button>
      </div>
      <p id="organization-status" role="status"></p><p id="organization-error" role="alert"></p>
      <section id="organization-review" hidden>
        <p id="organization-summary"></p>
        <label id="organization-consent" hidden><input type="checkbox" id="organization-allow">
          Share current artwork, Undo/Redo history and their embedded assets. Named versions, revision comments and sync checkpoints stay local.
        </label>
        <div class="organization-actions">
          <button id="organization-publish" type="button">Publish</button>
          <button id="organization-checkout" type="button">Open local copy</button>
        </div>
        <details id="organization-sharing" hidden>
          <summary>Read sharing</summary>
          <form id="organization-grant">
            <label>Recipient organization ID<input id="organization-recipient" required maxlength="32" pattern="[a-f0-9]{32}" autocomplete="off" spellcheck="false"></label>
            <label>Recipient UID<input id="organization-uid" type="number" required min="0" max="4294967294" step="1"></label>
            <button type="submit" id="organization-grant-button">Grant read access</button>
          </form>
          <form id="organization-revoke" hidden>
            <label>Existing read grant<select id="organization-grant-select"></select></label>
            <button type="submit" id="organization-revoke-button">Revoke read access</button>
          </form>
          <p>Revocation stops future reads. Local copies already saved remain available to their recipients.</p>
        </details>
      </section>
      <details id="organization-audit" hidden>
        <summary>Audit history</summary>
        <label>Organization<select id="organization-audit-org"></select></label>
        <div class="organization-actions">
          <button type="button" id="organization-audit-read">Read audit history</button>
          <button type="button" id="organization-audit-more" hidden>More events</button>
        </div>
        <ul id="organization-audit-events"></ul>
      </details>
    </dialog>`
  }

  function resetReview() {
    reviewed = null
    el('allow').checked = false
    el('sharing').open = false
  }

  function sync() {
    if (!el('dialog')?.open) return
    const stale = reviewed && reviewed.local_revision < doc?.revision
    const ready = Boolean(reviewed && !stale)
    if (stale && !pending) el('status').textContent = 'The local project changed. Compare again.'
    el('review').hidden = !ready
    for (const name of ['close','refresh','project','allow','recipient','uid','grant-select','audit-org','audit-read','audit-more']) {
      el(name).disabled = pending
    }
    el('compare').disabled = pending || !el('project').value
    el('publish').hidden = !ready || !reviewed.remote.can_publish
    el('consent').hidden = el('publish').hidden
    el('publish').disabled = pending || !el('allow').checked
    el('checkout').hidden = !ready || !reviewed.remote.head
    el('checkout').disabled = pending
    el('sharing').hidden = !ready || !reviewed.remote.can_manage_access
    el('grant-button').disabled = pending || !ready
    el('revoke-button').disabled = pending || !ready || !el('grant-select').value
  }

  function post(operation,payload) {
    return request(`${projectPrefix}/organizations/${operation}`,{
      method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify(payload),
    })
  }

  function selectProjects() {
    const selected = el('project').value
    const organizations = new Map(inventory.organizations.map(org=>[org.id,org.name]))
    el('project').replaceChildren(...inventory.projects.map(entry=>
      item(`${entry.name} · ${organizations.get(entry.organization) ?? 'Shared with you'}`,entry.id)))
    if (inventory.projects.some(entry=>entry.id===selected)) el('project').value = selected
    const owned = inventory.organizations.filter(entry=>entry.role==='owner')
    const selection = el('audit-org').value
    el('audit-org').replaceChildren(...owned.map(entry=>item(entry.name,entry.id)))
    if (owned.some(entry=>entry.id===selection)) el('audit-org').value = selection
    el('audit').hidden = owned.length===0
    el('demo').hidden = !inventory.demo_same_uid
  }

  function resetAudit() {
    auditCursor = 0
    el('audit-more').hidden = true
    el('audit-events').replaceChildren()
  }

  async function perform(progress, operation, resetOnError = true) {
    if (pending) return
    pending = true
    el('error').textContent = ''
    el('status').textContent = progress
    sync()
    try {
      await operation()
    } catch (error) {
      if (resetOnError) resetReview()
      el('status').textContent = resetOnError ? 'Review the shared project before retrying.' : ''
      el('error').textContent = error.message
    } finally {
      pending = false
      sync()
    }
  }

  function refresh() {
    return perform('Loading organization projects…',async()=>{
      resetReview()
      resetAudit()
      inventory = await request(projectPrefix+'/organizations')
      selectProjects()
      el('status').textContent = inventory.projects.length ? 'Choose a project to compare.' : 'No organization projects are available.'
    })
  }

  function showReview() {
    const remote = reviewed.remote, head = remote.head
    const comparison = reviewed.artwork_matches ? 'The artwork matches.' : 'The artwork differs.'
    el('summary').textContent = head ?
      `Local revision ${reviewed.local_revision}. Shared generation ${head.generation} from revision ${head.snapshot.source_revision}. ${head.snapshot.undo_entries} Undo and ${head.snapshot.redo_entries} Redo entries.` :
      `Local revision ${reviewed.local_revision}. The shared project has no snapshot.`
    el('status').textContent = head ? comparison : 'Shared project reviewed.'
    const grants = remote.read_grants ?? []
    el('grant-select').replaceChildren(...grants.map((grant,index)=>item(`UID ${grant.uid} · ${grant.org}`,String(index))))
    el('revoke').hidden = grants.length===0
  }

  function compare() {
    return perform('Comparing artwork…',async()=>{
      resetReview()
      reviewed = await post('compare',{project:el('project').value})
      if (reviewed.local_revision > doc?.revision) await reloadState()
      showReview()
    })
  }

  function change(operation,extra={}) {
    if (!reviewed || reviewed.local_revision !== doc?.revision) return
    if (operation==='publish' && (busy || drag || importing || hasMediaImportDrafts())) {
      el('error').textContent = 'Finish or cancel the current edit before publishing saved artwork.'
      return
    }
    const checked = reviewed.remote
    return perform('Applying reviewed operation…',async()=>{
      const common = {project:checked.id,if_access:checked.access_revision}
      if (operation==='publish') {
        if (!el('allow').checked) return
        await post(operation,{...common,if_revision:reviewed.local_revision,
          if_head:checked.head?.token ?? 'empty',allow_history:true})
        resetReview()
        el('status').textContent = 'Shared snapshot published. Compare to review the new head.'
        say('Shared snapshot published.')
      } else if (operation==='checkout') {
        const created = await post(operation,{...common,if_head:checked.head.token})
        location.assign(created.url + location.hash)
      } else {
        await post(operation,{...common,...extra})
        resetReview()
        el('recipient').value = ''
        el('uid').value = ''
        el('status').textContent = operation==='grant-read' ? 'Read access granted. Compare to review sharing.' :
          'Read access revoked. Compare to review sharing.'
      }
    })
  }

  function audit(reset) {
    if (reset) resetAudit()
    return perform('Reading audit history…',async()=>{
      const response = await post('audit',{organization:el('audit-org').value,after:auditCursor})
      for (const event of response.events) {
        const row = document.createElement('li')
        row.textContent = `#${event.sequence} · ${event.operation.replaceAll('-',' ')} · ${event.outcome} · UID ${event.actor_uid}` +
          (event.project ? ` · project ${event.project}` : '')
        el('audit-events').append(row)
      }
      auditCursor = response.after
      el('audit-more').hidden = !response.more
      el('status').textContent = el('audit-events').children.length ? 'Audit history loaded.' : 'No audit events for this organization.'
    },false)
  }

  function mount() {
    if (!project.organizations) return
    const opener = el('open'), dialog = el('dialog')
    opener.hidden = false
    opener.addEventListener('click',()=>{
      const menu = $('#project-menu')
      if (menu.matches(':popover-open')) menu.hidePopover()
      dialog.showModal()
      focusControl(el('title'))
      void refresh()
    })
    el('close').addEventListener('click',()=>{if(!pending)dialog.close()})
    dialog.addEventListener('cancel',event=>{if(pending)event.preventDefault()})
    dialog.addEventListener('close',()=>focusControl($('.project-name')))
    el('refresh').addEventListener('click',refresh)
    el('project').addEventListener('change',()=>{
      resetReview()
      el('status').textContent = 'Choose Compare to review this project.'
      el('error').textContent = ''
      sync()
    })
    el('compare').addEventListener('click',compare)
    el('allow').addEventListener('change',sync)
    el('publish').addEventListener('click',()=>change('publish'))
    el('checkout').addEventListener('click',()=>change('checkout'))
    el('grant').addEventListener('submit',event=>{
      event.preventDefault()
      void change('grant-read',{recipient_org:el('recipient').value,recipient_uid:Number(el('uid').value)})
    })
    el('revoke').addEventListener('submit',event=>{
      event.preventDefault()
      const grant = reviewed?.remote.read_grants?.[Number(el('grant-select').value)]
      if (grant) void change('revoke-read',{recipient_org:grant.org,recipient_uid:grant.uid})
    })
    el('audit-org').addEventListener('change',resetAudit)
    el('audit-read').addEventListener('click',()=>audit(true))
    el('audit-more').addEventListener('click',()=>audit(false))
  }

  return {markup,mount,sync}
})()
