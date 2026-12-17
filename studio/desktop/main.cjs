'use strict'

const {app, BrowserWindow, dialog, protocol, session} = require('electron')
const {spawn} = require('node:child_process')
const {stat} = require('node:fs/promises')
const path = require('node:path')
const {Bridge} = require('./stdio.cjs')

const origin = 'liris-studio://editor'
const editorProtocol = 'liris-studio:'
const requestHeaders = ['content-type', 'if-none-match', 'x-liris-filename', 'x-liris-axes', 'x-liris-sample']
const policy = [
  "default-src 'self'",
  "script-src 'self'",
  "style-src 'self' 'unsafe-inline'",
  "img-src 'self' data: blob:",
  "font-src 'self' data:",
  "media-src 'self' data: blob:",
  "worker-src 'self' blob:",
  "connect-src 'self'",
  "object-src 'none'",
  "frame-src 'none'",
  "frame-ancestors 'none'",
  "base-uri 'none'",
  "form-action 'self'",
].join('; ')

protocol.registerSchemesAsPrivileged([{
  scheme: 'liris-studio',
  privileges: {standard: true, secure: true, supportFetchAPI: true, corsEnabled: true, stream: true},
}])
app.commandLine.appendSwitch('disable-background-networking')
app.commandLine.appendSwitch('disable-component-update')
app.commandLine.appendSwitch('disable-sync')

function editorUrl(value) {
  try {
    const url = new URL(value)
    if (url.protocol === editorProtocol && url.host === 'editor' &&
        !url.username && !url.password && !url.pathname.startsWith('//') && !url.pathname.includes('\\')) return url
  } catch {}
  return null
}

function reply(status, error) {
  return new Response(JSON.stringify({error}), {status, headers: {
    'Content-Type': 'application/json',
    'Cache-Control': 'no-store',
    'Content-Security-Policy': policy,
  }})
}

async function sourceRequest(request, bridge) {
  const url = editorUrl(request.url)
  if (!url || url.hash || url.pathname.length + url.search.length > 4096) return reply(400, 'Invalid Studio URL')
  if (request.method !== 'GET' && request.method !== 'POST') return reply(405, 'Use GET or POST')
  const caller = request.headers.get('origin')
  if (caller !== null && caller !== origin) return reply(403, 'Open Studio in the packaged editor')
  const headers = [['origin', origin]]
  for (const name of requestHeaders) {
    const value = request.headers.get(name)
    if (value !== null) headers.push([name, value])
  }
  try {
    const result = await bridge.send({method:request.method, target:url.pathname+url.search, headers}, request)
    const responseHeaders = new Headers(result.headers)
    responseHeaders.set('Content-Security-Policy', policy)
    const body = [204, 205, 304].includes(result.status) ? null : result.data
    return new Response(body, {status:result.status, headers:responseHeaders})
  } catch (error) {
    if (error instanceof RangeError) return reply(413, 'Studio request exceeds the desktop byte limit')
    return reply(503, 'Local Studio engine could not answer')
  }
}

function parseArguments() {
  // Electron only adds an application path for a default-app launch.
  const values = process.argv.slice(process.defaultApp ? 2 : 1)
  const [project, ...options] = values
  if (project?.startsWith('-') || options.length % 2) throw Error('Expected a project path and option values.')
  const passed = new Map()
  for (let i = 0; i < options.length; i += 2) {
    const [key, value] = options.slice(i, i+2)
    if (!['--library', '--sync-root', '--title', '--org-socket', '--org-service-uid'].includes(key) || passed.has(key) || !value || value.startsWith('--')) {
      throw Error('Invalid or repeated Studio option.')
    }
    passed.set(key, ['--title', '--org-service-uid'].includes(key) ? value : path.resolve(value))
  }
  if (passed.has('--org-socket') !== passed.has('--org-service-uid')) {
    throw Error('Specify both --org-socket and --org-service-uid for organization access.')
  }
  if (passed.has('--org-socket') && process.platform !== 'linux') {
    throw Error('Organization access requires the Linux desktop editor.')
  }
  const uid = passed.get('--org-service-uid')
  if (uid !== undefined && (!/^\d+$/.test(uid) || Number(uid) > 0xFFFFFFFF)) {
    throw Error('Expected a numeric organization service UID.')
  }
  return {project:project && path.resolve(project), options:[...passed].flat()}
}

async function openProject() {
  const {project, options} = parseArguments()
  if (project) return [project, ...options]
  const input = await dialog.showOpenDialog({
    title: 'Open a local Liris project',
    properties: ['openFile'],
    filters: [{name:'Liris project', extensions:['json']}],
  })
  return input.canceled ? null : [input.filePaths[0], ...options]
}

async function activate() {
  const args = await openProject()
  if (!args) {
    app.quit()
    return
  }
  const executable = path.join(process.resourcesPath, 'engine', process.platform === 'win32' ? 'liris.exe' : 'liris')
  const bundled = await stat(executable).catch(() => null)
  if (!bundled?.isFile()) throw Error('The packaged Liris engine is missing.')
  const child = spawn(executable, ['studio', '--stdio', ...args], {
    stdio:['pipe','pipe','ignore'],
    shell:false,
    detached:process.platform !== 'win32',
    windowsHide:true,
  })
  const bridge = new Bridge(child)
  const localSession = session.fromPartition('liris-studio-editor', {cache:false})
  localSession.setPermissionRequestHandler((_contents, _permission, callback) => callback(false))
  localSession.setPermissionCheckHandler(() => false)
  localSession.setDevicePermissionHandler(() => false)
  localSession.webRequest.onBeforeRequest((details, callback) => {
    const embedded = /^(data|blob):/.test(details.url) &&
      ['image','media','font','other'].includes(details.resourceType)
    callback({cancel:!editorUrl(details.url) && !embedded})
  })
  localSession.on('will-download', (event, item) => {
    const target = item.getURL()
    if (!editorUrl(target) && !(target.startsWith('blob:') && editorUrl(target.slice(5)))) {
      event.preventDefault()
      return
    }
    const defaultPath = path.join(path.dirname(args[0]), path.basename(item.getFilename()))
    item.setSaveDialogOptions({title:'Save Studio export', defaultPath})
  })
  localSession.protocol.handle('liris-studio', request => sourceRequest(request, bridge))
  const window = new BrowserWindow({
    show:false,
    width:1280,
    height:900,
    title:'Liris Studio',
    webPreferences:{
      session:localSession,
      nodeIntegration:false,
      contextIsolation:true,
      sandbox:true,
      webSecurity:true,
      webviewTag:false,
      spellcheck:false,
      devTools:false,
    },
  })
  window.removeMenu()
  window.webContents.setWindowOpenHandler(() => ({action:'deny'}))
  window.webContents.on('will-navigate', (event, target) => {
    if (!editorUrl(target)) event.preventDefault()
  })
  window.webContents.on('will-redirect', (event, target) => {
    if (!editorUrl(target)) event.preventDefault()
  })
  window.webContents.on('before-input-event', (event, input) => {
    const shortcut = process.platform === 'darwin' ? input.meta : input.control
    if (input.type === 'keyDown' && shortcut && !input.alt && !input.shift && input.key.toLowerCase() === 'q') {
      event.preventDefault()
      app.quit()
    }
  })
  window.webContents.on('will-attach-webview', event => event.preventDefault())
  window.webContents.once('render-process-gone', () => {
    bridge.close()
    app.quit()
  })
  window.once('closed', () => bridge.close())
  app.once('before-quit', () => bridge.close())
  await window.loadURL(origin+'/')
  window.show()
}

app.on('window-all-closed', () => app.quit())
app.whenReady().then(activate).catch(error => {
  dialog.showErrorBox('Liris Studio', error.message)
  app.exit(1)
})
