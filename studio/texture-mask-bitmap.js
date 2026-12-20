function sculptMaskBitmapPanel() {
  return `<details id="sculpt-mask-bitmap">
    <summary>Import bitmap mask</summary>
    <p id="sculpt-mask-bitmap-help" class="muted"></p>
    <label class="sculpt-layer-field">Grayscale PNG
      <input id="sculpt-mask-bitmap-file" type="file" accept=".png,image/png" aria-describedby="sculpt-mask-bitmap-help">
    </label>
    <label id="sculpt-mask-bitmap-replace-field" class="sculpt-mask-enabled" hidden>
      <input type="checkbox" id="sculpt-mask-bitmap-replace"> Replace the selected layer’s mask
    </label>
    <button type="button" id="sculpt-mask-bitmap-import">Import bitmap</button>
    <p id="sculpt-mask-bitmap-status" role="status" class="muted"></p>
  </details>`
}

function sculptMaskBitmapTarget(editor, layer) {
  return JSON.stringify([projectPrefix, doc.revision, editor.material, editor.tile, layer?.id])
}

function syncSculptMaskBitmap(editor, layer, blocked) {
  const panel = $('#sculpt-mask-bitmap'), input = $('#sculpt-mask-bitmap-file')
  const replace = $('#sculpt-mask-bitmap-replace'), texture = currentEditorSlot(editor)?.texture
  if (input.files.length && editor.maskBitmapDraft?.target !== sculptMaskBitmapTarget(editor, layer)) {
    input.value = ''
    replace.checked = false
    if (editor.maskBitmapDraft) editor.maskBitmapStatus = 'The project or selected layer changed. Choose the file again.'
    editor.maskBitmapDraft = undefined
  }
  panel.hidden = !layer || !texture
  $('#sculpt-mask-bitmap-help').textContent = texture
    ? `Use a ${texture.width} × ${texture.height} pixel, 8-bit or 16-bit grayscale PNG without transparency. Up to 16 MiB.`
    : ''
  $('#sculpt-mask-bitmap-replace-field').hidden = !layer?.mask
  input.disabled = replace.disabled = blocked || Boolean(editor.maskBitmapReading)
  $('#sculpt-mask-bitmap-import').disabled = input.disabled || !editor.maskBitmapDraft || Boolean(layer?.mask && !replace.checked)
  $('#sculpt-mask-bitmap-status').textContent = editor.maskBitmapStatus ?? ''
}

function setupSculptMaskBitmap() {
  const panel = $('#sculpt-mask-bitmap'), input = $('#sculpt-mask-bitmap-file')
  const replace = $('#sculpt-mask-bitmap-replace'), button = $('#sculpt-mask-bitmap-import')
  panel.addEventListener('change', event => {
    const editor = textureEditor
    if (!editor) return
    const layer = sculptSelectedLayer(editor, currentEditorSlot(editor)?.texture)
    if (event.target === input) {
      const file = input.files[0]
      editor.maskBitmapStatus = ''
      editor.maskBitmapDraft = undefined
      replace.checked = false
      if (file && layer && file.size > 0 && file.size <= 16 * 1024 * 1024) {
        editor.maskBitmapDraft = {file, target: sculptMaskBitmapTarget(editor, layer), revision: doc.revision}
      } else if (file) {
        input.value = ''
        editor.maskBitmapStatus = 'Choose a nonempty PNG up to 16 MiB.'
      }
    }
    syncSculptTextureEditor()
  })
  button.addEventListener('click', async () => {
    const editor = textureEditor, draft = editor?.maskBitmapDraft
    if (!draft || button.disabled || busy || editor.working || editor.stroke || editor.layerDraft) return
    const layer = sculptSelectedLayer(editor, currentEditorSlot(editor)?.texture)
    if (!layer || draft.target !== sculptMaskBitmapTarget(editor, layer)) return
    const overwrite = Boolean(layer.mask && replace.checked)
    editor.maskBitmapReading = true
    editor.maskBitmapStatus = 'Reading bitmap…'
    syncSculptTextureEditor()
    try {
      const image_data = await fileBase64(draft.file)
      if (textureEditor !== editor) return
      const current = sculptSelectedLayer(editor, currentEditorSlot(editor)?.texture)
      if (busy || editor.working || editor.stroke || editor.layerDraft ||
          draft !== editor.maskBitmapDraft || draft.target !== sculptMaskBitmapTarget(editor, current)) {
        editor.maskBitmapStatus = 'The project or selected layer changed. Review the destination again.'
        return
      }
      editor.maskBitmapStatus = ''
      await saveSculptPaint(editor, {
        op: 'import_texture_mask', material: editor.material, tile: editor.tile,
        layer: layer.id, image_data, replace: overwrite
      }, draft.revision, undefined, () => {
        input.value = ''
        replace.checked = false
        editor.maskBitmapDraft = undefined
        editor.maskBitmapStatus = 'Bitmap imported.'
        if (layer.mask?.enabled ?? true) {
          editor.maskTarget = true
          editor.composite = false
        }
      })
    } catch (error) {
      editor.maskBitmapStatus = error.message || 'Could not read the bitmap.'
    } finally {
      editor.maskBitmapReading = false
      if (textureEditor === editor) syncSculptTextureEditor()
    }
  })
}
