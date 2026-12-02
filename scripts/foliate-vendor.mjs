#!/usr/bin/env node
// Reconstruct vendored foliate-js from a pinned upstream and ordered patches.

import { execFileSync } from 'node:child_process'
import { createHash, randomUUID } from 'node:crypto'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { fileURLToPath } from 'node:url'

export class VendorError extends Error {
  constructor(message) {
    super(message)
    this.name = 'VendorError'
  }
}

export function run(args, { cwd, capture = false, env } = {}) {
  const [cmd, ...rest] = args
  try {
    const out = execFileSync(cmd, rest, {
      cwd,
      env: env ?? process.env,
      stdio: capture ? ['ignore', 'pipe', 'pipe'] : 'inherit',
      maxBuffer: 64 * 1024 * 1024,
    })
    return capture ? out : null
  } catch (error) {
    const detail = capture && error.stderr
      ? Buffer.from(error.stderr).toString('utf8').trim()
      : ''
    const suffix = detail ? `\n${detail}` : ''
    throw new VendorError(`Command failed: ${args.join(' ')}${suffix}`)
  }
}

export function digest(filePath) {
  return createHash('sha256').update(fs.readFileSync(filePath)).digest('hex')
}

export function entries(filePath) {
  return fs
    .readFileSync(filePath, 'utf8')
    .split(/\r?\n/)
    .map(line => line.trim())
    .filter(line => line && !line.startsWith('#'))
}

export function sourceFiles(root) {
  const files = entries(path.join(root, 'scripts/foliate-js-files.txt'))
  if (!files.length || new Set(files).size !== files.length) {
    throw new VendorError('Source file list is empty or contains duplicates')
  }
  for (const name of files) {
    const normalized = path.posix.normalize(name)
    const parts = name.split('/')
    if (
      !parts.length
      || path.posix.isAbsolute(name)
      || parts.some(part => part === '' || part === '.' || part === '..' || part === '.git')
      || normalized !== name
      || name.includes('\\')
    ) {
      throw new VendorError(`Unsafe source path: ${name}`)
    }
  }
  return files
}

export function patchFiles(root) {
  const directory = path.join(root, 'patches/foliate-js')
  const names = entries(path.join(directory, 'series'))
  if (new Set(names).size !== names.length) {
    throw new VendorError('Duplicate patch in series')
  }
  for (const name of names) {
    if (!/^[0-9]{4}-[A-Za-z0-9_.-]+\.patch$/.test(name)) {
      throw new VendorError(`Unsafe patch name: ${name}`)
    }
    const full = path.join(directory, name)
    let stat
    try {
      stat = fs.lstatSync(full)
    } catch {
      throw new VendorError(`Missing patch or symlink: ${name}`)
    }
    if (!stat.isFile() || stat.isSymbolicLink()) {
      throw new VendorError(`Missing patch or symlink: ${name}`)
    }
  }
  const onDisk = fs
    .readdirSync(directory)
    .filter(name => name.endsWith('.patch'))
  const listed = new Set(names)
  const unlisted = onDisk.filter(name => !listed.has(name)).sort()
  if (unlisted.length) {
    throw new VendorError(`Patches missing from series: ${unlisted.join(', ')}`)
  }
  return names.map(name => path.join(directory, name))
}

export function treeHashes(directory) {
  const hashes = {}
  const walk = current => {
    for (const dirent of fs.readdirSync(current, { withFileTypes: true }).sort((a, b) => a.name.localeCompare(b.name))) {
      const full = path.join(current, dirent.name)
      if (dirent.isSymbolicLink()) {
        throw new VendorError(`Symlink in vendor tree: ${full}`)
      }
      if (dirent.isDirectory()) {
        walk(full)
      } else if (dirent.isFile()) {
        const rel = path.relative(directory, full).split(path.sep).join('/')
        hashes[rel] = digest(full)
      }
    }
  }
  walk(directory)
  return Object.fromEntries(Object.keys(hashes).sort().map(k => [k, hashes[k]]))
}

export function metadataText(upstream, patches) {
  const lines = ['repo', 'commit', 'date', 'subject'].map(key => `${key}=${upstream[key]}`)
  lines.push(`local_patches=${patches.map(p => p.file).join(',')}`)
  return `${lines.join('\n')}\n`
}

function sortDeep(value) {
  if (Array.isArray(value)) return value.map(sortDeep)
  if (value && typeof value === 'object') {
    return Object.fromEntries(
      Object.keys(value)
        .sort()
        .map(k => [k, sortDeep(value[k])])
    )
  }
  return value
}

export function stableJson(value) {
  return `${JSON.stringify(sortDeep(value), null, 2)}\n`
}

export function manifest(root, stage, upstream) {
  return sortDeep({
    version: 1,
    upstream,
    patches: patchFiles(root).map(p => ({ file: path.basename(p), sha256: digest(p) })),
    series_sha256: digest(path.join(root, 'patches/foliate-js/series')),
    source_files_sha256: digest(path.join(root, 'scripts/foliate-js-files.txt')),
    files: treeHashes(stage),
  })
}

export function readLock(root) {
  const lock = JSON.parse(fs.readFileSync(path.join(root, 'scripts/foliate-js-lock.json'), 'utf8'))
  if (lock?.version !== 1 || !/^[0-9a-f]{40}$/.test(lock?.upstream?.commit ?? '')) {
    throw new VendorError('Invalid foliate-js lock format or commit')
  }
  return sortDeep(lock)
}

export function checkLocal(root, lock, { checkPatchHashes = true } = {}) {
  const actual = treeHashes(path.join(root, 'foliate-js'))
  const allNames = [...new Set([...Object.keys(actual), ...Object.keys(lock.files)])].sort()
  const changed = allNames.filter(name => actual[name] !== lock.files[name])
  if (changed.length) {
    throw new VendorError(
      `Unrecorded vendor changes (move edits into patches first): ${changed.join(', ')}`
    )
  }
  if (checkPatchHashes) {
    const current = manifest(root, path.join(root, 'foliate-js'), lock.upstream)
    if (stableJson(current) !== stableJson(lock)) {
      throw new VendorError(
        'Patch/series/source-list checksum mismatch; run update after reviewing changes'
      )
    }
  }
  const expected = metadataText(lock.upstream, lock.patches)
  const actualMeta = fs.readFileSync(path.join(root, 'scripts/foliate-js-upstream.txt'), 'utf8')
  if (actualMeta !== expected) {
    throw new VendorError('Upstream metadata differs from lock')
  }
}

export function parseNumstatZ(buffer) {
  const text = Buffer.from(buffer).toString('utf8')
  const records = text.split('\0')
  if (records.length && records.at(-1) === '') records.pop()
  const touched = []
  for (const rec of records) {
    const firstTab = rec.indexOf('\t')
    const secondTab = firstTab >= 0 ? rec.indexOf('\t', firstTab + 1) : -1
    if (firstTab < 0 || secondTab < 0) {
      throw new VendorError('Patch contains malformed numstat entry')
    }
    const filePath = rec.slice(secondTab + 1)
    if (!filePath) {
      throw new VendorError('Patch contains an empty numstat path')
    }
    touched.push(filePath)
  }
  return touched
}

export function prepare(root, workspace, repo, ref) {
  if (!ref || ref.startsWith('-') || /[\n\r]/.test(ref)) {
    throw new VendorError('Invalid upstream ref')
  }
  const clone = path.join(workspace, 'upstream')
  fs.mkdirSync(clone)
  run(['git', 'init', '-q', clone])
  // Transport override allows offline reconstruction from a local mirror.
  const transport = process.env.FOLIATE_JS_REPO || repo
  run(['git', 'remote', 'add', 'origin', transport], { cwd: clone })
  run(['git', '-c', 'http.version=HTTP/1.1', 'fetch', '--quiet', '--depth', '1', 'origin', ref], {
    cwd: clone,
  })
  const gitText = (...args) => run(['git', ...args], { cwd: clone, capture: true }).toString('utf8').trim()
  const commit = gitText('rev-parse', 'FETCH_HEAD^{commit}')
  const upstream = {
    repo,
    commit,
    date: gitText('show', '-s', '--format=%cs', commit),
    subject: gitText('show', '-s', '--format=%s', commit),
  }

  const stage = path.join(workspace, 'foliate-js')
  fs.mkdirSync(stage)
  const allowed = sourceFiles(root)
  const allowedSet = new Set(allowed)
  for (const name of allowed) {
    const data = run(['git', 'show', `${commit}:${name}`], { cwd: clone, capture: true })
    const target = path.join(stage, name)
    fs.mkdirSync(path.dirname(target), { recursive: true })
    fs.writeFileSync(target, data)
  }

  // Isolate git apply from the user's checkout and index.
  run(['git', 'init', '-q', stage])
  for (const patchPath of patchFiles(root)) {
    const patchName = path.basename(patchPath)
    process.stdout.write(`Applying ${patchName}\n`)
    try {
      // Unlike git diff --numstat, git apply --numstat -z reports only the
      // destination of a rename/copy. Ask Git for its parsed summary as well.
      const summary = run(['git', 'apply', '--summary', patchPath], {
        cwd: stage,
        capture: true,
        env: { ...process.env, LC_ALL: 'C' },
      }).toString('utf8')
      if (/^ (?:rename|copy) /m.test(summary)) {
        throw new VendorError('Patch contains unsupported rename/copy entry')
      }
      const stats = run(['git', 'apply', '--numstat', '-z', patchPath], {
        cwd: stage,
        capture: true,
      })
      const touched = parseNumstatZ(stats)
      if (!touched.length || touched.some(name => !allowedSet.has(name))) {
        throw new VendorError('Patch touches paths outside the source file list')
      }
      run(['git', 'apply', '--check', '--whitespace=error', patchPath], {
        cwd: stage,
        capture: true,
      })
      run(['git', 'apply', '--whitespace=error', patchPath], {
        cwd: stage,
        capture: true,
      })
    } catch (error) {
      throw new VendorError(
        `Patch failed: ${patchName}\n${error.message}\nExisting vendor files were not replaced. `
          + 'If upstream already fixed this issue, review the fix and remove the patch explicitly.'
      )
    }
  }
  fs.rmSync(path.join(stage, '.git'), { recursive: true, force: true })
  const stageFiles = Object.keys(treeHashes(stage))
  if (stageFiles.length !== allowedSet.size || stageFiles.some(name => !allowedSet.has(name))) {
    throw new VendorError('Patched output does not match source file list')
  }
  return { stage, upstream }
}

export function validate(root, stage, workspace) {
  run(
    [
      process.execPath,
      '--test',
      '--test-timeout=15000',
      path.join(root, 'tests/security/vendor-workflow.test.mjs'),
      path.join(root, 'tests/security/vendor-lock.test.mjs'),
      path.join(root, 'tests/security/foliate.test.mjs'),
    ],
    { env: { ...process.env, FOLIATE_JS_DIR: stage } }
  )
  // Compile/test the candidate resources without modifying the actual vendor tree.
  const crate = path.join(workspace, 'verso')
  fs.mkdirSync(crate)
  for (const name of ['Cargo.toml', 'Cargo.lock']) {
    fs.copyFileSync(path.join(root, name), path.join(crate, name))
  }
  fs.cpSync(path.join(root, 'src'), path.join(crate, 'src'), { recursive: true })
  fs.cpSync(stage, path.join(crate, 'foliate-js'), { recursive: true })
  run(['cargo', 'test', '--locked', '--manifest-path', path.join(crate, 'Cargo.toml')], {
    env: { ...process.env, CARGO_TARGET_DIR: path.join(root, 'target') },
  })
}

export function install(root, stage, lock, { renameSync = fs.renameSync } = {}) {
  const transaction = fs.mkdtempSync(path.join(root, '.foliate-install-'))
  try {
    const candidate = path.join(transaction, 'candidate')
    fs.cpSync(stage, candidate, { recursive: true })
    const dest = path.join(root, 'foliate-js')
    const lockPath = path.join(root, 'scripts/foliate-js-lock.json')
    const textPath = path.join(root, 'scripts/foliate-js-upstream.txt')
    const newLock = path.join(transaction, 'new-lock.json')
    const newText = path.join(transaction, 'new-upstream.txt')
    fs.writeFileSync(newLock, stableJson(lock))
    fs.writeFileSync(newText, metadataText(lock.upstream, lock.patches))
    const backups = []
    const swaps = [
      [dest, candidate],
      [lockPath, newLock],
      [textPath, newText],
    ]
    try {
      for (let i = 0; i < swaps.length; i++) {
        const [targetPath, incoming] = swaps[i]
        const backup = path.join(transaction, `previous-${i}`)
        renameSync(targetPath, backup)
        backups.push([targetPath, backup])
        renameSync(incoming, targetPath)
      }
    } catch (error) {
      for (const [targetPath, backup] of backups.reverse()) {
        fs.rmSync(targetPath, { recursive: true, force: true })
        renameSync(backup, targetPath)
      }
      throw error
    }
  } finally {
    fs.rmSync(transaction, { recursive: true, force: true })
  }
}

export function execute(root, mode, ref = null, hooks = {}) {
  const prepareFn = hooks.prepare ?? prepare
  const validateFn = hooks.validate ?? validate
  const installFn = hooks.install ?? install

  const lock = readLock(root)
  // Updates may change patches, but may not discard direct vendor edits.
  checkLocal(root, lock, { checkPatchHashes: mode === 'verify' })
  const workspace = fs.mkdtempSync(path.join(os.tmpdir(), 'verso-foliate-'))
  try {
    const { stage, upstream } = prepareFn(
      root,
      workspace,
      lock.upstream.repo,
      ref || lock.upstream.commit
    )
    const candidate = manifest(root, stage, upstream)
    if (mode === 'verify' && stableJson(candidate) !== stableJson(lock)) {
      throw new VendorError('Reconstructed upstream + patches differs from lock/vendor tree')
    }
    validateFn(root, stage, workspace)
    if (stableJson(readLock(root)) !== stableJson(lock)) {
      throw new VendorError('Lock changed during validation; retry the operation')
    }
    if (mode === 'verify') {
      checkLocal(root, lock)
    }
    if (mode === 'update') {
      // Detect editor changes made during validation.
      checkLocal(root, lock, { checkPatchHashes: false })
      if (stableJson(candidate) !== stableJson(manifest(root, stage, upstream))) {
        throw new VendorError('Patches changed during validation; retry the update')
      }
      installFn(root, stage, candidate)
    }
    const verb = mode === 'verify' ? 'Verified' : 'Updated'
    process.stdout.write(
      `${verb} foliate-js ${upstream.commit} (${candidate.patches.length} patches); reconstruction and tests passed\n`
    )
  } finally {
    fs.rmSync(workspace, { recursive: true, force: true })
  }
}

export function acquireLock(lockPath) {
  // symlink creation publishes PID + token atomically, with no empty-file
  // window. The target is ownership metadata, not a filesystem destination.
  const owner = `${process.pid}:${randomUUID()}`
  try {
    fs.symlinkSync(owner, lockPath)
  } catch (error) {
    if (error.code !== 'EEXIST') throw error
    let detail = 'another foliate-js update/verification is running or ownership is unknown'
    try {
      const existing = fs.readlinkSync(lockPath)
      const match = /^([1-9][0-9]*):[0-9a-f-]{36}$/.exec(existing)
      if (match) {
        try {
          process.kill(Number(match[1]), 0)
          detail = `another foliate-js update/verification is running (PID ${match[1]})`
        } catch (probeError) {
          if (probeError.code === 'ESRCH') {
            detail = `stale foliate-js lock from exited PID ${match[1]}`
          }
        }
      }
    } catch {}
    // Even a stale owner must not be unlinked automatically: another reaper
    // could already have removed it and a new owner could now hold this path.
    throw new VendorError(`${detail}; lock: ${lockPath}. `
      + 'After confirming no update/verification is running, remove this lock manually and retry.')
  }
  return () => {
    try {
      // A delayed/repeated release must never remove a replacement owner's lock.
      if (fs.readlinkSync(lockPath) === owner) fs.unlinkSync(lockPath)
    } catch (error) {
      if (error.code !== 'ENOENT' && error.code !== 'EINVAL') throw error
    }
  }
}

function cli() {
  const major = Number(process.versions.node.split('.')[0])
  if (!Number.isFinite(major) || major < 24) {
    process.stderr.write(`error: Node.js 24+ is required (current: ${process.versions.node})\n`)
    process.exit(1)
  }
  const args = process.argv.slice(2)
  const mode = args[0]
  const ref = args[1] ?? null
  if ((mode !== 'update' && mode !== 'verify') || args.length > 2) {
    process.stderr.write('usage: foliate-vendor.mjs <update|verify> [ref]\n')
    process.exit(2)
  }
  if (mode === 'verify' && ref) {
    process.stderr.write('error: verify always reconstructs the locked commit\n')
    process.exit(2)
  }
  const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..')
  const lockDir = path.join(root, 'target')
  fs.mkdirSync(lockDir, { recursive: true })
  let releaseLock = null
  try {
    releaseLock = acquireLock(path.join(lockDir, 'foliate-js-update.lock'))
    execute(root, mode, ref)
  } catch (error) {
    process.stderr.write(`error: ${error.message}\n`)
    process.exitCode = 1
  } finally {
    releaseLock?.()
  }
}

const isMain = process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)
if (isMain) cli()
