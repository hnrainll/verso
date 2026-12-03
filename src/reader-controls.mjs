// Reading starts unobstructed. Edge reveals are temporary; opening a tool pins the UI.
export function createReaderControls({ onChange, isBusy = () => false }) {
  let visible = false
  let immersive = true
  const update = value => {
    if (visible === value) return
    visible = value
    onChange(value)
  }
  const show = ({ pin = false } = {}) => {
    if (pin) immersive = false
    update(true)
  }
  const hide = () => { immersive = true; update(false) }
  return {
    get visible() { return visible },
    show, hide,
    toggle: () => visible ? hide() : show({ pin: true }),
    pointer: nearEdge => {
      if (!immersive) return
      if (nearEdge) show()
      else if (!isBusy()) update(false)
    },
  }
}
