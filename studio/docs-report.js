const DocsReport = (() => {
  const el = name => document.getElementById('report-' + name)
  const formatOptions = values => values.map(value => `<option value="${value}">${value.replaceAll('-', ' ')}</option>`).join('')
  const paperDefaults = {width: 612, height: 792, margin: 54}
  const styleDefaults = {font: 'sans', size: 11, leading: 15, after: 7, color: '#20262c', align: 'left'}
  const rowLimit = 20
  const markup = () => `
    <dialog id="report-dialog" aria-labelledby="report-title">
      <header class="report-top"><h2 id="report-title">Report</h2><button type="button" id="report-close">Close</button></header>
      <div class="report-actions">
        <button type="button" id="report-reload">Reload saved report</button>
        <button type="button" id="report-undo">Undo</button>
        <button type="button" id="report-redo">Redo</button>
        <button type="button" id="report-download" class="cta">Download print PDF</button>
        <button type="button" id="report-download-docx" hidden>Download editable DOCX</button>
        <button type="button" id="report-download-index-docx" hidden>Download indexed DOCX</button>
      </div>
      <p class="report-message" id="report-status" role="status"></p>
      <p class="report-message" id="report-error" role="alert" hidden></p>
      <div class="report-layout">
        <section id="report-preview-area" aria-label="Print preview">
          <div id="report-navigation" class="report-actions" hidden>
            <button type="button" id="report-previous" aria-label="Previous physical page">Previous</button>
            <label>Physical page <select id="report-page"></select></label>
            <button type="button" id="report-next" aria-label="Next physical page">Next</button>
          </div>
          <div id="report-paper-preview" hidden><img id="report-preview" alt="Report page preview"></div>
          <details id="report-page-content" hidden><summary>Page text</summary><div id="report-page-text"></div></details>
        </section>
        <aside class="report-settings" aria-label="Report settings">
          <details id="report-paper-panel" open>
            <summary>Paper</summary>
            <form id="report-paper-form">
              <div class="report-fields">
                <label>Width (pt) <input id="report-width" type="number" min="144" max="2000" step="any" required></label>
                <label>Height (pt) <input id="report-height" type="number" min="144" max="2000" step="any" required></label>
                <label>Margin (pt) <input id="report-margin" type="number" min="24" max="952" step="any" required></label>
              </div>
              <button type="submit" id="report-paper-save">Start report</button>
            </form>
          </details>
          ${DocsReportStructure.markup()}
          <div id="report-config" hidden>
            ${DocsReportSources.markup()}
            <details id="report-watermark-panel">
              <summary>Text watermark</summary>
              <form id="report-watermark-form">
                <label>Watermark text <input id="report-watermark-text" maxlength="128" required></label>
                <div class="report-fields">
                  <label>Color <input id="report-watermark-color" type="color"></label>
                  <label>Opacity (%) <input id="report-watermark-opacity" type="number" min="0" max="100" step="any" required></label>
                </div>
                <label class="report-check"><input id="report-watermark-diagonal" type="checkbox"> Diagonal</label>
                <div class="report-actions">
                  <button type="submit" id="report-watermark-save">Add watermark</button>
                  <button type="button" id="report-watermark-remove">Remove watermark</button>
                </div>
              </form>
            </details>
            <details id="report-index-panel">
              <summary>Alphabetical index</summary>
              <form id="report-index-form">
                <label>Index title<input id="report-index-title" maxlength="160" required></label>
                <div class="cluster">
                  <button type="submit">Preview index settings</button>
                  <button type="button" id="report-index-remove">Review hiding index</button>
                </div>
              </form>
              <form id="report-index-mark-form">
                <label>Saved mark<select id="report-index-mark-picker"></select></label>
                <label>Term<input id="report-index-term" maxlength="160" required></label>
                <label>Anchor paragraph<select id="report-index-paragraph" required></select></label>
                <div class="cluster">
                  <button type="submit">Preview index mark</button>
                  <button type="button" id="report-index-mark-remove">Review removing mark</button>
                </div>
              </form>
              <p id="report-index-status" role="status"></p>
              <button type="button" id="report-index-apply" class="cta" disabled>Apply reviewed index change</button>
              <div id="report-index-preview" hidden>
                <h4>Proposed entries</h4>
                <ul id="report-index-preview-rows"></ul>
              </div>
              <button type="button" id="report-index-jump" hidden>Preview index page</button>
              <ul id="report-index-rows" aria-label="Saved index entries"></ul>
            </details>
            <details id="report-contents-panel">
              <summary>Table of contents</summary>
              <form id="report-contents-form">
                <label>Title <input id="report-contents-title" maxlength="1024"></label>
                <label>Place before <select id="report-contents-before"></select></label>
                <div class="report-fields">
                  <label>Heading levels <select id="report-contents-levels">${formatOptions(['1', '2', '3'])}</select></label>
                  <label>Leader <select id="report-contents-leader">${formatOptions(['dot', 'hyphen', 'underscore', 'none'])}</select></label>
                </div>
                <label class="report-check"><input id="report-contents-page-numbers" type="checkbox"> Show page numbers</label>
                <div class="report-actions">
                  <button type="submit" class="cta" id="report-contents-save">Add table of contents</button>
                  <button type="button" id="report-contents-remove">Remove</button>
                </div>
              </form>
              <p id="report-contents-empty" hidden>No headings at the selected levels.</p>
              <ol id="report-contents-entries" aria-label="Table of contents entries" hidden></ol>
            </details>
            <details>
              <summary>Text styles</summary>
              <form id="report-style-form">
                <label>Named style <select id="report-style-picker"></select></label>
                <div class="report-fields">
                  <label>Style ID <input id="report-style-id" required></label>
                  <label>Name <input id="report-style-name" maxlength="128" required></label>
                  <label>Typeface <select id="report-style-font"><option value="sans">Sans</option><option value="serif">Bold serif</option></select></label>
                  <label>Alignment <select id="report-style-align">${formatOptions(['left', 'center', 'right'])}</select></label>
                  <label>Size (pt) <input id="report-style-size" type="number" min="6" max="72" step="any" required></label>
                  <label>Line spacing (pt) <input id="report-style-leading" type="number" min="6" max="108" step="any" required></label>
                  <label>Space after (pt) <input id="report-style-after" type="number" min="0" max="96" step="any" required></label>
                  <label>Text color <input id="report-style-color" type="color"></label>
                </div>
                <div class="report-actions">
                  <button type="submit">Save style</button>
                  <button type="button" id="report-style-remove">Remove style</button>
                </div>
              </form>
              <form id="report-assignment-form">
                <label>Paragraph <select id="report-assignment-paragraph" required></select></label>
                <label>Style to apply <select id="report-assignment-style"></select></label>
                <button type="submit">Apply style</button>
              </form>
            </details>
            <details>
              <summary>Sections and running text</summary>
              <form id="report-section-form">
                <label>Section <select id="report-section-picker"></select></label>
                <label>Section ID <input id="report-section-id" required></label>
                <label>Start at paragraph <select id="report-section-start"></select></label>
                <label>Running header <input id="report-section-header" maxlength="256"></label>
                <label>Running footer <input id="report-section-footer" maxlength="256"></label>
                <small>Type {page} to insert the page label.</small>
                <label class="report-check"><input id="report-section-automatic-page-number" type="checkbox"> Show automatic page number</label>
                <div class="report-fields">
                  <label>Numbering <select id="report-section-numbering">${formatOptions(['decimal', 'lower-roman', 'upper-roman', 'lower-letter', 'upper-letter', 'none'])}</select></label>
                  <label>Restart at <input id="report-section-start-number" type="number" min="1" max="32767" placeholder="Continue"></label>
                </div>
                <div class="report-actions">
                  <button type="submit">Save section</button>
                  <button type="button" id="report-section-remove">Remove section</button>
                </div>
              </form>
            </details>
            <details>
              <summary>Tables</summary>
              <form id="report-table-form">
                <label>Table <select id="report-table-picker"></select></label>
                <div class="report-fields">
                  <label>Table ID <input id="report-table-id" required></label>
                  <label>After paragraph <select id="report-table-after" required></select></label>
                </div>
                <label>Caption <input id="report-table-caption" maxlength="256"></label>
                <label>Minimum row height (pt) <input id="report-table-row-height" type="number" min="12" max="144" step="any" required></label>
                <label class="report-check"><input id="report-table-header" type="checkbox"> Repeat first row as header</label>
                <div class="report-actions">
                  <button type="button" id="report-table-row-add">Add row</button>
                  <button type="button" id="report-table-column-add">Add column</button>
                  <button type="button" id="report-table-column-remove">Remove last column</button>
                </div>
                <div class="report-actions">
                  <button type="button" id="report-table-previous">Previous rows</button>
                  <span id="report-table-row-range" role="status"></span>
                  <button type="button" id="report-table-next">Next rows</button>
                </div>
                <div class="report-table-scroller" role="region" aria-label="Editable table cells" tabindex="0"><table><tbody id="report-table-cells"></tbody></table></div>
                <details><summary>Replace cells from a spreadsheet</summary>
                  <label>Paste tab-separated rows <textarea id="report-table-paste" rows="3"></textarea></label>
                  <button type="button" id="report-table-paste-apply">Use pasted cells</button>
                </details>
                <div class="report-actions">
                  <button type="submit">Save table</button>
                  <button type="button" id="report-table-remove">Remove table</button>
                </div>
              </form>
            </details>
            <details>
              <summary>Cross-references</summary>
              <form id="report-reference-form">
                <label>Reference <select id="report-reference-picker"></select></label>
                <div class="report-fields">
                  <label>Reference ID <input id="report-reference-id" required></label>
                  <label>Append to paragraph <select id="report-reference-paragraph" required></select></label>
                  <label>Target <select id="report-reference-target" required></select></label>
                  <label>Show <select id="report-reference-format">${formatOptions(['text', 'page', 'number'])}</select></label>
                  <label>Text before <input id="report-reference-prefix" maxlength="256"></label>
                  <label>Text after <input id="report-reference-suffix" maxlength="256"></label>
                </div>
                <p id="report-reference-resolution" role="status"></p>
                <button type="button" id="report-reference-jump" hidden>Preview target page</button>
                <div class="report-actions">
                  <button type="submit">Save reference</button>
                  <button type="button" id="report-reference-remove">Remove reference</button>
                </div>
              </form>
            </details>
            <details>
              <summary>Footnotes and endnotes</summary>
              <form id="report-note-form">
                <label>Note <select id="report-note-picker"></select></label>
                <div class="report-fields">
                  <label>Note ID <input id="report-note-id" required></label>
                  <label>Note type <select id="report-note-kind"><option value="footnote">Footnote</option><option value="endnote">Endnote</option></select></label>
                </div>
                <label>Anchor paragraph <select id="report-note-paragraph" required></select></label>
                <label>Anchor text <textarea id="report-note-anchor" rows="2" readonly></textarea></label>
                <div class="report-actions">
                  <button type="button" id="report-note-cursor">Use text cursor</button>
                  <label>Characters before note <input id="report-note-offset" type="number" min="0" step="1" required></label>
                </div>
                <label>Note text <textarea id="report-note-text" rows="4" maxlength="4096"></textarea></label>
                <p id="report-note-resolution" role="status" hidden></p>
                <div class="report-actions">
                  <button type="submit" class="cta">Save note</button>
                  <button type="button" id="report-note-remove">Remove note</button>
                  <button type="button" id="report-note-jump" hidden>Preview note page</button>
                </div>
              </form>
            </details>
          </div>
        </aside>
      </div>
    </dialog>`

  function mount(api) {
    const dialog = el('dialog')
    let session, previewUrl, previewRequest, transfer
    let preferredPage = 1
    let tableRows, tableOffset
    let indexPlan
    const url = (active, endpoint, fields = {}) =>
      active.prefix + '/' + endpoint + '?' + new URLSearchParams({revision: active.revision, ...fields})
    const current = active => Boolean(active && dialog.open && session === active && api.prefix() === active.prefix)
    const problem = message => {
      el('error').textContent = message || ''
      el('error').hidden = !message
    }
    const status = message => { el('status').textContent = message }
    const value = id => el(id).value
    const number = id => el(id).valueAsNumber
    const set = (id, value) => { el(id).value = value ?? '' }
    const choice = (label, value) => new Option(label, value)
    const options = (id, entries, selected, emptyLabel) => {
      const select = el(id)
      select.replaceChildren(...(emptyLabel === undefined ? [] : [choice(emptyLabel, '')]),
        ...entries.map(([key, label]) => choice(label, key)))
      if ([...select.options].some(option => option.value === selected)) select.value = selected
    }
    const short = value => String(value).trim().replace(/\s+/gu, ' ').slice(0, 48)
    const own = (items, id) => Object.hasOwn(items, id) ? items[id] : undefined
    const paragraphs = () => session.paragraphs.map(({id, text}) => [id, short(text) || id])

    function renderHeader() {
      const saved = session.report
      el('config').hidden = !saved
      el('paper-save').textContent = saved ? 'Save paper' : 'Start report'
      el('paper-panel').open = !saved
      el('download').disabled = !session.page
      el('download-docx').hidden = !((saved?.contents || saved?.watermark) && !saved?.source_registry &&
        !saved?.index && !Object.keys(saved?.index_marks || {}).length)
      el('download-docx').disabled = !session.page
      el('download-index-docx').hidden = !(saved?.index || Object.keys(saved?.index_marks || {}).length) || Boolean(saved?.source_registry)
      el('download-index-docx').disabled = !session.page
      for (const field of Object.keys(paperDefaults)) set(field, (saved?.paper || paperDefaults)[field])
    }

    function renderStyle() {
      const styles = session.report.styles
      const id = value('style-picker')
      const style = own(styles, id)
      set('style-id', id)
      el('style-id').readOnly = Boolean(id)
      set('style-name', style?.name)
      for (const field of Object.keys(styleDefaults)) set('style-' + field, style?.[field] ?? styleDefaults[field])
      el('style-remove').disabled = !id
    }

    function renderAssignment() {
      options('assignment-style', Object.entries(session.report.styles).map(([id, style]) => [id, style.name]),
        own(session.report.assignments, value('assignment-paragraph')) || '', 'Paragraph’s built-in style')
    }

    function renderSection() {
      const id = value('section-picker')
      const section = own(session.report.sections, id)
      set('section-id', id)
      el('section-id').readOnly = Boolean(id)
      options('section-start', paragraphs(), section?.start || '', 'Beginning of document (main section)')
      el('section-start').disabled = id === 'main'
      for (const field of ['header', 'footer', 'numbering', 'start-number']) {
        set('section-' + field, section?.[field.replace('-', '_')] ?? (field === 'numbering' ? 'decimal' : ''))
      }
      el('section-automatic-page-number').checked = !section?.hide_automatic_page_number
      el('section-remove').disabled = !id || id === 'main'
    }

    function renderTable() {
      const id = value('table-picker')
      const table = own(session.report.tables, id)
      set('table-id', id)
      el('table-id').readOnly = Boolean(id)
      options('table-after', paragraphs(), table?.after)
      set('table-caption', table?.caption)
      set('table-row-height', table?.row_height ?? 22)
      el('table-header').checked = table?.header ?? false
      el('table-remove').disabled = !id
      set('table-paste', '')
      tableRows = table?.rows.map(row => [...row]) ?? [['', ''], ['', '']]
      tableOffset = 0
      renderCells()
    }

    function renderCells(focus) {
      const columns = tableRows[0].length
      const end = Math.min(tableOffset + rowLimit, tableRows.length)
      const rows = tableRows.slice(tableOffset, end).map((row, offset) => {
        const index = tableOffset + offset
        const tr = document.createElement('tr')
        const th = document.createElement('th')
        th.scope = 'row'
        th.textContent = index + 1
        tr.append(th)
        for (let column = 0; column < row.length; column++) {
          const cell = document.createElement('td')
          const input = document.createElement('input')
          input.type = 'text'
          input.setAttribute('aria-label', `Row ${index + 1}, column ${column + 1}`)
          input.maxLength = 4096
          input.value = row[column]
          input.addEventListener('input', () => { row[column] = input.value })
          cell.append(input)
          tr.append(cell)
        }
        const cell = document.createElement('td')
        const remove = document.createElement('button')
        remove.type = 'button'
        remove.textContent = 'Remove'
        remove.setAttribute('aria-label', `Remove row ${index + 1}`)
        remove.disabled = tableRows.length === 1
        remove.addEventListener('click', () => {
          tableRows.splice(index, 1)
          tableOffset = Math.min(tableOffset, Math.floor((tableRows.length - 1) / rowLimit) * rowLimit)
          renderCells()
        })
        cell.append(remove)
        tr.append(cell)
        return tr
      })
      el('table-cells').replaceChildren(...rows)
      el('table-row-range').textContent = `Rows ${tableOffset + 1}–${end} of ${tableRows.length}`
      el('table-previous').disabled = tableOffset === 0
      el('table-next').disabled = end === tableRows.length
      el('table-row-add').disabled = (tableRows.length + 1) * columns > 8192
      el('table-column-add').disabled = columns === 16 || (columns + 1) * tableRows.length > 8192
      el('table-column-remove').disabled = columns === 1
      if (focus !== undefined) rows[focus - tableOffset]?.querySelector('input')?.focus()
    }

    function renderReference() {
      const id = value('reference-picker')
      const reference = own(session.report.references, id)
      set('reference-id', id)
      el('reference-id').readOnly = Boolean(id)
      options('reference-paragraph', paragraphs(), reference?.paragraph)
      const entries = [
        ...paragraphs().map(([key, label]) => ['paragraph:' + key, 'Paragraph · ' + label]),
        ...Object.entries(session.report.tables).map(([key, table]) => ['table:' + key, 'Table · ' + (short(table.caption) || key)]),
      ]
      options('reference-target', entries, reference && (reference.table ? 'table:' : 'paragraph:') + reference.target)
      set('reference-format', reference?.format ?? 'page')
      set('reference-prefix', reference?.prefix)
      set('reference-suffix', reference?.suffix)
      el('reference-remove').disabled = !id
      renderResolution()
    }

    function renderResolution() {
      const id = value('reference-picker')
      const resolved = session.read && own(session.read.references, id)
      el('reference-resolution').textContent = resolved ? `${resolved.text} · destination on physical page ${resolved.physical}` : ''
      el('reference-jump').hidden = !resolved
    }

    function renderNote() {
      const id = value('note-picker')
      const note = own(session.report.notes || {}, id)
      set('note-id', id)
      el('note-id').readOnly = Boolean(id)
      set('note-kind', note?.kind ?? 'footnote')
      options('note-paragraph', paragraphs(), note?.paragraph)
      set('note-text', note?.text)
      el('note-remove').disabled = !id
      renderNoteAnchor(note?.offset)
      renderNoteResolution()
    }

    function renderNoteAnchor(offset) {
      const paragraph = session.paragraphs.find(({id}) => id === value('note-paragraph'))
      const text = paragraph?.text || ''
      const characters = Array.from(text)
      el('note-cursor').disabled = !paragraph
      el('note-offset').max = characters.length
      set('note-offset', offset ?? characters.length)
      set('note-anchor', text)
      const index = characters.slice(0, number('note-offset')).join('').length
      el('note-anchor').setSelectionRange(index, index)
    }

    function renderNoteResolution() {
      const physical = own(session.read?.locations.notes || {}, value('note-picker'))
      el('note-resolution').hidden = el('note-jump').hidden = !physical
      el('note-resolution').textContent = physical ? `Note on physical page ${physical}` : ''
    }

    function renderContents() {
      const contents = session.report.contents
      set('contents-title', contents?.title ?? 'Contents')
      options('contents-before', paragraphs(), contents?.before || '', 'Beginning of report')
      set('contents-levels', contents?.levels ?? 3)
      set('contents-leader', contents?.leader ?? 'dot')
      el('contents-page-numbers').checked = contents?.page_numbers ?? true
      el('contents-leader').disabled = !el('contents-page-numbers').checked
      el('contents-save').textContent = contents ? 'Save table of contents' : 'Add table of contents'
      el('contents-remove').disabled = !contents
      renderContentsEntries()
    }

    function renderContentsEntries() {
      const entries = session.read?.contents?.entries
      el('contents-empty').hidden = !entries || entries.length > 0
      el('contents-entries').hidden = !entries?.length
      el('contents-entries').replaceChildren(...(entries || []).map(entry => {
        const row = document.createElement('li')
        row.dataset.level = entry.level
        const button = document.createElement('button')
        button.type = 'button'
        const title = document.createElement('span')
        title.textContent = entry.title
        const label = document.createElement('span')
        label.textContent = session.report.contents.page_numbers ? entry.label : ''
        button.append(title, label)
        button.setAttribute('aria-label', `Level ${entry.level}, ${entry.title}, preview page ${entry.label}`)
        button.addEventListener('click', async () => {
          const active = session
          await loadPage(active, entry.physical)
          if (current(active)) el('paper-preview').scrollIntoView({block:'nearest'})
        })
        row.append(button)
        return row
      }))
    }

    function invalidateIndex(message='') {
      indexPlan=null
      el('index-status').textContent=message
      el('index-preview').hidden=true
      el('index-preview-rows').replaceChildren()
      el('index-apply').disabled=true
    }

    function renderIndexMark() {
      const id=value('index-mark-picker')
      const mark=own(session.report.index_marks || {},id)
      set('index-term',mark?.term ?? '')
      options('index-paragraph',paragraphs(),mark?.paragraph ?? '', 'Choose a paragraph')
      el('index-mark-remove').disabled=!mark
    }

    function renderIndex(selection) {
      const report=session.report
      set('index-title',report.index?.title ?? 'Index')
      el('index-remove').disabled=!report.index
      options('index-mark-picker',Object.entries(report.index_marks || {}).map(([id,mark])=>[
        id,`${mark.term} · ${short(session.paragraphs.find(item=>item.id===mark.paragraph)?.text ?? mark.paragraph)}`,
      ]),selection,'New index mark')
      invalidateIndex()
      renderIndexMark()
      renderIndexEntries()
    }

    function renderIndexEntries() {
      const index=session.read?.index
      el('index-jump').hidden=!index?.physical
      el('index-rows').replaceChildren(...(index?.entries || []).map(entry=>{
        const item=document.createElement('li')
        const term=document.createElement('strong')
        term.textContent=entry.term
        item.append(term)
        const pages=document.createElement('div')
        pages.className='cluster'
        for (const page of entry.pages) {
          const link=document.createElement('button')
          link.type='button'
          link.textContent=`Page ${page.label}`
          link.setAttribute('aria-label',`${entry.term}, page ${page.label} (physical ${page.physical})`)
          link.addEventListener('click',()=>loadPage(session,page.physical))
          pages.append(link)
        }
        item.append(pages)
        return item
      }))
    }

    async function reviewIndex(edit) {
      const active=session
      if (!current(active) || active.indexChecking || active.busy) return
      invalidateIndex()
      if (active.revision!==api.snapshot().revision) {
        invalidateIndex('The report changed. Reload it and preview the index change again.')
        return
      }
      const draft=JSON.stringify([value('index-title'),value('index-mark-picker'),value('index-term'),value('index-paragraph')])
      active.indexChecking=true
      el('index-status').textContent='Resolving report page references…'
      try {
        const proposed=await api.request(active.prefix+'/preview-edit',{
          method:'POST',headers:{'Content-Type':'application/json'},
          body:JSON.stringify({revision:active.revision,change:{op:'edit_report',edit}}),
        })
        if (!current(active) || draft!==JSON.stringify([value('index-title'),value('index-mark-picker'),value('index-term'),value('index-paragraph')])) return
        if (active.revision!==api.snapshot().revision) {
          invalidateIndex('The report changed. Reload it and preview the index change again.')
          return
        }
        indexPlan={edit,active}
        const report=proposed.index
        const entries=report?.entries ?? []
        el('index-preview-rows').replaceChildren(...entries.map(entry=>{
          const row=document.createElement('li')
          row.textContent=`${entry.term}, ${entry.labels.join(', ')}`
          return row
        }))
        el('index-preview').hidden=false
        el('index-status').textContent=`${entries.length} ${entries.length===1?'entry':'entries'} · ${report?.physical
          ? `Appendix starts on physical page ${report.physical}.`
          : 'No index appendix will print.'} Ready to apply.`
        el('index-apply').disabled=false
      } catch(error) {
        if (current(active)) invalidateIndex(error.message)
      } finally {active.indexChecking=false}
    }

    function renderWatermark() {
      const mark = session.report.watermark
      set('watermark-text', mark?.text ?? '')
      set('watermark-color', (mark?.color ?? '#b2b7c1').toLowerCase())
      set('watermark-opacity', (mark?.opacity ?? 0.5) * 100)
      el('watermark-diagonal').checked = mark?.diagonal ?? true
      el('watermark-save').textContent = mark ? 'Save watermark' : 'Add watermark'
      el('watermark-remove').disabled = !mark
    }

    function renderSettings(selections = {}) {
      renderHeader()
      if (!session.report) return
      sourceControls.render(session.report, paragraphs(), selections.sources)
      const {styles, sections, tables, references, notes = {}} = session.report
      options('style-picker', Object.entries(styles).map(([id, style]) => [id, style.name]), selections.style, 'New style')
      options('assignment-paragraph', paragraphs(), selections.paragraph)
      options('section-picker', Object.entries(sections).map(([id, section]) => [id, id === 'main' ? 'Main section' : section.header || id]),
        selections.section ?? 'main', 'New section')
      options('table-picker', Object.entries(tables).map(([id, table]) => [id, table.caption || id]), selections.table, 'New table')
      options('reference-picker', Object.keys(references).map(id => [id, id]), selections.reference, 'New reference')
      options('note-picker', Object.entries(notes).map(([id, note]) =>
        [id, `${note.kind === 'footnote' ? 'Footnote' : 'Endnote'} · ${short(note.text) || id}`]), selections.note, 'New note')
      renderNote()
      renderWatermark()
      renderContents()
      renderIndex(selections.indexMark)
      renderStyle()
      renderAssignment()
      renderSection()
      renderTable()
      renderReference()
    }

    function clearPreview() {
      previewRequest?.abort()
      previewRequest = undefined
      if (previewUrl) URL.revokeObjectURL(previewUrl)
      previewUrl = undefined
      el('preview').removeAttribute('src')
      for (const id of ['navigation', 'page-content', 'paper-preview']) el(id).hidden = true
      el('download').disabled = true
      el('download-docx').disabled = true
      el('download-index-docx').disabled = true
    }

    async function responseBlob(endpoint, signal) {
      const response = await fetch(endpoint, {cache: 'no-store', signal})
      if (!response.ok) {
        const data = await response.json()
        throw Error(data.error || 'Report preview failed')
      }
      return response.blob()
    }

    async function loadPage(active, page, initial = false) {
      if (!current(active) || !active.report) return
      previewRequest?.abort()
      const controller = new AbortController()
      previewRequest = controller
      const pending = () => current(active) && previewRequest === controller && !controller.signal.aborted
      try {
        const parameters = {cache: 'no-store', signal: controller.signal}
        const info = await api.request(url(active, 'report', {page}), parameters).catch(async error => {
          if (!initial || !pending()) throw error
          const summary = await api.request(url(active, 'report'), parameters)
          page = Math.min(page, summary.pages.length)
          return api.request(url(active, 'report', {page}), parameters)
        })
        if (!pending()) return
        const blob = await responseBlob(url(active, 'report-page.svg', {page}), controller.signal)
        if (!pending()) return
        const old = previewUrl
        previewUrl = URL.createObjectURL(blob)
        el('preview').src = previewUrl
        if (old) URL.revokeObjectURL(old)
        active.read = info
        active.page = page
        preferredPage = page
        options('page', info.pages.map(item => [String(item.physical), String(item.physical) + (item.label ? ' · ' + item.label : '')]), String(page))
        el('previous').disabled = page <= 1
        el('next').disabled = page === info.pages.length
        el('download').disabled = false
        el('download-docx').disabled = false
        el('download-index-docx').disabled = false
        const lines = [info.page.header, ...info.page.blocks.flatMap(block => block.lines), info.page.footer].filter(Boolean)
        el('page-text').replaceChildren(...lines.map(text => {
          const line = document.createElement('div')
          line.textContent = text
          return line
        }))
        el('preview').alt = `Report physical page ${page} of ${info.pages.length}`
        for (const id of ['navigation', 'page-content', 'paper-preview']) el(id).hidden = false
        status(`Physical page ${page} of ${info.pages.length} · Section ${info.page.section} · Revision ${active.revision}`)
        problem('')
        renderResolution()
        renderNoteResolution()
        renderContentsEntries()
        renderIndexEntries()
      } catch (error) {
        if (!pending()) return
        if (active.page) set('page', String(active.page))
        problem(error.message)
      } finally {
        if (previewRequest === controller) previewRequest = undefined
      }
    }

    function openFromSnapshot(preferred = preferredPage, selections = {}) {
      clearPreview()
      const snapshot = api.snapshot()
      if (!snapshot?.docs || !dialog.open) return
      session = {
        prefix: api.prefix(), revision: snapshot.revision, report: snapshot.docs.report,
        paragraphs: snapshot.docs.paragraphs,
      }
      renderSettings(selections)
      structure.refresh(session)
      problem('')
      if (session.report) {
        status(`Loading revision ${session.revision}…`)
        loadPage(session, preferred, true)
      } else {
        status('Start a report from the saved document.')
      }
    }

    function selected() {
      return {
        style: value('style-picker'), paragraph: value('assignment-paragraph'), section: value('section-picker'),
        table: value('table-picker'), reference: value('reference-picker'), note: value('note-picker'), indexMark: value('index-mark-picker'), sources: sourceControls.selection(),
      }
    }

    async function mutate(run, selections = selected()) {
      const active = session
      if (!current(active) || active.busy) return
      active.busy = true
      problem('')
      try {
        const saved = await run(active.revision, message => {
          if (current(active)) problem(message)
        })
        if (saved && current(active)) openFromSnapshot(active.page || 1, selections)
      } catch (error) {
        if (current(active)) problem(error.message)
      } finally {
        active.busy = false
      }
    }

    const structure = DocsReportStructure.mount({el, api, url, current, mutate})
    const commit = (edit, selections) => mutate(
      (revision, report) => api.commit([{op: 'edit_report', edit}], revision, report), selections)
    const submit = (name, handler) => el(name + '-form').addEventListener('submit', event => {
      event.preventDefault()
      handler()
    })
    const click = (name, handler) => el(name).addEventListener('click', handler)
    const onChange = (name, handler) => el(name).addEventListener('change', handler)
    const removeItem = name => click(name + '-remove', () => {
      const id = value(name + '-picker')
      if (id) commit({kind: 'remove-' + name, id}, {...selected(), [name]: ''})
    })

    const sourceControls = DocsReportSources.mount({
      save: (edit, sources) => commit({kind:'edit-sources', edits:[edit]}, {...selected(),sources}),
      preview: async edit => {
        const active = session
        if (!current(active) || active.busy) return
        const result = await api.request(active.prefix + '/preview-edit', {
          method:'POST', headers:{'Content-Type':'application/json'},
          body:JSON.stringify({revision:active.revision,change:{op:'edit_report',edit:{kind:'edit-sources',edits:[edit]}}})
        })
        if (current(active) && result.revision===active.revision) return result
      },
    })

    click('open', () => {
      dialog.showModal()
      openFromSnapshot()
    })
    click('close', () => dialog.close())
    dialog.addEventListener('close', () => {
      transfer?.abort()
      sourceControls.clear()
      clearPreview()
      session = undefined
      structure.refresh(session)
      el('open').focus({preventScroll: true})
    })
    click('reload', async () => {
      const active = session
      try {
        await api.reload()
        if (current(active)) openFromSnapshot(active.page || 1)
      } catch (error) {
        if (current(active)) problem(error.message)
      }
    })
    for (const history of ['undo', 'redo']) {
      click(history, () => mutate((revision, report) => api.history(history, revision, report)))
    }
    onChange('page', () => {
      const target = Number(value('page'))
      set('page', String(session.page))
      loadPage(session, target)
    })
    click('previous', () => loadPage(session, session.page - 1))
    click('next', () => loadPage(session, session.page + 1))
    click('reference-jump', () => {
      const resolved = own(session.read.references, value('reference-picker'))
      if (resolved) loadPage(session, resolved.physical)
    })
    async function downloadReport(endpoint, extension) {
      const active = session
      if (transfer || !active.page) return
      const controller = new AbortController()
      transfer = controller
      problem('')
      try {
        const blob = await responseBlob(url(active, endpoint), controller.signal)
        if (!await api.isCurrent(active.revision, () => current(active) && !controller.signal.aborted)) return
        api.download(blob, api.filename().replace(/\.pdf$/u, extension))
      } catch (error) {
        if (current(active) && !controller.signal.aborted) problem(error.message)
      } finally { if (transfer === controller) transfer = undefined }
    }
    click('download', () => downloadReport('report.pdf', '.pdf'))
    click('download-docx', () => downloadReport('export.docx', '.docx'))
    click('download-index-docx', () => downloadReport('export-index.docx', '-index.docx'))
    submit('paper', () => commit({kind: 'set-paper', paper: {
      width: number('width'), height: number('height'), margin: number('margin'),
    }}))
    onChange('style-picker', renderStyle)
    submit('style', () => {
      const id = value('style-id')
      commit({kind: 'set-style', id, style: {
        name: value('style-name'), font: value('style-font'), align: value('style-align'), color: value('style-color'),
        size: number('style-size'), leading: number('style-leading'), after: number('style-after'),
      }}, {...selected(), style: id})
    })
    removeItem('style')
    onChange('assignment-paragraph', renderAssignment)
    submit('assignment', () => commit({
      kind: 'apply-style', paragraph: value('assignment-paragraph'), style: value('assignment-style') || null,
    }))
    onChange('section-picker', renderSection)
    submit('section', () => {
      const id = value('section-id')
      commit({kind: 'set-section', id, section: {
        start: id === 'main' ? null : value('section-start') || null,
        header: value('section-header'), footer: value('section-footer'), numbering: value('section-numbering'),
        hide_automatic_page_number: !el('section-automatic-page-number').checked,
        start_number: value('section-start-number') ? number('section-start-number') : null,
      }}, {...selected(), section: id})
    })
    removeItem('section')
    onChange('table-picker', renderTable)
    click('table-row-add', () => {
      tableRows.push(Array(tableRows[0].length).fill(''))
      const index = tableRows.length - 1
      tableOffset = Math.floor(index / rowLimit) * rowLimit
      renderCells(index)
    })
    click('table-column-add', () => {
      tableRows.forEach(row => row.push(''))
      renderCells()
    })
    click('table-column-remove', () => {
      tableRows.forEach(row => row.pop())
      renderCells()
    })
    click('table-previous', () => {
      tableOffset -= rowLimit
      renderCells()
    })
    click('table-next', () => {
      tableOffset += rowLimit
      renderCells()
    })
    click('table-paste-apply', () => {
      const text = value('table-paste').replace(/\r\n?/gu, '\n').replace(/\n$/u, '')
      const rows = text.split('\n').map(line => line.split('\t'))
      const columns = rows[0].length
      if (columns > 16 || columns * rows.length > 8192 || rows.some(row => row.length !== columns)) {
        problem('Paste a rectangular table with up to 16 columns and 8,192 cells.')
        return
      }
      tableRows = rows
      tableOffset = 0
      problem('')
      renderCells()
    })
    submit('table', () => {
      const id = value('table-id')
      commit({kind: 'set-table', id, table: {
        after: value('table-after'), caption: value('table-caption'), row_height: number('table-row-height'),
        header: el('table-header').checked, rows: tableRows,
      }}, {...selected(), table: id})
    })
    removeItem('table')
    onChange('reference-picker', renderReference)
    submit('reference', () => {
      const id = value('reference-id')
      const target = value('reference-target')
      commit({kind: 'set-reference', id, reference: {
        paragraph: value('reference-paragraph'), target: target.slice(target.indexOf(':') + 1),
        table: target.startsWith('table:'), format: value('reference-format'),
        prefix: value('reference-prefix'), suffix: value('reference-suffix'),
      }}, {...selected(), reference: id})
    })
    removeItem('reference')
    onChange('note-picker', renderNote)
    onChange('note-paragraph', () => renderNoteAnchor())
    onChange('note-offset', () => {
      if (el('note-offset').validity.valid) renderNoteAnchor(number('note-offset'))
    })
    click('note-cursor', () => {
      const source = el('note-anchor')
      const prefix = source.value.slice(0, source.selectionStart)
      set('note-offset', Array.from(prefix).length)
    })
    click('note-jump', () => {
      const physical = own(session.read?.locations.notes || {}, value('note-picker'))
      if (physical) loadPage(session, physical)
    })
    submit('watermark', () => {
      const saved = session.report.watermark
      const diagonal = el('watermark-diagonal').checked
      const watermark = {
        text: value('watermark-text'), color: value('watermark-color'),
        opacity: number('watermark-opacity') / 100, diagonal,
        typeface: saved?.typeface ?? 'sans',
      }
      if (saved?.diagonal === diagonal && saved.box_points) watermark.box_points = saved.box_points
      commit({kind:'set-watermark', watermark})
    })
    click('watermark-remove', () => commit({kind:'remove-watermark'}))
    for (const form of ['index-form','index-mark-form']) {
      el(form).addEventListener('input',()=>invalidateIndex())
    }
    onChange('index-mark-picker',()=>{
      invalidateIndex()
      renderIndexMark()
    })
    submit('index',()=>reviewIndex({kind:'set-index',index:{title:value('index-title')}}))
    click('index-remove',()=>reviewIndex({kind:'remove-index'}))
    submit('index-mark',()=>reviewIndex({
      kind:'set-index-mark',id:value('index-mark-picker') || `index-${crypto.randomUUID()}`,
      mark:{paragraph:value('index-paragraph'),term:value('index-term')},
    }))
    click('index-mark-remove',()=>{
      const id=value('index-mark-picker')
      if (id) reviewIndex({kind:'remove-index-mark',id})
    })
    click('index-jump',()=>{
      const page=session.read?.index?.physical
      if (page) loadPage(session,page)
    })
    click('index-apply',()=>{
      const plan=indexPlan
      if (!plan || !current(plan.active)) return
      if (plan.active.revision!==api.snapshot().revision) {
        invalidateIndex('The report changed. Reload it and preview the index change again.')
        return
      }
      const edit=plan.edit
      invalidateIndex()
      commit(edit,{...selected(),indexMark:edit.kind==='set-index-mark'?edit.id:
        edit.kind==='remove-index-mark'?'':value('index-mark-picker')})
    })
    onChange('contents-page-numbers', () => {
      el('contents-leader').disabled = !el('contents-page-numbers').checked
    })
    submit('contents', () => commit({kind: 'set-contents', contents: {
      before: value('contents-before') || null, title: value('contents-title'),
      levels: Number(value('contents-levels')), leader: value('contents-leader'),
      page_numbers: el('contents-page-numbers').checked,
    }}))
    click('contents-remove', () => commit({kind: 'remove-contents'}))
    submit('note', () => {
      const id = value('note-id')
      commit({kind: 'set-note', id, note: {
        kind: value('note-kind'), paragraph: value('note-paragraph'),
        offset: number('note-offset'), text: value('note-text'),
      }}, {...selected(), note: id})
    })
    removeItem('note')
  }
  return {markup, mount}
})()
