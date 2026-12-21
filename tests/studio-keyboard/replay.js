async page => {
  const check = (ok, step) => { if (!ok) throw Error(step) }
  const cdp = await page.context().newCDPSession(page)
  const axTree = async () => (await cdp.send('Accessibility.getFullAXTree')).nodes.filter(node => !node.ignored)
  const assertLive = async (role, live, content) => {
    const tree = await axTree()
    const byId = new Map(tree.map(node => [node.nodeId, node]))
    const isMessage = node => (node.childIds ?? []).some(id => {
      const child = byId.get(id)
      return child && (child.name?.value?.includes(content) || isMessage(child))
    })
    check(tree.some(node => node.role?.value === role && isMessage(node) &&
      node.properties?.some(property => property.name === 'live' && property.value.value === live)), role + ' exposes ' + content)
  }
  const stateUrl = new URL('/state', page.url()).href
  const state = async () => (await page.request.get(stateUrl)).json()
  const focus = selector => page.evaluate(css => document.activeElement.matches(css), selector)
  const key = value => page.keyboard.press(value)
  const enter = () => key('Enter')
  const tab = async selector => {
    for (let i = 0; i < 160; i++) {
      if (await focus(selector)) return
      await key('Tab')
    }
    throw Error('Tab could not reach ' + selector + ' from ' + await page.evaluate(() => document.activeElement.outerHTML.slice(0, 150)))
  }
  const showFocus = async (label) => {
    const result = await page.evaluate(() => {
      const el = document.activeElement
      const rect = el.getBoundingClientRect()
      const x = (rect.left + rect.right) / 2
      const y = (rect.top + rect.bottom) / 2
      const hit = document.elementFromPoint(x, y)
      return {
        visible: x > 0 && x < innerWidth && y > 0 && y < innerHeight &&
          hit && (el === hit || el.contains(hit)),
        element: el.outerHTML.slice(0, 130), rect: rect.toJSON(),
      }
    })
    check(result.visible, label + ' focused control was clipped or covered ' + JSON.stringify(result))
  }
  const observe = async revision => {
    await page.waitForFunction(expected => document.querySelector('#studio-revision').textContent === 'Revision ' + expected, revision, {timeout: 7000})
    return state()
  }
  const edit = async (field, value, submit) => {
    await tab(field)
    await showFocus(field)
    await key('Control+a')
    await page.keyboard.type(String(value))
    if (submit) await tab(submit)
    return submit ? enter() : key('Control+s')
  }
  const field = (form, name) => form + ' [name="' + name + '"]'
  const submit = form => form + ' button[type="submit"]'
  const download = async (filename, trigger, confirm) => {
    await tab(trigger)
    await showFocus(filename + ' opener')
    if (confirm) {
      await enter()
      await tab(confirm)
      await showFocus(filename + ' download')
    }
    const pending = page.waitForEvent('download', {timeout: 15000})
    await enter()
    const result = await pending.catch(async error => {
      await page.screenshot({path: filename + '.failed.png'})
      throw new Error(filename + ': ' + error.message + ' ' + await page.evaluate(() =>
        [...document.querySelectorAll('[role="alert"], [role="status"]')]
          .filter(node => node.getClientRects().length && node.textContent.trim())
          .map(node => node.id + '=' + node.textContent.trim()).join(' / ')))
    })
    check(result.suggestedFilename().endsWith('.' + filename.split('.').at(-1)), filename + ' returned ' + result.suggestedFilename())
    await result.saveAs(filename)
    if (await page.locator('[popover]:popover-open').count()) await key('Escape')
  }
  const designs = {
    canvas: {form: '[data-board-form]', field: 'name', value: w => 'Keyboard board ' + w, read: d => d.artboards[0].name, export: ['svg', '.export-actions > [data-board-export]']},
    draw: {form: '[data-layer-geometry]', field: 'x', value: w => w / 10, read: d => d.layers[0].x, export: ['svg', '.export-actions > [data-board-export]']},
    photo: {form: '[data-layer-geometry]', field: 'width', value: w => w / 10 + 40, read: d => d.layers[0].width, export: ['svg', '#png-settings', '#photo-export-svg']},
    video: {form: '[data-video-settings]', field: 'frames', value: w => w / 10 + 60, read: d => d.timeline.frames, export: ['png', '#video-export', '#png-download']},
    audio: {form: '[data-audio-edit="gain"]', field: 'gain_db', value: w => w / 320, read: d => d.audio.clips[0].gain_db, export: ['wav', '#audio-bounce', '#audio-bounce-download']},
    sculpt: {form: '#sculpt-transform', field: 'x', value: w => w / 10, read: d => d.sculpt.transform.x, export: ['obj', '#sculpt-model-settings', '#sculpt-export']},
    docs: {value: w => 'Keyboard document ' + w, read: d => d.docs.paragraphs[0].text, export: ['txt', '#docs-export', '[data-action="docs-download:txt"]']},
  }
  const origin = new URL(page.url()).origin
  // Keep the project menu usable at both edges of the single-row header.
  for (const width of [601, 641, 761, 856, 921, 1121, 1201]) {
    await page.setViewportSize({width, height: 840})
    await page.goto(origin + '/#workspace=draw')
    await page.locator('#editor[data-workspace="draw"] .progress').waitFor()
    await page.evaluate(() => document.fonts.ready)
    const project = page.locator('.bar .project-name')
    const finder = page.getByRole('button', {name: 'Find command', exact: true})
    const nameBox = await project.boundingBox()
    const findBox = await finder.boundingBox()
    check(nameBox.width >= 35 && nameBox.x + nameBox.width <= findBox.x + 1, width + ' project name beside finder')
    await project.focus()
    await showFocus(width + ' project menu')
    await enter()
    await page.locator('#project-menu').waitFor()
    await key('Escape')
    await finder.focus()
    await showFocus(width + ' command finder')
    await enter()
    await page.locator('#command-finder').waitFor()
    await key('Escape')
    await page.locator('#command-finder').waitFor({state: 'hidden'})
  }
  // Animated projects add a camera control next to the export settings.
  for (const width of [320, 360, 361, 601, 920, 921]) {
    await page.setViewportSize({width, height: 840})
    const camera = page.getByRole('button', {name: 'Scene camera', exact: true})
    const settings = page.locator('#png-settings')
    for (const control of [camera, settings]) {
      const box = await control.boundingBox()
      check(box && box.width >= 24 && box.x >= 0 && box.x + box.width <= width, width + ' Draw camera and export controls')
    }
    check(await page.evaluate(() => document.documentElement.scrollWidth === innerWidth), width + ' Draw header fits')
    await settings.focus()
    await enter()
    await page.locator('#png-export:popover-open').waitFor()
    check(await page.evaluate(() => document.documentElement.scrollWidth === innerWidth && !scrollX), width + ' export settings fit')
    await key('Escape')
    await page.locator('#png-export:popover-open').waitFor({state: 'hidden'})
  }
  const results = []
  for (const width of [1240, 320]) {
    await page.setViewportSize({width, height: width === 320 ? 650 : 860})
    await page.goto(origin + '/')
    await page.locator('#editor').waitFor()
    for (const [mode, spec] of Object.entries(designs)) {
      const run = width + ' ' + mode
      console.log('Running ' + run)
      await tab('.bar .brand')
      await enter()
      await tab('[data-action="workspace:' + mode + '"]')
      await showFocus(run + ' workspace choice')
      await enter()
      await page.waitForFunction(current => document.getElementById('editor').dataset.workspace === current, mode)
      check(await focus('.bar .brand'), run + ' mode switch focus')
      const before = await state(), value = spec.value(width)
      check(spec.read(before) !== value, run + ' fixture starts with different value')
      if (spec.form) {
        await tab('[data-action="skip-inspector"]')
        await enter()
        await showFocus(run + ' inspector')
        if (width === 320 && mode === 'draw') {
          await key('Escape')
          check(await focus('[data-action="panel"]'), run + ' Escape returns to the inspector toggle')
          await enter()
          await showFocus(run + ' reopened inspector')
        }
      }
      const tree = await axTree()
      const roles = new Set(['button', 'link', 'textbox', 'spinbutton', 'combobox', 'checkbox', 'slider', 'tab'])
      const controls = tree.filter(node => roles.has(node.role?.value))
      check(controls.length && controls.every(node => node.name?.value?.trim()), run + ' accessible control names')
      check(await page.evaluate(() => document.documentElement.scrollWidth === document.documentElement.clientWidth), run + ' horizontal overflow')
      const input = spec.form ? field(spec.form, spec.field) : '#docs-text'
      const save = spec.form ? submit(spec.form) : undefined
      await edit(input, value, save)
      check(spec.read(await observe(before.revision + 1)) === value, run + ' saved value')
      check(await focus(spec.form ? spec.form + ' :focus' : input), run + ' save lost form focus to ' + await page.evaluate(() => document.activeElement.outerHTML.slice(0, 180)))
      await showFocus(run + ' saved focus')
      await tab('.bar .brand')
      await key('Control+z')
      check(spec.read(await observe(before.revision + 2)) === spec.read(before), run + ' keyboard Undo')
      await key('Control+Shift+z')
      const redone = await observe(before.revision + 3)
      check(spec.read(redone) === value, run + ' keyboard Redo')
      await assertLive('status', 'polite', 'Revision ' + redone.revision)
      if (mode === 'photo') {
        await tab('#png-settings')
        await enter()
        await tab('#photo-export-ora')
        await enter()
        await page.getByText(/OpenRaster export requires raster layers/).waitFor()
        await assertLive('alert', 'assertive', 'OpenRaster export requires raster layers')
        await key('Escape')
        check(await focus('#png-settings'), run + ' Escape returns to image export')
      }
      const [extension, trigger, confirm] = spec.export
      await download(mode + '-' + width + '.' + extension, trigger, confirm)
      results.push({width, mode, revision: redone.revision, value})
    }
  }
  await tab('.bar .brand')
  await enter()
  await tab('[data-action="workspace:draw"]')
  await enter()
  await tab('[data-action="skip-inspector"]')
  await enter()
  const conflictField = '[data-layer-geometry] [name="x"]'
  await tab(conflictField)
  await key('Control+a')
  await page.keyboard.type('42')
  const current = await state()
  const outside = await page.request.post(new URL('/apply', origin).href, {
    headers: {Origin: origin},
    data: {revision: current.revision, changes: [{op: 'set', id: current.selection, fill: '#663344'}]},
  })
  check(outside.ok(), 'Independent Studio client updates saved artwork')
  const changed = await observe(current.revision + 1)
  check(changed.layers[0].x === current.layers[0].x, 'Conflicting geometry draft did not save implicitly')
  check(await focus(conflictField) && await page.locator(conflictField).inputValue() === '42',
    'External revision preserves field focus and draft')
  await showFocus('Draft receives visible focus after an external edit')
  await assertLive('status', 'polite', 'The project changed. Saved geometry:')
  await tab('[data-action="review-layer-geometry"]')
  await enter()
  check(await focus('[data-layer-geometry] button[type="submit"]'), 'Review returns to Apply')
  await enter()
  check((await observe(current.revision + 2)).layers[0].x === 42, 'Explicit review saves the revised draft')
  // Exercise the empty cache path at open and when Undo removes the sole mesh.
  const created = await page.request.post(new URL('/new', origin).href, {
    headers: {Origin: origin},
    data: {name: 'Keyboard Sculpt empty', width: 64, height: 64},
  })
  check(created.ok(), 'Create a disposable empty Sculpt project')
  const blank = new URL((await created.json()).url, origin)
  const emptyErrors = []
  const onEmptyError = error => emptyErrors.push(error.message)
  page.on('pageerror', onEmptyError)
  await page.goto(blank.href + '#workspace=sculpt')
  await page.locator('#sculpt-empty').waitFor()
  check(!(await (await page.request.get(new URL('state', blank).href)).json()).sculpt,
    'Blank Sculpt project opens without a mesh')
  const placed = await page.request.post(new URL('place-obj?revision=0', blank).href, {
    headers: {Origin: origin, 'Content-Type': 'text/plain', 'X-Liris-Filename': 'triangle.obj'},
    data: 'v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n',
  })
  check(placed.ok(), 'Place the disposable triangle')
  await page.reload()
  await page.locator('#sculpt-viewport').waitFor()
  await page.locator('#sculpt-viewport').focus()
  await key('Control+z')
  await page.locator('#sculpt-empty').waitFor()
  const undone = await (await page.request.get(new URL('state', blank).href)).json()
  check(!undone.sculpt && undone.revision === 2, 'Undo the last Sculpt mesh')
  check(emptyErrors.length === 0, 'Empty Sculpt preview produced JavaScript errors: ' + emptyErrors.join(' / '))
  page.off('pageerror', onEmptyError)
  await cdp.detach()
  return {passed: 'studio-keyboard', results}
}
