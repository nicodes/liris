/* global $, jsonReply */
const VideoProxies = (() => {
  let context, busy, working
  const el = name => $('#video-proxy-' + name)

  function details() {
    return `<details id="video-proxy-details" hidden>
      <summary>Editing proxy</summary>
      <div class="video-recordings-actions">
        <button type="button" data-proxy-action="inspect">Inspect proxy</button>
        <button type="button" data-proxy-action="create">Create proxy</button>
        <button type="button" data-proxy-action="rebuild">Rebuild proxy</button>
        <button type="button" data-proxy-action="cancel" hidden>Cancel generation</button>
        <button type="button" data-proxy-action="remove">Remove proxy</button>
      </div>
      <p id="video-proxy-result" role="status"></p>
      <p id="video-proxy-error" role="alert" hidden></p>
      <progress id="video-proxy-progress" aria-label="Proxy generation progress" hidden></progress>
    </details>`
  }

  function controls() {
    const selected = Boolean(context?.id)
    const details = el('details')
    details.hidden = !selected
    for (const button of details.querySelectorAll('[data-proxy-action]')) {
      const cancel = button.dataset.proxyAction === 'cancel'
      if (cancel) button.hidden = !working || context?.key !== working.scope.key
      button.disabled = !selected || Boolean(busy) && !cancel
    }
  }

  function sync(prefix, revision, id) {
    const key = JSON.stringify([prefix, id])
    if (key !== context?.key) {
      el('result').textContent = ''
      el('error').hidden = true
      el('progress').hidden = true
    }
    context = {key, prefix, revision, id}
    controls()
  }

  async function request(scope, action) {
    const response = await fetch(`${scope.prefix}/recording-proxy?revision=${scope.revision}`, {
      method:'POST', headers:{'Content-Type':'application/json'},
      body:JSON.stringify({id:scope.id,action}),
    })
    return (await jsonReply(response)).result
  }

  function proxyName(proxy) {
    return `${proxy.width} × ${proxy.height} · ${(proxy.byte_length / 1024 / 1024).toFixed(1)} MiB`
  }

  function describe(data, action) {
    if (action === 'inspect') {
      const messages = {
        available:`Proxy available${data.cache.proxy ? ' · ' + proxyName(data.cache.proxy) : ''}`,
        missing:'No cached proxy.',
        stale:'Proxy metadata is stale.',
        invalid:data.cache.error || 'Cached proxy is invalid.',
      }
      const original = {
        present:'Original file present.', missing:'Original file missing.',
        changed_size:'Original size changed.', unsafe:'Original path is unavailable.',
        root_not_configured:'Media root is unconfigured.',
      }
      return `${messages[data.cache.status]} ${original[data.original]}`
    }
    if (action === 'remove') return data.removed ? 'Proxy removed.' : 'No cached proxy.'
    return `Proxy ready · ${proxyName(data.proxy)}`
  }

  async function poll(task) {
    if (working !== task || context?.key !== task.scope.key || task.reading) return
    task.reading = true
    try {
      const {progress} = await request(task.scope, 'progress')
      if (working !== task || context?.key !== task.scope.key || !progress) return
      const bar = el('progress')
      const labels = {
        verify_original:'Verifying original…', encode:'Encoding proxy…', verify_proxy:'Verifying proxy…',
      }
      bar.hidden = false
      if (progress.stage === 'encode' && progress.duration_us > 0) {
        bar.max = progress.duration_us
        bar.value = progress.position_us
        const percent = Math.floor(100 * progress.position_us / progress.duration_us)
        el('result').textContent = `Encoding proxy… ${percent}%`
      } else {
        bar.removeAttribute('value')
        el('result').textContent = labels[progress.stage]
      }
    } catch {
      // The active generation response reports its final result.
    } finally {
      task.reading = false
    }
  }

  async function activate(action) {
    const scope = context
    if (!scope?.id) return
    if (action === 'cancel') {
      if (!working) return
      try {
        const data = await request(working.scope, 'cancel')
        if (data.cancellation_requested && context?.key === scope.key) {
          el('result').textContent = 'Cancelling…'
        }
      } catch (error) {
        el('error').textContent = error.message
        el('error').hidden = false
      }
      return
    }
    if (busy) return
    busy = scope
    el('error').hidden = true
    el('result').textContent = action === 'inspect' ? 'Verifying cached proxy…' : 'Working…'
    let task
    if (action === 'create' || action === 'rebuild') {
      task = {scope, reading:false}
      working = task
      task.timer = window.setInterval(() => poll(task), 1000)
      el('progress').removeAttribute('value')
      el('progress').hidden = false
    }
    controls()
    try {
      const data = await request(scope, action)
      if (context?.key === scope.key) el('result').textContent = describe(data, action)
    } catch (error) {
      if (context?.key !== scope.key) return
      el('result').textContent = ''
      el('error').textContent = error.message
      el('error').hidden = false
    } finally {
      if (task) {
        window.clearInterval(task.timer)
        working = null
      }
      el('progress').hidden = true
      busy = null
      controls()
    }
  }

  function mount() {
    el('details').addEventListener('click', event => {
      const action = event.target.closest('[data-proxy-action]')?.dataset.proxyAction
      if (action) activate(action)
    })
  }

  return {details,mount,sync}
})()
