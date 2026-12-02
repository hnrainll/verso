// Reading starts unobstructed. Edge reveals are temporary; opening a tool pins the UI.
export function createReaderChrome({ onChange, isBusy = () => false, delay = 700,
  schedule = setTimeout, cancel = clearTimeout }) {
  let visible = false
  let immersive = true
  let pending = null
  let generation = 0
  const cancelHide = () => { generation++; if (pending !== null) cancel(pending); pending = null }
  const update = value => {
    if (visible === value) return
    visible = value
    onChange(value)
  }
  const show = ({ pin = false } = {}) => {
    cancelHide()
    if (pin) immersive = false
    update(true)
  }
  const hide = () => { cancelHide(); immersive = true; update(false) }
  return {
    get visible() { return visible },
    show, hide, cancelHide,
    toggle: () => visible ? hide() : show({ pin: true }),
    pointer: nearEdge => {
      if (!immersive) return
      cancelHide()
      if (nearEdge) show()
      else if (!isBusy()) {
        const ticket = generation
        pending = schedule(() => {
          if (ticket !== generation) return
          pending = null
          if (immersive && !isBusy()) update(false)
        }, delay)
      }
    },
  }
}
