/* global $, busy, doc, drag, focusControl, hasMediaImportDrafts, importing, project, projectPrefix, reloadState, request, say */
const ProjectSyncStudio = (() => {
  const element = id => $('#project-sync-'+id)
  const states = {
    empty: 'This channel has no shared copy.',
    matched: 'The local and shared artwork match.',
    'local-only': 'The local project has newer edits.',
    'shared-only': 'The shared copy has newer edits.',
    'both-changed': 'Both copies changed. Choose which artwork to keep.',
    unpaired: 'These copies have no common checkpoint. Review which artwork to keep.',
  }
  let comparison, pending = false

  function markup() {
    return `<dialog id="project-sync-dialog" aria-labelledby="project-sync-title">
      <header><h2 id="project-sync-title" tabindex="-1">Project sync</h2><button type="button" id="project-sync-close">Close</button></header>
      <form id="project-sync-form">
        <label>Shared channel<input id="project-sync-channel" autocomplete="off" spellcheck="false" required maxlength="48" pattern="[a-z][a-z0-9_\\-]{0,47}"></label>
        <button id="project-sync-compare" type="submit">Compare</button>
      </form>
      <p id="project-sync-status" role="status"></p><p id="project-sync-error" role="alert"></p>
      <section id="project-sync-review" hidden>
        <p id="project-sync-counts"></p>
        <p id="project-sync-publish-info" hidden>Publishing advances the shared head. Earlier shared snapshots remain available in the folder.</p>
        <p id="project-sync-pull-info" hidden>Pulling applies shared artwork as one local Undo step and clears local Redo. Shared history stays in the shared snapshot. Local named versions stay in this project.</p>
        <label id="project-sync-consent" hidden><input id="project-sync-allow" type="checkbox">
          Share current artwork, Undo/Redo history and their embedded assets. Named versions, revision comments and sync checkpoints stay local.
        </label>
        <div class="project-sync-actions">
          <button type="button" id="project-sync-publish">Publish</button>
          <button type="button" id="project-sync-pull">Pull</button>
        </div>
      </section>
    </dialog>`
  }

  const needsDecision = (state, publish) => !(
    state === 'matched' || state === (publish ? 'local-only' : 'shared-only') || state === 'empty'
  )

  function show() {
    if (!element('dialog')?.open) return
    const state = comparison?.state
    const stale = comparison && comparison.revision < doc?.revision
    const usable = Boolean(comparison && !stale)
    const canPublish = usable && state !== 'matched'
    const canPull = usable && state !== 'empty' && (state !== 'matched' || !comparison.checkpoint_current)
    element('review').hidden = !usable
    element('close').disabled = pending
    element('channel').disabled = pending
    element('compare').disabled = pending || !element('channel').value
    if (stale && !pending) {
      element('status').textContent = 'The local project changed. Compare again.'
      return
    }
    element('publish').hidden = !canPublish
    element('pull').hidden = !canPull
    element('consent').hidden = !canPublish
    element('publish-info').hidden = !canPublish || state === 'empty'
    element('pull-info').hidden = !canPull || state === 'matched'
    element('publish').disabled = pending || !element('allow').checked
    element('pull').disabled = pending
    element('allow').disabled = pending
    if (!usable) return

    element('publish').textContent = needsDecision(state, true) ? 'Keep local and publish' : 'Publish'
    element('pull').textContent = state === 'matched' ? 'Save checkpoint' :
      needsDecision(state, false) ? 'Use shared copy' : 'Pull'
    const head = comparison.head
    const counts = `Local write revision ${comparison.revision}. ${comparison.local_undo_entries} Undo and ${comparison.local_redo_entries} Redo entries.`
    element('counts').textContent = head ? `${counts} Shared generation ${head.generation} (${head.snapshot.slice(0,12)}). ${head.undo_entries} Undo and ${head.redo_entries} Redo entries.` : counts
  }

  function post(operation, input) {
    return request(`${projectPrefix}/project-sync/${operation}`, {
      method:'POST', headers:{'Content-Type':'application/json'}, body:JSON.stringify(input),
    })
  }

  async function compare(event) {
    event.preventDefault()
    if (pending) return
    pending = true
    comparison = null
    element('allow').checked = false
    element('status').textContent = 'Comparing saved copies…'
    element('error').textContent = ''
    show()
    try {
      comparison = await post('compare', {channel:element('channel').value})
      if (comparison.revision > doc?.revision) await reloadState()
      element('status').textContent = states[comparison.state]
    } catch (error) {
      comparison = null
      element('status').textContent = ''
      element('error').textContent = error.message
    } finally {
      pending = false
      show()
      focusControl(element('compare'))
    }
  }

  async function apply(publish) {
    if (!comparison || pending || comparison.revision !== doc?.revision || busy || drag || importing || hasMediaImportDrafts()) return
    const reviewed = comparison
    const guard = {if_revision:reviewed.revision, if_head:reviewed.head?.token ?? 'empty'}
    if (publish) {
      if (!element('allow').checked) return
      guard.allow_history = true
    }
    if (needsDecision(reviewed.state, publish)) guard.resolve = publish ? 'keep-local' : 'use-shared'
    pending = true
    element('status').textContent = publish ? 'Publishing…' : 'Applying shared checkpoint…'
    element('error').textContent = ''
    show()

    try {
      const result = await post(publish ? 'publish' : 'pull', {channel:reviewed.channel, guard})
      comparison = null
      element('allow').checked = false
      const history = [
        result.cleared_redo ? `${result.cleared_redo} local Redo entries cleared.` : '',
        result.compacted_oldest ? 'The oldest Undo entry was dropped at the history limit.' : '',
      ].filter(Boolean).join(' ')
      const status = result.published ? 'Shared snapshot published.' :
        result.pulled ? 'Shared artwork applied.' : 'Checkpoint saved.'
      element('status').textContent = [status, history].filter(Boolean).join(' ')
      if (result.warning) element('error').textContent = result.warning
      try {
        await reloadState()
      } catch {
        element('error').textContent ||= 'The operation completed. Studio could not reload the saved project.'
      }
      comparison = result.warning ? null : result.comparison
      say(status)
    } catch (error) {
      comparison = null
      element('allow').checked = false
      element('status').textContent = 'Compare again before applying changes.'
      element('error').textContent = error.message
    } finally {
      pending = false
      show()
      focusControl(element('compare'))
    }
  }

  function mount() {
    const open = element('open')
    if (!project.project_sync) return
    const dialog = element('dialog')
    open.hidden = false
    open.addEventListener('click', () => {
      const menu = $('#project-menu')
      if (menu.matches(':popover-open')) menu.hidePopover()
      dialog.showModal()
      show()
      element('channel').focus()
    })
    element('close').addEventListener('click', () => { if (!pending) dialog.close() })
    dialog.addEventListener('cancel', event => { if (pending) event.preventDefault() })
    dialog.addEventListener('close', () => focusControl($('.project-name')))
    element('form').addEventListener('submit', compare)
    element('channel').addEventListener('input', () => {
      comparison = null
      element('allow').checked = false
      element('status').textContent = ''
      element('error').textContent = ''
      show()
    })
    element('allow').addEventListener('change', show)
    element('publish').addEventListener('click', () => apply(true))
    element('pull').addEventListener('click', () => apply(false))
  }

  return {markup, mount, sync:show}
})()
