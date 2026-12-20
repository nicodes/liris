const PublicationPackageStudio=(()=>{
  const field=id=>document.querySelector('#publication-package-'+id)
  let hooks,session

  function markup() {
    return `<dialog id="publication-package-dialog" aria-labelledby="publication-package-title">
      <h2 id="publication-package-title">Package publication</h2>
      <p>The ZIP includes an editable copy of the saved layout and its artwork. Hidden layers, off-page artwork and parent-page content remain in the editable copy.</p>
      <fieldset>
        <legend>Package contents</legend>
        <label><input id="publication-package-proof" type="checkbox" checked> Include printable RGB proof</label>
        <label><input id="publication-package-fonts" type="checkbox"> I have permission to share the embedded custom fonts</label>
      </fieldset>
      <section id="publication-package-result" tabindex="-1" aria-labelledby="publication-package-result-title" hidden>
        <h3 id="publication-package-result-title">Package review</h3>
        <p id="publication-package-summary"></p>
        <ul id="publication-package-blockers"></ul>
        <ul id="publication-package-warnings"></ul>
        <details id="publication-package-inventory"><summary>Artwork and file inventory</summary>
          <ul id="publication-package-files"></ul>
        </details>
      </section>
      <p id="publication-package-status" role="status" aria-live="polite"></p>
      <div class="photo-library-actions">
        <button type="button" id="publication-package-preview">Review package</button>
        <button type="button" class="cta" id="publication-package-download" disabled>Download ZIP</button>
        <button type="button" id="publication-package-close">Close</button>
      </div>
    </dialog>`
  }

  function node(tag,text) {
    const el=document.createElement(tag)
    el.textContent=text
    return el
  }

  function show(report) {
    const files=report.artwork.length,uses=report.artwork_uses
    const fonts=report.fonts.length
    field('summary').textContent=`${report.pages} pages · ${files} distinct artwork files for ${uses} uses · ${fonts} embedded custom fonts.`
    field('blockers').replaceChildren(...report.blockers.map(text=>node('li',text)),
      ...report.missing_artwork.map(slot=>node('li',`Artwork ${slot.id} · ${slot.status}`)))
    field('warnings').replaceChildren(...report.warnings.map(text=>node('li',text)),
      node('li','Omitted: '+report.omits.join(', ')+'.'))
    const entry=name=>report.files.find(file=>file.name===name)
    const entries=['publication.json','proof.pdf'].filter(name=>entry(name)).map(name=>node('li',`${name} · ${entry(name).bytes} bytes`))
    entries.push(...report.artwork.map(item=>node('li',`${item.name} · ${item.width} × ${item.height} · ${item.uses.length} uses`)))
    entries.push(...report.fonts.map(font=>node('li',`${font.family} ${font.style} · embedded font · ${font.bytes} bytes`)))
    field('files').replaceChildren(...entries)
  }

  function sync() {
    if (!session) return
    const state=hooks.context()
    if (state.project!==session.project || !state.allowed) {
      field('dialog').close()
      return
    }
    const stale=session.review && session.revision!==state.revision
    if (stale) {
      session.review=undefined
      session.message='The publication changed. Review the package again.'
    }
    const blocked=Boolean(session.pending)
    for (const id of ['proof','fonts','preview']) field(id).disabled=blocked
    field('download').disabled=blocked || !session.review?.ready
    field('result').hidden=!session.review
    field('status').textContent=session.message
  }

  function payload(revision) {
    return {revision,options:{proof:field('proof').checked,acknowledge_fonts:field('fonts').checked}}
  }

  async function prepare(exporting) {
    const current=session,state=hooks.context()
    if (!current || current.pending || state.project!==current.project || !state.allowed) return
    if (exporting && (!current.review?.ready || state.revision!==current.revision)) return
    const controller=current.pending=new AbortController()
    const revision=current.revision=state.revision
    const args=payload(revision)
    if (exporting) args.plan=current.review.plan
    else current.review=undefined
    current.message=exporting?'Preparing ZIP download…':'Reviewing saved publication…'
    sync()
    const active=()=>session===current && !controller.signal.aborted && hooks.context().project===current.project
    try {
      const response=await fetch(current.project+(exporting?'/export-publication-package':'/preview-publication-package'),{
        method:'POST',signal:controller.signal,headers:{'Content-Type':'application/json'},body:JSON.stringify(args)
      })
      if (response.status===409) {
        if (active()) {
          current.review=undefined
          current.message='The publication changed. Review the package again.'
          await hooks.reload()
        }
        return
      }
      if (!response.ok) await hooks.json(response)
      if (!active()) return
      if (exporting) {
        const blob=await response.blob()
        if (blob.type!=='application/zip' || blob.size<22) throw Error('Studio did not return a complete ZIP.')
        if (!await hooks.current(revision,active)) {
          current.review=undefined
          current.message='The publication changed. Review the package again.'
          return
        }
        hooks.save(blob,'publication-package.zip')
        current.message='Publication package downloaded.'
      } else {
        const result=await response.json()
        if (!active() || result.revision!==revision || result.options.proof!==args.options.proof
          || result.options.acknowledge_fonts!==args.options.acknowledge_fonts) return
        current.review=result
        current.message=result.ready?'Package ready to download.':'Resolve the listed blockers before downloading.'
        show(result)
      }
    } catch(error) {
      if (active()) current.message=error.message
    } finally {
      if (active()) {
        current.pending=undefined
        sync()
        if (!exporting && current.review) field('result').focus()
        if (exporting) (field('download').disabled?field('preview'):field('download')).focus()
      }
    }
  }

  function setup(options) {
    hooks=options
    const dialog=field('dialog')
    for (const id of ['proof','fonts']) field(id).addEventListener('change',()=>{
      session.review=undefined
      session.message=''
      sync()
    })
    field('preview').addEventListener('click',()=>prepare(false))
    field('download').addEventListener('click',()=>prepare(true))
    field('close').addEventListener('click',()=>dialog.close())
    dialog.addEventListener('close',()=>{
      const opener=session?.opener
      session?.pending?.abort()
      session=undefined
      hooks.focus(opener) || hooks.focus(document.querySelector('[data-action="publication-package"]'))
    })
  }

  function open(opener) {
    const state=hooks.context()
    if (!state.allowed || !state.canOpen || session) return
    session={opener,project:state.project,revision:state.revision,message:''}
    field('proof').checked=true
    field('fonts').checked=false
    sync()
    field('dialog').showModal()
    field('preview').focus()
  }

  return {markup,setup,open,sync}
})()
