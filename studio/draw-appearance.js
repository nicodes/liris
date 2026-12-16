function drawAppearanceMarkup() {
  const layouts = '<option value="grid">Grid</option><option value="brick-row">Offset rows</option><option value="brick-column">Offset columns</option>'
  return `<dialog id="draw-appearance-dialog" aria-labelledby="draw-appearance-heading">
    <div class="between"><h2 id="draw-appearance-heading">Patterns and live effects</h2><button type="button" id="draw-appearance-close">Close</button></div>
    <label>Show<select id="draw-appearance-section"><option value="patterns">Vector patterns</option><option value="effects">Live effects</option></select></label>
    <section id="draw-appearance-patterns">
      <label>Pattern<select id="draw-appearance-tile"></select></label>
      <p id="draw-appearance-binding-count" class="muted"></p>
      <form id="draw-appearance-pattern-form">
        <label>Name<input name="name" maxlength="80" autocomplete="off" required></label>
        <div class="draw-appearance-fields">
          <label>Tile width<input name="width" type="number" min="0.25" max="4096" step="any" placeholder="From artwork"></label>
          <label>Tile height<input name="height" type="number" min="0.25" max="4096" step="any" placeholder="From artwork"></label>
          <label>Repeat<select name="layout">${layouts}</select></label>
          <label>Offset fraction<input name="offset" type="number" min="0" max="1" step="any" value="0.5" required></label>
        </div>
        <div class="compound-action-row">
          <button type="submit" id="draw-appearance-save-pattern" class="cta"></button>
          <button type="button" id="draw-appearance-replace" data-edit-pattern>Replace tile artwork</button>
          <button type="button" id="draw-appearance-place" data-edit-pattern>Place editable copy</button>
          <button type="button" id="draw-appearance-delete" data-edit-pattern>Remove swatch</button>
        </div>
      </form>
      <p id="draw-appearance-source" class="muted"></p>
      <p class="muted">Swatches copy artwork. Edit a placed tile, then use Replace tile artwork to update its bindings.</p>
      <form id="draw-appearance-binding-form">
        <h3>Pattern fill</h3><label>Shape<select id="draw-appearance-pattern-layer"></select></label>
        <details><summary>Tile position and transform</summary>
          <div class="draw-appearance-fields">
            <label>Start X<input name="x" type="number" step="any" value="0" required></label>
            <label>Start Y<input name="y" type="number" step="any" value="0" required></label>
            <label>Scale X<input name="sx" type="number" step="any" min="0.001" max="100" value="1" required></label>
            <label>Scale Y<input name="sy" type="number" step="any" value="1" required></label>
            <label>Rotation in degrees<input name="rotation" type="number" step="any" value="0" required></label>
            <label>Horizontal shear<input name="shear" type="number" step="any" value="0" required></label>
          </div>
        </details>
        <div class="compound-action-row">
          <button type="submit" id="draw-appearance-bind" class="cta">Apply pattern fill</button>
          <button type="button" id="draw-appearance-clear">Restore solid fill</button>
        </div>
      </form>
    </section>
    <section id="draw-appearance-effects" hidden>
      <label>Shape<select id="draw-appearance-effect-layer"></select></label>
      <label>Effect<select id="draw-appearance-effect"></select></label>
      <form id="draw-appearance-effect-form">
        <label>Type<select name="kind"><option value="drop-shadow">Drop shadow</option><option value="gaussian-blur">Gaussian blur</option></select></label>
        <div class="draw-appearance-fields" id="draw-appearance-shadow">
          <label>Offset X<input name="x" type="number" min="-512" max="512" step="any" value="4" required></label>
          <label>Offset Y<input name="y" type="number" min="-512" max="512" step="any" value="4" required></label>
          <label>Blur<input name="blur" type="number" min="0" max="128" step="any" value="8" required></label>
          <label>Color<input name="color" type="color" value="#000000"></label>
          <label>Opacity<input name="opacity" type="number" min="0" max="1" step="any" value="0.35" required></label>
        </div>
        <div class="draw-appearance-fields" id="draw-appearance-blur" hidden>
          <label>Radius<input name="radius" type="number" min="0" max="128" step="any" value="4" required></label>
          <label class="draw-appearance-check"><input name="linear" type="checkbox">Linear RGB</label>
        </div>
        <div class="compound-action-row">
          <button type="submit" id="draw-appearance-save-effect" class="cta"></button>
          <button type="button" id="draw-appearance-toggle">Bypass effect</button>
          <button type="button" id="draw-appearance-earlier">Move earlier</button>
          <button type="button" id="draw-appearance-later">Move later</button>
          <button type="button" id="draw-appearance-remove-effect">Remove effect</button>
        </div>
      </form>
    </section>
    <p id="draw-appearance-status" role="status"></p>
    <p id="draw-appearance-error" role="alert" hidden></p>
    <button type="button" id="draw-appearance-review" hidden>Review current revision</button>
  </dialog>`
}

function setupDrawAppearance(context) {
  const dialog = document.querySelector('#draw-appearance-dialog')
  const $ = name => dialog.querySelector('#draw-appearance-' + name)
  const form = name => $(name + '-form')
  const defaults = {'drop-shadow':{x:4,y:4,blur:8,color:'#000000',opacity:.35},'gaussian-blur':{radius:4,linear:false}}
  const effectLabels = {'drop-shadow':'Drop shadow','gaussian-blur':'Gaussian blur'}
  let session

  function options(node, choices, preferred = node.value) {
    if (preferred && !choices.some(([value]) => value === preferred) && (session?.reviewed || session?.revision !== context.revision())) {
      choices=[...choices,[preferred,`${preferred} (unavailable)`]]
    }
    const stamp = JSON.stringify(choices)
    if (node.dataset.options !== stamp) {
      node.replaceChildren(...choices.map(([value, label]) => new Option(label, value)))
      node.dataset.options = stamp
    }
    if (choices.some(([value]) => value === preferred)) node.value = preferred
  }

  function layer(kind) { return context.layers().find(item => item.id === $(kind + '-layer').value) }
  function pattern() { return context.patterns()[$('tile').value] }
  function effects() { return layer('effect')?.effects ?? [] }
  function effectIndex() { return $('effect').value === '' ? -1 : Number($('effect').value) }
  function sourceDescription() {
    $('source').textContent = session.members.length
      ? 'Tile source: ' + session.members.map(context.label).join(', ')
      : 'Select artwork in Layers before creating or replacing a tile.'
  }

  function setFields(target, values) {
    for (const [name, value] of Object.entries(values)) {
      const input = target.elements.namedItem(name)
      if (!input) continue
      if (input.type === 'checkbox') input.checked = Boolean(value)
      else input.value = value ?? ''
    }
  }

  function readFields(target, names) {
    return Object.fromEntries(names.map(name => {
      const item = target.elements.namedItem(name)
      return [name, item.type === 'checkbox' ? item.checked : item.type === 'number'
        ? item.value === '' ? null : item.valueAsNumber : item.value]
    }))
  }

  function patternDraft() {
    const tile = pattern()
    setFields(form('pattern'), tile ?? {name:'',width:null,height:null,layout:'grid',offset:.5})
  }

  function bindingDraft() {
    const [a,b,c,d,x,y] = layer('pattern')?.pattern?.transform ?? [1,0,0,1,0,0]
    const sx = Math.hypot(a,b)
    setFields(form('binding'),{x,y,sx,sy:(a*d-b*c)/sx,rotation:Math.atan2(b,a)*180/Math.PI,shear:(a*c+b*d)/sx})
  }

  function showEffectFields() {
    const shadow = form('effect').elements.kind.value === 'drop-shadow'
    for (const [key, shown] of [['shadow',shadow],['blur',!shadow]]) {
      $(key).hidden = !shown
      for (const input of $(key).querySelectorAll('input')) input.disabled = !shown
    }
  }

  function effectDraft() {
    const effect = effects()[effectIndex()]
    const kind = effect?.kind ?? 'drop-shadow'
    setFields(form('effect'), {...defaults['drop-shadow'],...defaults['gaussian-blur'],...effect,kind,
      color:colorForPicker(effect?.color ?? '#000000')})
    showEffectFields()
  }

  function sync() {
    if (!session) return
    const choices = context.layers().map(item => [item.id, context.label(item.id)])
    for (const kind of ['pattern','effect']) options($(kind+'-layer'),choices)
    options($('tile'),[['','New swatch'],...Object.entries(context.patterns()).map(([id,tile]) => [id,tile.name])])
    options($('effect'),[['','New effect'],...effects().map((effect,index) =>
      [String(index), (index+1)+'. '+effectLabels[effect.kind]+(effect.enabled===false?' (bypassed)':'')])])
    const tile=pattern(), target=layer('pattern'), shape=layer('effect')
    const index=effectIndex(), effect=effects()[index]
    const blocked=session.pending || session.revision!==context.revision()
    const unavailableTile=Boolean($('tile').value && !tile)
    const unavailableEffect=Boolean($('effect').value && !effect)
    $('patterns').hidden=$('section').value!=='patterns'
    $('effects').hidden=$('section').value!=='effects'
    $('review').hidden=session.revision===context.revision()
    $('save-pattern').textContent=tile?'Save tile settings':'Create pattern'
    $('save-pattern').disabled=blocked || unavailableTile || !tile && !session.members.length
    $('replace').disabled=blocked || !session.members.length
    $('place').disabled=blocked
    const count=tile ? context.bindings($('tile').value) : 0
    $('binding-count').textContent=tile ? count===1?'1 bound shape':count+' bound shapes' : ''
    $('delete').disabled=blocked || count>0
    dialog.querySelectorAll('[data-edit-pattern]').forEach(button=>button.hidden=!tile)
    $('bind').disabled=blocked || !tile || !target || context.locked(target)
    $('clear').disabled=blocked || !target?.pattern || context.locked(target)
    $('save-effect').textContent=effect?'Save effect':'Add effect'
    $('save-effect').disabled=blocked || unavailableEffect || !shape || context.locked(shape) || !effect && effects().length>=6
    $('toggle').textContent=effect?.enabled===false?'Enable effect':'Bypass effect'
    for (const name of ['toggle','earlier','later','remove-effect']) {
      $(name).disabled=blocked || !effect || context.locked(shape)
        || name==='earlier' && index===0 || name==='later' && index===effects().length-1
    }
    sourceDescription()
  }

  function error(message = '') {
    $('error').hidden=!message
    $('error').textContent=message
  }

  async function commit(change, message, complete) {
    if (!session || session.pending || session.revision!==context.revision()) return
    const active=session
    active.pending=true
    error()
    sync()
    try {
      if (await context.apply(change,active.revision,error) && session===active) {
        active.revision=context.revision()
        $('status').textContent=message
        sync()
        complete?.()
      }
    } catch (problem) { if (session===active) error(problem.message) }
    finally { active.pending=false; if (session===active) sync() }
  }

  function open(trigger, view) {
    if (!context.ready() || dialog.open) return
    const selection=context.selection()
    session={trigger,revision:context.revision(),members:context.picks(),pending:false}
    $('section').value=view==='effects'?'effects':'patterns'
    $('status').textContent=''
    error()
    sync()
    for (const kind of ['pattern','effect']) $(kind+'-layer').value=selection?.id ?? $(kind+'-layer').value
    const tile=selection?.pattern?.pattern
    $('tile').value=tile && Object.hasOwn(context.patterns(),tile)?tile:''
    $('effect').value=''
    patternDraft()
    bindingDraft()
    effectDraft()
    sync()
    dialog.showModal()
    context.focus($('section'))
  }

  $('close').addEventListener('click',()=>dialog.close())
  dialog.addEventListener('close',()=>{
    const active=session
    session=null
    if (active && !context.focus(active.trigger)) context.restoreFocus()
  })
  $('section').addEventListener('change',sync)
  $('tile').addEventListener('change',()=>{patternDraft();sync()})
  $('pattern-layer').addEventListener('change',()=>{bindingDraft();sync()})
  $('effect-layer').addEventListener('change',()=>{$('effect').value='';sync();effectDraft()})
  $('effect').addEventListener('change',()=>{effectDraft();sync()})
  form('effect').elements.kind.addEventListener('change',showEffectFields)
  $('review').addEventListener('click',()=>{
    if (!session) return
    session.revision=context.revision()
    session.reviewed=true
    error()
    $('status').textContent='Current revision reviewed. Typed settings and tile source selection are still here.'
    sync()
    context.focus($('section'))
  })
  form('pattern').addEventListener('submit',event=>{
    event.preventDefault()
    const edit=readFields(form('pattern'),['name','width','height','layout','offset'])
    const existing=$('tile').value, id=existing || context.uniquePattern(edit.name)
    commit({action:existing?'set_pattern':'create_pattern',id,...edit,...(!existing&&{members:session.members})},
      existing?'Tile settings saved.':'Pattern created.',()=>{$('tile').value=id;patternDraft()})
  })
  $('replace').addEventListener('click',()=>commit({action:'replace_pattern_art',id:$('tile').value,members:session.members},'Tile artwork replaced.'))
  $('place').addEventListener('click',()=>{
    const id=context.uniqueLayer('pattern-tile'), point=context.placeOrigin(pattern())
    commit({action:'place_pattern_art',pattern:$('tile').value,id,...point},'Editable tile placed.',()=>{
      context.placed(id)
      dialog.close()
    })
  })
  $('delete').addEventListener('click',()=>commit({action:'remove_pattern',id:$('tile').value},'Pattern removed.',patternDraft))
  form('binding').addEventListener('submit',event=>{
    event.preventDefault()
    const {x,y,sx,sy,rotation,shear}=readFields(form('binding'),['x','y','sx','sy','rotation','shear'])
    const radians=rotation*Math.PI/180, cos=Math.cos(radians), sin=Math.sin(radians)
    const transform=[sx*cos,sx*sin,shear*cos-sy*sin,shear*sin+sy*cos,x,y]
    commit({action:'bind_pattern',id:$('pattern-layer').value,pattern:$('tile').value,transform},'Pattern fill applied.')
  })
  $('clear').addEventListener('click',()=>commit({action:'clear_pattern',id:$('pattern-layer').value},'Solid fill restored.',bindingDraft))
  form('effect').addEventListener('submit',event=>{
    event.preventDefault()
    const index=effectIndex(), kind=form('effect').elements.kind.value
    const effect={kind,...readFields(form('effect'),Object.keys(defaults[kind]))}
    const position=index<0?effects().length:index
    commit({action:index<0?'add_effect':'set_effect',id:$('effect-layer').value,effect,...(index>=0&&{index})},
      'Live effect saved.',()=>{$('effect').value=String(position);effectDraft()})
  })
  $('toggle').addEventListener('click',()=>{
    const index=effectIndex(), enabled=effects()[index]?.enabled===false
    commit({action:'set_effect_enabled',id:$('effect-layer').value,index,enabled},enabled?'Effect enabled.':'Effect bypassed.')
  })
  for (const [name, delta] of [['earlier',-1],['later',1]]) $(name).addEventListener('click',()=>{
    const index=effectIndex(),to=index+delta
    commit({action:'move_effect',id:$('effect-layer').value,index,to},'Effect order updated.',()=>{$('effect').value=String(to);effectDraft()})
  })
  $('remove-effect').addEventListener('click',()=>commit({action:'remove_effect',id:$('effect-layer').value,index:effectIndex()},
    'Effect removed.',()=>{$('effect').value='';effectDraft()}))
  return {open,sync,leave(){if(dialog.open)dialog.close()}}
}

function drawPatternPaint(defs, binding, document, sources, artwork, place) {
  const tile = document.patterns?.[binding.pattern]
  const plan = document.draw_appearance?.tiles?.[binding.pattern]
  if (!tile || !plan) return
  let sourceId = sources.get(binding.pattern)
  if (!sourceId) {
    sourceId = 'studio-pattern-tile-'+defs.childElementCount
    const source=svgEl('g',{id:sourceId})
    for (const motif of tile.art) {
      const element=place(artwork(motif),motif.transform)
      element.removeAttribute('data-layer')
      source.append(element)
    }
    defs.append(source)
    sources.set(binding.pattern, sourceId)
  }
  const [width,height]=plan.period
  const id='studio-pattern-'+defs.childElementCount
  const pattern=svgEl('pattern',{id,patternUnits:'userSpaceOnUse',width,height,
    ...(binding.transform && {patternTransform:svgMatrix(binding.transform)})})
  for (const [x,y] of plan.copies) pattern.append(svgEl('use',{href:'#'+sourceId,x,y}))
  defs.append(pattern)
  return 'url(#'+id+')'
}

function drawLiveFilter(defs, effects, bounds, element) {
  if (!bounds || !effects?.some(effect=>effect.enabled!==false)) return element
  const id='studio-live-filter-'+defs.childElementCount
  const filter=svgEl('filter',{id,...bounds,filterUnits:'userSpaceOnUse','color-interpolation-filters':'sRGB'})
  let input='SourceGraphic'
  for (const [i,effect] of effects.filter(effect=>effect.enabled!==false).entries()) {
    const result='out'+i
    if (effect.kind==='gaussian-blur') filter.append(svgEl('feGaussianBlur',{in:input,stdDeviation:effect.radius/2,
      'color-interpolation-filters':effect.linear?'linearRGB':'sRGB',result}))
    else {
      filter.append(
        svgEl('feGaussianBlur',{in:i===0?'SourceAlpha':input,stdDeviation:effect.blur/2,result:'blur'+i}),
        svgEl('feOffset',{in:'blur'+i,dx:effect.x,dy:effect.y,result:'shadow'+i}),
        svgEl('feFlood',{'flood-color':effect.color,'flood-opacity':effect.opacity,result:'color'+i}),
        svgEl('feComposite',{in:'color'+i,in2:'shadow'+i,operator:'in',result:'paint'+i}),
      )
      const merge=svgEl('feMerge',{result})
      merge.append(svgEl('feMergeNode',{in:'paint'+i}),svgEl('feMergeNode',{in:input}))
      filter.append(merge)
    }
    input=result
  }
  defs.append(filter)
  const wrapper=svgEl('g',{filter:'url(#'+id+')'})
  wrapper.append(element)
  return wrapper
}
