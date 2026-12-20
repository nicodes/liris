'use strict'

const assert = require('node:assert/strict')
const {EventEmitter} = require('node:events')
const {PassThrough} = require('node:stream')
const {test} = require('node:test')
const {existsSync} = require('node:fs')
const path = require('node:path')

// The smoke harness copies this test beside the packaged bridge.
const {Bridge} = require(existsSync(path.join(__dirname,'stdio.cjs'))
  ? './stdio.cjs' : '../../studio/desktop/stdio.cjs')

const origin = 'liris-studio://editor'
const busy = /Studio engine is busy/

function engine() {
  const child = new EventEmitter()
  child.stdin = new PassThrough()
  child.stdout = new PassThrough()
  const requests = []
  let buffer = Buffer.alloc(0)
  let responding = false
  const respond = (status = 200) => {
    const header = Buffer.from(JSON.stringify({status,headers:[]}))
    const prefix = Buffer.alloc(8)
    prefix.writeUInt32BE(header.length)
    child.stdout.write(Buffer.concat([prefix,header]))
  }
  child.stdin.on('data',chunk => {
    buffer = Buffer.concat([buffer,chunk])
    while (buffer.length >= 8) {
      const metadataSize = buffer.readUInt32BE(0)
      const bodySize = buffer.readUInt32BE(4)
      const stop = 8 + metadataSize + bodySize
      if (buffer.length < stop) break
      const meta = JSON.parse(buffer.subarray(8,8 + metadataSize))
      requests.push({meta,bodySize})
      buffer = buffer.subarray(stop)
      child.emit('request')
      if (responding) respond(meta.target === '/missing.js' ? 404 : 200)
    }
  })
  const first = new Promise(resolve => child.once('request',resolve))
  return {child,requests,first,
    drain() {
      assert.equal(requests.length,1)
      respond()
      responding = true
    },
  }
}

function send(bridge,target,options = {},metadata = {}) {
  const request = new Request(origin + target,options)
  return bridge.send({method:request.method,target,headers:[['origin',origin]],...metadata},request)
}

test('cold static burst has its own finite reserve and preserves one FIFO',async () => {
  const transport = engine()
  const bridge = new Bridge(transport.child)
  try {
    const tickets = []
    const order = []
    const add = (target,options,metadata) => {
      order.push(target)
      tickets.push(send(bridge,target,options,metadata))
    }
    add('/state/0')
    for (let index = 0; index < 101; index++) add(`/startup-${index}.js`)
    for (let index = 1; index < 96; index++) add(`/state/${index}`)
    for (let index = 101; index < 191; index++) add(`/startup-${index}.js`)
    add('/style.css')
    assert.equal(bridge.pending,96)
    assert.equal(bridge.staticPending,192)
    await transport.first
    assert.deepEqual(transport.requests.map(row=>row.meta.target),['/state/0'])
    await assert.rejects(send(bridge,'/late.js'),busy)
    await assert.rejects(send(bridge,'/late'),busy)
    transport.drain()
    const results = await Promise.all(tickets)
    assert.equal(results.length,288)
    assert(results.every(response=>response.status === 200))
    assert(transport.requests.every(row=>row.bodySize === 0))
    assert.deepEqual(transport.requests.map(row=>row.meta.target),order)
    assert.equal(bridge.pending,0)
    assert.equal(bridge.staticPending,0)
  } finally {
    bridge.close(false)
  }
})

test('only simple bodyless script and style GETs can use the static reserve',async () => {
  const transport = engine()
  const bridge = new Bridge(transport.child)
  try {
    const api = Array.from({length:96},(_,index)=>send(bridge,`/state?index=${index}`))
    const malformed = [
      ['/theme.js?v=1'],
      ['/theme.js?'],
      ['/theme.js#frag'],
      ['/nested/theme.js'],
      ['/nested/../theme.js'],
      ['/%2e%2e/theme.js'],
      ['/%74heme.js'],
      ['/theme.png'],
      ['/theme.css\n'],
      ['/theme.js',{method:'POST',body:'payload'}],
      ['/theme.js',{method:'POST'},{method:'GET'}],
      ['/theme.js',{}, {method:'POST'}],
      ['/theme.js',{headers:{'Content-Length':'0'}}],
      ['/theme.js',{}, {headers:[['Transfer-Encoding','chunked']]}],
      ['/theme.js',{}, {headers:[['Content-Type','application/octet-stream']]}],
      ['/wrong.css',{}, {target:'/theme.js'}],
    ]
    for (const args of malformed) await assert.rejects(send(bridge,...args),busy)
    const fakeGet = {
      method:'GET', url:origin+'/theme.js', body:new ReadableStream(),
      headers:new Headers(), signal:new AbortController().signal,
    }
    await assert.rejects(bridge.send({method:'GET',target:'/theme.js',headers:[]},fakeGet),busy)

    const controller = new AbortController()
    const aborted = assert.rejects(send(bridge,'/aborted.js',{signal:controller.signal}),/request is closed/)
    controller.abort()
    // A queued abort retains its bounded reservation until the queue reaches it.
    assert.equal(bridge.staticPending,1)
    const missing = send(bridge,'/missing.js')
    const sheet = send(bridge,'/theme.css')
    await transport.first
    transport.drain()
    await Promise.all([...api,aborted])
    assert.equal((await missing).status,404)
    assert.equal((await sheet).status,200)
    assert.equal(bridge.pending,0)
    assert.equal(bridge.staticPending,0)
    assert(!transport.requests.some(row=>row.meta.target==='/aborted.js'))
    assert.equal((await send(bridge,'/after.js')).status,200)
    assert.equal(bridge.staticPending,0)
  } finally {
    bridge.close(false)
  }
})

test('invalid engine framing releases both classes including queued requests',async () => {
  const transport = engine()
  const bridge = new Bridge(transport.child)
  try {
    const invalid = assert.rejects(send(bridge,'/app.js'),/invalid Studio response frame/)
    const queued = assert.rejects(send(bridge,'/state'),/request is closed/)
    await transport.first
    transport.child.stdout.write(Buffer.alloc(8))
    await Promise.all([invalid,queued])
    assert.equal(bridge.closed,true)
    assert.equal(bridge.pending,0)
    assert.equal(bridge.staticPending,0)
    assert.deepEqual(transport.requests.map(row=>row.meta.target),['/app.js'])
  } finally {
    bridge.close(false)
  }
})
