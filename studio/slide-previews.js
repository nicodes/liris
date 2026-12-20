const SlidePreviews = (() => {
  const backoff = [150, 300, 600, 1200, 1800, 2400]
  const cacheBytes = 8 * 1024 * 1024
  const cacheEntries = 24
  const pending = new Map()
  const cache = new Map()
  const watches = new WeakMap()
  let bytes = 0, running, timer, deferUntil = 0

  function forget(url) {
    bytes -= cache.get(url)?.blob?.size ?? 0
    cache.delete(url)
  }

  function remember(url, value) {
    forget(url)
    if (value.blob?.size > cacheBytes) return
    cache.set(url, value)
    bytes += value.blob?.size ?? 0
    while (bytes > cacheBytes || cache.size > cacheEntries) forget(cache.keys().next().value)
  }

  function finish(entry, value) {
    if (pending.get(entry.url) !== entry) return
    pending.delete(entry.url)
    if (entry.users.size) remember(entry.url,value)
    for (const user of entry.users) {
      user.signal.removeEventListener('abort',user.cancel)
      if (value.error) user.reject(value.error)
      else user.resolve(value.blob)
    }
    entry.users.clear()
  }

  async function render(entry) {
    try {
      const response = await fetch(entry.url,{signal:entry.controller.signal,cache:'no-store'})
      if (response.status===503 && entry.attempt<backoff.length) {
        await response.body?.cancel()
        if (!entry.controller.signal.aborted) deferUntil = Date.now() + backoff[entry.attempt++]
        return
      }
      if (!response.ok) {
        const data = await response.json().catch(()=>null)
        const message = response.status===409 ? 'The saved slide changed. Reload to see its preview.'
          : response.status===503 ? 'The render queue is busy. Try the slide preview again.'
          : data?.error || `Could not generate the slide preview (HTTP ${response.status}).`
        finish(entry,{error:Object.assign(new Error(message),{status:response.status})})
        return
      }
      const blob = await response.blob()
      if (!blob.size || blob.type.split(';')[0]!=='image/png') throw new Error('Studio did not return a slide preview.')
      finish(entry,{blob})
    } catch(error) {
      finish(entry,{error})
    } finally {
      running = undefined
      schedule()
    }
  }

  function schedule() {
    clearTimeout(timer)
    timer = undefined
    if (running || !pending.size) return
    timer = setTimeout(()=>{
      let selected, highest = -1
      for (const entry of pending.values()) {
        const priority = Math.max(...Array.from(entry.users,user=>user.priority))
        if (priority>highest) {selected=entry;highest=priority}
      }
      if (!selected) return
      running = selected
      render(selected)
    },Math.max(0,deferUntil-Date.now()))
  }

  function request(url, {signal,priority=1,retry=false}) {
    if (signal.aborted) return Promise.reject(signal.reason)
    const saved = cache.get(url)
    if (saved && (!saved.error || !retry || saved.error.status===409)) {
      remember(url,saved)
      return saved.error ? Promise.reject(saved.error) : Promise.resolve(saved.blob)
    }
    if (saved) forget(url)
    let entry = pending.get(url)
    if (!entry) {
      entry = {url,attempt:0,controller:new AbortController(),users:new Set()}
      pending.set(url,entry)
    }
    return new Promise((resolve,reject)=>{
      const user = {signal,priority,resolve,reject,cancel:()=>{
        entry.users.delete(user)
        reject(signal.reason)
        if (!entry.users.size && pending.get(url)===entry) {
          pending.delete(url)
          entry.controller.abort()
          schedule()
        }
      }}
      entry.users.add(user)
      signal.addEventListener('abort',user.cancel,{once:true})
      schedule()
    })
  }

  async function show(image, url, options) {
    const blob = await request(url,options)
    options.signal.throwIfAborted()
    const source = URL.createObjectURL(blob)
    const clear = () => {if (image.src===source) image.removeAttribute('src')}
    options.signal.addEventListener('abort',clear,{once:true})
    try {
      image.src = source
      await image.decode()
      options.signal.throwIfAborted()
    } finally {
      URL.revokeObjectURL(source)
      options.signal.removeEventListener('abort',clear)
    }
  }

  function watch(root, {thumbnails=false, retry=false, error} = {}) {
    const previous = watches.get(root)
    const jobs = new Map()
    function start(image) {
      if (jobs.has(image) || image.dataset.previewFinished) return
      const controller = new AbortController()
      jobs.set(image,controller)
      show(image,image.dataset.slidePreview,{signal:controller.signal,priority:thumbnails?0:1,retry})
        .then(()=>{if (!controller.signal.aborted) image.dataset.previewFinished='ready'})
        .catch(failure=>{
          if (controller.signal.aborted || failure.name==='AbortError') return
          image.dataset.previewFinished='error'
          error?.(failure)
        })
        .finally(()=>{if (jobs.get(image)===controller) jobs.delete(image)})
    }
    function stop(image) {
      jobs.get(image)?.abort()
      jobs.delete(image)
    }
    const observer = thumbnails ? new IntersectionObserver(entries=>{
      for (const {target,isIntersecting} of entries) {
        if (isIntersecting) start(target)
        else stop(target)
      }
    },{root}) : null
    for (const image of root.querySelectorAll('img[data-slide-preview]')) {
      if (observer) observer.observe(image)
      else start(image)
    }
    watches.set(root,()=>{
      observer?.disconnect()
      for (const image of jobs.keys()) stop(image)
    })
    previous?.()
  }

  function stop(root) {
    watches.get(root)?.()
    watches.delete(root)
  }

  function invalidate() {
    for (const entry of pending.values()) {
      for (const user of entry.users) {
        user.signal.removeEventListener('abort',user.cancel)
        user.reject(new DOMException('Slide preview context changed','AbortError'))
      }
      entry.users.clear()
      entry.controller.abort()
    }
    pending.clear()
    cache.clear()
    bytes = 0
    deferUntil = 0
    schedule()
  }

  return {request,show,watch,stop,invalidate}
})()
