const PdfEditor = (() => {
  const el = id => document.getElementById('pdf-' + id)
  const pt = value => String(Number(value.toFixed(3)))
  const svgNS = 'http://www.w3.org/2000/svg'
  const markup = () => `
    <dialog id="pdf-dialog" aria-labelledby="pdf-title">
      <header><h2 id="pdf-title">PDF pages</h2><button id="pdf-close" type="button">Close</button></header>
      <div class="pdf-import-row">
        <form id="pdf-import">
          <label>Local PDF <input id="pdf-file" type="file" accept=".pdf,application/pdf" required></label>
          <label id="pdf-import-password-label">Open password, if required
            <input id="pdf-import-password" type="password" autocomplete="off" maxlength="127">
          </label>
          <label id="pdf-replace-field" hidden><input id="pdf-replace" type="checkbox"> Replace saved PDF</label>
          <button type="submit">Import PDF</button>
        </form>
        <button id="pdf-reload" type="button">Reload saved state</button>
      </div>
      <p id="pdf-error" role="alert" hidden></p>
      <p id="pdf-status" role="status"></p>
      <div id="pdf-saved" class="pdf-layout" hidden>
        <aside aria-label="PDF page and search controls">
          <label for="pdf-page">Page</label>
          <select id="pdf-page"></select>
          <div class="pdf-actions">
            <button id="pdf-rotate-left" type="button">Rotate left</button>
            <button id="pdf-rotate-right" type="button">Rotate right</button>
            <button id="pdf-move-up" type="button">Move earlier</button>
            <button id="pdf-move-down" type="button">Move later</button>
            <button id="pdf-remove-page" type="button">Remove page</button>
          </div>
          <details id="pdf-page-crop">
            <summary>Page crop</summary>
            <form id="pdf-page-crop-form">
              <label>Crop box (absolute PDF points)
                <input id="pdf-crop-box" type="text" inputmode="text" required aria-describedby="pdf-crop-help pdf-crop-media">
              </label>
              <small id="pdf-crop-media"></small>
              <p id="pdf-crop-help">Enter left, bottom, right and top. Coordinates stay fixed when the page rotates. The crop hides content from view. The exported PDF still contains it.</p>
              <small id="pdf-crop-lock" hidden>Pages with saved recognition or pending redactions cannot change crop.</small>
              <div class="pdf-actions">
                <button id="pdf-apply-crop" type="submit">Apply crop</button>
                <button id="pdf-reset-crop" type="button">Restore source crop</button>
              </div>
            </form>
          </details>
          <details id="pdf-page-insert">
            <summary>Insert pages</summary>
            <form id="pdf-page-insert-form">
              <label>Insert at position <input id="pdf-insert-position" type="number" min="1" required></label>
              <label>Blank width (pt) <input id="pdf-insert-width" type="number" min="1" max="2000" step="any" value="612" required></label>
              <label>Blank height (pt) <input id="pdf-insert-height" type="number" min="1" max="2000" step="any" value="792" required></label>
              <div class="pdf-actions">
                <button id="pdf-insert-blank" type="submit">Insert blank page</button>
                <button id="pdf-duplicate-page" type="button">Duplicate current page</button>
              </div>
            </form>
          </details>
          <details id="pdf-bookmarks">
            <summary>Page bookmarks</summary>
            <p id="pdf-bookmark-status" role="status" hidden></p>
            <form id="pdf-bookmark-form">
              <label>Bookmark<select id="pdf-bookmark"></select></label>
              <label>Bookmark title<input id="pdf-bookmark-title" type="text" maxlength="240" required></label>
              <label>Target page<select id="pdf-bookmark-page"></select></label>
              <div class="pdf-actions">
                <button id="pdf-bookmark-save" type="submit">Add bookmark</button>
                <button id="pdf-bookmark-open" type="button">Open bookmark</button>
                <button id="pdf-bookmark-retarget" type="button">Retarget</button>
                <button id="pdf-bookmark-earlier" type="button">Move bookmark earlier</button>
                <button id="pdf-bookmark-later" type="button">Move bookmark later</button>
                <button id="pdf-bookmark-remove" type="button">Remove bookmark</button>
              </div>
            </form>
          </details>
          <form id="pdf-search">
            <label>Find text <input id="pdf-query" type="search" maxlength="256" required></label>
            <button type="submit">Find</button>
          </form>
          <p id="pdf-search-status" role="status"></p>
          <ul id="pdf-results" aria-label="Search results"></ul>
          <button id="pdf-save-location" type="button" hidden>Save selected location</button>
          <label for="pdf-location">Saved locations</label>
          <select id="pdf-location"></select>
          <button id="pdf-remove-location" type="button" hidden>Remove location</button>
        </aside>
        <section aria-label="PDF page preview">
          <div id="pdf-preview-frame">
            <img id="pdf-preview" alt="PDF page preview">
            <svg id="pdf-overlay" aria-hidden="true"></svg>
          </div>
          <p id="pdf-preview-warning" role="status" hidden></p>
          <details><summary>Page text</summary><pre id="pdf-text"></pre></details>
          <details id="pdf-place-text-panel">
            <summary>Place searchable text</summary>
            <label for="pdf-place-text-item">Editable text</label>
            <select id="pdf-place-text-item"></select>
            <form id="pdf-place-text-form">
              <label>Text to place<input id="pdf-place-text-value" type="text" maxlength="160" required></label>
              <p id="pdf-place-text-guide">Measure from the top-left of the unrotated page. Use one WinAnsi line in Courier.</p>
              <div class="pdf-place-text-position" aria-describedby="pdf-place-text-guide">
                <label>Baseline X (pt)<input id="pdf-place-text-x" type="number" min="0" step="any" required></label>
                <label>Baseline Y (pt)<input id="pdf-place-text-y" type="number" min="0" step="any" required></label>
                <label>Font size (pt)<input id="pdf-place-text-size" type="number" min="4" max="96" step="any" value="12" required></label>
              </div>
              <div class="pdf-actions">
                <button id="pdf-place-text-save" type="submit">Add searchable text</button>
                <button id="pdf-place-text-remove" type="button" hidden>Remove placed text</button>
              </div>
            </form>
            <p id="pdf-place-text-status" role="status"></p>
          </details>
          <details id="pdf-ocr-panel">
            <summary>Recognize and review text</summary>
            <form id="pdf-ocr-recognize">
              <label>Local language <select id="pdf-ocr-language" required></select></label>
              <label>Resolution (dpi) <input id="pdf-ocr-dpi" type="number" min="72" max="240" value="144" required></label>
              <button id="pdf-ocr-run" type="submit" disabled>Recognize page</button>
            </form>
            <p id="pdf-ocr-status" role="status"></p>
            <div id="pdf-ocr-review" hidden>
              <label><input id="pdf-ocr-low" type="checkbox" checked> Unreviewed low-confidence words</label>
              <label>Recognized word <select id="pdf-ocr-word"></select></label>
              <form id="pdf-ocr-correction" hidden>
                <label>Corrected text <input id="pdf-ocr-text" type="text" maxlength="256" required></label>
                <div class="pdf-actions">
                  <button type="submit">Save review</button>
                  <button id="pdf-ocr-remove" type="button">Remove word</button>
                </div>
              </form>
            </div>
          </details>
          <details id="pdf-protection-panel">
            <summary>Protect PDF copy</summary>
            <form id="pdf-protection">
              <label>New open password <input id="pdf-protection-password" type="password" required autocomplete="off" maxlength="127"></label>
              <button type="submit" id="pdf-protection-download" disabled>Download protected PDF</button>
            </form>
            <p id="pdf-protection-status" role="status"></p>
          </details>
          <details id="pdf-signature-panel">
            <summary>Digital signatures</summary>
            <form id="pdf-signature-sign">
              <label>Local PKCS#12 identity <input id="pdf-signature-identity" type="file" accept=".p12,.pfx" required></label>
              <label>Identity passphrase <input id="pdf-signature-password" type="password" autocomplete="off" maxlength="127" required></label>
              <button id="pdf-signature-download" type="submit" disabled>Download signed copy</button>
            </form>
            <form id="pdf-signature-verify">
              <label>Local PDF to verify <input id="pdf-signature-file" type="file" accept=".pdf,application/pdf" required></label>
              <button id="pdf-signature-check" type="submit" disabled>Check signature integrity</button>
            </form>
            <p id="pdf-signature-status" role="status"></p>
            <ul id="pdf-signature-results" aria-label="PDF signature checks"></ul>
          </details>
          <details id="pdf-bates-panel">
            <summary>Bates numbering</summary>
            <form id="pdf-bates-form">
              <label>Saved PDF project<select id="pdf-bates-source"></select></label>
              <button type="button" id="pdf-bates-add">Add project</button>
              <ol id="pdf-bates-order" aria-label="PDF numbering order"></ol>
              <div class="report-fields">
                <label>Prefix<input id="pdf-bates-prefix" maxlength="32"></label>
                <label>Suffix<input id="pdf-bates-suffix" maxlength="32"></label>
                <label>First number<input id="pdf-bates-start" type="number" min="1" max="999999999999" step="1" value="1" required></label>
                <label>Digits<input id="pdf-bates-digits" type="number" min="1" max="12" step="1" value="6" required></label>
              </div>
              <div class="pdf-actions">
                <button type="submit" id="pdf-bates-preview" disabled>Preview ranges</button>
                <button type="button" id="pdf-bates-export" disabled>Download numbered PDFs</button>
              </div>
              <p id="pdf-bates-status" role="status"></p>
              <ol id="pdf-bates-ranges" aria-label="Bates number ranges" hidden></ol>
            </form>
          </details>
          <details id="pdf-extract-panel">
            <summary>Extract pages</summary>
            <form id="pdf-extract-form">
              <label>Page to add<select id="pdf-extract-page"></select></label>
              <button id="pdf-extract-add" type="button">Add page to extraction</button>
              <ol id="pdf-extract-order" aria-label="Extraction order"></ol>
              <div class="pdf-actions">
                <button id="pdf-extract-review" type="submit" disabled>Review selection</button>
                <button id="pdf-extract-download" type="button" disabled>Download selected pages</button>
              </div>
              <p id="pdf-extract-status" role="status"></p>
              <p id="pdf-extract-summary" hidden></p>
            </form>
          </details>
          <div class="pdf-actions">
            <button id="pdf-undo" type="button">Undo</button>
            <button id="pdf-redo" type="button">Redo</button>
            <label id="pdf-source-consent" hidden>
              <input type="checkbox" id="pdf-allow-unredacted"> Include original content under all pending redactions
            </label>
            <button id="pdf-download" type="button">Download edited PDF</button>
            <p id="pdf-outline-export-status" role="status" hidden></p>
            <button id="pdf-go-redactions" type="button" hidden>Review redactions</button>
          </div>
        </section>
        <section class="pdf-annotations" aria-label="Page annotations">
          <details id="pdf-author-field">
            <summary>Add form field</summary>
            <form id="pdf-author-field-form">
              <label>Field name<input name="name" type="text" maxlength="256" required></label>
              <label>Field type
                <select name="kind"><option value="text">Text</option><option value="checkbox">Checkbox</option></select>
              </label>
              <div id="pdf-author-text-options">
                <label>Initial text<textarea name="text" rows="2" maxlength="4096"></textarea></label>
                <label class="pdf-author-check"><input type="checkbox" name="multiline">Allow multiple lines</label>
              </div>
              <label class="pdf-author-check" id="pdf-author-checked-option" hidden><input type="checkbox" name="checked">Initially checked</label>
              <fieldset>
                <legend>Bounds on the displayed page</legend>
                <p class="muted">Points from the upper-left. Right and bottom are edges.</p>
                <div class="pdf-author-coordinates">
                  <label>Left (pt)<input type="number" name="left" min="0" step="any" required></label>
                  <label>Top (pt)<input type="number" name="top" min="0" step="any" required></label>
                  <label>Right (pt)<input type="number" name="right" min="0" step="any" required></label>
                  <label>Bottom (pt)<input type="number" name="bottom" min="0" step="any" required></label>
                </div>
              </fieldset>
              <p id="pdf-author-field-status" role="status"></p>
              <div class="pdf-actions">
                <button type="button" id="pdf-author-field-center">Center on page</button>
                <button type="submit">Preview form field</button>
                <button type="button" id="pdf-author-field-save" class="cta" disabled>Create reviewed field</button>
              </div>
            </form>
          </details>
          <section id="pdf-form-panel" aria-labelledby="pdf-form-title" hidden>
            <h3 id="pdf-form-title">Form fields</h3>
            <div id="pdf-form-fields"></div>
          </section>
          <label for="pdf-annotation">Annotation</label>
          <select id="pdf-annotation"></select>
          <form id="pdf-annotation-form">
            <label>Type
              <select id="pdf-kind"><option value="note">Note</option><option value="highlight">Highlight</option></select>
            </label>
            <label>Bounds (unrotated points)
              <input id="pdf-bounds" type="text" aria-describedby="pdf-bounds-help" placeholder="x0, y0, x1, y1" required>
            </label>
            <small id="pdf-bounds-help">Click the page to place a note or select a match to use its bounds.</small>
            <p id="pdf-annotation-details" hidden></p>
            <label>Text <textarea id="pdf-comment" rows="3" maxlength="4096"></textarea></label>
            <button type="submit">Save annotation</button>
          </form>
          <button id="pdf-remove-annotation" type="button" hidden>Remove annotation</button>
          <details id="pdf-redaction-panel">
            <summary>Redacted copy</summary>
            <p>Mark regions for a separate image-only PDF. Its pages will lose text search and annotations.</p>
            <label for="pdf-redaction-region">Pending region</label>
            <select id="pdf-redaction-region"></select>
            <button id="pdf-redaction-pick" type="button" aria-pressed="false">Choose page corners</button>
            <button id="pdf-redaction-match" type="button" hidden>Use search bounds</button>
            <p id="pdf-redaction-point-status" role="status"></p>
            <form id="pdf-redaction-form">
              <label>Region bounds (unrotated points)
                <input id="pdf-redaction-bounds" type="text" placeholder="x0, y0, x1, y1" required>
              </label>
              <button id="pdf-redaction-add" type="submit">Save pending region</button>
            </form>
            <button id="pdf-redaction-remove" type="button" hidden>Remove region</button>
            <form id="pdf-redaction-review-form">
              <label>Flattened copy resolution (dpi)
                <input id="pdf-redaction-dpi" type="number" min="72" max="240" value="144" required>
              </label>
              <button id="pdf-redaction-review" type="submit">Review redacted copy</button>
            </form>
            <p id="pdf-redaction-summary" role="status"></p>
            <ul id="pdf-redaction-pages" aria-label="Redaction page review"></ul>
            <button id="pdf-redaction-download" type="button" disabled>Download flattened redacted copy</button>
          </details>
        </section>
      </div>
    </dialog>`

  function mount(api) {
    const dialog = el('dialog')
    let snapshot
    let documentPdf
    let selectedId
    let selectedAnnotation = ''
    let selectedPlacedText = ''
    let selectedBookmark = ''
    let selectedHit
    let hits = []
    let query = ''
    let incompletePages = 0
    let redactionReview = null
    let selectedRegion = ''
    let firstCorner = null
    let pending = false
    let pdfSecurity
    let ocrEngine
    let ocrPage
    let ocrWord
    let extractionOrder = [], extractionReview = null
    let fieldPlan = null, fieldProject = null
    const fieldForm = el('author-field-form'), fieldInputs = fieldForm.elements

    const error = message => {
      el('error').textContent = message
      el('error').hidden = !message
    }
    const status = text => { el('status').textContent = text }
    const endpoint = (name, args = {}) =>
      api.prefix() + '/' + name + '?' + new URLSearchParams({revision: snapshot.revision, ...args})
    const selectedPage = () => documentPdf?.selected
    const svg = (name, attrs) => {
      const entry = document.createElementNS(svgNS, name)
      for (const [key, value] of Object.entries(attrs)) entry.setAttribute(key, value)
      return entry
    }

    async function during(action) {
      if (pending || !dialog.open) return
      pending = true
      dialog.setAttribute('aria-busy', 'true')
      error('')
      try {
        return await action()
      } catch (failure) {
        error(failure.message)
      } finally {
        pending = false
        dialog.removeAttribute('aria-busy')
      }
    }

    function syncExtraction() {
      const current = documentPdf?.pages ?? []
      const chooser = el('extract-page'), preferred = chooser.value || selectedId
      const options = current.filter(page => !extractionOrder.includes(page.id))
      chooser.replaceChildren(...options.map(page => new Option(`Page ${page.position}`,page.id)))
      if (options.some(page=>page.id===preferred)) chooser.value=preferred
      const marked = documentPdf?.pending_redactions > 0
      el('extract-add').disabled = marked || !options.length
      el('extract-review').disabled = marked || !extractionOrder.length
      el('extract-download').disabled = marked || !extractionReview
      el('extract-summary').hidden = !extractionReview
      el('extract-status').textContent = marked ? 'Pending redactions need a redacted export before pages can be extracted.' : extractMessage
      const rows=extractionOrder.flatMap((id,index)=>{
        const page=current.find(item=>item.id===id)
        if (!page) return []
        const row=document.createElement('li'), label=document.createElement('span')
        label.textContent=`Page ${page.position} · ${page.rotation}°`
        row.append(label)
        for (const [key,title,delta] of [['earlier','Move earlier',-1],['later','Move later',1],['remove','Remove from extraction',0]]) {
          const button=document.createElement('button')
          button.type='button'
          button.textContent=title
          button.setAttribute('aria-label',`${title} page ${page.position}`)
          button.dataset.extractAction=key
          button.dataset.page=id
          button.disabled=marked || (delta!==0 && !extractionOrder[index+delta])
          button.addEventListener('click',()=>{
            if (pending) return
            if (delta===0) extractionOrder.splice(index,1)
            else [extractionOrder[index],extractionOrder[index+delta]]=[extractionOrder[index+delta],extractionOrder[index]]
            clearExtraction()
            const replacement=[...el('extract-order').querySelectorAll('button')].find(item=>item.dataset.page===id&&item.dataset.extractAction===key&&!item.disabled)
            ;(replacement || el('extract-add')).focus()
          })
          row.append(button)
        }
        return [row]
      })
      el('extract-order').replaceChildren(...rows)
    }

    let extractMessage = ''
    function clearExtraction(message='') {
      extractionReview=null
      extractMessage=message
      syncExtraction()
    }

    function clearSearch() {
      selectedHit = null
      hits = []
      query = ''
      incompletePages = 0
      el('results').replaceChildren()
      el('search-status').textContent = ''
      el('location').value = ''
      el('remove-location').hidden = true
      el('save-location').hidden = true
    }

    function displayBounds(bounds, matrix) {
      const [a,b,c,d,e,f] = matrix
      const [x0,y0,x1,y1] = bounds
      const corners = [[x0,y0],[x0,y1],[x1,y0],[x1,y1]]
      const xs = corners.map(([x,y]) => a*x+c*y+e)
      const ys = corners.map(([x,y]) => b*x+d*y+f)
      return [Math.min(...xs),Math.min(...ys),Math.max(...xs),Math.max(...ys)]
    }

    function syncFieldAuthor() {
      const enabled=Boolean(selectedPage() && !documentPdf?.pending_redactions)
      const checkbox=fieldInputs.kind.value==='checkbox'
      el('author-text-options').hidden=checkbox
      el('author-checked-option').hidden=!checkbox
      fieldForm.querySelector('[type=submit]').disabled=!enabled
      el('author-field-center').disabled=!enabled
      el('author-field-save').disabled=!enabled || !fieldPlan || fieldPlan.revision!==api.snapshot()?.revision
        || fieldPlan.prefix!==api.prefix() || fieldPlan.edit.field.page!==selectedId
      if (!enabled && documentPdf?.pending_redactions) {
        el('author-field-status').textContent='Resolve pending redactions before adding form fields.'
      }
    }

    function resetFieldPlan(message='') {
      fieldPlan=null
      el('author-field-status').textContent=message
      syncFieldAuthor()
      drawOverlay()
    }

    function fieldDraft() {
      return {
        name:fieldInputs.name.value, field_type:fieldInputs.kind.value,
        bounds:['left','top','right','bottom'].map(key=>fieldInputs[key].valueAsNumber),
        multiline:fieldInputs.kind.value==='text' && fieldInputs.multiline.checked,
        value:fieldInputs.kind.value==='text'?fieldInputs.text.value:fieldInputs.checked.checked,
      }
    }

    function renderFields(page) {
      const panel = el('form-fields')
      panel.replaceChildren()
      const fields = documentPdf.form_fields?.filter(field =>
        field.widgets.some(widget => widget.page === page.id)) ?? []
      el('form-panel').hidden = !fields.length
      for (const field of fields) {
        const form = document.createElement('form')
        form.className = 'pdf-field-form'
        form.dataset.field = field.id
        const label = document.createElement('label')
        label.textContent = field.name
        const input = document.createElement(field.multiline ? 'textarea' : 'input')
        input.dataset.pdfField = field.id
        if (field.kind === 'checkbox') {
          input.type = 'checkbox'
          input.checked = field.value
        } else {
          input.type = 'text'
          input.value = field.value
          input.maxLength = field.max_length ?? 4096
        }
        input.disabled = field.read_only
        label.append(input)
        form.append(label)
        const detail = document.createElement('small')
        detail.textContent = field.read_only ? 'Read-only field' :
          field.widgets.length > 1 ? `Shared across ${field.widgets.length} widgets` : field.required ? 'Required field' : ''
        if (detail.textContent) form.append(detail)
        if (!field.read_only) {
          const save = document.createElement('button')
          save.type = 'submit'
          save.textContent = 'Save field'
          form.append(save)
          form.addEventListener('submit', event => {
            event.preventDefault()
            commit({kind:'set_field',id:field.id,value:field.kind==='checkbox' ? input.checked : input.value})
          })
        }
        panel.append(form)
      }
    }

    function drawOverlay() {
      const page = selectedPage()
      if (!page) return
      const overlay = el('overlay')
      overlay.setAttribute('viewBox', `0 0 ${page.width} ${page.height}`)
      overlay.replaceChildren()
      const rectangle = (bounds, className, data = {}) => {
        const [x,y,x1,y1] = bounds
        overlay.append(svg('rect', {x,y,width:x1-x,height:y1-y,class:className,
          'vector-effect':'non-scaling-stroke', ...data}))
      }
      for (const field of documentPdf.form_fields ?? []) {
        for (const [index, widget] of field.widgets.entries()) {
          if (widget.page !== page.id || !widget.visible) continue
          const [x,y,x1,y1] = widget.bounds
          const w = x1-x, h = y1-y
          const group = svg('g',{
            'data-field':field.id, transform:`matrix(${page.source_to_display.join(' ')})`,
            class:'pdf-widget',
          })
          group.append(svg('rect',{x,y,width:w,height:h,class:'pdf-widget-box','vector-effect':'non-scaling-stroke'}))
          const clipId = `pdf-widget-clip-${field.id}-${index}`
          const clip = svg('clipPath',{id:clipId})
          clip.append(svg('rect',{x,y,width:w,height:h}))
          group.append(clip)
          if (field.kind === 'checkbox' && field.value) {
            const d = `M ${x+w*.2} ${y+h*.48} L ${x+w*.43} ${y+h*.72} L ${x+w*.8} ${y+h*.23}`
            group.append(svg('path',{d, class:'pdf-widget-check','clip-path':`url(#${clipId})`}))
          } else if (field.kind === 'text' && field.value) {
            const lines = field.multiline ? field.value.split(/\r?\n/) : [field.value]
            const size = Math.min(11,h*.72,(w-2)/(Math.max(...lines.map(line => line.length),1)*.8))
            for (const [i,line] of lines.entries()) {
              const baseline = field.multiline ? y+2+size*(i*1.2+.8) : y+h*.5+size*.32
              if (baseline>y+h+size) break
              const text = svg('text',{x:x+2,y:baseline,fill:'#282d35','font-size':Math.max(.1,size),
                'clip-path':`url(#${clipId})`})
              text.textContent = line
              group.append(text)
            }
          }
          overlay.append(group)
        }
      }
      if (fieldPlan?.edit.field.page===page.id && fieldPlan.revision===api.snapshot()?.revision
          && fieldPlan.prefix===api.prefix() && el('author-field').open) {
        rectangle(fieldPlan.bounds,'pdf-widget-draft')
      }
      for (const annotation of page.annotations) {
        const selected = annotation.id === selectedAnnotation
        if (annotation.reply_to && !annotation.reply_parent_missing && !selected) continue
        const style = `pdf-mark ${annotation.kind}${selected ? ' selected' : ''}`
        if (annotation.display_quads?.length) {
          for (const polygon of annotation.display_quads) {
            overlay.append(svg('polygon',{points:polygon.map(point=>point.join(',')).join(' '),
              class:style,'vector-effect':'non-scaling-stroke','data-annotation':annotation.id}))
          }
        } else rectangle(annotation.display_bounds,style,{'data-annotation':annotation.id})
      }
      for (const region of page.redactions ?? []) {
        const style = region.id === selectedRegion ? 'pdf-redaction selected' : 'pdf-redaction'
        rectangle(region.display_bounds,style,{'data-redaction':region.id})
      }
      if (ocrPage?.page === page.id && el('ocr-panel').open && ocrWord) {
        rectangle(ocrWord.display_bounds, 'pdf-ocr-word')
      }
      el('redaction-match').hidden = selectedHit?.page !== page.id
      if (selectedHit?.page === page.id) {
        rectangle(displayBounds(selectedHit.bounds,page.source_to_display), 'pdf-match')
      }
    }

    function placedTextFields(id) {
      const page=selectedPage()
      const label=page?.placed_text?.find(item=>item.id===id)
      selectedPlacedText=label?.id ?? ''
      el('place-text-item').value=selectedPlacedText
      el('place-text-value').value=label?.text ?? ''
      el('place-text-x').value=label?.baseline[0] ?? ''
      el('place-text-y').value=label?.baseline[1] ?? ''
      el('place-text-size').value=label?.size ?? 12
      el('place-text-save').textContent=label ? 'Update placed text' : 'Add searchable text'
      el('place-text-remove').hidden=!label
      const blocked=Boolean(page?.redactions?.length)
      el('place-text-save').disabled=blocked
      el('place-text-status').textContent=blocked ? 'Resolve pending redactions to add or update text on this page.' : ''
    }

    function annotationForm(id, suggested = null) {
      selectedAnnotation = id
      const annotation = selectedPage()?.annotations.find(item => item.id === id)
      el('annotation').value = id
      el('kind').value = annotation?.kind ?? (suggested ? 'highlight' : 'note')
      el('bounds').value = (annotation?.bounds ?? suggested)?.join(', ') ?? ''
      el('comment').value = annotation?.text ?? ''
      el('bounds').readOnly = Boolean(annotation?.geometry_locked)
      el('kind').disabled = Boolean(annotation?.geometry_locked)
      el('remove-annotation').hidden = !annotation
      el('remove-annotation').disabled = Boolean(annotation?.has_replies)
      const parent = annotation?.reply_to && selectedPage()?.annotations.find(item => item.id === annotation.reply_to)
      const details = [
        annotation?.author && `Author: ${annotation.author}`,
        annotation?.reply_to && (annotation.reply_parent_missing ? 'Original parent missing. Remove this reply before exporting.' :
          `Reply to ${parent?.author || parent?.text || annotation.reply_to}`),
        annotation?.has_replies && 'Remove the replies first to delete this annotation.',
        annotation?.geometry_locked && 'Imported geometry is preserved. You can update the text.',
      ].filter(Boolean)
      el('annotation-details').textContent = details.join(' ')
      el('annotation-details').hidden = !details.length
      drawOverlay()
    }

    function redactionFields(id, bounds = null) {
      const region = selectedPage()?.redactions?.find(item => item.id === id)
      selectedRegion = region?.id ?? ''
      el('redaction-region').value = selectedRegion
      el('redaction-bounds').value = (region?.bounds ?? bounds)?.join(', ') ?? ''
      el('redaction-remove').hidden = !region
      drawOverlay()
    }

    function picking(active) {
      el('redaction-pick').setAttribute('aria-pressed',String(active))
      firstCorner = null
      el('redaction-point-status').textContent = active ? 'Choose the first corner on the page.' : ''
    }

    function clearRedactionReview() {
      redactionReview = null
      el('redaction-summary').textContent = ''
      el('redaction-pages').replaceChildren()
      el('redaction-download').disabled = true
    }

    function sourcePoint(event,page) {
      const box = el('overlay').getBoundingClientRect()
      const x = (event.clientX-box.left)*page.width/box.width
      const y = (event.clientY-box.top)*page.height/box.height
      const [a,b,c,d,e,f] = page.source_to_display
      return [Math.max(0,Math.min(page.source_width,d*(x-e)-c*(y-f))),
        Math.max(0,Math.min(page.source_height,-b*(x-e)+a*(y-f)))]
    }

    function bookmarkFields() {
      const outline = documentPdf?.outline
      const items = outline?.bookmarks ?? []
      const current = items.find(item => item.id === selectedBookmark)
      selectedBookmark = current?.id ?? ''
      el('bookmark-status').hidden = !outline?.reason
      el('bookmark-status').textContent = outline?.reason ?? ''
      el('bookmark-form').hidden = !outline?.supported
      el('bookmark').replaceChildren(new Option('New bookmark',''),
        ...items.map(item => new Option(`${item.position}. ${item.title} · Page ${item.page_position}`,item.id)))
      el('bookmark').value = selectedBookmark
      el('bookmark-title').value = current?.title ?? ''
      el('bookmark-page').replaceChildren(...documentPdf.pages.map(page => new Option(`Page ${page.position}`,page.id)))
      el('bookmark-page').value = current?.page ?? selectedId
      el('bookmark-save').textContent = current ? 'Save title' : 'Add bookmark'
      for (const name of ['open','retarget','earlier','later','remove']) {
        el('bookmark-'+name).disabled = !current ||
          name === 'earlier' && current.position <= 1 ||
          name === 'later' && current.position >= items.length
      }
    }

    function currentBookmark() {
      return documentPdf?.outline?.bookmarks.find(item => item.id === selectedBookmark)
    }

    async function showPage(id, focus = null) {
      const data = await api.request(endpoint('pdf-pages', {page:id}), {cache:'no-store'})
      if (!dialog.open) return
      const page = data.selected
      // Change the visible target and its related controls only after the page has loaded.
      if (focus || selectedId !== page.id) {
        selectedHit = focus
        selectedAnnotation = ''
      } else if (selectedHit && !hits.includes(selectedHit)) {
        selectedHit = data.locations.find(item => item.id === selectedHit.id) ?? null
      }
      el('save-location').hidden = !hits.includes(selectedHit)
      const marked = data.pending_redactions > 0
      el('source-consent').hidden = el('go-redactions').hidden = !marked
      el('allow-unredacted').checked = false
      el('download').disabled = marked || data.outline?.supported === false
      el('outline-export-status').hidden = !data.outline?.reason
      el('outline-export-status').textContent = data.outline?.reason ?? ''
      el('download').textContent = marked ? 'Download unredacted PDF' : 'Download edited PDF'
      documentPdf = data
      showProtection()
      showSignatureAvailability()
      selectedId = page.id
      if (fieldProject!==api.prefix()) {
        fieldProject=api.prefix()
        fieldForm.reset()
        fieldPlan=null
        el('author-field').open=false
        el('author-field-status').textContent=''
      } else if (fieldPlan && (fieldPlan.edit.field.page!==selectedId || fieldPlan.revision!==snapshot.revision)) {
        fieldPlan=null
        el('author-field-status').textContent='The page or revision changed. Preview the field again.'
      }
      syncFieldAuthor()
      extractionOrder = extractionOrder.filter(id=>data.pages.some(page=>page.id===id))
      syncExtraction()
      bookmarkFields()
      renderFields(page)
      picking(false)
      el('redaction-region').replaceChildren(new Option('New region',''), ...(page.redactions ?? []).map((region,index) =>
        new Option(`Region ${index+1} · ${region.id}`,region.id)))
      redactionFields(selectedRegion)
      el('page').replaceChildren(...data.pages.map(item =>
        new Option(`Page ${item.position} · ${pt(item.width)} × ${pt(item.height)} pt`,item.id)))
      el('page').value = page.id
      el('move-up').disabled = page.position <= 1
      el('move-down').disabled = page.position >= data.pages.length
      el('remove-page').disabled = data.pages.length <= 1
      el('crop-box').value = page.crop_box.join(', ')
      el('crop-box').readOnly = page.crop_locked
      el('crop-media').textContent = `Media box ${page.media_box.join(', ')} · Source crop ${page.source_crop_box.join(', ')}`
      el('crop-lock').hidden = !page.crop_locked
      el('apply-crop').disabled = page.crop_locked
      el('reset-crop').disabled = page.crop_locked || !page.crop_edited
      el('insert-position').max = data.pages.length + 1
      el('insert-position').value = page.position + 1
      el('insert-blank').disabled = data.pages.length >= 256
      el('duplicate-page').disabled = data.pages.length >= 256 || Boolean(page.placed_text?.length)
      el('duplicate-page').title = page.placed_text?.length ? 'Remove editable placed text before duplicating this page.' : ''
      el('preview-frame').style.aspectRatio = `${page.width} / ${page.height}`
      el('preview').hidden = false
      el('preview').src = endpoint('pdf-page.svg', {page:page.id})
      el('preview').alt = `PDF page ${page.position}`
      el('preview-warning').textContent = (page.warnings ?? []).join(' ')
      el('preview-warning').hidden = !(page.warnings?.length)
      el('text').textContent = page.text ?? ''
      el('place-text-item').replaceChildren(new Option('New text',''), ...((page.placed_text ?? []).map(item=>
        new Option(item.text,item.id))))
      placedTextFields(selectedPlacedText)

      ocrPage = null
      ocrWord = null
      if (el('ocr-panel').open) await loadOcr(page.id)
      el('annotation').replaceChildren(new Option('New annotation',''),...page.annotations.map(item =>
        new Option(`${item.reply_to ? 'Reply' : item.kind === 'note' ? 'Note' : 'Highlight'} · ${item.text || item.id}`,item.id)))
      annotationForm(page.annotations.some(item => item.id === selectedAnnotation) ? selectedAnnotation : '',
        selectedHit?.page === page.id ? selectedHit.bounds : null)
      const location = selectedHit?.id ?? ''
      el('location').replaceChildren(new Option('Choose a saved location',''),
        ...data.locations.map(item => new Option(`${item.query} · Page ${item.position}`,item.id)))
      el('location').value = data.locations.some(item => item.id === location) ? location : ''
      el('remove-location').hidden = !el('location').value
      status(`Page ${page.position} of ${data.pages.length} · ${page.rotation}° clockwise`)
    }

    function showResults() {
      const resultStatus = `${hits.length} ${hits.length===1?'match':'matches'}`
      const warning = incompletePages ? ` · Limited search on ${incompletePages} pages` : ''
      const truncated = hits.length>160 ? ' · First 160 shown' : ''
      el('search-status').textContent = resultStatus + warning + truncated
      const buttons = hits.slice(0,160).map(hit => {
        const item = document.createElement('li')
        const button = document.createElement('button')
        button.type = 'button'
        button.textContent = `Page ${hit.position} · ${hit.snippet}`
        button.addEventListener('click', () => during(async () => {
          await showPage(hit.page, hit)
        }))
        item.append(button)
        return item
      })
      el('results').replaceChildren(...buttons)
    }

    async function load(preferredPosition) {
      const next = api.snapshot()
      if (snapshot?.revision !== next.revision) {
        if (snapshot?.pdf?.asset !== next.pdf?.asset) extractionOrder=[]
        clearExtraction(extractionReview ? 'The PDF changed. Review the selection again.' : '')
      }
      if (snapshot?.revision !== next.revision && hits.some(hit => hit.recognized)) clearSearch()
      snapshot = next
      clearRedactionReview()
      el('saved').hidden = true
      el('replace-field').hidden = !snapshot.pdf
      el('replace').checked = false
      if (!snapshot.pdf) {
        documentPdf = null
        selectedId = null
        selectedBookmark = ''
        status('Import a local PDF to organize pages, search text and add annotations.')
        return
      }
      status('Loading saved PDF…')
      const info = await api.request(endpoint('pdf-pages'), {cache:'no-store'})
      if (!dialog.open) return
      const previousCrops = new Map(documentPdf?.pages.map(page => [page.id,page.crop_box.join(',')]))
      if (info.pages.some(page => previousCrops.has(page.id) && previousCrops.get(page.id) !== page.crop_box.join(','))) {
        clearSearch()
      }
      const positions = new Map(info.pages.map(page => [page.id, page.position]))
      if (selectedHit && !positions.has(selectedHit.page)) {
        selectedHit = null
        el('save-location').hidden = true
      }
      hits = hits.filter(hit => positions.has(hit.page))
      for (const hit of hits) hit.position = positions.get(hit.page)
      hits.sort((a,b) => a.position - b.position)
      if (query) showResults()
      const page = info.pages[preferredPosition - 1] ?? info.pages.find(item => item.id === selectedId) ?? info.pages[0]
      await showPage(page.id)
      el('saved').hidden = false
    }

    function showProtection() {
      const marked = documentPdf?.pending_redactions > 0
      const tool = pdfSecurity?.passwords
      el('protection-download').disabled = marked || !tool?.available
      el('protection-status').textContent = marked ? 'Review the pending redactions before protecting a copy.' :
        tool && !tool.available ? 'Local qpdf is unavailable.' : ''
    }

    function showSignatureAvailability() {
      const marked = documentPdf?.pending_redactions > 0
      const tool = pdfSecurity?.signatures
      el('signature-download').disabled = marked || !tool?.available
      el('signature-check').disabled = !tool?.available
      if (tool && !tool.available) el('signature-status').textContent = 'Local pyHanko is unavailable.'
    }

    async function downloadPrivatePdf(route, payload, panel, fallback) {
      const response = await fetch(api.prefix() + '/' + route, {method:'POST',cache:'no-store',
        headers:{'Content-Type':'application/json'},body:JSON.stringify(payload)})
      if (!response.ok) throw new Error((await response.json()).error ?? 'Could not prepare the PDF copy.')
      const bytes = await response.blob()
      if (!await api.isCurrent(payload.revision, () => dialog.open && el(panel).open)) return
      const filename = response.headers.get('Content-Disposition')?.match(/filename="([^"]+)"/)?.[1]
      api.download(bytes, filename ?? fallback)
    }

    function showOcrWord(id) {
      ocrWord = ocrPage?.words.find(word => String(word.id) === id)
      el('ocr-correction').hidden = !ocrWord
      el('ocr-text').value = ocrWord?.text ?? ''
      drawOverlay()
    }

    function showOcrWords() {
      const options = (ocrPage?.words ?? []).filter(word =>
        !el('ocr-low').checked || (word.confidence_band === 'low' && !word.reviewed))
      el('ocr-word').replaceChildren(new Option('Choose a word',''), ...options.map(word => {
        const confidence = `${Math.round(word.confidence)}% confidence`
        return new Option(`${word.text} · ${confidence}${word.reviewed ? ' · reviewed' : ''}`,word.id)
      }))
      if (options.length === 1) el('ocr-word').value = options[0].id
      el('ocr-word').disabled = !options.length
      showOcrWord(el('ocr-word').value)
    }

    async function loadOcr(page) {
      const report = await api.request(endpoint('pdf-ocr', {page}), {cache:'no-store'})
      if (!dialog.open || selectedId !== page) return
      ocrPage = report
      const alreadySearchable = Boolean(selectedPage().text?.trim())
      const recognize = !report.recognized && !alreadySearchable
      el('ocr-recognize').hidden = !recognize
      el('ocr-review').hidden = !report.recognized
      if (recognize) {
        const language = el('ocr-language').value
        const found = ocrEngine ?? await api.request(api.prefix() + '/pdf-ocr-status', {cache:'no-store'})
        if (!dialog.open || selectedId !== page) return
        ocrEngine = found
        el('ocr-language').replaceChildren(...found.languages.map(code => new Option(code,code)))
        if (found.languages.includes(language)) el('ocr-language').value = language
        el('ocr-run').disabled = !found.available
        el('ocr-status').textContent = found.reason ?? 'Recognize this page to add searchable text.'
      } else {
        el('ocr-status').textContent = report.recognized ?
          `${report.words.length} saved words · ${report.pending_low_confidence} unreviewed low-confidence` :
          'This page already contains searchable text.'
      }
      showOcrWords()
    }

    const readBase64 = file => new Promise((resolve,reject) => {
      const reader = new FileReader()
      reader.onload = () => resolve(reader.result.split(',')[1])
      reader.onerror = () => reject(new Error('Could not read the selected local file.'))
      reader.readAsDataURL(file)
    })

    const commit = (edit, after, preferredPosition) => during(async () => {
      if (await api.commit([{op:'edit_pdf',edit}],snapshot.revision,error) && dialog.open) {
        after?.()
        await load(preferredPosition)
      }
    })
    const submit = (id, handler) => el(id).addEventListener('submit', event => {
      event.preventDefault()
      handler()
    })
    const click = (id, handler) => el(id).addEventListener('click', handler)

    const batesPanel = el('bates-panel'), batesForm = el('bates-form')
    const batesSource = el('bates-source'), batesStatus = el('bates-status')
    let batesProjects = [], batesOrder = [], batesPlan = null, batesBusy = false, batesSession = 0

    function batesRequest() {
      const settings = {
        prefix:el('bates-prefix').value, suffix:el('bates-suffix').value,
        start:el('bates-start').valueAsNumber, digits:el('bates-digits').valueAsNumber,
      }
      const documents = batesOrder.map(({id,revision,filename},index) => ({
        project:id, revision, output:`${String(index+1).padStart(2,'0')}-${filename.replace(/\.svg$/i,'').slice(0,74).replace(/[^a-z0-9]+$/i,'')}.pdf`,
      }))
      return {settings,documents}
    }

    function syncBates() {
      const projects = batesProjects.filter(item=>!batesOrder.some(selected=>selected.id===item.id))
      const previous = batesSource.value
      batesSource.replaceChildren(...projects.map(item=>new Option(item.name,item.id)))
      if (projects.some(item=>item.id===previous)) batesSource.value = previous
      batesSource.disabled = batesBusy || !projects.length
      el('bates-add').disabled = batesSource.disabled || batesOrder.length >= 16
      el('bates-preview').disabled = batesBusy || batesOrder.length < 2
      el('bates-export').disabled = batesBusy || !batesPlan
      el('bates-order').replaceChildren(...batesOrder.map((item,index)=>{
        const row=document.createElement('li')
        const label=document.createElement('span')
        label.textContent = `${item.name} · r${item.revision}`
        row.append(label)
        for (const [verb, offset] of [['Move earlier',-1], ['Move later',1], ['Remove',0]]) {
          const button=document.createElement('button')
          button.type='button'
          button.textContent=verb
          button.setAttribute('aria-label',`${verb} ${item.name}`)
          const target=index+offset
          button.disabled=batesBusy || target<0 || target>=batesOrder.length
          button.addEventListener('click',()=>{
            if (offset) [batesOrder[index],batesOrder[target]]=[batesOrder[target],batesOrder[index]]
            else batesOrder.splice(index,1)
            batesPlan=null
            batesStatus.textContent=''
            syncBates()
            el('bates-order').children[Math.min(target,batesOrder.length-1)]?.querySelector('button:not(:disabled)')?.focus()
          })
          row.append(button)
        }
        return row
      }))
      const ranges=el('bates-ranges')
      ranges.hidden=!batesPlan
      ranges.replaceChildren(...(batesPlan?.documents ?? []).map((entry,index)=>{
        const row=document.createElement('li')
        row.textContent=`${batesOrder[index].name} · ${entry.first_label} to ${entry.last_label} · ${entry.pages} pages`
        return row
      }))
    }

    async function withBates(action) {
      if (batesBusy || !dialog.open) return
      const generation=batesSession
      const current=()=>dialog.open && generation===batesSession
      batesBusy=true
      syncBates()
      try { await action(current) }
      catch (failure) {
        if (current()) {
          batesPlan=null
          batesStatus.textContent=failure.message
        }
      } finally {
        if (current()) {
          batesBusy=false
          syncBates()
        }
      }
    }

    batesPanel.addEventListener('toggle',()=>{
      if (!batesPanel.open || batesProjects.length) return
      withBates(async current=>{
        const projects=await api.request('/projects')
        if (current()) batesProjects=projects
      })
    })
    click('bates-add',()=>{
      const item=batesProjects.find(project=>project.id===batesSource.value)
      if (!item) return
      withBates(async current=>{
        const state=await api.request(item.url+'state',{cache:'no-store'})
        if (!state.pdf) throw new Error('Choose a saved project with an imported PDF.')
        if (!current()) return
        batesOrder.push({...item,revision:state.revision})
        batesPlan=null
        batesStatus.textContent=''
      })
    })
    batesForm.addEventListener('input',event=>{
      if (event.target===batesSource) return
      batesPlan=null
      batesStatus.textContent=''
      syncBates()
    })
    const batesPost=(action,request)=>fetch('/'+action+'-pdf-bates',{
      method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify(request),
    })
    submit('bates-form',()=>withBates(async current=>{
      const request=batesRequest()
      const signature=JSON.stringify(request)
      batesPlan=null
      const response=await batesPost('preview',request)
      const result=await response.json()
      if (!response.ok) throw new Error(result.error ?? 'Could not preview Bates numbering.')
      if (!current() || signature!==JSON.stringify(batesRequest())) return
      batesPlan=result
      batesStatus.textContent=`${result.pages} pages across ${result.documents.length} PDFs.`
    }))
    click('bates-export',()=>{
      if (!batesPlan) return
      withBates(async current=>{
        const request=batesRequest()
        const signature=JSON.stringify(request)
        const response=await batesPost('export',request)
        if (!response.ok) {
          const data=await response.json()
          throw new Error(response.status===409 ? 'A source changed. Remove it and add its saved revision again.' : data.error)
        }
        const zip=await response.blob()
        if (!current() || signature!==JSON.stringify(batesRequest())) return
        api.download(zip,'numbered-pdfs.zip')
        batesStatus.textContent='Numbered PDFs downloaded.'
      })
    })
    dialog.addEventListener('close',()=>{
      batesSession++
      batesBusy=false
      batesOrder=[]
      batesProjects=[]
      batesPlan=null
      batesPanel.open=false
      batesForm.reset()
      batesStatus.textContent=''
      syncBates()
    })

    click('open', () => {
      clearSearch()
      dialog.showModal()
      during(load)
    })
    dialog.addEventListener('close', () => {
      fieldPlan=null
      fieldProject=null
      el('import-password').value = ''
      el('protection-password').value = ''
      el('signature-password').value = ''
      el('signature-identity').value = ''
    })
    click('close', () => dialog.close())
    click('reload', () => during(async () => {
      clearSearch()
      await api.reload()
      await load()
    }))
    submit('import', () => during(async () => {
      const file = el('file').files[0]
      if (!file || file.size > 8*1024*1024) throw new Error('Choose a PDF of up to 8 MiB.')
      const replace = el('replace').checked
      if (snapshot.pdf && !replace) throw new Error('Select Replace saved PDF to use new source pages.')
      const revision = snapshot.revision
      const data = await readBase64(file)
      if (!dialog.open) return
      const password = el('import-password').value
      el('import-password').value = ''
      let saved
      if (password) {
        await api.request(api.prefix() + '/pdf-unlock', {method:'POST',
          headers:{'Content-Type':'application/json'},body:JSON.stringify({revision,password,data,replace})})
        await api.reload()
        saved = true
      } else {
        saved = await api.commit([{op:'import_pdf',data,replace}],revision,error)
      }
      if (saved && dialog.open) {
        el('file').value = ''
        selectedId = null
        selectedAnnotation = ''
        selectedPlacedText = ''
        clearSearch()
        await load()
      }
    }))
    el('page').addEventListener('change', event => {
      const id = event.target.value
      event.target.value = selectedId
      if (id !== selectedId) during(() => showPage(id))
    })
    click('rotate-left', () => commit({kind:'rotate_page',page:selectedId,degrees:-90}))
    click('rotate-right', () => commit({kind:'rotate_page',page:selectedId,degrees:90}))
    click('move-up', () => commit({kind:'move_page',page:selectedId,to:selectedPage().position-1}))
    click('move-down', () => commit({kind:'move_page',page:selectedId,to:selectedPage().position+1}))
    click('remove-page', () => commit({kind:'remove_page',page:selectedId}))
    submit('page-crop-form', () => {
      const values = el('crop-box').value.split(',')
      const bounds = values.map(Number)
      if (values.length !== 4 || values.some(value => !value.trim()) || bounds.some(value => !Number.isFinite(value))) {
        error('Enter four finite crop coordinates separated by commas.')
        return
      }
      if (selectedPage() && !selectedPage().crop_locked) {
        commit({kind:'set_page_crop',page:selectedId,bounds})
      }
    })
    click('reset-crop', () => {
      if (selectedPage()?.crop_edited && !selectedPage().crop_locked) {
        commit({kind:'reset_page_crop',page:selectedId})
      }
    })
    el('preview').addEventListener('error', () => {
      if (!selectedPage() || !dialog.open) return
      el('preview-warning').hidden = false
      el('preview-warning').textContent = (selectedPage().warnings ?? []).join(' ')
        || 'The local page preview is unavailable. The edited PDF remains available for download.'
    })
    el('annotation').addEventListener('change', event => annotationForm(event.target.value))
    el('overlay').addEventListener('click', event => {
      const page = selectedPage()
      if (!page || pending) return
      const point = sourcePoint(event,page)
      if (el('redaction-pick').getAttribute('aria-pressed') === 'true') {
        if (!firstCorner) {
          firstCorner = point
          el('redaction-point-status').textContent = 'Choose the opposite corner.'
        } else {
          const [x0,y0] = firstCorner
          const [x1,y1] = point
          redactionFields('',[Math.min(x0,x1),Math.min(y0,y1),Math.max(x0,x1),Math.max(y0,y1)])
          picking(false)
          el('redaction-bounds').focus()
        }
        return
      }
      const field = event.target.closest('[data-field]')?.dataset.field
      if (field) {
        el('form-fields').querySelector(`[data-pdf-field="${field}"]`)?.focus()
        return
      }
      if (event.target.dataset.annotation) {
        annotationForm(event.target.dataset.annotation)
        return
      }
      const region = event.target.dataset.redaction
      if (region) {
        el('redaction-panel').open = true
        redactionFields(region)
        return
      }
      const sourceX = Math.max(0,Math.min(page.source_width - .01,point[0]))
      const sourceY = Math.max(0,Math.min(page.source_height - .01,point[1]))
      annotationForm('')
      el('bounds').value = [sourceX,sourceY,Math.min(page.source_width,sourceX+18),
        Math.min(page.source_height,sourceY+18)].map(pt).join(', ')
      el('comment').focus()
    })
    fieldForm.addEventListener('input',()=>resetFieldPlan())
    el('author-field').addEventListener('toggle',drawOverlay)
    click('author-field-center',()=>{
      const page=selectedPage()
      if (!page) return
      const checkbox=fieldInputs.kind.value==='checkbox'
      const w=Math.min(page.width*.7,checkbox?18:110), h=Math.min(page.height*.7,checkbox?18:26)
      const x=(page.width-w)/2,y=(page.height-h)/2
      for (const [name,value] of [['left',x],['top',y],['right',x+w],['bottom',y+h]]) {
        fieldInputs[name].value=String(Number(value.toFixed(3)))
      }
      resetFieldPlan()
    })
    submit('author-field-form',()=>during(async()=>{
      if (!selectedPage() || documentPdf?.pending_redactions) return
      if (fieldProject!==api.prefix() || snapshot.revision!==api.snapshot()?.revision) {
        await load()
        resetFieldPlan('The project changed. Preview the field on the latest page.')
        return
      }
      const draft=fieldDraft()
      const {revision}=snapshot, prefix=api.prefix()
      const field={...draft,id:'widget-'+crypto.randomUUID(),page:selectedId}
      const edit={kind:'add_field',field}
      resetFieldPlan('Checking field bounds…')
      try {
        const report=await api.request(prefix+'/preview-edit',{
          method:'POST',headers:{'Content-Type':'application/json'},
          body:JSON.stringify({revision,change:{op:'edit_pdf',edit}}),
        })
        if (!dialog.open || prefix!==api.prefix() || selectedId!==field.page
            || revision!==api.snapshot()?.revision || JSON.stringify(draft)!==JSON.stringify(fieldDraft())) return
        fieldPlan={revision,prefix,edit,bounds:report.widgets[0].display_bounds}
        el('author-field-status').textContent=`${report.name} · Page ${report.widgets[0].position} · ${fieldPlan.bounds.map(pt).join(', ')} pt. Ready to create.`
        syncFieldAuthor()
        drawOverlay()
      } catch (failure) {
        if (prefix===api.prefix() && dialog.open) resetFieldPlan(failure.message)
      }
    }))
    click('author-field-save',()=>during(async()=>{
      const plan=fieldPlan
      if (!plan || plan.prefix!==api.prefix() || plan.edit.field.page!==selectedId) return
      if (plan.revision!==api.snapshot()?.revision) {
        await load()
        resetFieldPlan('The project changed. Preview the field again.')
        return
      }
      resetFieldPlan('Creating field…')
      const saved=await api.commit([{op:'edit_pdf',edit:plan.edit}],plan.revision,error)
      if (!dialog.open || plan.prefix!==api.prefix()) return
      if (saved) {
        fieldForm.reset()
        await load()
        resetFieldPlan('Editable form field created.')
      } else {
        await load()
        resetFieldPlan('Field was not saved. Preview the current page again.')
      }
    }))
    el('place-text-item').addEventListener('change',event=>placedTextFields(event.target.value))
    submit('place-text-form', () => {
      if (!selectedPage() || selectedPage().redactions?.length) return
      const id=selectedPlacedText || 'placed-text-'+crypto.randomUUID()
      const at=[el('place-text-x').valueAsNumber,el('place-text-y').valueAsNumber]
      const size=el('place-text-size').valueAsNumber
      if (![...at,size].every(Number.isFinite)) {
        error('Enter both baseline coordinates and the font size in points.')
        return
      }
      commit({kind:'set_page_text',id,page:selectedId,at,size,text:el('place-text-value').value},
        ()=>{selectedPlacedText=id})
    })
    click('place-text-remove',()=>{
      if(selectedPlacedText) commit({kind:'remove_page_text',id:selectedPlacedText})
    })
    submit('annotation-form', () => {
      const pieces = el('bounds').value.split(',')
      const bounds = pieces.map(Number)
      if (pieces.length !== 4 || pieces.some(value => !value.trim()) || bounds.some(value => !Number.isFinite(value))) {
        error('Enter four point coordinates separated by commas.')
        return
      }
      const id = selectedAnnotation || 'annotation-' + crypto.randomUUID()
      selectedAnnotation = id
      commit({kind:'set_annotation',id,page:selectedId,annotation:el('kind').value,bounds,text:el('comment').value})
    })
    click('remove-annotation', () => {
      const id = selectedAnnotation
      if (id) commit({kind:'remove_annotation',id})
    })
    submit('search', () => during(async () => {
      clearSearch()
      query = el('query').value
      const report = await api.request(endpoint('pdf-search',{query}), {cache:'no-store'})
      hits = report.hits
      incompletePages = report.incomplete_pages.length
      showResults()
      drawOverlay()
    }))
    submit('page-insert-form', () => {
      const at = el('insert-position').valueAsNumber
      const width = el('insert-width').valueAsNumber
      const height = el('insert-height').valueAsNumber
      commit({kind:'insert_blank_page',at,width,height},null,at)
    })
    click('duplicate-page', () => {
      const position = el('insert-position')
      if (!selectedId || !position.reportValidity()) return
      const at = position.valueAsNumber
      commit({kind:'duplicate_page',page:selectedId,at},null,at)
    })
    const bookmarkEdit = (action, fields, after) => commit({kind:'bookmark',edit:{action,...fields}},after)
    el('bookmark').addEventListener('change', event => {
      if (pending) return
      selectedBookmark = event.target.value
      bookmarkFields()
    })
    submit('bookmark-form', () => {
      const title = el('bookmark-title').value
      if (selectedBookmark) bookmarkEdit('rename',{id:selectedBookmark,title})
      else {
        const id = 'bookmark-' + crypto.randomUUID()
        bookmarkEdit('add',{id,title,page:el('bookmark-page').value},()=>{selectedBookmark=id})
      }
    })
    click('bookmark-open', () => {
      const item = currentBookmark()
      if (item) during(() => showPage(item.page))
    })
    click('bookmark-retarget', () => {
      if (selectedBookmark) bookmarkEdit('retarget',{id:selectedBookmark,page:el('bookmark-page').value})
    })
    for (const [name, step] of [['earlier',-1],['later',1]]) {
      click('bookmark-'+name, () => {
        const item = currentBookmark()
        if (item) bookmarkEdit('move',{id:item.id,to:item.position+step})
      })
    }
    click('bookmark-remove', () => {
      if (selectedBookmark) bookmarkEdit('remove',{id:selectedBookmark},()=>{selectedBookmark=''})
    })
    click('save-location', () => {
      if (!hits.includes(selectedHit) || selectedHit.page !== selectedId) return
      const local = hits.filter(hit => hit.page === selectedHit.page).indexOf(selectedHit) + 1
      commit({kind:'save_location',id:'location-' + crypto.randomUUID(),
        query,page:selectedHit.page,hit:local})
    })
    el('location').addEventListener('change', event => {
      const location = documentPdf?.locations.find(item => item.id === event.target.value)
      event.target.value = selectedHit?.id ?? ''
      if (pending) return
      if (location) {
        during(() => showPage(location.page, location))
      } else {
        selectedHit = null
        event.target.value = ''
        el('remove-location').hidden = true
        drawOverlay()
      }
    })
    click('remove-location', () => {
      const id = el('location').value
      if (id) commit({kind:'remove_location',id})
    })
    for (const action of ['undo','redo']) {
      click(action, () => during(async () => {
        if (await api.history(action,snapshot.revision,error) && dialog.open) await load()
      }))
    }
    for (const panel of ['protection-panel','signature-panel']) {
      el(panel).addEventListener('toggle', () => {
        if (el(panel).open) during(async () => {
          pdfSecurity ??= await api.request(api.prefix() + '/pdf-security-status', {cache:'no-store'})
          showProtection()
          showSignatureAvailability()
        })
      })
    }
    submit('protection', () => during(async () => {
      const password = el('protection-password').value
      el('protection-password').value = ''
      await downloadPrivatePdf('pdf-protect',{revision:snapshot.revision,password},'protection-panel','protected.pdf')
    }))
    submit('signature-sign', () => during(async () => {
      const file = el('signature-identity').files[0]
      if (!file || file.size > 1024*1024) throw new Error('Choose a local PKCS#12 identity of up to 1 MiB.')
      const revision = snapshot.revision
      const password = el('signature-password').value
      el('signature-password').value = ''
      const identity = await readBase64(file)
      if (!dialog.open) return
      el('signature-identity').value = ''
      await downloadPrivatePdf('pdf-sign',{revision,identity,password},'signature-panel','signed.pdf')
    }))
    submit('signature-verify', () => during(async () => {
      const file = el('signature-file').files[0]
      if (!file || file.size > 16*1024*1024) throw new Error('Choose a local PDF of up to 16 MiB.')
      const report = await api.request(api.prefix() + '/pdf-signatures', {method:'POST',cache:'no-store',
        headers:{'Content-Type':'application/pdf'},body:file})
      if (!dialog.open) return
      el('signature-results').replaceChildren(...report.signatures.map(signature => {
        const result = document.createElement('li')
        const signer = signature.signer_subject || signature.field
        const integrity = signature.status === 'intact' ? 'Intact signature' : 'Invalid signature'
        const coverage = signature.coverage === 'entire_file' ? 'covers the full PDF' :
          signature.coverage === 'entire_revision' ? 'covers an earlier revision' : 'has limited byte coverage'
        result.textContent = `${integrity} · ${signer} · ${coverage}`
        return result
      }))
      el('signature-status').textContent = report.signatures.length ? 'Certificate trust was not assessed.' : 'No digital signatures found.'
    }))
    el('ocr-panel').addEventListener('toggle', () => {
      if (el('ocr-panel').open && selectedId) during(() => loadOcr(selectedId))
      else drawOverlay()
    })
    el('ocr-low').addEventListener('change', showOcrWords)
    el('ocr-word').addEventListener('change', event => showOcrWord(event.target.value))
    submit('ocr-recognize', () => during(async () => {
      el('ocr-status').textContent = 'Recognizing page locally…'
      const options = {revision:snapshot.revision,page:selectedId,
        language:el('ocr-language').value,dpi:Number(el('ocr-dpi').value)}
      try {
        await api.request(api.prefix() + '/pdf-recognize', {method:'POST',
          headers:{'Content-Type':'application/json'},body:JSON.stringify(options)})
      } finally {
        el('ocr-status').textContent = ''
      }
      await api.reload()
      if (dialog.open) await load()
    }))
    submit('ocr-correction', () => {
      if (ocrWord) commit({kind:'correct_ocr',page:selectedId,word:ocrWord.id,text:el('ocr-text').value.trim()})
    })
    click('ocr-remove', () => {
      if (ocrWord) commit({kind:'correct_ocr',page:selectedId,word:ocrWord.id,text:''})
    })

    el('redaction-region').addEventListener('change', event => redactionFields(event.target.value))
    click('redaction-pick', () => {
      const choosing = el('redaction-pick').getAttribute('aria-pressed') !== 'true'
      picking(choosing)
    })
    click('redaction-match', () => {
      if (selectedHit?.page === selectedId) {
        picking(false)
        redactionFields('',selectedHit.bounds)
      }
    })
    submit('redaction-form', () => {
      const pieces = el('redaction-bounds').value.split(',')
      const bounds = pieces.map(Number)
      if (pieces.length !== 4 || pieces.some(value => !value.trim()) || bounds.some(value => !Number.isFinite(value))) {
        error('Enter four redaction coordinates separated by commas.')
        return
      }
      const id = selectedRegion || 'region-' + crypto.randomUUID()
      selectedRegion = id
      commit({kind:'set_redaction',id,page:selectedId,bounds})
    })
    click('redaction-remove', () => {
      if (selectedRegion) commit({kind:'remove_redaction',id:selectedRegion})
    })
    el('redaction-dpi').addEventListener('input',clearRedactionReview)
    submit('redaction-review-form', () => during(async () => {
      clearRedactionReview()
      el('redaction-summary').textContent = 'Checking complete page rendering…'
      let result
      try {
        result = await api.request(endpoint('pdf-redaction-review',{dpi:el('redaction-dpi').value}),{cache:'no-store'})
      } catch (failure) {
        el('redaction-summary').textContent = 'Redaction review could not finish.'
        throw failure
      }
      redactionReview = result.ready ? result : null
      el('redaction-download').disabled = !result.ready
      el('redaction-summary').textContent = result.review_message ??
        `${result.region_count} pending ${result.region_count===1?'region':'regions'} on ${result.affected_pages} of ${result.page_count} pages. All pages will lose text search; ${result.annotations_omitted} annotations will be omitted.`
      el('redaction-pages').replaceChildren(...result.pages.map(page => {
        const li = document.createElement('li')
        li.textContent =
          `Page ${page.position} · ${page.source_rotation}° baked into ${page.width_px} × ${page.height_px} pixels · ${page.region_count} ${page.region_count===1?'region':'regions'}` +
          (page.unsupported_content ? ' · ' + page.unsupported_content : '')
        return li
      }))
    }))
    click('redaction-download', () => during(async () => {
      const checked = redactionReview
      if (!checked || checked.revision!==snapshot.revision) return
      const response = await fetch(endpoint('pdf-redacted.pdf',{dpi:checked.dpi}),{cache:'no-store'})
      if (!response.ok) throw new Error((await response.json()).error ?? 'Could not export the redacted copy.')
      const data = await response.blob()
      if (!await api.isCurrent(checked.revision, () => dialog.open && redactionReview === checked)) return
      const filename = response.headers.get('Content-Disposition')?.match(/filename="([^"]+)"/)?.[1]
      api.download(data,filename ?? 'flattened-redacted.pdf')
    }))
    click('go-redactions', () => {
      el('redaction-panel').open = true
      el('redaction-review').focus()
    })
    click('extract-add', () => {
      const id = el('extract-page').value
      if (!pending && id && !extractionOrder.includes(id)) {
        extractionOrder.push(id)
        clearExtraction()
      }
    })
    submit('extract-form', () => during(async () => {
      if (!extractionOrder.length || documentPdf.pending_redactions) return
      const revision = snapshot.revision, pages = extractionOrder.join(',')
      clearExtraction('Checking the selected page order and resources…')
      try {
        const result = await api.request(endpoint('pdf-extraction',{pages}),{cache:'no-store'})
        const active = () => dialog.open && pages===extractionOrder.join(',')
        if (result.revision!==revision || !await api.isCurrent(revision,active)) {
          clearExtraction('The PDF changed. Review the selection again.')
          return
        }
        extractionReview = {revision,pages}
        el('extract-summary').textContent = `${result.page_count} pages · ${result.annotations} annotations · ${result.bookmarks} bookmarks retained. ${result.omitted_bookmarks} bookmarks point outside the selection.`
        extractMessage='Selection reviewed.'
        syncExtraction()
      } catch (failure) {
        clearExtraction(failure.message)
      }
    }))
    click('extract-download', () => during(async () => {
      const checked=extractionReview
      if (!checked || checked.revision!==snapshot.revision || checked.pages!==extractionOrder.join(',') || documentPdf.pending_redactions) return
      const response=await fetch(endpoint('pdf-extracted.pdf',{pages:checked.pages}),{cache:'no-store'})
      if (response.status===409) {
        await api.reload()
        if (dialog.open) await load()
        clearExtraction('The PDF changed. Review the selection again.')
        return
      }
      if (!response.ok) throw Error((await response.json()).error ?? 'Could not extract the selected pages.')
      const data=await response.blob()
      if (!await api.isCurrent(checked.revision,()=>dialog.open&&extractionReview===checked)) {
        clearExtraction('The PDF changed. Review the selection again.')
        return
      }
      const filename=response.headers.get('Content-Disposition')?.match(/filename="([^"]+)"/)?.[1]
      api.download(data,filename ?? 'selected-pages.pdf')
    }))
    el('allow-unredacted').addEventListener('change', () => {
      el('download').disabled = documentPdf?.outline?.supported === false || !el('allow-unredacted').checked
    })
    click('download', () => during(async () => {
      const revision = snapshot.revision
      const marked = documentPdf.pending_redactions > 0
      const active = () => dialog.open && (!marked || el('allow-unredacted').checked)
      if (!active()) return
      const extra = marked ? {allow_unredacted:'true'} : {}
      const response = await fetch(endpoint('pdf-export.pdf', extra),{cache:'no-store'})
      if (!response.ok) throw new Error((await response.json()).error ?? 'Could not export the PDF.')
      const data = await response.blob()
      if (!await api.isCurrent(revision, active)) return
      if (marked) {
        el('allow-unredacted').checked = false
        el('download').disabled = true
      }
      const filename = response.headers.get('Content-Disposition')?.match(/filename="([^"]+)"/)?.[1]
      api.download(data,filename ?? (marked ? 'unredacted.pdf' : 'reviewed.pdf'))
    }))
  }

  return {markup,mount}
})()
