// Detail editors consume the native derived shapes and preserve sketch references.
const DraftDetails = (() => {
  let host, plotStatus = '', working = false
  const opened = new Set()
  const sections = [
    {key:'measurements', kind:'measurement', action:'set_measurement', title:'Measurements'},
    {key:'radial_measurements', kind:'radial', action:'set_radial_measurement', title:'Circle measurements'},
    {key:'blocks', kind:'block', action:'set_block', title:'Block definitions'},
    {key:'instances', kind:'instance', action:'set_block_instance', title:'Block instances'},
    {key:'arrays', kind:'array', action:'set_array', title:'Arrays'},
    {key:'hatches', kind:'hatch', action:'set_hatch', title:'Section hatches'},
  ]
  const state = () => host.snapshot()
  const $ = selector => document.querySelector(selector)
  const html = value => String(value).replace(/[&<>"']/g, ch => ({
    '&':'&amp;', '<':'&lt;', '>':'&gt;', '"':'&quot;', "'":'&#39;',
  })[ch])
  const preference = new Map()

  const sketch = () => state().sketch
  const inUnits = mm => mm / sketch().millimetres_per_unit
  const titleCase = word => word[0].toUpperCase() + word.slice(1).replaceAll('-', ' ')
  const layerName = id => sketch()?.layers.find(layer => layer.id === id)?.name ?? id
  const itemLabel = item => `${item.id} · ${titleCase(item.geometry.kind)}`
  const pointKey = (entity, feature) => entity + ':' + feature
  const option = (key, text, selected) =>
    `<option value="${html(key)}" ${key === selected ? 'selected' : ''}>${html(text)}</option>`
  const select = (name, label, options, selected) =>
    `<label>${html(label)}<select name="${name}">${options.map(([key, text]) => option(key,text,selected)).join('')}</select></label>`
  const number = (name, label, value, limits = 'step="any"') =>
    `<label><span>${html(label)}</span><input type="number" name="${name}" value="${html(value)}" ${limits} required></label>`

  function detailId(kind, records) {
    const base = {measurement:'dimension', radial:'bore-size', block:'block', instance:'instance', array:'array', hatch:'section'}[kind]
    let id = base, suffix = 2
    while (records.some(record => record.id === id)) id = base + '-' + suffix++
    return id
  }

  function optionsForOutlines() {
    const outlines = sketch().entities.map(item => ({key:item.id, ref:item.id, label:itemLabel(item), type:item.geometry.kind}))
    for (const instance of sketch().details?.instances ?? []) {
      const block = sketch().details.blocks.find(record => record.id === instance.spec.block)
      for (const member of block.spec.members) {
        const item = sketch().entities.find(entity => entity.id === member)
        const ref = {instance:instance.id,member}
        outlines.push({key:outlineKey(ref), ref, label:`${instance.id} / ${itemLabel(item)}`, type:item.geometry.kind})
      }
    }
    return outlines.filter(item => item.type === 'rectangle' || item.type === 'circle')
  }

  function outlineKey(ref) {
    return typeof ref === 'string' ? ref : ref.instance + ':' + ref.member
  }

  function initial(kind, layer) {
    const {layers, entities, resolved, details} = sketch()
    const active = layers.find(item => item.id === layer && !item.locked) ?? layers.find(item => !item.locked)
    layer = active?.id ?? ''
    const visible = item => layers.find(layer => layer.id === item.layer)?.visible
    const outline = entities.find(item => item.geometry.kind === 'rectangle' && visible(item))
      ?? entities.find(visible) ?? entities[0]
    const resolvedOutline = resolved.find(item => item.id === outline?.id)
    const shape = resolvedOutline?.geometry
    const snap = feature => ({entity:outline.id,feature})
    if (kind === 'radial') {
      const circle = entities.find(item => item.geometry.kind === 'circle' && visible(item))
        ?? entities.find(item => item.geometry.kind === 'circle')
      const radius = resolved.find(item => item.id === circle?.id)?.geometry.radius
      return {layer,kind:'radius',circle:circle?.id ?? '',angle:40,leader:Math.max(2,(radius ?? 0)*0.3),precision:2}
    }
    if (kind === 'measurement') {
      const start = resolvedOutline?.snaps?.find(item => item.feature === 'start')?.point
      const end = resolvedOutline?.snaps?.find(item => item.feature === 'end')?.point
      const chord = start && end ? Math.hypot(end[0] - start[0],end[1] - start[1]) : 0
      const [axis, from, to, span] = shape?.kind === 'rectangle' ? ['horizontal',snap('top-left'),snap('top-right'),shape.width]
        : shape?.kind === 'circle' ? ['horizontal',snap('west'),snap('east'),shape.radius * 2]
        : chord >= 1e-6 ? ['aligned',snap('start'),snap('end'),chord]
        : ['horizontal',[0,0],[20,0],20]
      return {layer,kind:axis,from,to,offset:Math.max(2,span * 0.1),precision:2}
    }
    if (kind === 'block') {
      const sourceLayer = layers.find(item => !item.visible && entities.some(entity => entity.layer === item.id))
        ?? layers.find(item => item.id === (entities.find(entity => entity.layer === layer) ?? outline)?.layer)
      const members = entities.filter(entity => entity.layer === sourceLayer?.id)
      const source = members[0]
      const anchor = {rectangle:'bottom-left', line:'start', circle:'center', arc:'center'}[source?.geometry.kind]
      return {name:sourceLayer?.name ?? 'Reusable part',base:source ? {entity:source.id,feature:anchor} : [0,0],members:members.slice(0,1).map(item => item.id)}
    }
    if (kind === 'instance') {
      const at = shape?.kind === 'rectangle' ? {...snap('bottom-left'),offset:[shape.width * 0.12,shape.height * 0.24]} : [0,0]
      return {block:details?.blocks?.[0]?.id ?? '',layer,at,rotation:0,scale:1}
    }
    if (kind === 'array') {
      const {at,block} = initial('instance',layer)
      return {at,block,layer,pattern:{kind:'rectangular',rows:2,columns:3,row_spacing:15,column_spacing:20}}
    }
    const boundary = optionsForOutlines().find(item => item.key === outline?.id)
      ?? optionsForOutlines()[0]
    const span = shape?.kind === 'rectangle' ? Math.min(shape.width,shape.height)
      : shape?.kind === 'circle' ? shape.radius * 2 : 30
    return {layer,boundary:boundary?.ref ?? '',cutouts:[],spacing:Math.max(0.25,span / 20),angle:45}
  }

  function axisField(key, axis, value, snapped) {
    const driven = typeof value === 'object'
    const names = sketch().dimensions.map(item => [item.id,item.id])
    const position = snapped ? 'Offset ' + axis : axis
    return `<div class="cad-detail-axis" data-detail-axis="${axis}">
      ${names.length ? select(key + axis + 'Dimension', position + ' source', [['','Fixed value'], ...names], driven ? value.dimension : '') : ''}
      ${number(key + axis, driven ? position + ' multiplier' : `${position} (${sketch().unit})`, driven ? value.scale ?? 1 : inUnits(value))}
    </div>`
  }

  function pointFields(key, label, value) {
    const snap = !Array.isArray(value)
    const selected = snap ? pointKey(value.entity,value.feature) : ''
    const [x,y] = snap ? value.offset ?? [0,0] : value
    return `<fieldset class="cad-point-fields cad-detail-point" data-detail-point="${key}">
      <legend>${label}</legend>
      <label>Reference<select name="${key}Point" data-detail-point-reference>
        ${option('','Coordinates',selected)}
        ${sketch().resolved.map(item => `<optgroup label="${html(itemLabel(item))}">
          ${item.snaps.map(({feature}) => option(pointKey(item.id,feature),titleCase(feature),selected)).join('')}
        </optgroup>`).join('')}
      </select></label>
      <div class="cad-pair">${axisField(key,'X',x,snap)}${axisField(key,'Y',y,snap)}</div>
    </fieldset>`
  }

  function drawingLayer(selected) {
    return `<label>Drawing layer<select name="layer" required>${sketch().layers.map(layer =>
      `<option value="${html(layer.id)}" ${layer.id === selected ? 'selected' : ''} ${layer.locked ? 'disabled' : ''}>${html(layer.name)}${layer.locked ? ' · Locked' : ''}</option>`
    ).join('')}</select></label>`
  }

  function check(name, key, label, selected, disabled = false) {
    return `<label class="cad-check"><input type="checkbox" name="${name}" value="${html(key)}" ${selected ? 'checked' : ''} ${disabled ? 'disabled' : ''}><span>${html(label)}</span></label>`
  }

  function blockMembers(members, existing) {
    return `<fieldset class="cad-detail-choices"><legend>Source geometry</legend>${sketch().layers.map(layer => {
      const options = sketch().entities.filter(entity => entity.layer === layer.id)
      if (!options.length) return ''
      const count = options.filter(item => members.includes(item.id)).length
      return `<details ${count > 0 || (!existing && sketch().layers.length === 1) ? 'open' : ''}>
        <summary>${html(layer.name)} <small>${count} selected</small></summary>
        ${options.map(item => check('member',item.id,itemLabel(item),members.includes(item.id))).join('')}
      </details>`
    }).join('')}</fieldset>`
  }

  function hatchOutlines(spec) {
    const outlines = optionsForOutlines()
    const choices = outlines.map(({key,label}) => [key,label])
    const cutouts = spec.cutouts.map(outlineKey)
    const boundary = outlineKey(spec.boundary)
    const circles = outlines.filter(item => item.type === 'circle')
    return select('boundary','Boundary',choices,boundary) +
      (circles.length ? `<fieldset class="cad-detail-choices"><legend>Circular cutouts</legend>
        ${circles.map(({key,label}) => check('cutout',key,label,cutouts.includes(key),key === boundary)).join('')}
      </fieldset>` : '')
  }

  function arrayFields(spec) {
    const polar = spec.pattern.kind === 'polar'
    const rectFields = polar ? {rows:2,columns:3,row_spacing:15,column_spacing:20} : spec.pattern
    const polarFields = polar ? spec.pattern : {center:[-30,0],count:6,sweep:360,rotate:true}
    const unit = sketch().unit
    return select('block','Block definition',(sketch().details?.blocks ?? []).map(({id,spec}) => [id,spec.name]),spec.block)
      + drawingLayer(spec.layer) + pointFields('at','First placement',spec.at)
      + select('patternKind','Array type',[['rectangular','Rectangular'],['polar','Polar']],spec.pattern.kind)
      + `<fieldset data-array-pattern="rectangular" ${polar ? 'hidden disabled' : ''}>
        <legend>Rectangular spacing</legend>
        <div class="cad-pair">
          ${number('rows','Rows',rectFields.rows,'min="1" max="64" step="1"')}
          ${number('columns','Columns',rectFields.columns,'min="1" max="64" step="1"')}
        </div>
        <div class="cad-pair">
          ${number('rowSpacing',`Row spacing (${unit})`,inUnits(rectFields.row_spacing))}
          ${number('columnSpacing',`Column spacing (${unit})`,inUnits(rectFields.column_spacing))}
        </div>
      </fieldset>
      <fieldset data-array-pattern="polar" ${polar ? '' : 'hidden disabled'}>
        <legend>Polar placement</legend>
        ${pointFields('center','Array center',polarFields.center)}
        <div class="cad-pair">
          ${number('count','Items',polarFields.count,'min="1" max="64" step="1"')}
          ${number('sweep','Sweep (°)',polarFields.sweep,'min="-360" max="360" step="any"')}
        </div>
        ${check('rotate','yes','Rotate each item',polarFields.rotate ?? true)}
      </fieldset>`
  }

  function fieldsFor(kind, spec, existing) {
    if (kind === 'radial') {
      const circles = sketch().entities.filter(item => item.geometry.kind === 'circle')
      return drawingLayer(spec.layer)
        + select('kind','Measurement kind',[['radius','Radius'],['diameter','Diameter']],spec.kind)
        + select('circle','Source circle',circles.map(item=>[item.id,item.id]),spec.circle)
        + `<div class="cad-pair">
          ${number('angle','Leader angle (°)',spec.angle,'min="-36000" max="36000" step="any"')}
          ${number('leader',`Distance past rim (${sketch().unit})`,inUnits(spec.leader),'min="0" step="any"')}
        </div>`
        + number('precision','Decimal places',spec.precision,'min="0" max="6" step="1"')
    }
    if (kind === 'measurement') return drawingLayer(spec.layer) +
      select('kind','Direction',[['horizontal','Horizontal'],['vertical','Vertical'],['aligned','Along the points']],spec.kind) +
      pointFields('from','Start point',spec.from) + pointFields('to','End point',spec.to) +
      `<div class="cad-pair">${number('offset',`Offset (${sketch().unit})`,inUnits(spec.offset))}
        ${number('precision','Decimal places',spec.precision,'min="0" max="6" step="1"')}</div>`
    if (kind === 'block') return `<label>Block name<input name="name" value="${html(spec.name)}" maxlength="512" required></label>` +
      blockMembers(spec.members,existing) + pointFields('base','Base point',spec.base)
    if (kind === 'instance') return select('block','Block definition',(sketch().details?.blocks ?? []).map(({id,spec}) => [id,spec.name]),spec.block)
      + drawingLayer(spec.layer) + pointFields('at','Insertion point',spec.at)
      + `<div class="cad-pair">${number('rotation','Rotation (°)',spec.rotation,'min="-36000" max="36000" step="any"')}
        ${number('scale','Uniform scale',spec.scale,'min="0.001" max="1000" step="any"')}</div>`
    if (kind === 'array') return arrayFields(spec)
    return drawingLayer(spec.layer) + hatchOutlines(spec) + `<div class="cad-pair">
      ${number('spacing',`Spacing (${sketch().unit})`,inUnits(spec.spacing),'min="0" step="any"')}
      ${number('angle','Angle (°)',spec.angle,'min="-36000" max="36000" step="any"')}
    </div>`
  }

  function unavailable(kind, spec) {
    if (kind !== 'block' && !spec.layer) return 'Unlock a drawing layer before saving this detail.'
    if (kind === 'block' && !sketch().entities.length) return 'Draw a line, rectangle, or circle to use as block source geometry.'
    if ((kind === 'instance' || kind === 'array') && !spec.block) return 'Save a block definition before placing this detail.'
    if (kind === 'radial' && !spec.circle) return 'Draw a circle before adding a radius or diameter measurement.'
    if (kind === 'hatch' && !spec.boundary) return 'Draw a rectangle or circle, or place a block containing one, to use as the hatch boundary.'
    if (kind !== 'block' && sketch().layers.find(item => item.id === spec.layer)?.locked)
      return 'Unlock this detail’s drawing layer before changing it.'
    return ''
  }

  function detailEditor(section, layer) {
    const {key, kind, title} = section
    const records = sketch().details?.[key] ?? []
    const selected = records.find(item => item.id === preference.get(kind))
    const spec = selected?.spec ?? initial(kind,layer)
    const issue = unavailable(kind,spec)
    const saveLabel = kind === 'radial' ? 'Save circle measurement' : `Save ${kind}`
    return `<details class="cad-panel cad-detail-panel" data-cad-detail-panel="${kind}" ${opened.has(kind) ? 'open' : ''}>
      <summary>${title}${records.length ? ` <small>${records.length}</small>` : ''}</summary>
      <form class="cad-form" data-cad-detail-form="${kind}" data-revision="${state().revision}">
        ${records.length ? `<label>Choose existing<select name="existing" data-cad-detail-select="${kind}">
          ${option('','New',selected?.id ?? '')}${records.map(({id,spec}) => option(id,kind === 'block' ? `${spec.name} · ${id}` : id,selected?.id)).join('')}
        </select></label>` : ''}
        ${issue ? `<p class="cad-detail-message">${html(issue)}</p>` : `
          <label>ID<input name="id" value="${html(selected?.id ?? detailId(kind,records))}" maxlength="48" ${selected ? 'readonly' : ''} required></label>
          ${kind === 'radial' && selected ? `<p>Current length: ${html(sketch().radial_values_mm?.[selected.id] ?? '')} mm</p>` : ''}
          ${fieldsFor(kind,spec,Boolean(selected))}
          <p class="cad-detail-message" data-detail-error role="alert" hidden></p>
          <div class="cad-form-actions"><button type="submit">${saveLabel}</button>
            ${selected ? `<button type="button" data-cad-detail-remove="${kind}" data-id="${html(selected.id)}">Remove</button>` : ''}
          </div>`}
      </form>
    </details>`
  }

  function panel(layer) {
    const sheet = state().sketch.details?.sheet ?? {paper:'a4',landscape:true,scale:2,margin_mm:10,title:'Sculpt drawing'}
    return sections.map(section => detailEditor(section,layer)).join('') + `<details class="cad-panel cad-detail-panel" data-cad-detail-panel="plot" ${opened.has('plot') ? 'open' : ''}>
      <summary>Plot sheet${state().sketch.details?.sheet ? ` <small>1:${sheet.scale}</small>` : ''}</summary>
      <form class="cad-form" data-cad-detail-form="plot" data-revision="${state().revision}">
        <label>Title<input name="title" value="${html(sheet.title)}" maxlength="80" required></label>
        <label>Paper<select name="paper">${[['a4','A4'],['a3','A3'],['letter','US Letter']].map(([id,title]) =>
          `<option value="${id}" ${id===sheet.paper?'selected':''}>${title}</option>`).join('')}</select></label>
        <label class="cad-check"><input type="checkbox" name="landscape" ${sheet.landscape?'checked':''}>Landscape</label>
        <div class="cad-pair">
          <label>Scale 1:N<input name="scale" type="number" min="1" max="1000" step="any" value="${sheet.scale}" required></label>
          <label>Margin (mm)<input name="margin" type="number" min="5" max="50" step="any" value="${sheet.margin_mm}" required></label>
        </div>
        <button type="submit">Save sheet</button>
      </form>
      <div class="cad-form-actions cad-plot-actions">
        <button type="button" id="cad-plot-svg" data-cad-plot="svg" ${!state().sketch.details?.sheet || working?'disabled':''}>Plot SVG</button>
        <button type="button" id="cad-plot-pdf" data-cad-plot="pdf" ${!state().sketch.details?.sheet || working?'disabled':''}>Plot PDF</button>
        <button type="button" id="cad-plot-png" data-cad-plot="png" ${!state().sketch.details?.sheet || working?'disabled':''}>Plot PNG (300 DPI)</button>
      </div>
      <p id="cad-plot-status" role="status">${html(plotStatus)}</p>
    </details>`
  }

  function readNumber(fields, name) {
    const input = fields.get(name)
    const value = Number(input)
    if (!input || !Number.isFinite(value)) throw Error('Enter a finite number in each numeric field.')
    return value
  }

  function readPoint(fields, key) {
    const coordinate = axis => {
      const dimension = fields.get(key + axis + 'Dimension')
      const value = readNumber(fields,key + axis)
      return dimension ? {dimension,scale:value} : value
    }
    const values = ['X','Y'].map(coordinate)
    const reference = fields.get(key + 'Point')
    if (!reference) return values
    const [entity,feature] = reference.split(':')
    return {entity,feature,offset:values}
  }

  function readSpec(fields, kind, previous) {
    const layer = fields.get('layer')
    const value = name => readNumber(fields,name)
    if (kind === 'radial') {
      const leader=value('leader')
      if(leader<=0) throw Error('Enter a positive distance past the rim.')
      return {layer,kind:fields.get('kind'),circle:fields.get('circle'),angle:value('angle'),
        leader,precision:value('precision')}
    }
    if (kind === 'measurement') {
      return {layer,kind:fields.get('kind'),from:readPoint(fields,'from'),to:readPoint(fields,'to'),
        offset:value('offset'),precision:value('precision')}
    }
    if (kind === 'block') {
      const members = fields.getAll('member')
      if (!members.length) throw Error('Select at least one source entity for the block.')
      const name = fields.get('name')
      if (!name.trim()) throw Error('Enter a name for the block.')
      if (new TextEncoder().encode(name).length > 512) throw Error('Use a block name no longer than 512 UTF-8 bytes.')
      const prior = previous?.members ?? []
      return {name,base:readPoint(fields,'base'),members:[
        ...prior.filter(id => members.includes(id)), ...members.filter(id => !prior.includes(id)),
      ]}
    }
    if (kind === 'instance') {
      return {layer,block:fields.get('block'),at:readPoint(fields,'at'),rotation:value('rotation'),scale:value('scale')}
    }
    if (kind === 'array') {
      const pattern = fields.get('patternKind') === 'polar'
        ? {kind:'polar',center:readPoint(fields,'center'),count:value('count'),sweep:value('sweep'),rotate:fields.has('rotate')}
        : {kind:'rectangular',rows:value('rows'),columns:value('columns'),row_spacing:value('rowSpacing'),column_spacing:value('columnSpacing')}
      return {layer,block:fields.get('block'),at:readPoint(fields,'at'),pattern}
    }
    const outlines = optionsForOutlines()
    const reference = key => outlines.find(item => item.key === key).ref
    const boundary = fields.get('boundary')
    const cutouts = fields.getAll('cutout')
    if (cutouts.includes(boundary)) throw Error('Choose cutouts different from the hatch boundary.')
    const spacing = value('spacing')
    if (spacing <= 0) throw Error('Hatch spacing must be greater than zero.')
    return {layer,boundary:reference(boundary),cutouts:cutouts.map(reference),spacing,angle:value('angle')}
  }

  function pointChange(event) {
    const point = event.target.closest('[data-detail-point]')
    if (!point) return
    const snapped = Boolean(point.querySelector('[data-detail-point-reference]').value)
    for (const axis of point.querySelectorAll('[data-detail-axis]')) {
      const label = (snapped ? 'Offset ' : '') + axis.dataset.detailAxis
      const source = axis.querySelector('select')
      const input = axis.querySelector('input')
      if (source) source.labels[0].firstChild.textContent = label + ' source'
      if (event.target === source) input.value = source.value ? 1 : 0
      input.labels[0].firstElementChild.textContent = source?.value ? label + ' multiplier' : `${label} (${sketch().unit})`
    }
  }

  function syncChoices(form) {
    if (form.dataset.cadDetailForm === 'block') {
      for (const group of form.querySelectorAll('.cad-detail-choices details')) {
        group.querySelector('small').textContent = group.querySelectorAll('[name=member]:checked').length + ' selected'
      }
    }
    const boundary = form.elements.boundary?.value
    if (boundary === undefined) return
    for (const input of form.querySelectorAll('[name=cutout]')) {
      input.disabled = input.value === boundary
      if (input.disabled) input.checked = false
    }
  }

  function review(edit, attemptedUnit, revision, conflict) {
    const section = sections.find(item => item.action === edit.action || item.kind === edit.kind)
    const record = sketch()?.details?.[section?.key]?.find(item => item.id === edit.id)
    const current = section ? record?.spec : sketch()?.details?.sheet
    const heading = section ? `${titleCase(section.kind)} · ${edit.id}` : 'Plot sheet'
    const brief = (spec, persisted) => {
      if (!spec) return 'No saved detail'
      const unit = persisted ? sketch().unit : attemptedUnit
      const length = value => `${persisted ? inUnits(value) : value} ${unit}`
      const location = position => {
        const coordinate = value => typeof value === 'number' ? length(value)
          : `@${value.dimension} × ${value.scale ?? 1}`
        const pair = values => values.map(coordinate).join(', ')
        if (Array.isArray(position)) return pair(position)
        return position.entity + ' · ' + position.feature + (position.offset ? ` (${pair(position.offset)})` : '')
      }
      const layer = spec.layer && layerName(spec.layer)
      if (section?.kind === 'measurement') return [
        titleCase(spec.kind) + ' · ' + layer, `From ${location(spec.from)} to ${location(spec.to)}`,
        `Offset ${length(spec.offset)} · ${spec.precision ?? 2} decimal places`,
      ]
      if (section?.kind === 'radial') return [
        titleCase(spec.kind) + ' · ' + layer, `Circle ${spec.circle}`,
        `Leader ${spec.angle}° · ${length(spec.leader)} past rim · ${spec.precision ?? 2} decimal places`,
      ]
      if (section?.kind === 'block') return [spec.name, `Members ${spec.members.join(', ')}`, `Base point ${location(spec.base)}`]
      if (section?.kind === 'instance') return [`Block ${spec.block} · ${layer}`, `At ${location(spec.at)}`,
        `Rotation ${spec.rotation ?? 0}° · Scale ${spec.scale ?? 1}`]
      if (section?.kind === 'array') {
        const pattern = spec.pattern
        const summary = pattern.kind === 'polar'
          ? `${pattern.count} items · ${pattern.sweep}° from ${location(pattern.center)}`
          : `${pattern.rows} rows × ${pattern.columns} columns · ${length(pattern.row_spacing)} × ${length(pattern.column_spacing)} spacing`
        return [`Block ${spec.block} · ${layer}`, `First placement ${location(spec.at)}`, summary]
      }
      if (section?.kind === 'hatch') return [`Boundary ${outlineKey(spec.boundary)} · ${layer}`,
        spec.cutouts.length ? `Cutouts ${spec.cutouts.map(outlineKey).join(', ')}` : 'No cutouts',
        `Spacing ${length(spec.spacing)} · Angle ${spec.angle ?? 45}°`]
      return [spec.title, `${spec.paper.toUpperCase()} · ${spec.landscape ? 'Landscape' : 'Portrait'} · 1:${spec.scale}`,
        `Margin ${spec.margin_mm} mm`]
    }
    const lines = values => Array.isArray(values)
      ? `<ul>${values.map(value => `<li>${html(value)}</li>`).join('')}</ul>`
      : `<p>${html(values)}</p>`
    return `<details class="cad-detail-review" ${conflict ? 'open' : ''}>
      <summary>Attempted change at revision ${revision}</summary>
      <p><strong>${html(heading)}</strong></p>
      ${conflict ? `<p>Saved at revision ${state().revision}</p>${lines(brief(current,true))}` : ''}
      <p>Attempted</p>${lines(edit.action === 'remove_detail' ? 'Remove this detail' : brief(edit.spec,false))}
    </details>`
  }

  function mount(context) {
    host = context
    const inspector = $('#inspector')
    inspector.addEventListener('change', event => {
      const kind = event.target.dataset.cadDetailSelect
      if (!host.visible()) return
      const form = event.target.closest('[data-cad-detail-form]')
      if (!form) return
      if (!kind) {
        pointChange(event)
        if (event.target.name === 'patternKind') {
          for (const group of form.querySelectorAll('[data-array-pattern]')) {
            group.hidden = group.disabled = group.dataset.arrayPattern !== event.target.value
          }
        }
        syncChoices(form)
        const error = form.querySelector('[data-detail-error]')
        if (error) error.hidden = true
        return
      }
      preference.set(kind,event.target.value)
      opened.add(kind)
      host.panels()
    })
    inspector.addEventListener('toggle', event => {
      const kind = event.target.dataset?.cadDetailPanel
      if (!kind || !event.target.isConnected) return
      if (event.target.open) opened.add(kind)
      else opened.delete(kind)
    }, true)
    inspector.addEventListener('submit', async event => {
      const form = event.target.closest('[data-cad-detail-form]')
      if (!form || !host.visible()) return
      event.preventDefault()
      const fields = new FormData(form)
      const kind = form.dataset.cadDetailForm
      const revision = Number(form.dataset.revision)
      opened.add(kind)
      let edit
      try {
        if (kind === 'plot') {
          edit = {action:'set_plot',spec:{
            title:fields.get('title').trim(),paper:fields.get('paper'),
            landscape:fields.has('landscape'),scale:Number(fields.get('scale')),margin_mm:Number(fields.get('margin')),
          }}
        } else {
          const section = sections.find(section => section.kind === kind)
          const id = fields.get('id').trim()
          if (!/^[A-Za-z_][A-Za-z0-9_.-]{0,47}$/.test(id)) throw Error('Use a letter or underscore first, then letters, digits, dots, dashes or underscores.')
          const previous = sketch().details?.[section.key]?.find(record => record.id === fields.get('existing'))
          if (!previous && sketch().details?.[section.key]?.some(record => record.id === id))
            throw Error('That ID already exists. Choose the existing detail to edit it.')
          const spec = readSpec(fields,kind,previous?.spec)
          edit = {action:section.action,id,spec}
        }
      } catch (error) {
        const alert = form.querySelector('[data-detail-error]')
        if (!alert) return host.notify(error.message)
        alert.textContent = error.message
        alert.hidden = false
        return
      }
      if (await host.commit({action:'detail',edit},revision)) {
        if (kind === 'plot') plotStatus = 'Sheet saved.'
        else preference.set(kind,edit.id)
        host.panels()
      }
    })
    inspector.addEventListener('click', async event => {
      const button = event.target.closest('[data-cad-plot], [data-cad-detail-remove]')
      if (!button || !host.visible()) return
      if (button.dataset.cadPlot) return plot(button.dataset.cadPlot)
      const kind = button.dataset.cadDetailRemove, id = button.dataset.id
      if (await host.commit({action:'detail',edit:{action:'remove_detail',kind,id}},Number(button.form.dataset.revision))) {
        preference.delete(kind)
        host.panels()
      }
    })
  }

  async function plot(format) {
    if (working) return
    working = true
    plotStatus = 'Preparing sheet…'
    host.panels()
    const revision = state().revision
    try {
      const response = await fetch(host.prefix() + '/sketch-plot.' + format + '?revision=' + revision)
      if (!response.ok) throw Error((await response.json()).error || 'Could not plot the sketch.')
      const blob = await response.blob()
      let current
      if (host.isCurrent) current = await host.isCurrent(revision)
      else { await host.reload(); current = state().revision === revision }
      if (!current || !host.visible()) throw Error('The sketch changed. Plot the latest revision again.')
      const filename = response.headers.get('Content-Disposition')?.match(/filename="([a-z0-9._-]+)"/i)?.[1] ?? 'drawing-plot.' + format
      host.download(blob,filename)
      plotStatus = 'Sheet downloaded.'
    } catch (error) { plotStatus = error.message }
    finally { working = false; host.panels() }
  }

  function shapes(mark, color) {
    const stroke = mark.kind === 'hatch' ? 1 : 1.4
    const attr = `stroke="${color}" stroke-width="${stroke}" vector-effect="non-scaling-stroke"`
    return mark.shapes.map(shape => {
      if (shape.kind === 'line') {
        const [x,y] = shape.from, [u,v] = shape.to
        return `<line ${attr} x1="${x}" y1="${y}" x2="${u}" y2="${v}"/>`
      }
      if (shape.kind === 'path') {
        const tag = shape.closed ? 'polygon' : 'polyline'
        const paint = shape.filled ? `fill="${color}" stroke="none"` : `${attr} fill="none"`
        return `<${tag} ${paint} points="${shape.points.map(point => point.join(',')).join(' ')}"/>`
      }
      if (shape.kind === 'arc') {
        return `<path ${attr} fill="none" d="${Drafting.arcPath(shape.arc)}"/>`
      }
      if (shape.kind === 'circle') {
        return `<circle ${attr} cx="${shape.center[0]}" cy="${shape.center[1]}" r="${shape.radius}" fill="none"/>`
      }
      const [x,y] = shape.at
      return `<text transform="translate(${x} ${y}) rotate(${shape.rotation}) scale(1 -1)" fill="${color}" font-size="${shape.height}" text-anchor="middle">${html(shape.text)}</text>`
    }).join('')
  }

  return {mount,panel,shapes,review}
})()
