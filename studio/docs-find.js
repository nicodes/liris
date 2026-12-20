'use strict'

const docsFind = (() => {
  const el = name => document.getElementById('docs-find-' + name)
  let session

  function searchOptions() {
    return {query:el('query').value,case_sensitive:el('case').checked,whole_word:el('whole').checked}
  }

  function sync() {
    const found = session?.found
    const working = session?.working
    el('dialog').setAttribute('aria-busy', String(Boolean(working)))
    el('close').disabled = Boolean(working)
    el('submit').disabled = Boolean(working)
    el('query').readOnly = Boolean(working)
    el('replacement').readOnly = Boolean(working)
    el('case').disabled = Boolean(working)
    el('whole').disabled = Boolean(working)
    el('navigation').hidden = !found?.total
    el('previous').disabled = Boolean(working) || found?.total <= 1
    el('next').disabled = Boolean(working) || found?.total <= 1
    for (const name of ['one','all']) el(name).disabled = Boolean(working || !found?.total || trackParagraphEdits)
    el('apply').disabled = Boolean(working || !session?.review || trackParagraphEdits)
    el('review').hidden = !session?.review
  }

  function excerpt(item) {
    const label = document.createElement('span')
    label.className = 'docs-find-excerpt'
    label.append(item.before)
    if (item.matched) {
      const mark = document.createElement('mark')
      const scalars = Array.from(item.matched)
      let end = 0
      for (const run of item.runs) {
        mark.append(scalars.slice(end,run.start).join(''))
        const style = document.createElement('span')
        style.textContent = scalars.slice(run.start,run.end).join('')
        if (run.bold !== undefined && run.bold !== null) style.style.fontWeight = run.bold ? 'bold' : 'normal'
        if (run.italic !== undefined && run.italic !== null) style.style.fontStyle = run.italic ? 'italic' : 'normal'
        if (run.underline || run.strike) style.style.textDecoration =
          [run.underline && 'underline',run.strike && 'line-through'].filter(Boolean).join(' ')
        mark.append(style)
        end = run.end
      }
      mark.append(scalars.slice(end).join(''))
      label.append(mark)
    }
    label.append(item.after)
    return label
  }

  function showHit(results) {
    const item = results.matches.find(match => match.occurrence === results.selected)
    el('hit').replaceChildren()
    el('location').textContent = item ? `Match ${item.occurrence} of ${results.total} · ${item.paragraph}` : ''
    if (item) el('hit').append(excerpt(item))
    el('select-paragraph').disabled = !item
  }

  function showReview(result) {
    el('examples').replaceChildren()
    el('review-heading').textContent = result.replaced === 1 ? 'Review one replacement' : `Review ${result.replaced} replacements`
    for (const item of result.matches.slice(0, 8)) {
      const card = document.createElement('article')
      const location = document.createElement('h4')
      location.textContent = `Match ${item.occurrence} · ${item.paragraph}`
      const before = document.createElement('p')
      const after = document.createElement('p')
      before.append('Before ', excerpt(item))
      after.append('After ', excerpt(item.result))
      card.append(location,before,after)
      el('examples').append(card)
    }
    el('sample').textContent = result.replaced > 8 ?
      `Showing the first 8 of ${result.replaced} replacements in document order.` : ''
  }

  async function submit(action, occurrence) {
    const current = session
    if (!current || current.working || current.project !== projectPrefix || busy || docsWorking) return
    if (docsDrafts.size) {
      el('status').textContent = 'Save or discard paragraph drafts before finding and replacing.'
      return
    }
    if (action !== 'find' && trackParagraphEdits) {
      el('status').textContent = 'Turn off Track paragraph edits to replace text directly.'
      return
    }
    const focused = document.activeElement
    let focusTarget = focused
    const search = searchOptions()
    const savedReview = current.review
    if (action === 'apply' && !savedReview) return
    const revision = action === 'find' && occurrence === 1 ? doc.revision :
      action === 'apply' ? savedReview.result.revision : current.found?.revision
    if (revision !== doc.revision) {
      clearResults()
      el('status').textContent = 'The report changed. Find matches again.'
      return
    }
    if (!search.query.length) {
      el('query').reportValidity()
      return
    }
    const request = action === 'apply' ? savedReview.request : {
      search, replacement:el('replacement').value, ...(occurrence !== undefined ? {occurrence} : {}),
    }
    const [endpoint, body] = {
      find:['find-report',{revision,search,occurrence}],
      preview:['preview-replace-report',{revision,request}],
      apply:['replace-report',{revision,request,plan:savedReview?.result.plan}],
    }[action]
    current.working = true
    if (action !== 'apply') current.review = null
    el('status').textContent = action === 'find' ? 'Finding text…' : action === 'preview' ? 'Reviewing replacement…' : 'Applying replacement…'
    sync()
    try {
      const response = await fetch(current.project + '/' + endpoint, {
        method:'POST', headers:{'Content-Type':'application/json'}, body:JSON.stringify(body),
      })
      if (current !== session || current.project !== projectPrefix) return
      if (response.status === 409) {
        clearResults()
        el('status').textContent = 'The report changed. Find matches again.'
        await reloadState()
        focusTarget = el('query')
        return
      }
      const result = await jsonReply(response)
      if (action === 'find') {
        current.found = result
        showHit(result)
        el('status').textContent = result.total ? '' : 'No matches in saved body paragraphs.'
      } else if (action === 'preview') {
        current.review = {result, request}
        showReview(result)
        el('status').textContent = 'Preview ready. Apply or discard the replacement.'
        focusTarget = el('review-heading')
      } else {
        await reloadState()
        if (current !== session || current.project !== projectPrefix) return
        clearResults()
        el('status').textContent = savedReview.result.replaced === 1 ?
          'Replaced one match. Undo restores it.' : `Replaced ${savedReview.result.replaced} matches. Undo restores them.`
        focusTarget = el('query')
      }
    } catch (error) {
      if (current === session) {
        current.review = null
        el('status').textContent = error.message
      }
    } finally {
      current.working = false
      if (current === session) {
        sync()
        focusTarget?.focus({preventScroll:focusTarget === focused})
      }
    }
  }

  function clearResults() {
    if (!session) return
    session.found = null
    session.review = null
    el('hit').replaceChildren()
    el('location').textContent = ''
    el('examples').replaceChildren()
    sync()
  }

  function open() {
    if (mode !== 'docs' || docsView !== 'document' || session || busy || docsWorking) return
    session = {project:projectPrefix}
    el('form').reset()
    clearResults()
    el('status').textContent = docsDrafts.size ? 'Save or discard paragraph drafts before finding and replacing.' :
      trackParagraphEdits ? 'Search is available while Track paragraph edits is on.' : ''
    el('dialog').showModal()
    el('query').focus()
  }

  function install() {
    el('form').addEventListener('submit', event => {event.preventDefault(); submit('find',1)})
    el('previous').addEventListener('click', () => submit('find',session.found.previous))
    el('next').addEventListener('click', () => submit('find',session.found.next))
    el('one').addEventListener('click', () => submit('preview',session.found.selected))
    el('all').addEventListener('click', () => submit('preview'))
    el('apply').addEventListener('click', () => submit('apply'))
    el('discard').addEventListener('click', () => {
      session.review = null
      el('examples').replaceChildren()
      el('status').textContent = 'Preview discarded.'
      sync()
      el('one').focus()
    })
    let jumpTo
    el('select-paragraph').addEventListener('click', () => {
      const selected = session.found.matches.find(item => item.occurrence === session.found.selected)
      if (!selected) return
      jumpTo = selected
      el('dialog').close()
    })
    el('close').addEventListener('click', () => el('dialog').close())
    el('dialog').addEventListener('cancel', event => {if (session?.working) event.preventDefault()})
    el('dialog').addEventListener('close', () => {
      clearResults()
      session = null
      if (jumpTo) {
        focusDocsParagraph(jumpTo.paragraph, true)
        const editor = document.getElementById('docs-text')
        if (editor) {
          const scalars = Array.from(editor.value)
          if (scalars.slice(jumpTo.start,jumpTo.end).join('') === jumpTo.matched) {
            const start = scalars.slice(0,jumpTo.start).join('').length
            editor.setSelectionRange(start,start + jumpTo.matched.length)
          }
        }
        jumpTo = undefined
      } else el('open')?.focus({preventScroll:true})
    })
    for (const name of ['query','case','whole']) el(name).addEventListener('input', () => {
      clearResults()
      el('status').textContent = ''
    })
    el('replacement').addEventListener('input', () => {
      if (!session) return
      session.review = null
      el('status').textContent = ''
      sync()
    })
  }

  return {open,install}
})()
