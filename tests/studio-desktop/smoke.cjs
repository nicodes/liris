'use strict'

// Loaded only from an instrumented copy of the packaged app.
const {app, dialog} = require('electron')
const assert = require('node:assert/strict')
const fs = require('node:fs/promises')
const {spawnSync} = require('node:child_process')
const path = require('node:path')
const {createHash} = require('node:crypto')
const {setTimeout: delay} = require('node:timers/promises')

const run = process.env.LIRIS_DESKTOP_SMOKE_RUN
const round = process.env.LIRIS_DESKTOP_SMOKE_ROUND
if (!run || !['edit', 'reopen'].includes(round)) throw new Error('Missing desktop smoke fixture')
// Hosted Xvfb has no hardware compositor. Use software rendering only in
// its instrumented copy and still require every screenshot and sandbox check.
if (process.platform === 'linux' && process.env.GITHUB_ACTIONS === 'true') {
  app.disableHardwareAcceleration()
}
const project = path.join(run, 'project.json')
const engine = path.join(process.resourcesPath, 'engine', process.platform === 'win32' ? 'liris.exe' : 'liris')
const report = path.join(run, round+'.json')
const guiSvg = path.join(run, 'studio.svg')
const expectedSvg = path.join(run, 'cli.svg')
app.setPath('userData', path.join(run, 'profile'))
app.setPath('sessionData', path.join(run, 'profile'))

// A modal startup error would otherwise wait for a human on the runner.
dialog.showErrorBox = (title, message) => {
  console.error(title, message)
  app.exit(1)
}

function command(file, args, accepted = [0]) {
  const result = spawnSync(file, args, {
    cwd:run,
    encoding:'utf8',
    timeout:file === 'powershell.exe' ? 60_000 : 15_000,
    maxBuffer:2*1024*1024,
    windowsHide:true,
    shell:false,
  })
  if (result.error) throw result.error
  if (!accepted.includes(result.status)) {
    throw new Error(`${file} exited with ${result.status}: ${result.stderr.trim()}`)
  }
  return result.stdout
}

function descendants(rows, roots) {
  const found = new Set(roots)
  for (let changed = true; changed;) {
    changed = false
    for (const [pid, parent] of rows) {
      if (found.has(parent) && !found.has(pid)) {
        found.add(pid)
        changed = true
      }
    }
  }
  return [...found]
}

function noListeners() {
  const known = [process.pid, ...app.getAppMetrics().map(entry => entry.pid)]
  if (process.platform === 'win32') {
    // One PowerShell startup per observation. Fail on either missing result,
    // including a failed listener query on a machine with no open sockets.
    const script = [
      "$ErrorActionPreference = 'Stop'",
      '$processes = @(Get-CimInstance Win32_Process -Property ProcessId,ParentProcessId | Select-Object ProcessId,ParentProcessId)',
      "$listeners = @(Get-NetTCPConnection | Where-Object { $_.State -eq 'Listen' } | Select-Object -ExpandProperty OwningProcess)",
      'ConvertTo-Json -InputObject @{processes=$processes; listeners=$listeners} -Compress -Depth 3',
    ].join('\n')
    const snapshot = JSON.parse(command('powershell.exe', ['-NoProfile','-NonInteractive','-Command',script]))
    const rows = snapshot.processes.map(row => [row.ProcessId,row.ParentProcessId])
    assert(rows.some(([pid]) => pid === process.pid), 'process list includes the editor')
    const pids = new Set(descendants(rows,known))
    const sockets = snapshot.listeners.filter(pid => pids.has(pid))
    assert.deepEqual(sockets,[], 'packaged editor has no TCP listener')
  } else {
    const rows = command('ps',['-axo','pid=,ppid=']).trim().split('\n')
      .map(row => row.trim().split(/\s+/).map(Number))
    const pids = descendants(rows,known)
    if (process.platform === 'darwin') {
      const sockets = command('lsof',['-nP','-a','-p',pids.join(','),'-iTCP','-sTCP:LISTEN'],[0,1])
      assert.equal(sockets.trim(),'','packaged editor has no TCP listener')
    } else {
      const lines = command('ss',['-H','-ltnp']).split('\n')
      const own = new Set(pids)
      const listeners = lines.filter(line => [...line.matchAll(/\bpid=(\d+)\b/g)]
        .some(match => own.has(Number(match[1]))))
      assert.deepEqual(listeners,[],'packaged editor has no TCP listener')
    }
  }
  return 'none'
}

async function until(label, inspect) {
  const deadline = Date.now()+20_000
  let diagnostic=''
  while (Date.now()<deadline) {
    try {
      const result = await inspect()
      if (result) return result
    } catch (error) {
      diagnostic = error.message
    }
    await delay(90)
  }
  throw new Error(`Timed out waiting for ${label}${diagnostic ? ': '+diagnostic : ''}`)
}

function evaluate(contents, fn, argument) {
  return contents.executeJavaScript(`(${fn})(${JSON.stringify(argument ?? null)})`)
}

function state(contents) {
  return evaluate(contents, async () => {
    const reply = await fetch('/state',{cache:'no-store'})
    if (!reply.ok) throw new Error('state request failed')
    return reply.json()
  })
}

async function click(window, selector) {
  const coordinates = await until(selector, () => evaluate(window.webContents, target => {
    const element = [...document.querySelectorAll(target)].find(node => {
      const rect=node.getBoundingClientRect()
      return rect.width && rect.height
    })
    if (!element) return null
    element.scrollIntoView({block:'nearest'})
    const bounds=element.getBoundingClientRect()
    return {x:Math.round(bounds.x+bounds.width/2),y:Math.round(bounds.y+bounds.height/2)}
  }, selector))
  window.focus()
  window.webContents.focus()
  window.webContents.sendInputEvent({type:'mouseDown',button:'left',clickCount:1,...coordinates})
  window.webContents.sendInputEvent({type:'mouseUp',button:'left',clickCount:1,...coordinates})
}

function key(window, keyCode) {
  window.focus()
  window.webContents.focus()
  const modifiers = [process.platform === 'darwin' ? 'meta' : 'control']
  window.webContents.sendInputEvent({type:'keyDown',keyCode,modifiers})
  window.webContents.sendInputEvent({type:'keyUp',keyCode,modifiers})
}

async function editorReady(window, expectedCount) {
  const contents = window.webContents
  const title = await until('visible Studio editor', () => (
    window.isVisible() && contents.getTitle().includes('Liris Draw') && contents.getTitle()
  ))
  assert.match(contents.getURL(), /^liris-studio:\/\/editor\//)
  const prefs = contents.getLastWebPreferences()
  assert.equal(prefs.sandbox, true)
  assert.equal(prefs.contextIsolation, true)
  assert.equal(prefs.nodeIntegration, false)
  assert.equal(prefs.webSecurity, true)
  assert.equal(prefs.webviewTag, false)
  const runtime = await evaluate(contents, () => ({
    secure:window.isSecureContext,
    require:typeof globalThis.require,
    process:typeof globalThis.process,
    sprite:!!document.querySelector('symbol#liris-studio-icon-layers'),
  }))
  assert.deepEqual(runtime,{secure:true,require:'undefined',process:'undefined',sprite:true})
  const stateWhenReady = await until('saved project state', async () => {
    const value = await state(contents)
    return value.layers?.length === expectedCount && value
  })
  return {title,state:stateWhenReady}
}

async function screenshot(contents, filename) {
  // A visible window can still be waiting for its first compositor frame.
  const image = await until('painted '+filename, async () => {
    const frame = await contents.capturePage()
    return !frame.isEmpty() && frame
  })
  await fs.writeFile(path.join(run,filename),image.toPNG())
}

function waitDownload(contents) {
  return new Promise((resolve,reject) => {
    contents.session.once('will-download', (_event,item,owner) => {
      if (owner?.id !== contents.id || !item.getURL().startsWith('liris-studio://editor/')) {
        reject(new Error('unexpected download owner or origin'))
        item.cancel()
        return
      }
      item.setSavePath(guiSvg)
      item.once('done', (_done,outcome) => {
        if (outcome === 'completed') resolve()
        else reject(new Error(`Studio download ${outcome}`))
      })
    })
  })
}

async function edit(window) {
  const contents = window.webContents
  const ready = await editorReady(window, 1)
  assert.equal(ready.state.layers[0].id,'sample')
  const startup = noListeners()
  await click(window,'[data-action="select:sample"]')
  await until('saved selection', async () => (await state(contents)).selection === 'sample')
  await screenshot(contents,'selected.png')
  key(window,'D')
  await until('duplicated layer', async () => (await state(contents)).layers.length === 2)
  await until('duplicated layer shown in the renderer', () => evaluate(contents, () =>
    !!document.querySelector('[data-action="select:sample-copy-1"]')))
  await click(window,'[data-action="undo"]:not(:disabled)')
  await until('Undo restored one layer', async () => (await state(contents)).layers.length === 1)
  await until('Undo refreshed the renderer', () => evaluate(contents, () =>
    !document.querySelector('[data-action="select:sample-copy-1"]')))
  await click(window,'[data-action="redo"]:not(:disabled)')
  const beforeCli = await until('Redo restored two layers', async () => {
    const value=await state(contents)
    return value.layers.length === 2 && value
  })
  command(engine,['draw','create',project,'ellipse','external','--x','365','--y','150','--width','125','--height','90','--fill','#32a86f'])
  await until('CLI layer visible in the open renderer', () => evaluate(contents, () =>
    !!document.querySelector('[data-action="select:external"]')))
  const stale = await evaluate(contents, async revision => {
    const response = await fetch('/undo',{
      method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({revision}),
    })
    return response.status
  }, beforeCli.revision)
  assert.equal(stale,409,'stale editor request rejected after the CLI edit')
  const saved = await state(contents)
  assert.equal(saved.layers.length,3)
  assert(saved.layers.some(layer => layer.id === 'external'))
  const download = waitDownload(contents)
  await click(window,'a[data-board-export][aria-label="Export SVG"]')
  await download
  command(engine,['draw','export',project,expectedSvg,'--if-revision',String(saved.revision)])
  const bytes = await fs.readFile(guiSvg)
  assert.deepEqual(bytes,await fs.readFile(expectedSvg),'GUI and CLI SVG bytes match')
  await screenshot(contents,'after-cli.png')
  return {title:ready.title,revision:saved.revision,selected:true,undoRedo:true,cliEditVisible:true,stale,
    bytes:bytes.length,sha256:createHash('sha256').update(bytes).digest('hex'),listeners:[startup,noListeners()]}
}

async function reopen(window) {
  const ready = await editorReady(window,3)
  const previous = JSON.parse(await fs.readFile(path.join(run,'edit.json'),'utf8'))
  assert.equal(ready.state.revision,previous.revision)
  assert(ready.state.layers.some(layer => layer.id === 'external'))
  await screenshot(window.webContents,'reopened.png')
  return {title:ready.title,revision:ready.state.revision,reopened:true,listeners:[noListeners()]}
}

let knownWindow
const watchdog = setTimeout(() => {
  console.error('Desktop smoke renderer did not finish in time')
  if (knownWindow && !knownWindow.isDestroyed()) knownWindow.destroy()
  app.exit(1)
}, process.platform === 'win32' ? 165_000 : 55_000)

app.once('browser-window-created', (_event,window) => {
  knownWindow = window
  const validate = round === 'edit' ? edit : reopen
  void validate(window).then(async result => {
    await fs.writeFile(report,JSON.stringify(result,null,2)+'\n')
    clearTimeout(watchdog)
    window.close()
  }).catch(async error => {
    console.error(error.stack)
    if (!window.isDestroyed()) {
      await screenshot(window.webContents,'failure-'+round+'.png').catch(() => {})
      window.destroy()
    }
    clearTimeout(watchdog)
    app.exit(1)
  })
})

app.on('before-quit', () => {
  if (knownWindow?.isDestroyed()) clearTimeout(watchdog)
})

require('./main.cjs')
