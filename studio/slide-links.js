const SlideLinks = (() => {
  const field = name => document.getElementById('slide-links-' + name)
  const markup = () => `<dialog id="slide-links-dialog" aria-labelledby="slide-links-heading">
    <header class="master-editor-toolbar"><h2 id="slide-links-heading">Slide links</h2><button id="slide-links-close">Close</button></header>
    <p id="slide-links-status" role="status"></p>
    <div class="master-editor-toolbar"><button id="slide-links-reload">Reload saved slide</button><button id="slide-links-undo">Undo</button></div>
    <ul id="slide-links-list"></ul>
    <form id="slide-links-form">
      <label>Attach to<select id="slide-links-kind"><option value="text">Text range</option><option value="shape">Shape</option></select></label>
      <label>Target<select id="slide-links-target" required></select></label>
      <section id="slide-links-range">
        <label>Saved text<textarea id="slide-links-text" rows="2" readonly></textarea></label>
        <button type="button" id="slide-links-selection">Use text selection</button>
        <div class="slide-link-range-fields">
          <label>Start<input id="slide-links-start" type="number" min="0" value="0" required></label>
          <label>End (exclusive)<input id="slide-links-end" type="number" min="1" value="1" required></label>
        </div>
      </section>
      <label>Destination type<select id="slide-links-destination"><option value="web">Web URL</option><option value="slide">Slide in this deck</option></select></label>
      <label id="slide-links-web-field">Web URL<input id="slide-links-url" type="url" maxlength="2048" required placeholder="https://example.test"></label>
      <label id="slide-links-slide-field" hidden>Destination slide<select id="slide-links-slide-id" required disabled></select></label>
      <label>Tooltip<input id="slide-links-tooltip" maxlength="256"></label>
      <div class="master-editor-toolbar"><button id="slide-links-save">Add link</button><button type="button" id="slide-links-new" hidden>New link</button></div>
    </form>
  </dialog>`

  function label(view, link) {
    const target = link.target
    if (target.kind === 'shape') return view.shapes.find(shape => shape.id === target.object)?.name || target.object
    const saved = view.text.find(text => text.field === target.field)?.text || ''
    return Array.from(saved).slice(target.start, target.end).join('') || target.field
  }

  function slideLabel(destination) {
    return `Slide ${destination.number} · ${destination.title || 'Untitled'}${destination.hidden ? ' (hidden)' : ''}`
  }

  function mount(api) {
    const dialog = field('dialog')
    const form = field('form')
    const opener = document.getElementById('open-slide-links')
    let current, selected
    const status = message => { field('status').textContent = message }
    const live = state => dialog.open && current === state && state.prefix === api.prefix()
    function targetOptions(desired) {
      if (!current?.view) return
      const text = field('kind').value === 'text'
      const options = text ? current.view.text.map(item => new Option(item.field, item.field))
        : current.view.shapes.map(item => new Option(item.name || item.id, item.id))
      field('range').hidden = !text
      field('start').disabled = !text
      field('end').disabled = !text
      field('target').replaceChildren(...options)
      if (desired && options.some(option => option.value === desired)) field('target').value = desired
      field('save').disabled = !options.length
      previewText()
    }
    function previewText() {
      field('text').value = current?.view?.text.find(item => item.field === field('target').value)?.text || ''
      const length = Array.from(current?.view?.text.find(item => item.field === field('target').value)?.text || '').length
      field('start').max = Math.max(0, length - 1)
      field('end').max = Math.max(1, length)
    }
    function destinationOptions(selected) {
      const isSlide = field('destination').value === 'slide'
      field('web-field').hidden = isSlide
      field('url').disabled = isSlide
      field('slide-field').hidden = !isSlide
      field('slide-id').disabled = !isSlide
      const slides = current?.view?.destinations || []
      field('slide-id').replaceChildren(new Option('Choose a slide', ''),
        ...slides.map(destination => new Option(slideLabel(destination), destination.id)))
      if (selected) field('slide-id').value = selected
    }
    function fill(link) {
      selected = link?.id
      form.reset()
      field('save').textContent = link ? 'Save link' : 'Add link'
      field('new').hidden = !link
      destinationOptions(link?.slide_id)
      if (!link) {
        targetOptions()
        return
      }
      const target = link.target
      field('kind').value = target.kind
      targetOptions(target.field || target.object)
      if (target.kind === 'text') {
        field('start').value = target.start
        field('end').value = target.end
      }
      field('destination').value = link.slide_id ? 'slide' : 'web'
      destinationOptions(link.slide_id)
      field('url').value = link.url || ''
      field('tooltip').value = link.tooltip || ''
    }
    function render(state) {
      field('list').replaceChildren(...state.view.links.map(link => {
        const row = document.createElement('li')
        const name = document.createElement('strong')
        const url = document.createElement('p')
        const edit = document.createElement('button')
        const remove = document.createElement('button')
        name.textContent = label(state.view, link)
        const destination = state.view.destinations.find(item=>item.id===link.slide_id)
        url.textContent = destination ? slideLabel(destination) : link.url
        edit.textContent = 'Edit'
        remove.textContent = 'Remove'
        edit.type = remove.type = 'button'
        edit.addEventListener('click', () => { fill(link); field(link.slide_id ? 'slide-id' : 'url').focus() })
        remove.addEventListener('click', () => save({action:'remove', slide:state.slide, id:link.id}))
        row.append(name, url, edit, remove)
        return row
      }))
      form.hidden = false
      fill()
    }
    async function load() {
      const state = current = {slide:api.slide(), revision:api.snapshot().revision, prefix:api.prefix()}
      form.hidden = true
      field('list').replaceChildren()
      status('Loading saved links…')
      try {
        state.view = await api.request(state.prefix + '/slide-links?' + new URLSearchParams({
          slide:state.slide, revision:state.revision,
        }))
        if (!live(state)) return
        render(state)
        status(state.view.links.length ? `Revision ${state.revision}` : 'No links on this slide.')
      } catch (error) {
        if (live(state)) status(error.message)
      }
    }
    async function save(edit) {
      const state = current
      if (!state?.view || !live(state) || state.busy) return
      state.busy = true
      try {
        if (state.revision !== api.snapshot().revision) throw Error('The project changed. Reload the saved slide.')
        if (await api.apply([{op:'edit_slide_links', edit}], state.revision, status) && live(state)) await load()
      } catch (error) {
        if (live(state)) status(error.message)
      } finally { state.busy = false }
    }
    opener.addEventListener('click', () => { if (api.slide()) { dialog.showModal(); load() } })
    field('close').addEventListener('click', () => dialog.close())
    dialog.addEventListener('close', () => { current = undefined; opener.focus() })
    field('reload').addEventListener('click', async () => {
      try { await api.reload(); if (dialog.open) await load() } catch (error) { status(error.message) }
    })
    field('undo').addEventListener('click', async () => {
      const state = current
      if (!state?.view || !live(state) || state.busy) return
      state.busy = true
      try { if (await api.history('undo', state.revision, status) && live(state)) await load() }
      finally { state.busy = false }
    })
    field('kind').addEventListener('change', () => targetOptions())
    field('destination').addEventListener('change', () => destinationOptions())
    field('target').addEventListener('change', previewText)
    field('new').addEventListener('click', () => fill())
    field('selection').addEventListener('click', () => {
      const text = field('text')
      if (text.selectionStart === text.selectionEnd) { status('Select some saved text first.'); return }
      const source = current.view.text.find(item => item.field === field('target').value).text
      const offsets = [0]
      let width = 0, scalars = 0
      for (const character of source.match(/\r\n|[\s\S]/gu) || []) {
        width += character === '\r\n' ? 1 : character.length
        scalars += Array.from(character).length
        offsets[width] = scalars
      }
      field('start').value = offsets[text.selectionStart] ?? 0
      field('end').value = offsets[text.selectionEnd] ?? scalars
    })
    form.addEventListener('submit', event => {
      event.preventDefault()
      if (!current?.view) return
      const value = field('target').value
      const target = field('kind').value === 'text'
        ? {kind:'text', field:value, start:Number(field('start').value), end:Number(field('end').value)}
        : {kind:'shape', object:value}
      let index = 1
      while (current.view.links.some(link => link.id === 'link-' + index)) index++
      save({action:'set', slide:current.slide, link:{
        id:selected || 'link-' + index, target, tooltip:field('tooltip').value,
        ...(field('destination').value==='slide' ? {slide_id:field('slide-id').value} : {url:field('url').value}),
      }})
    })
  }

  function playback(container, view, jump) {
    const list = document.createElement('details')
    const summary = document.createElement('summary')
    summary.textContent = 'Slide links'
    list.append(summary)
    for (const link of view.links) {
      const row = document.createElement('div')
      const name = document.createElement('strong')
      const destination = document.createElement('p')
      name.textContent = link.tooltip || label(view, link)
      const slide = view.destinations.find(item=>item.id===link.slide_id)
      destination.textContent = slide ? slideLabel(slide) : link.url
      row.append(name, destination)
      if (slide) {
        const open=document.createElement('button')
        open.type='button'
        open.textContent=`Go to ${slideLabel(slide)}`
        open.addEventListener('click',()=>jump(slide.id))
        row.append(open)
      } else if (['http:', 'https:'].includes(location.protocol)) {
        let url
        try { url = new URL(link.url) } catch { continue }
        if (!['http:', 'https:'].includes(url.protocol) || url.username || url.password) continue
        const open = document.createElement('button')
        open.type = 'button'
        open.textContent = 'Open link in a new tab'
        open.addEventListener('click', event => {
          if (event.isTrusted) window.open(url.href, '_blank', 'noopener,noreferrer')
        })
        row.append(open)
      }
      list.append(row)
    }
    container.replaceChildren(list)
    container.hidden = false
  }

  return {markup, mount, playback}
})()
