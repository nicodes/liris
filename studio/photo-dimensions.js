/* global $, apply, busy, doc, mode, projectPrefix, reloadState, request, focusControl */
const PhotoDimensions = (() => {
  const el = name => $('#photo-dimensions-'+name)
  let state, working = false
  const saved = 'Image dimensions saved.'
  const saving = 'Saving image dimensions…'
  const mmPerInch = 25.4
  const px = (width,height) => `${width} × ${height} px`
  const mm = size => size.map(value=>Number(value.toFixed(3))).join(' × ')+' mm'
  const whole = element => element.valueAsNumber
  const write = (name,value) => {el(name).textContent=value}
  const stale = () => state && state.revision!==doc?.revision

  function markup() {
    return `<dialog id="photo-dimensions-dialog" aria-labelledby="photo-dimensions-title">
      <header><h2 id="photo-dimensions-title" tabindex="-1">Image dimensions</h2><button id="photo-dimensions-close" type="button">Close</button></header>
      <p id="photo-dimensions-current"></p>
      <p id="photo-dimensions-status" role="status"></p>
      <p id="photo-dimensions-error" role="alert"></p>
      <button id="photo-dimensions-refresh" type="button" hidden>Load current dimensions</button>
      <form id="photo-dimensions-form">
        <fieldset id="photo-dimensions-fields" disabled>
          <label>Change<select id="photo-dimensions-action">
            <option value="set_density">Print density</option><option value="resize">Resize pixels</option><option value="crop">Crop pixels</option>
          </select></label>
          <p id="photo-dimensions-scope" hidden>Crop and resize require one unlocked, unmasked full-canvas 8-bit raster.</p>
          <div id="photo-dimensions-resolution" class="photo-dimensions-pair">
            <label>Horizontal ppi<input id="photo-dimensions-x-ppi" type="number" min="1" max="10000" step="any" required></label>
            <label>Vertical ppi<input id="photo-dimensions-y-ppi" type="number" min="1" max="10000" step="any" required></label>
          </div>
          <label id="photo-dimensions-keep-label" hidden><input id="photo-dimensions-keep" type="checkbox"> Resample to keep the print size</label>
          <div id="photo-dimensions-origin" class="photo-dimensions-pair" hidden>
            <label>Crop left<input id="photo-dimensions-x" type="number" min="0" step="1" required></label>
            <label>Crop top<input id="photo-dimensions-y" type="number" min="0" step="1" required></label>
          </div>
          <div id="photo-dimensions-size" class="photo-dimensions-pair" hidden>
            <label>Pixel width<input id="photo-dimensions-width" type="number" min="1" max="16384" step="1" required></label>
            <label>Pixel height<input id="photo-dimensions-height" type="number" min="1" max="16384" step="1" required></label>
          </div>
          <p id="photo-dimensions-resample" hidden>Resizing uses nearest-neighbor sampling.</p>
          <p id="photo-dimensions-preview" aria-label="Proposed image dimensions"></p>
          <div class="photo-dimensions-actions">
            <button id="photo-dimensions-save" type="submit">Save dimensions</button>
            <button id="photo-dimensions-clear" type="button" hidden>Clear saved density</button>
          </div>
        </fieldset>
      </form>
    </dialog>`
  }

  function values() {
    if (!state) return null
    const action = el('action').value
    if (action==='set_density') {
      const x_ppi = whole(el('x-ppi')), y_ppi = whole(el('y-ppi'))
      return {action,resolution:{x_ppi,y_ppi},keep_print_size:el('keep').checked}
    }
    const width = whole(el('width')), height = whole(el('height'))
    return action==='crop'
      ? {action,x:whole(el('x')),y:whole(el('y')),width,height}
      : {action,width,height}
  }

  function preview() {
    const edit = values()
    if (!edit) return
    let {width,height,print_mm} = state
    let densityChanged = false
    const density = state.density?.unit==='meter' ? [state.density.x_ppu,state.density.y_ppu] : null
    if (edit.action==='set_density') {
      const {x_ppi,y_ppi} = edit.resolution
      if (!(x_ppi>=1&&x_ppi<=10000&&y_ppi>=1&&y_ppi<=10000)) {
        write('preview','')
        return
      }
      const next = [x_ppi,y_ppi].map(ppi=>Math.round(ppi*1000/mmPerInch))
      densityChanged = !density || next.some((value,index)=>value!==density[index])
      if (edit.keep_print_size && density) {
        width = Math.round(width*next[0]/density[0])
        height = Math.round(height*next[1]/density[1])
      }
      print_mm = [width*1000/next[0],height*1000/next[1]]
    } else {
      width = edit.width
      height = edit.height
      print_mm = density ? [width*1000/density[0],height*1000/density[1]] : null
    }
    const changed = densityChanged || width!==state.width || height!==state.height
    const fits = edit.action!=='crop' || edit.x>=0&&edit.y>=0&&edit.x+width<=state.width&&edit.y+height<=state.height
    const valid = width>0&&height>0&&(edit.action==='set_density'&&!edit.keep_print_size ||
      width<=16384&&height<=16384&&width*height<=9000000)
    write('preview',changed&&fits&&valid ? `Output · ${px(width,height)}${print_mm ? ' · '+mm(print_mm) : ''}` : '')
  }

  function sync() {
    el('open').hidden = mode!=='photo'
    if (!el('dialog').open) return
    const action = el('action').value
    const density = action==='set_density', crop = action==='crop'
    el('fields').disabled = !state || working || Boolean(stale())
    el('close').disabled = working
    el('refresh').hidden = Boolean(state) && !stale()
    el('refresh').disabled = working
    el('action').options[1].disabled = !state?.can_edit_pixels
    el('action').options[2].disabled = !state?.can_edit_pixels
    el('scope').hidden = Boolean(state?.can_edit_pixels) || !state
    el('resolution').hidden = !density
    el('keep-label').hidden = !density || !state?.print_mm || !state?.can_edit_pixels
    el('origin').hidden = !crop
    el('size').hidden = density
    el('resample').hidden = !((action==='resize') || density && el('keep').checked)
    el('clear').hidden = !state?.density || !density
    for (const item of ['x-ppi','y-ppi']) el(item).disabled = !density
    for (const item of ['x','y']) el(item).disabled = !crop
    for (const item of ['width','height']) el(item).disabled = density
    if (stale()&&!working) write('status','The project changed. Load its current dimensions before editing.')
    preview()
  }

  async function load(refresh=false) {
    working = true
    write('status','Reading dimensions…')
    write('error','')
    sync()
    try {
      if (refresh) await reloadState()
      const result = await request(`${projectPrefix}/photo-dimensions?revision=${doc.revision}`)
      state = result
      const ppi = result.ppi?.map(value=>Number(value.toFixed(2))) ?? []
      const density = result.print_mm
        ? `${ppi.join(' × ')} ppi · ${mm(result.print_mm)}`
        : result.density
          ? `Unitless pixel aspect ${result.pixel_aspect_ratio.join(':')}. Print size unknown.`
          : 'Print density unset.'
      write('current',`${px(result.width,result.height)} · ${density}`)
      el('x-ppi').value = result.ppi?.[0]??''
      el('y-ppi').value = result.ppi?.[1]??''
      el('x').value = 0
      el('y').value = 0
      el('width').value = result.width
      el('height').value = result.height
      el('keep').checked = false
      if (!result.can_edit_pixels) el('action').value = 'set_density'
      write('status','')
    } catch(error) {
      state = null
      write('status','')
      write('error',error.message)
    } finally {
      working = false
      sync()
    }
  }

  async function save(edit) {
    if (working || !state || stale()) return
    working = true
    write('status',saving)
    sync()
    write('error','')
    try {
      if (await apply([{op:'edit_photo_dimensions',edit}],state.revision,message=>{
        write('status','')
        write('error',message)
      })) {
        await load()
        if (state) write('status',saved)
      }
    } finally {
      working = false
      if (el('status').textContent===saving) write('status','')
      sync()
    }
  }

  function bind() {
    const dialog = el('dialog')
    el('open').addEventListener('click',()=>{
      if (mode!=='photo'||busy||working) return
      const menu = $('#project-menu')
      if (menu.matches(':popover-open')) menu.hidePopover()
      state = null
      el('form').reset()
      write('current','')
      dialog.showModal()
      focusControl(el('title'))
      void load(true)
    })
    el('close').addEventListener('click',()=>{if(!working)dialog.close()})
    dialog.addEventListener('cancel',event=>{if(working)event.preventDefault()})
    dialog.addEventListener('close',()=>focusControl($('.project-name')))
    el('refresh').addEventListener('click',()=>load(true))
    el('form').addEventListener('input',()=>{
      if (el('status').textContent===saved) write('status','')
      sync()
    })
    el('form').addEventListener('submit',event=>{
      event.preventDefault()
      const edit=values()
      if (edit) void save(edit)
    })
    el('clear').addEventListener('click',()=>save({action:'clear_density'}))
  }

  return {markup,bind,sync}
})()
