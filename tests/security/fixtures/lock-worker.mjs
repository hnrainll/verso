// Separate process used by the lock contention tests. All lock operations use
// the production implementation; IPC only coordinates acquisition and release.
import { acquireLock } from '../../../scripts/foliate-vendor.mjs'

let release = null
process.on('message', command => {
  try {
    if (command === 'acquire') {
      release = acquireLock(process.argv[2])
      process.send({ status: 'acquired' })
    } else if (command === 'release') {
      release?.()
      release = null
      process.send({ status: 'released' })
    }
  } catch (error) {
    process.send({ status: 'blocked', message: error.message })
  }
})
process.send({ status: 'ready' })
