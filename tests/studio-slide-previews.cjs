const assert = require('node:assert/strict')
const fs = require('node:fs')
const test = require('node:test')
const vm = require('node:vm')

const source = fs.readFileSync(require.resolve('../studio/slide-previews.js'), 'utf8')
const image = (length=20) => new Response(new Uint8Array(length),{headers:{'Content-Type':'image/png'}})
const unavailable = () => new Response('{"error":"Studio is rendering another export. Try again."}',{status:503})
const context = fetch => vm.runInNewContext(source+'\nSlidePreviews', {
  AbortController, DOMException, Date, fetch, setTimeout, clearTimeout,
})
const signal = () => new AbortController().signal
const request = (preview,url,options) => preview.request(url,{signal:signal(),...options})
const delay = ms => new Promise(resolve=>setTimeout(resolve,ms))

test('deduplicates shared previews and favors the selected slide over queued thumbnails',async()=>{
  const calls = []
  let release, started
  const active = new Promise(resolve=>{started=resolve})
  const preview = context(async url=>{
    calls.push(url)
    if (url==='visible-thumb') {
      started()
      await new Promise(resolve=>{release=resolve})
    }
    return image()
  })
  const thumb = request(preview,'visible-thumb',{priority:0})
  await active
  const small = request(preview,'queued-thumb',{priority:0})
  const current = request(preview,'selected',{priority:1})
  const modal = request(preview,'selected',{priority:2})
  release()
  const [, , editor,dialog] = await Promise.all([thumb,small,current,modal])
  assert.equal(editor,dialog)
  assert.deepEqual(calls,['visible-thumb','selected','queued-thumb'])
})

test('discards abandoned requests, invalidates context, and bounds cached bytes and entries',async()=>{
  const calls = new Map()
  let release, active
  const started = new Promise(resolve=>{active=resolve})
  const preview = context(async url=>{
    calls.set(url,(calls.get(url)??0)+1)
    if (url==='obsolete') {
      active()
      await new Promise(resolve=>{release=resolve})
    }
    return image(url.startsWith('large')?5*1024*1024:20)
  })
  const obsolete = request(preview,'obsolete')
  await started
  const controller = new AbortController()
  const abandoned = request(preview,'abandoned',{signal:controller.signal})
  controller.abort()
  await assert.rejects(abandoned,{name:'AbortError'})
  preview.invalidate()
  await assert.rejects(obsolete,{name:'AbortError'})
  release()
  await request(preview,'large-one')
  await request(preview,'large-two')
  await request(preview,'large-one')
  assert.equal(calls.get('large-one'),2)
  assert(!calls.has('abandoned'))
  preview.invalidate()
  for (let index=0;index<25;index++) await request(preview,'small-'+index)
  await request(preview,'small-0')
  await request(preview,'small-24')
  assert.equal(calls.get('small-0'),2)
  assert.equal(calls.get('small-24'),1)
  preview.invalidate()
  await request(preview,'small-24')
  assert.equal(calls.get('small-24'),2)
})

test('retries busy responses finitely, never retries a stale revision, and permits explicit recovery',async()=>{
  const calls = new Map()
  let recover = false
  const preview = context(async url=>{
    const attempt = (calls.get(url)??0)+1
    calls.set(url,attempt)
    if (url==='stale') return new Response('{}',{status:409})
    if (url==='brief' && attempt<3 || url==='busy' && !recover) return unavailable()
    return image()
  })
  await request(preview,'brief')
  assert.equal(calls.get('brief'),3)
  await assert.rejects(request(preview,'stale'),/saved slide changed/)
  await assert.rejects(request(preview,'stale',{retry:true}),/saved slide changed/)
  assert.equal(calls.get('stale'),1)
  await assert.rejects(request(preview,'busy'),/render queue is busy/)
  await assert.rejects(request(preview,'busy'),/render queue is busy/)
  assert.equal(calls.get('busy'),7)
  recover = true
  await request(preview,'busy',{retry:true})
  assert.equal(calls.get('busy'),8)
})

test('cancels busy backoff when the deck changes',async()=>{
  let attempts = 0, started
  const active = new Promise(resolve=>{started=resolve})
  const preview = context(async url=>{
    if (url==='old') {attempts++;started();return unavailable()}
    return image()
  })
  const old = request(preview,'old')
  await active
  preview.invalidate()
  await assert.rejects(old,{name:'AbortError'})
  await request(preview,'new')
  await delay(180)
  assert.equal(attempts,1)
})
