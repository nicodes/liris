'use strict'

const MAX_META = 32 * 1024
const MAX_BODY = 64 * 1024 * 1024
const MAX_REPLY = 128 * 1024 * 1024
const MAX_PENDING = 96
// Cold starts currently request more than one hundred deferred scripts.
const MAX_STATIC_PENDING = 192
const REQUEST_TIMEOUT_MS = 120_000
const BODY_TIMEOUT_MS = 10_000

function staticAsset(meta, request) {
  const bodyHeader = name => ['content-type', 'content-length', 'transfer-encoding'].includes(name.toLowerCase())
  return meta.method === 'GET' && request.method === 'GET' && request.body === null &&
    typeof meta.target === 'string' && /^\/[A-Za-z0-9_-]+\.(?:js|css)$/.test(meta.target) &&
    request.url === 'liris-studio://editor' + meta.target &&
    Array.isArray(meta.headers) &&
    meta.headers.every(header => Array.isArray(header) && typeof header[0] === 'string' && !bodyHeader(header[0])) &&
    request.headers && !['content-type', 'content-length', 'transfer-encoding'].some(name => request.headers.has(name))
}

async function requestBytes(request) {
  if (request.method === 'GET') {
    if (request.body) throw Error('GET requests cannot have a body')
    return Buffer.alloc(0)
  }
  if (!request.body) return Buffer.alloc(0)
  const reader = request.body.getReader()
  const chunks = []
  let size = 0
  let expired = false
  const deadline = setTimeout(() => {
    expired = true
    void reader.cancel().catch(() => {})
  },BODY_TIMEOUT_MS)
  try {
    for (;;) {
      const {done, value} = await reader.read()
      if (expired) throw Error('Studio request body timed out')
      if (done) break
      size += value.byteLength
      if (size > MAX_BODY) throw new RangeError('oversized Studio request')
      chunks.push(Buffer.from(value))
    }
    return Buffer.concat(chunks, size)
  } catch (error) {
    void reader.cancel().catch(() => {})
    throw error
  } finally {
    clearTimeout(deadline)
    reader.releaseLock()
  }
}

class Bridge {
  constructor(child) {
    this.child = child
    this.reading = child.stdout[Symbol.asyncIterator]()
    this.remaining = Buffer.alloc(0)
    this.queue = Promise.resolve()
    this.pending = 0
    this.staticPending = 0
    this.closed = false
    child.once('error', () => this.close())
    child.once('exit', () => this.close(false))
    child.stdin.on('error', () => this.close())
    child.stdout.on('error', () => this.close())
  }

  close(terminate = true) {
    if (this.closed) return
    this.closed = true
    this.child.stdin.destroy()
    this.child.stdout.destroy()
    if (!terminate || !this.child.pid) return
    try {
      if (process.platform === 'win32') this.child.kill()
      else process.kill(-this.child.pid, 'SIGTERM')
    } catch {}
  }

  async exact(size) {
    const bytes = Buffer.allocUnsafe(size)
    for (let written = 0; written < size;) {
      if (!this.remaining.length) {
        const {value, done} = await this.reading.next()
        if (done) throw Error('Studio engine closed the response stream')
        this.remaining = value
      }
      const count = Math.min(size-written,this.remaining.length)
      this.remaining.copy(bytes,written,0,count)
      this.remaining = this.remaining.subarray(count)
      written += count
    }
    return bytes
  }

  write(bytes) {
    return new Promise((resolve,reject) => {
      if (this.closed) return reject(Error('Studio engine is closed'))
      this.child.stdin.write(bytes,error => error ? reject(error) : resolve())
    })
  }

  async transaction(meta, request) {
    if (this.closed || request.signal.aborted) throw Error('Studio request is closed')
    const header = Buffer.from(JSON.stringify(meta))
    if (header.length > MAX_META) throw new RangeError('oversized Studio metadata')
    const body = await requestBytes(request)
    if (request.signal.aborted) throw Error('Studio request is closed')
    const prefix = Buffer.alloc(8)
    prefix.writeUInt32BE(header.length,0)
    prefix.writeUInt32BE(body.length,4)
    let timer
    try {
      const exchange = async () => {
        await this.write(prefix)
        await this.write(header)
        await this.write(body)
        const lengths = await this.exact(8)
        const metaSize = lengths.readUInt32BE(0)
        const dataSize = lengths.readUInt32BE(4)
        if (!metaSize || metaSize > MAX_META || dataSize > MAX_REPLY) throw Error('invalid Studio response frame')
        const result = JSON.parse((await this.exact(metaSize)).toString('utf8'))
        if (!Number.isInteger(result.status) || result.status < 200 || result.status > 599 || !Array.isArray(result.headers)) {
          throw Error('invalid Studio response metadata')
        }
        return {...result, data:await this.exact(dataSize)}
      }
      const timeout = new Promise((_,reject) => {
        timer = setTimeout(() => reject(Error('Studio engine timed out')),REQUEST_TIMEOUT_MS)
      })
      return await Promise.race([exchange(),timeout])
    } catch (error) {
      this.close()
      throw error
    } finally {
      clearTimeout(timer)
    }
  }

  send(meta, request) {
    const asset = staticAsset(meta, request)
    if (this.closed || (asset ? this.staticPending >= MAX_STATIC_PENDING : this.pending >= MAX_PENDING)) {
      return Promise.reject(Error('Studio engine is busy'))
    }
    if (asset) this.staticPending++
    else this.pending++
    const result = this.queue.then(() => this.transaction(meta,request))
    this.queue = result.catch(() => {})
    return result.finally(() => {
      if (asset) this.staticPending--
      else this.pending--
    })
  }
}

module.exports = {Bridge}
