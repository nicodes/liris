function sampleBrowserMarkup() {
  return `<dialog id="sample-browser" aria-labelledby="sample-browser-title">
    <header class="sample-browser-header">
      <h2 id="sample-browser-title">Audio samples</h2>
      <button type="button" id="sample-browser-close">Close</button>
    </header>
    <div class="sample-browser-sources" role="group" aria-label="Sample source">
      <button type="button" id="sample-browser-choose-folder">Choose folder…</button>
      <button type="button" id="sample-browser-choose-files">Choose files…</button>
      <span class="muted">WAV and Broadcast WAV</span>
      <input type="file" id="sample-browser-files" webkitdirectory multiple hidden>
      <input type="file" id="sample-browser-picks" multiple accept=".wav,.bwf,audio/wav" hidden>
    </div>
    <section class="sample-browser-results" aria-label="Browse samples">
      <div class="sample-browser-filters">
        <label>Search <input type="search" id="sample-browser-query" maxlength="120" placeholder="Sample name"></label>
        <label>Folder <select id="sample-browser-folder"></select></label>
        <label class="sample-browser-check"><input type="checkbox" id="sample-browser-only"> Favorites only</label>
      </div>
      <label>Samples <select id="sample-browser-items" size="6" aria-describedby="sample-browser-info"></select></label>
      <p id="sample-browser-info" role="status"></p>
      <div class="sample-browser-actions">
        <button type="button" id="sample-browser-player" disabled>Play sample</button>
        <button type="button" id="sample-browser-favorite" aria-pressed="false">Favorite</button>
        <button type="button" class="cta" id="sample-browser-place">Place at playhead</button>
      </div>
    </section>
    <fieldset class="sample-browser-sampler">
      <legend>Beat sampler</legend>
      <label>Instrument <select id="sample-browser-voice"></select></label>
      <label>Root MIDI note <input type="number" id="sample-browser-root" min="0" max="127" step="1" value="60"></label>
      <button type="button" id="sample-browser-load">Load into instrument</button>
    </fieldset>
    <footer class="sample-browser-footer">
      <div class="sample-browser-favorites" role="group" aria-label="Portable favorites">
        <button type="button" id="sample-browser-choose-import">Import favorites…</button>
        <input type="file" id="sample-browser-import" accept=".json,application/json" hidden>
        <button type="button" id="sample-browser-export">Export favorites</button>
      </div>
      <p id="sample-browser-status" role="status"></p>
      <button type="button" id="sample-browser-latest" hidden>Use latest project revision</button>
    </footer>
  </dialog>`
}

function setupSampleBrowser(context) {
  const get = name => document.querySelector('#sample-browser-'+name)
  const dialog = document.querySelector('#sample-browser')
  const selected = () => entries.get(get('items').value)
  const maxFiles=2048, maxFavorites=512, maxFile=16*1024*1024, maxFavoriteFile=128*1024
  const entries = new Map()
  let favorites = new Set(), active, player, audio, revision, working=false
  const report = message => { get('status').textContent=message }
  const audioName = path => /\.(wav|bwf)$/i.test(path)
  const relative = path => typeof path==='string' && new TextEncoder().encode(path).length<=1024
    && path.split('/').every(part=>part && part!=='.' && part!=='..' && !/[\\:\p{Cc}\p{Surrogate}]/u.test(part))

  function stop() {
    if (player) {
      player.onended=null
      player.stop()
      player.disconnect()
      player=null
    }
    get('player').textContent='Play sample'
  }
  function sync() {
    const item = selected()
    const stale = context.revision()!==revision
    get('favorite').disabled=!item
    get('player').disabled=!active||active!==item
    get('favorite').setAttribute('aria-pressed',String(favorites.has(get('items').value)))
    get('place').disabled=working||stale||!active||active!==item
    const root=get('root').valueAsNumber
    get('load').disabled=get('place').disabled||item?.size>4*1024*1024||!Number.isInteger(root)||root<0||root>127
    get('latest').hidden=!stale
    get('close').disabled=working
  }

  async function inspect(file) {
    if (!file.size||file.size>maxFile) throw Error('Choose a nonempty sample up to 16 MiB.')
    const view = new DataView(await file.arrayBuffer())
    const text = (offset, name) => offset+name.length<=view.byteLength
      && Array.from(name).every((value,index)=>view.getUint8(offset+index)===value.charCodeAt(0))
    if (!text(0,'RIFF')||!text(8,'WAVE')) throw Error('This file is not a WAV or Broadcast WAV sample.')
    let rate, channels, stride, size
    for (let offset=12;offset+8<=view.byteLength;) {
      const bytes=view.getUint32(offset+4,true), body=offset+8
      if (bytes>view.byteLength-body) throw Error('The WAV file has an incomplete chunk.')
      if (text(offset,'fmt ')&&bytes>=16) {
        rate=view.getUint32(body+4,true)
        channels=view.getUint16(body+2,true)
        stride=view.getUint16(body+12,true)
      }
      if (text(offset,'data')) size=bytes
      if (rate&&channels&&stride&&size) break
      offset=body+bytes+(bytes&1)
    }
    if (!rate||!channels||!stride||!size||size%stride) throw Error('The WAV file has incomplete sample data.')
    return `${channels} ${channels===1?'channel':'channels'} · ${rate} Hz · ${size/stride} frames · ${(size/stride/rate).toFixed(3)} s`
  }

  async function select() {
    stop()
    active=null
    const file=selected()
    get('info').textContent=file?'Reading sample…':''
    sync()
    if (!file) return
    try {
      const info=await inspect(file)
      if (!dialog.open||selected()!==file) return
      get('info').textContent=info
      active=file
    } catch(error) {
      if (dialog.open&&selected()===file) get('info').textContent=error.message
    } finally {
      sync()
    }
  }

  async function audition() {
    if (player) { stop(); return }
    const file=active, button=get('player')
    if (!file||button.disabled) return
    button.disabled=true
    try {
      audio??=new AudioContext()
      const context=audio
      await context.resume()
      const buffer=await context.decodeAudioData(await file.arrayBuffer())
      if (!dialog.open||active!==file||audio!==context) return
      const playback=context.createBufferSource()
      playback.buffer=buffer
      playback.connect(context.destination)
      playback.onended=()=>{
        playback.disconnect()
        if (player===playback) {
          player=null
          button.textContent='Play sample'
        }
      }
      playback.start()
      player=playback
      button.textContent='Stop sample'
    } catch(error) {
      if (dialog.open&&active===file) report(error.message)
    } finally {
      sync()
    }
  }

  function render() {
    const current=get('items').value, folder=get('folder').value, query=get('query').value.trim().toLowerCase()
    const visible=[...entries.keys()].filter(path=>(!folder||path.startsWith(folder+'/'))
      && path.toLowerCase().includes(query)&&(!get('only').checked||favorites.has(path))).slice(0,512)
    get('items').replaceChildren(...visible.map(path=>new Option(path,path)))
    if (visible.includes(current)) get('items').value=current
    if (active!==selected()) void select()
    else sync()
  }
  function choose(input) {
    entries.clear()
    const files=Array.from(input.files).slice(0,maxFiles)
    const paths=files.flatMap(file=>{
      const path=file.webkitRelativePath ? file.webkitRelativePath.split('/').slice(1).join('/') : file.name
      return relative(path)&&audioName(path) ? [[path,file]] : []
    }).sort((a,b)=>a[0].localeCompare(b[0],undefined,{sensitivity:'base'}))
    for (const [path,file] of paths) if (!entries.has(path)) entries.set(path,file)
    const folders = new Set()
    for (const path of entries.keys()) {
      const parts=path.split('/')
      for (let length=1;length<parts.length;length++) folders.add(parts.slice(0,length).join('/'))
    }
    get('folder').replaceChildren(new Option('All folders',''),...[...folders].sort().map(path=>new Option(path,path)))
    report(input.files.length>maxFiles?'Showing samples from the first 2,048 files.':entries.size?'':'No WAV or Broadcast WAV samples found.')
    input.value=''
    render()
  }

  async function apply(kind) {
    const file=active
    if (!file||working||!context.ready()) return
    if (context.revision()!==revision) {
      report('The project changed. Review its latest revision before placing.')
      sync()
      return
    }
    working=true
    sync()
    report('')
    try {
      const applied=kind==='place'
        ? await context.place(file,revision,report)
        : await context.instrument(file,revision,get('voice').value,get('root').valueAsNumber)
      if (applied) {
        revision=context.revision()
        report(kind==='place'?'Sample placed at the playhead.':'Sample loaded into the instrument.')
      }
    } catch(error) {
      report(error.message)
    } finally {
      working=false
      sync()
    }
  }

  get('voice').replaceChildren(...Object.entries(context.voices).map(([key,label])=>new Option(label,key)))
  get('voice').value='keys'
  for (const [button, input] of [['choose-folder','files'],['choose-files','picks'],['choose-import','import']]) {
    get(button).addEventListener('click',()=>get(input).click())
  }
  for (const name of ['files','picks']) get(name).addEventListener('change',event=>choose(event.currentTarget))
  for (const name of ['folder','query','only']) get(name).addEventListener('input',render)
  get('items').addEventListener('change',select)
  get('root').addEventListener('input',sync)
  get('favorite').addEventListener('click',()=>{
    const path=get('items').value
    if (!selected()) return
    if (favorites.has(path)) favorites.delete(path)
    else if (favorites.size<maxFavorites) favorites.add(path)
    else { report('The favorites list is full.'); return }
    render()
  })
  get('import').addEventListener('change',async event=>{
    const file=event.currentTarget.files[0]
    event.currentTarget.value=''
    if (!file) return
    try {
      if (file.size>maxFavoriteFile) throw Error('Favorites exceed 128 KiB.')
      const {favorites: names,...other}=JSON.parse(new TextDecoder('utf-8',{fatal:true,ignoreBOM:true}).decode(await file.arrayBuffer()))
      if (Object.keys(other).length||!Array.isArray(names)||names.length>maxFavorites
          || names.some(name=>!relative(name)||!audioName(name))) throw Error('Choose a portable sample favorites JSON file.')
      favorites=new Set(names)
      render()
      report('Favorites imported.')
    } catch(error) { report(error.message) }
  })
  get('export').addEventListener('click',()=>{
    const text=JSON.stringify({favorites:[...favorites].sort()},null,2)
    if (new TextEncoder().encode(text).length>maxFavoriteFile) { report('Favorites exceed 128 KiB.'); return }
    context.download(new Blob([text],{type:'application/json'}),'sample-favorites.json')
  })
  get('place').addEventListener('click',()=>apply('place'))
  get('load').addEventListener('click',()=>apply('load'))
  get('player').addEventListener('click',audition)
  get('latest').addEventListener('click',()=>{revision=context.revision();report('');sync()})
  get('close').addEventListener('click',()=>dialog.close())
  dialog.addEventListener('cancel',event=>{if (working)event.preventDefault()})
  dialog.addEventListener('close',()=>{
    stop()
    active=null
    if (audio) void audio.close()
    audio=null
    context.focus()
  })
  return ()=>{
    if (dialog.open||!context.ready()) return
    revision=context.revision()
    report('')
    dialog.showModal()
    render()
  }
}
