const photoImportFields={exposure:['Exposure (EV)',-5,5,'any'],
  temperature:['White balance (K)',2000,50000,1],tint:['Tint',-150,150,'any']}

function photoImportChoicesMarkup() {
  return `<details id="photo-import-choices">
    <summary>Review duplicates or apply a recipe</summary>
    <fieldset id="photo-import-options">
      <label for="photo-import-duplicates">Matching sources</label>
      <select id="photo-import-duplicates">
        <option value="skip">Skip matches</option>
        <option value="keep">Keep as separate photos</option>
      </select>
      <p class="muted">Optional adjustments apply only to the new photos in this import.</p>
      <div class="photo-import-recipe">
        ${Object.entries(photoImportFields).map(([key,[label,min,max,step]])=>`<label for="photo-import-${key}">${label}
          <input id="photo-import-${key}" type="number" min="${min}" max="${max}" step="${step}"></label>`).join('')}
      </div>
      <button id="photo-import-review" type="button">Review photos</button>
    </fieldset>
    <p id="photo-import-status" role="status" hidden></p>
    <section id="photo-import-plan" aria-label="Photo import review" hidden>
      <ul id="photo-import-candidates"></ul>
      <button id="photo-import-commit" type="button" class="cta">Import reviewed photos</button>
    </section>
  </details>`
}

function setupPhotoImportChoices(context) {
  const panel=document.querySelector('#photo-import-choices')
  const get=key=>panel.querySelector('#photo-import-'+key)
  const status=get('status'), view=get('plan'), commit=get('commit')
  let draft, pending, review, message='', saving=false

  function discard() {
    pending?.abort()
    pending=undefined
    review=undefined
  }

  function sync() {
    const current=context.current()
    if(current?.draft!==draft) {
      draft=current?.draft
      discard()
      message=''
      panel.open=false
      get('duplicates').value='skip'
      for(const key of Object.keys(photoImportFields))get(key).value=''
    }
    if(!draft)return
    const stale=draft.revision!==current.revision
    if(stale||draft.raw&&!draft.consent)discard()
    get('options').disabled=stale||current.blocked||saving||Boolean(pending)
    view.hidden=!review
    commit.disabled=stale||current.blocked||saving||!review?.plan.can_apply
    status.textContent=stale?'Review the latest project revision before reviewing these photos.':message
    status.hidden=!status.textContent
  }

  function render(plan) {
    const ul=get('candidates')
    const rows=plan.candidates.map(candidate=>{
      const row=document.createElement('li')
      row.textContent=`${candidate.name} · ${candidate.id} · ${{
        import:'Import',skip_id_conflict:'Skip conflicting ID',skip_content_match:'Skip matching source'
      }[candidate.action]}`
      const matches=[]
      if(candidate.existing_content_ids.length)matches.push('Library: '+candidate.existing_content_ids.join(', '))
      if(candidate.earlier_content!==null)matches.push('Selected file '+(candidate.earlier_content+1))
      if(matches.length)row.append(' · '+matches.join(' · '))
      return row
    })
    ul.replaceChildren(...rows)
    message=plan.reason||`${plan.added.length} to import · ${rows.length-plan.added.length} to skip`
  }

  async function preview() {
    const current=context.current()
    if(!current||get('options').disabled)return
    const recipe={}
    for(const key of Object.keys(photoImportFields)) {
      const field=get(key)
      if(!field.reportValidity())return
      if(field.value!=='')recipe[key]=field.valueAsNumber
    }
    const controller=new AbortController()
    discard()
    pending=controller
    message='Reviewing photos…'
    sync()
    try {
      const change=await context.prepare(current.draft,get('duplicates').value,recipe)
      if(controller.signal.aborted)return
      const plan=await context.preview(change,current.revision,controller.signal)
      if(!controller.signal.aborted&&context.current()?.draft===current.draft&&context.current()?.revision===current.revision) {
        review={change,plan}
        render(plan)
      }
    } catch(error) {
      if(!controller.signal.aborted)message=error.message
    } finally {
      if(pending===controller)pending=undefined
      sync()
      if(review?.plan.can_apply)commit.focus()
    }
  }

  async function save() {
    const current=context.current()
    if(!current||commit.disabled||current.revision!==review?.plan.revision)return
    const {change,plan}=review
    saving=true
    sync()
    try {
      await context.apply({...change,if_batch:plan.batch_sha256},plan.revision,plan.added.length,
        error=>{message=error})
    } catch(error) {
      message=error.message
    } finally {
      saving=false
      sync()
    }
  }

  panel.addEventListener('input',()=>{discard();message='';sync()})
  get('review').addEventListener('click',preview)
  commit.addEventListener('click',save)
  return {sync}
}
