'use strict'

function prototypeInput(parent, activate) {
  const labels = {click:'Click', hover:'Hover', press:'Press'}
  const keys = {h:'hover', p:'press'}
  const buttons = new Map()
  let hovered, position, suppressClick = false, inactive = false

  const buttonAt = target => target?.closest('[data-hotspot]')
  const actionFor = (button, trigger) => {
    if (inactive || button?.disabled) return
    return buttons.get(button)?.find(action => action.trigger === trigger && action.available)
  }

  function run(button, trigger) {
    const action = actionFor(button, trigger)
    if (action) activate(action.hit, trigger)
  }

  parent.addEventListener('pointermove', event => {
    if (!event.isPrimary || event.pointerType === 'touch' || event.buttons !== 0) return
    const {clientX:x, clientY:y} = event
    if (position?.x === x && position?.y === y) return
    position = {x, y}
    const button = buttonAt(event.target)
    if (button === hovered) return
    hovered = button
    run(button, 'hover')
  })
  parent.addEventListener('pointerleave', () => { hovered = null })
  parent.addEventListener('pointerdown', event => {
    if (!event.isPrimary || event.button !== 0) return
    const button = buttonAt(event.target)
    if (event.pointerType !== 'touch') position = {x:event.clientX, y:event.clientY}
    suppressClick = Boolean(actionFor(button, 'press'))
    if (suppressClick) {
      event.preventDefault()
      run(button, 'press')
    }
  })
  parent.addEventListener('pointercancel', event => {
    if (event.isPrimary) suppressClick = true
  })
  parent.addEventListener('click', event => {
    const button = buttonAt(event.target)
    if (event.detail !== 0) {
      if (!suppressClick) run(button, 'click')
      return
    }
    const available = buttons.get(button)?.find(action => action.available)
    if (available) run(button, available.trigger)
  })
  parent.addEventListener('keydown', event => {
    if (event.repeat || event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return
    const button = buttonAt(event.target)
    const trigger = keys[event.key.toLowerCase()]
    if (!actionFor(button, trigger)) return
    event.preventDefault()
    run(button, trigger)
  })

  function disabled(value) {
    inactive = value
    for (const [button, actions] of buttons) {
      button.disabled = inactive || !actions.some(action => action.available)
    }
  }

  function render(board, hits, describe, className = '') {
    buttons.clear()
    parent.replaceChildren()
    const groups = new Map()
    for (const hit of hits) {
      if (typeof hit?.id !== 'string' || ![hit.x,hit.y,hit.width,hit.height].every(Number.isFinite)
        || hit.width <= 0 || hit.height <= 0) continue
      const trigger = hit.trigger ?? 'click'
      const action = describe(hit)
      if (!Object.hasOwn(labels, trigger) || !action) continue
      if (!groups.has(hit.id)) groups.set(hit.id, [])
      groups.get(hit.id).push({hit, trigger, ...action})
    }
    let active = 0
    const keysInUse = new Set()
    for (const [id, actions] of groups) {
      const {hit} = actions[0]
      const button = document.createElement('button')
      button.type = 'button'
      button.className = className
      button.dataset.hotspot = id
      const alternate = actions.some(action => action.trigger !== 'click')
      const description = actions.map(({trigger, label, available}) =>
        (alternate ? labels[trigger] + ': ' : '') + label + (available ? '' : ' (unavailable)')).join('; ')
      button.setAttribute('aria-label', description)
      button.title = description
      const shortcuts = actions.filter(action=>action.available)
        .map(action=>Object.keys(keys).find(key=>keys[key]===action.trigger)?.toUpperCase()).filter(Boolean)
      if (shortcuts.length) {
        for (const shortcut of shortcuts) keysInUse.add(shortcut)
        button.setAttribute('aria-keyshortcuts', shortcuts.join(' '))
        button.title += ' · ' + shortcuts.join(' / ')
      }
      Object.assign(button.style, {
        left:100*hit.x/board.width+'%', top:100*hit.y/board.height+'%',
        width:100*hit.width/board.width+'%', height:100*hit.height/board.height+'%',
      })
      if (actions.some(action=>action.available)) active++
      buttons.set(button, actions)
      parent.append(button)
    }
    disabled(inactive)
    const hints = [keysInUse.has('H') && 'H for hover', keysInUse.has('P') && 'P for press'].filter(Boolean)
    return {active, hint:hints.length ? ' Focus a hotspot, then use ' + hints.join(' or ') + '.' : ''}
  }

  function settlePointer() {
    // A board appearing under an unmoved pointer does not count as an entry.
    const button = position && buttonAt(document.elementFromPoint(position.x, position.y))
    hovered = buttons.has(button) ? button : null
  }

  return {disabled, render, settlePointer}
}
