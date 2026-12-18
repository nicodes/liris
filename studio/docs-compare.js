'use strict'

const docsComparison = (() => {
  const limit = 16 * 1024 * 1024
  let session
  const el = name => document.getElementById('docs-compare-' + name)

  function format(file) {
    return ({txt:'txt',docx:'docx',json:'native'})[file?.name.split('.').at(-1).toLowerCase()]
  }

  function read(file) {
    return new Promise((resolve,reject)=>{
      const reader = new FileReader()
      reader.onerror = () => reject(new Error('Could not read the revised document.'))
      reader.onload = () => resolve(reader.result.slice(reader.result.indexOf(',') + 1))
      reader.readAsDataURL(file)
    })
  }

  function paragraph(title, item, spans, tag) {
    if (!item) return null
    const panel = document.createElement('section')
    const heading = document.createElement('h4')
    heading.textContent = title + ' · ' + item.style.replaceAll('-', ' ')
    const body = document.createElement('p')
    body.className = 'docs-compare-text'
    const chars = Array.from(item.text)
    const runs = item.runs ?? []
    const boundaries = [...new Set([0,chars.length,...spans.flatMap(span=>[span.start,span.end]),
      ...runs.flatMap(run=>[run.start,run.end])])].sort((a,b)=>a-b)
    let changeIndex = 0, runIndex = 0
    for (let index=1;index<boundaries.length;index++) {
      const start=boundaries[index-1], end=boundaries[index]
      while (spans[changeIndex]?.end<=start) changeIndex++
      while (runs[runIndex]?.end<=start) runIndex++
      const change=spans[changeIndex], run=runs[runIndex]
      const node=document.createElement(change && change.start<=start ? tag : 'span')
      if (run && run.start<=start) {
        node.style.fontWeight=run.bold===true?'bold':run.bold===false?'normal':''
        node.style.fontStyle=run.italic===true?'italic':run.italic===false?'normal':''
        const decoration=[run.underline?'underline':'',run.strike?'line-through':''].filter(Boolean)
        if (decoration.length) node.style.textDecoration=decoration.join(' ')
      }
      node.textContent=chars.slice(start,end).join('')
      body.append(node)
    }
    if (!chars.length) body.textContent='(empty paragraph)'
    panel.append(heading,body)
    if (item.page_break_after) {
      const note = document.createElement('small')
      note.textContent = 'Page break after paragraph'
      panel.append(note)
    }
    return panel
  }

  function scalarSummary(spans) {
    const maximum = 32
    const names = {
      '\t':'tab', '\n':'line feed', '\r':'carriage return', ' ':'space',
      '\u00a0':'no-break space', '\u200b':'zero-width space',
      '\u200d':'zero-width joiner', '\u2028':'line separator', '\u2029':'paragraph separator',
    }
    const tokens = []
    for (const {text} of spans) {
      for (const char of text) {
        if (tokens.length === maximum) return tokens.join(' · ') + ' · …'
        const code = char.codePointAt(0).toString(16).toUpperCase().padStart(4,'0')
        tokens.push(Object.hasOwn(names,char) ? `${names[char]} (U+${code})` : `U+${code}`)
      }
    }
    return tokens.join(' · ') || 'None'
  }

  function characterDetail(change, edits) {
    const details = document.createElement('details')
    details.className = 'docs-compare-character-detail'
    const summary = document.createElement('summary')
    summary.textContent = 'Character detail'
    details.append(summary)
    for (const [label, key] of [['Original','original'],['Revised','revised']]) {
      const spans = edits.length ? edits.map(edit=>edit[key]) : change[key] ? [change[key]] : []
      const row = document.createElement('div')
      const heading = document.createElement('strong')
      const values = document.createElement('span')
      heading.textContent = label
      values.textContent = scalarSummary(spans)
      row.append(heading,values)
      details.append(row)
    }
    return details
  }

  function inlineChoices(change) {
    const details = document.createElement('details')
    details.className = 'docs-compare-inline'
    const summary = document.createElement('summary')
    summary.textContent = 'Choose individual changes'
    details.append(summary)
    details.addEventListener('toggle', () => {
      if (!details.open || details.childElementCount > 1) return
      const fields = document.createElement('div')
      if (change.formatting) {
        const note = document.createElement('small')
        note.textContent = 'Selected spans also apply their revised direct marks.'
        fields.append(note)
      }
      for (const edit of change.text_changes) {
        const input = document.createElement('input')
        input.type = 'checkbox'
        input.dataset.span = String(edit.id)
        input.dataset.change = String(change.id)
        const label = document.createElement('label')
        const parts = document.createElement('span')
        const old = edit.original.text, revised = edit.revised.text
        parts.append(old ? revised ? 'Replace ' : 'Remove ' : 'Insert ')
        if (old) parts.append(inlineExcerpt('del', old))
        if (old && revised) parts.append(' with ')
        if (revised) parts.append(inlineExcerpt('ins', revised))
        label.append(input,parts)
        fields.append(label)
      }
      details.append(fields)
      sync()
    })
    return details
  }

  function inlineExcerpt(tag, text) {
    const excerpt = document.createElement(tag)
    let display = '', count = 0
    for (const char of text) {
      if (++count > 36) {
        display += '…'
        break
      }
      display += char
    }
    excerpt.textContent = text.trim() ? display : scalarSummary([{text}])
    return excerpt
  }

  function showChanges() {
    const old = el('changes')
    old.replaceChildren()
    for (const change of session.plan?.changes ?? []) {
      const card = document.createElement('article')
      const title = document.createElement('label')
      const input = document.createElement('input')
      input.type = 'checkbox'
      input.dataset.whole = ''
      input.value = String(change.id)
      if (change.blocked) input.dataset.blocked = ''
      const position = (change.original_index ?? change.revised_index) + 1
      const kinds = {insert:'Insert',remove:'Remove',replace:'Replace',format:'Formatting only'}
      title.append(input,kinds[change.kind] + ' · Paragraph ' + position)
      card.append(title)
      if (change.blocked) {
        const status = document.createElement('p')
        status.textContent = 'Resolve the pending paragraph proposal before accepting this change.'
        card.append(status)
      } else if (change.formatting) {
        const status = document.createElement('p')
        status.textContent = change.inline_eligible || !change.text_changes.length
          ? 'Includes paragraph style, direct marks or page break changes.'
          : 'Select the whole paragraph to apply its style or page break change.'
        card.append(status)
      }
      const sides = document.createElement('div')
      sides.className = 'docs-compare-sides'
      const edits = change.text_changes ?? []
      sides.append(...[
        paragraph('Original',change.original,edits.map(edit=>edit.original),'del'),
        paragraph('Revised',change.revised,edits.map(edit=>edit.revised),'ins'),
      ].filter(Boolean))
      card.append(sides)
      if (change.inline_eligible && !change.blocked) card.append(inlineChoices(change))
      if (edits.length || change.kind==='insert' || change.kind==='remove') {
        card.append(characterDetail(change,edits))
      }
      old.append(card)
    }
    sync()
  }

  function wholeChoices() {
    return [...el('changes').querySelectorAll('input[data-whole]:not([data-blocked])')]
  }

  function selectedSpans() {
    return [...el('changes').querySelectorAll('input[data-span]:checked')].map(input=>({
      change:Number(input.dataset.change),span:Number(input.dataset.span),
    }))
  }

  function sync() {
    if (!session) return
    const choices = wholeChoices()
    const selected = choices.filter(choice=>choice.checked).length
    const spans = selectedSpans().length
    const count = selected + spans
    const stale = session.plan && session.plan.revision!==doc.revision
    el('file').disabled = session.working
    el('level').disabled = session.working
    el('preview').disabled = session.working
    el('close').disabled = session.working
    for (const input of el('changes').querySelectorAll('input')) {
      input.disabled = session.working || input.hasAttribute('data-blocked')
    }
    el('selection').hidden = !session.plan?.changes.length
    el('all').disabled = session.working || stale || !choices.length
    el('all').checked = choices.length>0 && selected===choices.length
    el('all').indeterminate = count>0 && selected<choices.length
    el('accept').disabled = session.working || stale || !count
    el('selected-count').textContent = spans
      ? [selected && selected + (selected===1 ? ' paragraph' : ' paragraphs'),spans + (spans===1 ? ' span' : ' spans')].filter(Boolean).join(', ') + ' selected'
      : selected + ' selected'
  }

  async function compare(apply) {
    const current = session
    if (!current || current.working || current.project!==projectPrefix) return
    if (docsDrafts.size) {
      el('status').textContent = 'Save or discard paragraph drafts before comparing saved text.'
      return
    }
    const file = el('file').files[0]
    const kind = format(file)
    if (!file || !kind || file.size>limit) {
      el('status').textContent = 'Choose a TXT, DOCX or native JSON file of at most 16 MiB.'
      return
    }
    const revision = apply ? current.plan?.revision : doc.revision
    if (revision!==doc.revision) {
      el('status').textContent = 'The project changed. Compare again to review the latest text.'
      sync()
      return
    }
    const changes = wholeChoices().filter(choice=>choice.checked).map(choice=>Number(choice.value))
    const spans = selectedSpans()
    if (apply && !changes.length && !spans.length) return
    const granularity = el('level').value
    current.working = true
    el('status').textContent = apply ? 'Accepting selected changes…' : 'Comparing saved paragraphs…'
    sync()
    try {
      const source = current.file===file && current.encoded ? current.encoded : await read(file)
      if (current!==session || current.project!==projectPrefix) return
      current.file = file
      current.encoded = source
      const response = await fetch(current.project + (apply ? '/accept-docs-comparison' : '/compare-docs'), {
        method:'POST',
        headers:{'Content-Type':'application/json'},
        body:JSON.stringify({revision,format:kind,granularity,source,...(apply ? {
          plan:current.plan.plan,changes,...(spans.length ? {inline:{plan:current.plan.inline_plan,spans}} : {}),
        } : {})}),
      })
      if (current!==session || current.project!==projectPrefix) return
      if (response.status===409) {
        await reloadState()
        el('status').textContent = 'The project changed. Compare again to review the latest text.'
        return
      }
      const result = await jsonReply(response)
      if (apply) {
        await reloadState()
        current.working = false
        el('dialog').close()
        if (spans.length) {
          const accepted = [changes.length && changes.length + (changes.length===1 ? ' paragraph' : ' paragraphs'),
            spans.length + (spans.length===1 ? ' span' : ' spans')].filter(Boolean).join(' and ')
          say('Accepted ' + accepted + '.')
        } else say(changes.length===1 ? 'Accepted one paragraph change.' : 'Accepted ' + changes.length + ' paragraph changes.')
      } else {
        current.plan = result
        showChanges()
        el('status').textContent = result.changes.length
          ? result.changes.length + (result.changes.length===1 ? ' paragraph change. Select it to accept.' : ' paragraph changes. Select the ones to accept.')
          : 'The saved text and formatting match.'
      }
    } catch (error) {
      el('status').textContent = error.message
    } finally {
      current.working = false
      sync()
    }
  }

  function open() {
    if (mode!=='docs' || docsView!=='document' || session || busy || docsWorking) return
    session = {project:projectPrefix}
    el('form').reset()
    el('status').textContent = ''
    showChanges()
    el('dialog').showModal()
    el('file').focus()
  }

  function install() {
    el('form').addEventListener('submit', event=>{event.preventDefault();compare(false)})
    el('accept').addEventListener('click',()=>compare(true))
    el('close').addEventListener('click',()=>el('dialog').close())
    el('dialog').addEventListener('cancel',event=>{if (session?.working) event.preventDefault()})
    el('dialog').addEventListener('close',()=>{
      session = null
      el('changes').replaceChildren()
      const trigger = el('open') ?? document.getElementById('docs-review-open')
      trigger?.focus({preventScroll:true})
    })
    for (const control of [el('file'),el('level')]) {
      control.addEventListener('change',()=>{
        session.plan = null
        el('status').textContent = ''
        showChanges()
      })
    }
    el('changes').addEventListener('change',event=>{
      const input = event.target
      const card = input.closest('article')
      if (input.checked && card) {
        if (input.hasAttribute('data-whole')) {
          for (const span of card.querySelectorAll('input[data-span]')) span.checked = false
        } else if (input.hasAttribute('data-span')) {
          card.querySelector('input[data-whole]').checked = false
        }
      }
      sync()
    })
    el('all').addEventListener('change',()=>{
      for (const choice of wholeChoices()) choice.checked = el('all').checked
      for (const span of el('changes').querySelectorAll('input[data-span]')) span.checked = false
      sync()
    })
  }

  return {open,install}
})()
