const DocsReportSources = (() => {
  const field = name => document.getElementById('report-sources-' + name)
  const markup = () => `
    <details id="report-sources-panel">
      <summary>Sources and bibliography</summary>
      <form id="report-sources-source-form">
        <label>Saved source <select id="report-sources-source"></select></label>
        <label>Source ID <input id="report-sources-source-id" required maxlength="64"></label>
        <label>Author or organization <input id="report-sources-author" required maxlength="128"></label>
        <label>Work title <input id="report-sources-title" required maxlength="256"></label>
        <label>Short title (optional) <input id="report-sources-short-title" maxlength="96"></label>
        <label>Publication year <input id="report-sources-year" type="number" min="1" max="9999" step="1" required></label>
        <label>HTTPS link (optional) <input id="report-sources-url" type="url" maxlength="2048"></label>
        <div class="report-actions">
          <button type="submit">Save source</button>
          <button type="button" data-preview="source">Preview source</button>
          <button type="button" id="report-sources-source-remove">Remove source</button>
        </div>
      </form>
      <form id="report-sources-citation-form">
        <label>Saved citation <select id="report-sources-citation"></select></label>
        <label>Citation ID <input id="report-sources-citation-id" required maxlength="64"></label>
        <label>Append citation to <select id="report-sources-paragraph" required></select></label>
        <label>Cited source <select id="report-sources-cited-source" required></select></label>
        <label>Locator (optional) <input id="report-sources-locator" maxlength="64" placeholder="p. 12"></label>
        <div class="report-actions">
          <button type="submit">Save citation</button>
          <button type="button" data-preview="citation">Preview citation</button>
          <button type="button" id="report-sources-citation-remove">Remove citation</button>
        </div>
      </form>
      <form id="report-sources-bibliography-form">
        <label>Bibliography title <input id="report-sources-bibliography-title" required maxlength="128"></label>
        <label>Place bibliography after <select id="report-sources-after"></select></label>
        <div class="report-actions">
          <button type="submit">Save bibliography</button>
          <button type="button" data-preview="bibliography">Preview bibliography</button>
          <button type="button" id="report-sources-bibliography-remove">Remove bibliography</button>
        </div>
      </form>
      <p id="report-sources-notice" hidden>Print PDF preserves the citations and bibliography. Editable DOCX and ODT cannot preserve the source registry.</p>
      <p id="report-sources-status" class="report-message" role="status"></p>
      <ul id="report-sources-results" aria-label="Draft bibliography entries"></ul>
    </details>`

  function mount({save, preview}) {
    let registry = {}, paragraphs = [], generation = 0
    const value = name => field(name).value
    const set = (name, text) => { field(name).value = text ?? '' }
    const status = text => { field('status').textContent = text }
    const clear = () => { generation++; status(''); field('results').replaceChildren() }
    function options(name, rows, selected, placeholder) {
      field(name).replaceChildren(new Option(placeholder, ''), ...rows.map(([id, label])=>new Option(label, id)))
      field(name).value = rows.some(([id])=>id===selected) ? selected : ''
    }
    const items = name => registry[name] ?? {}
    const saved = name => Object.hasOwn(items(name+'s'), value(name)) ? items(name+'s')[value(name)] : undefined
    const sourceOptions = () => Object.entries(items('sources')).map(([id, entry])=>[id, `${entry.author} · ${entry.title} · ${entry.year}`])
    function showSource() {
      const entry = saved('source')
      set('source-id', value('source'))
      field('source-id').readOnly = Boolean(entry)
      for (const property of ['author','title','year','url','short-title']) set(property, entry?.[property.replace('-', '_')])
      field('source-remove').disabled = !entry
    }
    function showCitation() {
      const entry = saved('citation')
      set('citation-id', value('citation'))
      field('citation-id').readOnly = Boolean(entry)
      options('paragraph', paragraphs, entry?.paragraph, 'Choose a paragraph')
      options('cited-source', sourceOptions(), entry?.source, 'Choose a source')
      set('locator', entry?.locator)
      field('citation-remove').disabled = !entry
    }
    function render(report, anchors, preferred) {
      registry = report?.source_registry ?? {}
      paragraphs = anchors
      options('source', sourceOptions(), preferred?.source, 'New source')
      options('citation', Object.entries(items('citations')).map(([id, entry])=>[id, `${id} · ${entry.source}`]),
        preferred?.citation, 'New citation')
      showSource()
      showCitation()
      set('bibliography-title', registry.bibliography?.title ?? 'Sources')
      options('after', paragraphs, registry.bibliography?.after, 'End of report')
      field('bibliography-remove').disabled = !registry.bibliography
      field('notice').hidden = !report?.source_registry
      clear()
    }
    const selection = () => ({source:value('source'),citation:value('citation')})
    const editFor = {
      source: () => ({
        action:'set-source', id:value('source-id'), source:{
          author:value('author').trim(), title:value('title').trim(), year:field('year').valueAsNumber,
          short_title:value('short-title').trim() || null, url:value('url').trim() || null,
        }
      }),
      citation: () => ({
        action:'set-citation', id:value('citation-id'), citation:{
          paragraph:value('paragraph'), source:value('cited-source'), locator:value('locator').trim() || null,
        }
      }),
      bibliography: () => ({
        action:'set-bibliography', bibliography:{title:value('bibliography-title').trim(),after:value('after') || null}
      }),
    }
    field('source').addEventListener('change',showSource)
    field('citation').addEventListener('change',showCitation)
    field('panel').addEventListener('input',clear)
    for (const kind of Object.keys(editFor)) {
      const form = field(kind+'-form')
      form.addEventListener('submit',event=>{
        event.preventDefault()
        const edit = editFor[kind]()
        save(edit, {...selection(),[kind]:edit.id})
      })
      field(kind+'-remove').addEventListener('click',()=>{
        const id = kind==='bibliography' ? undefined : value(kind)
        save({action:'remove-'+kind,id}, {...selection(),[kind]:''})
      })
      form.querySelector('[data-preview]').addEventListener('click',async ()=>{
        if (!form.reportValidity()) return
        clear()
        const id = generation
        const edit = editFor[kind]()
        status('Checking report layout…')
        try {
          const result = await preview(edit)
          if (!result || id!==generation) return
          const citations = result.source_read?.citations ?? {}
          const bibliography = result.source_read?.bibliography ?? []
          field('results').replaceChildren(...bibliography.map(entry=>{
            const line = document.createElement('li')
            line.textContent = entry.text
            return line
          }))
          const citation = kind==='citation' && Object.hasOwn(citations,edit.id) ? `${citations[edit.id]} · ` : ''
          status(`${citation}Draft · ${result.pages.length} pages · ${bibliography.length} bibliography entries`)
        } catch (error) { if (id===generation) status(error.message) }
      })
    }
    return {render, selection, clear}
  }
  return {markup,mount}
})()
