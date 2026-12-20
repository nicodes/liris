/* global $, doc, jsonReply, mode, projectPrefix, reloadState */
const BrandKitStudio = (() => {
  const el = name => $('#brand-kit-' + name)
  const maxKit = 4 * 1024 * 1024
  const maxAsset = 1024 * 1024
  let session, pending, summary, candidate

  function markup() {
    return `<dialog id="brand-kit-dialog" aria-labelledby="brand-kit-title">
      <header class="video-track-heading">
        <h2 id="brand-kit-title">Brand kit</h2>
        <form method="dialog"><button type="submit">Close</button></form>
      </header>
      <section id="brand-kit-current" aria-live="polite" aria-label="Installed channel style"></section>
      <div class="brand-kit-actions">
        <button type="button" id="brand-kit-export">Download installed kit</button>
        <button type="button" id="brand-kit-clear">Remove installed kit</button>
      </div>
      <details open>
        <summary>Install or update a kit</summary>
        <label>Portable kit <input type="file" id="brand-kit-file" accept=".json,application/json"></label>
        <label class="brand-kit-checkbox"><input type="checkbox" id="brand-kit-replace"> Replace a different channel</label>
        <div class="brand-kit-actions">
          <button type="button" id="brand-kit-preview">Preview style update</button>
          <button type="button" id="brand-kit-apply">Apply reviewed kit</button>
        </div>
        <section id="brand-kit-review" aria-label="Style update preview" hidden></section>
      </details>
      <details id="brand-kit-local" hidden>
        <summary>Project overrides</summary>
        <form id="brand-kit-overrides">
          <div class="brand-kit-fields">
            <label>Foreground <input name="foreground" placeholder="Inherit" pattern="#[0-9a-fA-F]{6}" maxlength="7"></label>
            <label>Background <input name="background" placeholder="Inherit" pattern="#[0-9a-fA-F]{6}" maxlength="7"></label>
            <label>Accent <input name="accent" placeholder="Inherit" pattern="#[0-9a-fA-F]{6}" maxlength="7"></label>
          </div>
          <label>Named colors (JSON) <textarea name="colors" rows="2" spellcheck="false">{}</textarea></label>
          <label>Layout overrides (JSON) <textarea name="layouts" rows="3" spellcheck="false">[]</textarea></label>
          <label>Embedded project font ID <input name="font" placeholder="Inherit" maxlength="64"></label>
          <button type="submit">Save local overrides</button>
        </form>
      </details>
      <details>
        <summary>Build a portable kit</summary>
        <form id="brand-kit-pack">
          <div class="brand-kit-fields">
            <label>Channel ID <input name="id" required maxlength="128"></label>
            <label>Version <input name="version" type="number" min="1" step="1" value="1" required></label>
            <label>Foreground <input name="foreground" type="color" value="#ffffff"></label>
            <label>Background <input name="background" type="color" value="#171a24"></label>
            <label>Accent <input name="accent" type="color" value="#e79b43"></label>
          </div>
          <label>Named colors (JSON) <textarea name="colors" rows="2" spellcheck="false">{}</textarea></label>
          <label>Layout presets (JSON) <textarea name="layouts" rows="3" spellcheck="false">[]</textarea></label>
          <label>Logo PNG <input name="logo" type="file" accept=".png,image/png"></label>
          <label>Editable TrueType font <input name="font" type="file" accept=".ttf,font/ttf"></label>
          <button type="submit">Download new kit</button>
        </form>
      </details>
      <p id="brand-kit-status" role="status"></p>
    </dialog>`
  }

  const instance = () => el('dialog')
  const supported = () => mode === 'canvas' || mode === 'video'

  function node(tag, text) {
    const element = document.createElement(tag)
    if (text) element.textContent = text
    return element
  }

  function stylePreview(target, style) {
    target.replaceChildren()
    if (!style) {
      target.append(node('p','No installed kit.'))
      return
    }
    target.append(node('h3',`${style.kit_id} · version ${style.version}`))
    const swatches = node('ul')
    swatches.className = 'brand-kit-swatches'
    for (const [role, value] of Object.entries({Foreground:style.foreground,Background:style.background,Accent:style.accent,...style.colors})) {
      const swatch = node('li',`${role} ${value}`)
      const chip = node('span')
      chip.setAttribute('aria-hidden','true')
      chip.style.backgroundColor = value
      swatch.prepend(chip)
      swatches.append(swatch)
    }
    target.append(swatches)
    const layout = node('p',style.layouts.map(preset => preset.id).join(', '))
    if (layout.textContent) target.append(layout)
  }

  function sync() {
    el('open').hidden = !supported()
    if (!session || !instance().open) return
    if (!supported() || session.prefix !== projectPrefix) {
      instance().close()
      return
    }
    const check = candidate?.revision === doc.revision && candidate?.preview.can_apply
    el('preview').disabled = pending || !el('file').files.length
    el('apply').disabled = pending || !check
    el('export').disabled = pending || !summary?.style
    el('clear').disabled = pending || !summary?.style
  }

  function showState(data) {
    summary = data
    stylePreview(el('current'),data.style)
    el('local').hidden = !data.style
    const form = el('overrides')
    for (const name of ['foreground','background','accent']) {
      form.elements[name].value = data.overrides?.[name] || ''
    }
    form.elements.colors.value = JSON.stringify(data.overrides?.colors || {},null,2)
    form.elements.layouts.value = JSON.stringify(data.overrides?.layouts || [],null,2)
    form.elements.font.value = data.overrides?.font_asset || ''
  }

  function candidateChanged() {
    candidate = null
    el('review').hidden = true
    sync()
  }

  function saveDownload(kit, filename) {
    const anchor = node('a')
    const url = URL.createObjectURL(new Blob([kit],{type:'application/json'}))
    anchor.href = url
    anchor.download = filename
    anchor.click()
    window.setTimeout(() => URL.revokeObjectURL(url), 500)
  }

  function asset(file) {
    if (!file) return Promise.resolve(null)
    if (file.size > maxAsset) return Promise.reject(new Error('Brand assets can use up to 1 MiB.'))
    return new Promise((resolve,reject) => {
      const reader = new FileReader()
      reader.onload = () => resolve(reader.result.split(',')[1])
      reader.onerror = () => reject(new Error('Cannot read the selected brand asset.'))
      reader.readAsDataURL(file)
    })
  }

  async function action(payload, change = false) {
    if (!session || pending) return
    const origin = session
    const revision = doc.revision
    pending = true
    el('status').textContent = 'Working…'
    sync()
    try {
      const input = await payload()
      if (session !== origin) return
      const response = await fetch(`${origin.prefix}/brand-kit?revision=${revision}`, {
        method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify(input),
      })
      if (response.status === 409 && session === origin) {
        candidateChanged()
        await reloadState()
      }
      const data = await jsonReply(response)
      if (session !== origin) return
      if (input.action === 'preview') {
        candidate = {kit:input.kit,replace:input.replace,revision:data.revision,preview:data.preview}
        stylePreview(el('review'),data.preview.resolved)
        if (data.preview.changes.length) el('review').append(node('p','Changes · '+data.preview.changes.join(', ')))
        if (data.preview.missing_assets.length) el('review').append(node('p','Missing assets · '+data.preview.missing_assets.join(', ')))
        if (data.preview.preserved_overrides) el('review').append(node('p','Local overrides retained.'))
        el('review').hidden = false
        el('status').textContent = data.preview.reason || 'Style preview ready.'
      } else if (input.action === 'pack' || input.action === 'export') {
        const id = input.spec?.id || summary?.style?.kit_id || 'channel'
        const version = input.spec?.version || summary?.style?.version || 1
        saveDownload(data.kit,`${id}-v${version}.brand.json`)
        el('status').textContent = 'Kit downloaded.'
      } else {
        if (change) await reloadState()
        if (session !== origin) return
        showState(data)
        candidateChanged()
        el('status').textContent = change ? 'Brand style saved.' : ''
      }
    } catch (error) {
      if (session === origin) el('status').textContent = error.message
    } finally {
      pending = false
      sync()
    }
  }

  function mount() {
    el('open').addEventListener('click', () => {
      $('#project-menu').hidePopover()
      session = {prefix:projectPrefix}
      summary = null
      el('file').value = ''
      el('replace').checked = false
      el('current').replaceChildren()
      candidateChanged()
      instance().showModal()
      action(() => ({action:'read'}))
    })
    instance().addEventListener('close', () => { session = null; el('open').focus() })
    el('file').addEventListener('change', candidateChanged)
    el('replace').addEventListener('change', candidateChanged)
    el('preview').addEventListener('click', () => action(async () => {
      const file = el('file').files[0]
      if (!file || file.size > maxKit) throw new Error('Choose a brand kit of up to 4 MiB.')
      return {action:'preview',kit:await file.text(),replace:el('replace').checked}
    }))
    el('apply').addEventListener('click', () => {
      if (candidate?.revision === doc.revision && candidate.preview.can_apply) {
        action(() => ({action:'apply',kit:candidate.kit,replace:candidate.replace}),true)
      }
    })
    el('export').addEventListener('click', () => action(() => ({action:'export'})))
    el('clear').addEventListener('click', () => action(() => ({action:'clear'}),true))
    el('overrides').addEventListener('submit', event => {
      event.preventDefault()
      const fields = event.currentTarget.elements
      action(() => ({action:'overrides',overrides:{
        foreground:fields.foreground.value || null,background:fields.background.value || null,accent:fields.accent.value || null,
        colors:JSON.parse(fields.colors.value),layouts:JSON.parse(fields.layouts.value),font_asset:fields.font.value || null,
      }}),true)
    })
    el('pack').addEventListener('submit', event => {
      event.preventDefault()
      const fields = event.currentTarget.elements
      action(async () => ({action:'pack',spec:{
        id:fields.id.value,version:fields.version.valueAsNumber,
        palette:{foreground:fields.foreground.value,background:fields.background.value,accent:fields.accent.value,
          colors:JSON.parse(fields.colors.value)},
        layouts:JSON.parse(fields.layouts.value),
      },font:await asset(fields.font.files[0]),logo:await asset(fields.logo.files[0])}))
    })
  }

  return {markup,mount,sync}
})()
