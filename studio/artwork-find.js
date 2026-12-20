'use strict'

const ArtworkFind = (() => {
  const el = name => document.getElementById('artwork-find-' + name)
  let session

  function sync() {
    const working = Boolean(session?.working)
    const results = session?.results
    el('dialog').setAttribute('aria-busy', String(working))
    for (const name of ['close', 'submit', 'case', 'whole']) el(name).disabled = working
    for (const name of ['query', 'replacement']) el(name).readOnly = working
    el('match').hidden = !results?.total
    el('skipped').hidden = !results
    for (const name of ['previous', 'next']) el(name).disabled = working || !(results?.total > 1)
    for (const name of ['one', 'all']) el(name).disabled = working || !results?.total
    el('review').hidden = !session?.reviewed
    el('apply').disabled = working || !session?.reviewed
    el('discard').disabled = working
  }

  function showResults(result) {
    const hit = result.matches.find(item => item.occurrence === result.selected)
    el('context').replaceChildren()
    el('location').textContent = hit ?
      `Match ${hit.occurrence} of ${result.total} · ${hit.name || hit.layer}` : ''
    if (hit) {
      const mark = document.createElement('mark')
      mark.textContent = hit.matched
      el('context').append(hit.before, mark, hit.after)
    }
    const {hidden, locked, unsupported, non_text: nonText, examples} = result.skipped
    const skipped = hidden + locked + unsupported
    el('skipped-count').textContent = `Skipped type layers: ${skipped} · Other layers: ${nonText}`
    const details = document.createElement('li')
    details.textContent = `${hidden} hidden, ${locked} locked, ${unsupported} unsupported`
    const items = examples.map(entry => {
      const item = document.createElement('li')
      item.textContent = `${entry.layer} · ${entry.reason}`
      return item
    })
    if (examples.length < skipped) {
      const more = document.createElement('li')
      more.textContent = `Showing ${examples.length} of ${skipped} skipped type layers.`
      items.push(more)
    }
    el('skipped-layers').replaceChildren(details, ...items)
  }

  function showReview(result) {
    el('review-heading').textContent =
      `Review ${result.replaced} ${result.replaced === 1 ? 'replacement' : 'replacements'}`
    const layers = result.layers.map(layer => {
      const card = document.createElement('article')
      const title = document.createElement('h4')
      const comparison = document.createElement('div')
      title.textContent = layer.name ? `${layer.name} · ${layer.layer}` : layer.layer
      for (const [heading, text] of [['Before', layer.before], ['After', layer.after]]) {
        const section = document.createElement('section')
        const label = document.createElement('h5')
        const content = document.createElement('div')
        label.textContent = heading
        content.dir = 'auto'
        content.textContent = text
        if (!text) {
          content.textContent = 'Empty text'
          content.classList.add('artwork-find-empty')
        }
        section.append(label, content)
        comparison.append(section)
      }
      card.append(title, comparison)
      return card
    })
    el('layers').replaceChildren(...layers)
  }

  function clear(status = '') {
    if (!session) return
    session.results = null
    session.reviewed = null
    el('layers').replaceChildren()
    el('status').textContent = status
    sync()
  }

  async function submit(action, occurrence = null, fresh = false) {
    const current = session
    if (!current || current.working || current.project !== projectPrefix || busy) return
    const focused = document.activeElement
    let focus = focused
    const review = current.reviewed
    const revision = action === 'apply' ? review?.result.revision :
      action === 'find' && fresh ? doc.revision : current.results?.revision
    if (revision === undefined) return
    if (revision !== doc.revision) {
      clear('The artwork changed. Find matches again.')
      el('query').focus()
      return
    }
    const search = {query:el('query').value, case_sensitive:el('case').checked, whole_word:el('whole').checked}
    if (!el('query').reportValidity()) return
    let endpoint, body
    if (action === 'find') {
      endpoint = 'find-artwork-text'
      body = {revision, search, occurrence}
    } else if (action === 'preview') {
      endpoint = 'preview-artwork-replace'
      body = {revision, request:{search, replacement:el('replacement').value, occurrence}}
    } else {
      endpoint = 'replace-artwork-text'
      body = {revision, request:review.request, plan:review.result.plan}
    }

    current.working = true
    if (action !== 'apply') current.reviewed = null
    el('status').textContent = {
      find:'Finding text…', preview:'Checking replacement…', apply:'Applying reviewed text…',
    }[action]
    sync()
    try {
      const response = await fetch(current.project + '/' + endpoint, {
        method:'POST', headers:{'Content-Type':'application/json'}, body:JSON.stringify(body),
      })
      if (session !== current || current.project !== projectPrefix) return
      if (response.status === 409) {
        clear('The artwork changed. Find matches again. Your text is still here.')
        focus = el('query')
        await reloadState()
        return
      }
      const result = await jsonReply(response)
      if (session !== current || current.project !== projectPrefix) return
      if (action === 'find') {
        current.results = result
        showResults(result)
        el('status').textContent = result.total ? '' : 'No matches in editable artwork text.'
      } else if (action === 'preview') {
        current.reviewed = {result, request:body.request}
        showReview(result)
        el('status').textContent = 'Review the text below before applying.'
        focus = el('review-heading')
      } else {
        clear(`Replaced ${review.result.replaced} ${review.result.replaced === 1 ? 'match' : 'matches'}. Undo restores the previous text.`)
        focus = el('query')
        await reloadState()
      }
    } catch (error) {
      if (session === current) {
        current.reviewed = null
        el('status').textContent = error.message
        if (focus.hidden || focus.disabled) focus = el('query')
      }
    } finally {
      current.working = false
      if (session === current) {
        sync()
        if (focus.disabled) focus = el('query')
        focus.focus({preventScroll:focus === focused})
      }
    }
  }

  function open() {
    if (!['draw', 'canvas'].includes(mode) || !doc || busy || drag || session) return
    const menu = document.getElementById('project-menu')
    if (menu.matches(':popover-open')) menu.hidePopover()
    session = {project:projectPrefix}
    el('form').reset()
    el('skipped').open = false
    clear()
    el('dialog').showModal()
    el('query').focus()
  }

  function install() {
    el('form').addEventListener('submit', event => {
      event.preventDefault()
      submit('find', 1, true)
    })
    el('query').addEventListener('keydown', event => {
      if ((event.ctrlKey || event.metaKey) && event.key === 'Enter') {
        event.preventDefault()
        el('form').requestSubmit()
      }
    })
    for (const direction of ['previous', 'next']) el(direction).addEventListener('click', () => {
      const ordinal = session?.results?.[direction]
      if (ordinal) submit('find', ordinal)
    })
    el('one').addEventListener('click', () => submit('preview', session?.results?.selected))
    el('all').addEventListener('click', () => submit('preview'))
    el('apply').addEventListener('click', () => submit('apply'))
    el('discard').addEventListener('click', () => {
      session.reviewed = null
      el('layers').replaceChildren()
      el('status').textContent = 'Review discarded.'
      sync()
      el('one').focus()
    })
    el('close').addEventListener('click', () => el('dialog').close())
    el('dialog').addEventListener('cancel', event => {
      if (session?.working) event.preventDefault()
    })
    el('dialog').addEventListener('close', () => {
      clear()
      session = null
      document.querySelector('[popovertarget="project-menu"]')?.focus({preventScroll:true})
    })
    for (const name of ['query', 'case', 'whole']) el(name).addEventListener('input', () => clear())
    el('replacement').addEventListener('input', () => {
      if (!session) return
      session.reviewed = null
      el('status').textContent = ''
      sync()
    })
  }

  return {open, install}
})()
