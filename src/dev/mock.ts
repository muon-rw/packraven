// Browser-only stand-in for the Tauri backend, so the UI can run in a plain browser during development.
// We load data from src/dev/fixtures.json when present (gitignored; you generate it from a real instance),
// and otherwise from the committed demo-fixtures.json, a snapshot of a real pack.
import demoFixtures from './demo-fixtures.json'
import defaultServerReadme from '../../src-tauri/resources/server-readme.txt?raw'
import { changedParts } from '../lib/fileNames'
import { matchesVersionFilter } from '../lib/taskHelpers'
import { showcase, showcaseComplete, showcaseMedia, showcasePreflight, showcaseServerIcon, showcaseTile, showcaseDir, showcaseFile, showcaseHover, showcaseJarDir, showcaseLint, showcaseProbejsComplete } from './showcase'
import type { ChangelogType, NewTask, PendingStep, Platform, ReleaseStatus, ServerPackUpload, Task, TaskBoard, TaskColumn, TaskPatch, UpdateType } from '../lib/api'

// Add `?scenario=` to the URL to put the pack in one of the states we review the UI in.
const scenarios = {
  dirty: 'Uncommitted changes, one commit to push, and a jar that blocks publishing',
  ready: 'A clean tree with mod changes since the last release and nothing blocking a publish',
  empty: 'A pack you just added, with no commits, releases or release notes',
  nopack: 'No packs added yet, so the app opens on Add pack',
  newerlock: "The dirty tree, but a newer packraven wrote mods.lock.json, so the pack won't load",
}
type Scenario = keyof typeof scenarios
const requested = new URLSearchParams(location.search).get('scenario')
const scenario: Scenario = requested && requested in scenarios ? (requested as Scenario) : 'dirty'
// `?accounts=2` signs in a second Minecraft account, and `?memory=low` makes each run warn that memory is short.
// `?showcase` swaps in the files and editor answers the packraven site captures (see showcase.ts).
const mockOptions = new URLSearchParams(location.search)

type Fixtures = {
  instance: string
  version: string
  minecraft: string
  loader: string
  lockCount: number
  dirs: Record<string, unknown[]>
  files: Record<string, unknown>
  status: { staged: { path: string; status: string }[]; unstaged: { path: string; status: string }[] } & Record<string, unknown>
  commits: unknown[]
  diffs: Record<string, unknown>
  changed: string[]
}

const found = import.meta.glob('./fixtures.json', { eager: true, import: 'default' }) as Record<string, Fixtures>
const fx: Fixtures = found['./fixtures.json'] ?? (demoFixtures as Fixtures)
if (scenario !== 'dirty' && scenario !== 'newerlock') {
  fx.status.staged = []
  fx.status.unstaged = []
  fx.changed = []
}
if (scenario === 'empty') {
  fx.commits = []
  fx.lockCount = 0
}

const staged = fx.status.staged.length ? fx.status.staged : fx.status.unstaged.slice(0, 2)
const unstaged = fx.status.staged.length ? fx.status.unstaged : fx.status.unstaged.slice(2)
// JEI backups from before the pack's .gitignore covered *.bak.*, so the Git view can offer to stop tracking them.
let trackedIgnored =
  scenario === 'dirty'
    ? ['config/jei/client/jei-client.ini.bak.1', 'config/jei/client/jei-client.ini.bak.2', 'config/jei/jei-colors.ini.bak.1', 'config/jei/recipe-category-sort-order.ini.bak.1']
    : []

let currentBranch = 'master'
const localBranches = scenario === 'empty' ? [] : ['master', '1.21.1-balance', 'quest-rework']
const branchUpstreams: Record<string, string> = scenario === 'empty' ? {} : { master: 'origin/master', '1.21.1-balance': 'origin/1.21.1-balance' }
const remoteBranches = scenario === 'empty' ? [] : [{ remote: 'origin', name: 'beta-rc2', full: 'origin/beta-rc2' }]
let merging = false
let mergeMessage: string | null = null
let conflictedFiles: { path: string; origPath: null; status: string }[] = []
const mockStashes: { message: string; when: string; staged: typeof staged; unstaged: typeof unstaged; changed: string[] }[] = []

const listMockStashes = () => mockStashes.map((s, i) => ({ ref: `stash@{${i}}`, message: s.message, when: s.when }))

const gitStatus = () => ({
  hasRemote: true,
  ...fx.status,
  branch: currentBranch,
  upstream: scenario === 'empty' ? null : (branchUpstreams[currentBranch] ?? null),
  ahead: scenario === 'dirty' && currentBranch === 'master' ? 1 : 0,
  behind: 0,
  hasCommits: scenario !== 'empty',
  merging,
  mergeMessage,
  conflicted: conflictedFiles,
  trackedIgnored,
  staged,
  unstaged,
})

// Texture changes, so the dirty scenario covers the side-by-side image diff.
if (scenario === 'dirty') {
  const texture = (path: string) => ({ text: `diff --git a/${path} b/${path}\nindex 3f2a1b0..9c8d7e6 100644\nBinary files a/${path} and b/${path} differ\n`, binary: true, truncated: false })
  unstaged.push({ path: 'kubejs/assets/ravens/textures/item/raven_feather.png', status: 'M' })
  staged.push({ path: 'kubejs/assets/ravens/textures/block/raven_banner.png', status: 'A' })
  fx.diffs['u:kubejs/assets/ravens/textures/item/raven_feather.png'] = texture('kubejs/assets/ravens/textures/item/raven_feather.png')
  fx.diffs['s:kubejs/assets/ravens/textures/block/raven_banner.png'] = texture('kubejs/assets/ravens/textures/block/raven_banner.png')
}
const diffFor = (path: string, isStaged: boolean) => fx.diffs[`${isStaged ? 's' : 'u'}:${path}`] ?? fx.diffs[`u:${path}`] ?? { text: '', binary: false, truncated: false }

const pack = {
  dir: fx.instance,
  name: "Raven's High Fantasy",
  minecraft: fx.minecraft,
  loader: fx.loader,
  addonCount: fx.lockCount,
  hasGit: true,
  hasLock: true,
  missingMods: 0,
  hooks: 'current',
  trackedBinaries: [],
  remote: 'https://github.com/muon-rw/Ravens-High-Fantasy.git',
  added: true,
}

// A second pack you can switch to. The mock serves the first pack's data for it under its own name.
const otherPack = { ...pack, dir: 'C:/Instances/Otherworld', name: 'Otherworld', remote: 'https://github.com/muon-rw/Otherworld.git' }
let activePack = pack.dir

const config = {
  author: 'muon-rw',
  curseforge: {
    project_id: scenario === 'empty' ? 0 : 1234567,
    release_type: 'beta',
    manual_release: false,
    server_changelog: 'Made with [packraven](https://packraven.app)',
    server_changelog_type: 'markdown' as ChangelogType,
    allowed_override_jars: [] as string[],
    exclude: [] as string[],
  },
  // In the dirty scenario, you included an older Prominent-GLOBAL before updating it.
  modrinth: { project_id: scenario === 'empty' ? '' : 'ravens-high-fantasy', allowed_override_jars: scenario === 'dirty' ? ['mods/Prominent-GLOBAL-MC1.21.1-4.1.4.jar'] : [], exclude: [] as string[], allowed_authors: [] as string[] },
  export: { exclude: [] },
  server: {
    exclude: [],
    client_only: [],
    keep: [],
    memory: '6G',
    jvm_args: scenario === 'empty' ? [] : ['-XX:+UseG1GC', '-Dfml.readTimeout=180'],
    args: [] as string[],
    graalvm: '',
    // Add `bundlemods` to the URL to have the pack's server packs include their mods.
    bundle_mods: new URLSearchParams(location.search).has('bundlemods'),
    properties: (scenario === 'empty'
      ? { 'allow-flight': 'true', 'max-tick-time': '60000', difficulty: 'normal' }
      : { motd: '§6{name} §e{version}§r\\n§7Dragons, dungeons and §aspells', 'allow-flight': 'true', difficulty: 'hard', 'max-players': '12', 'view-distance': '12', 'max-tick-time': '-1', 'pause-when-empty-seconds': '0' }) as Record<string, string>,
  },
  test: { port: 25565, client_memory: '8G' },
  discord: { role_id: '112233445566778899', color: '#4d6b2f', announce_on_approval: true, title: '{project_name} - v{version}', show_author: true, header: '', footer: '**[Install]({file_url})** <:raven:1180529370371141742>\n-# Back up your world before updating. Stuck? Ask in <#998877665544332211>.', condense_mod_updates: false },
  updates: { channel: 'alpha', locked: [] as string[] },
  update_checker: { add_releases: true, update_type: 'minor_breaking' as UpdateType },
}

const modrinthRelease = (version: string) => ({ status: 'Listed', url: `https://modrinth.com/project/ravens-high-fantasy/version/${version}` })
const zipStem = (version: string) => `${pack.name.replace(/[^\w -]/g, '').trim().replace(/ /g, '-')}-${version}`
const tooLargeForApi = "The server pack is 1.42 GB, more than packraven can upload to CurseForge"
const unconfirmedUpload = 'CurseForge received the whole file, but the connection dropped before it answered (error sending request), so it may have kept the file anyway'
const unsentServerPack = (version: string, fileId: number, error: string, { packChanged = false, zipGone = false, tooLarge = false, unconfirmed = false } = {}): ServerPackUpload => ({
  zip: zipGone ? null : `C:/Users/you/AppData/Roaming/dev.muon.packraven/packs/ravens-high-fantasy/builds/${version}/${zipStem(version)}-server.zip`,
  uploadPage: `https://authors.curseforge.com/#/projects/1234567/files/${fileId}/create-additional-file`,
  displayName: `Server Pack ${version}`,
  fileName: `${zipStem(version)}-server.zip`,
  changelog: config.curseforge.server_changelog.trim() ? config.curseforge.server_changelog : null,
  changelogType: config.curseforge.server_changelog_type,
  error,
  retryable: !tooLarge,
  rebuild: zipGone,
  tooLarge,
  unconfirmed,
  clientPage: `https://authors.curseforge.com/#/projects/1234567/files/${fileId}`,
  packChanged,
  tag: `v${version}`,
})
// Add `serverpackfails` to the URL to have a mock publish fail its server pack upload.
const serverPackFails = new URLSearchParams(location.search).has('serverpackfails')
// Add `serverpacklarge` to have a mock publish build a server pack too large for CurseForge's upload API.
const serverPackLarge = new URLSearchParams(location.search).has('serverpacklarge')
// Add `serverpackunconfirmed` to have the server pack upload lose CurseForge's answer after sending the whole file.
const serverPackUnconfirmed = new URLSearchParams(location.search).has('serverpackunconfirmed')
// Add `clientheld` to have CurseForge hold the newest release's client pack for manual review.
const clientHeld = new URLSearchParams(location.search).has('clientheld')
// Add `serverdeleted` to have the newest release's server pack gone from CurseForge, as after you delete it.
const serverDeleted = new URLSearchParams(location.search).has('serverdeleted')
// Add `firstheld` to have CurseForge hold the first release's server pack for manual review.
const firstHeld = new URLSearchParams(location.search).has('firstheld')
// Add `manyreleases` for enough releases to collapse older ones, `slowolder` to pause while loading them, and `failolder` to fail the first older load.
const manyReleases = new URLSearchParams(location.search).has('manyreleases')
const slowOlderReleases = new URLSearchParams(location.search).has('slowolder')
let failOlderReleases = new URLSearchParams(location.search).has('failolder')
const olderMockReleases: ReleaseStatus[] = manyReleases
  ? Array.from({ length: 6 }, (_, index) => {
      const n = index + 1
      const version = `0.0.${n}`
      const day = String(10 + n).padStart(2, '0')
      return {
        version,
        publishedAt: `2026-09-${day}T18:00:00Z`,
        announce: true,
        announcedAt: `2026-09-${day}T18:30:00Z`,
        announcementImages: [],
        displayName: `${pack.name} ${version}`,
        releaseType: 'beta',
        modrinth: modrinthRelease(version),
        modrinthMissing: null,
        serverPackMissing: null,
        curseforge: {
          projectId: 1234567,
          fileId: 6900000 + n * 10,
          status: 'Approved',
          serverStatus: 'Approved',
          serverPackLinked: true,
          state: 'approved',
          serverState: 'approved',
          uploaded: `2026-09-${day}T18:00:00Z`,
          serverUploaded: `2026-09-${day}T18:02:00Z`,
          page: `https://authors.curseforge.com/#/projects/1234567/files/${6900000 + n * 10}`,
          serverPage: `https://authors.curseforge.com/#/projects/1234567/files/${6900000 + n * 10 + 1}`,
        },
        packChanged: false,
        clientZipPresent: true,
        updateChecker: { updateType: 'minor_breaking', addedAt: `2026-09-${day}T18:30:00Z` },
      }
    })
  : []
// The newest release missed Modrinth and its server pack in the dirty scenario, so Releases offers to upload them.
const releases: ReleaseStatus[] = scenario === 'empty' ? [] : [
  ...olderMockReleases,
  { version: '0.1.0', publishedAt: '2026-10-03T18:20:00Z', announce: true, announcedAt: '2026-10-03T19:02:00Z', announcementImages: [], displayName: `${pack.name} 0.1.0`, releaseType: 'beta', modrinth: modrinthRelease('0.1.0'), modrinthMissing: null, serverPackMissing: null,
    curseforge: { projectId: 1234567, fileId: 7001001, status: 'Approved', serverStatus: 'Approved', serverPackLinked: true, state: 'approved', serverState: firstHeld ? 'manualReview' : 'approved', uploaded: '2026-10-03T18:20:00Z', serverUploaded: '2026-10-03T18:22:00Z', page: 'https://authors.curseforge.com/#/projects/1234567/files/7001001', serverPage: 'https://authors.curseforge.com/#/projects/1234567/files/7001002' }, packChanged: false, clientZipPresent: true,
    updateChecker: { updateType: 'minor_breaking', addedAt: '2026-10-03T19:02:00Z' } },
  { version: fx.version === '0.1.0' ? '0.1.1' : fx.version, publishedAt: '2026-10-12T21:40:00Z', announce: true, announcedAt: null, announcementImages: scenario === 'ready' ? [`${pack.dir}/screenshots/spawn.png`, `${pack.dir}/screenshots/nether hub.webp`] : [],
    displayName: `${pack.name} 0.1.1`, releaseType: 'beta', modrinth: scenario === 'dirty' ? null : modrinthRelease('0.1.1'), modrinthMissing: scenario === 'dirty' ? `${pack.name.replace(/[^\w -]/g, '').trim().replace(/ /g, '-')}-0.1.1.mrpack` : null,
    serverPackMissing: scenario === 'dirty' ? unsentServerPack('0.1.1', 7105511, 'packraven stopped before it finished this upload', { packChanged: true, zipGone: true }) : null,
    // In the ready scenario CurseForge holds its server pack for manual review, so Releases offers to replace it.
    curseforge: {
      projectId: 1234567,
      fileId: 7105511,
      status: clientHeld ? 'Under manual review' : 'Under review',
      serverStatus: scenario === 'dirty' ? 'Not uploaded' : serverDeleted ? 'Gone from CurseForge' : 'Under manual review',
      serverPackLinked: null,
      state: clientHeld ? 'manualReview' : 'inReview',
      serverState: scenario === 'dirty' ? null : serverDeleted ? 'deleted' : 'manualReview',
      uploaded: '2026-10-12T21:40:00Z',
      serverUploaded: scenario === 'dirty' ? null : '2026-10-12T21:43:00Z',
      page: 'https://authors.curseforge.com/#/projects/1234567/files/7105511',
      serverPage: scenario === 'dirty' ? null : 'https://authors.curseforge.com/#/projects/1234567/files/7105512',
    },
    packChanged: false,
    clientZipPresent: true,
    updateChecker:
      scenario === 'dirty'
        ? { updateType: 'minor_breaking', error: "Your GitHub token can't write to muon-rw/MPUC. Give it Contents: Read and write access to that repository." }
        : { updateType: 'major' } },
]

// In the dirty scenario the newest release also stopped before its commit, tag and push, and the mods changed since.
const unfinishedSteps = new Map<string, { pending: PendingStep[]; packChanged: boolean }>(
  scenario === 'dirty' && releases.length ? [[releases.at(-1)!.version, { pending: [{ step: 'tag', message: `Release ${releases.at(-1)!.version}` }, { step: 'push' }], packChanged: true }]] : [],
)

// Files a platform doesn't host, which a dual pack has to ship there or keep off it.
type MockSkew = { link: { projectId: string; title: string; url: string; evidence: 'sameFiles' | 'sameSource' | 'sameAuthor' }; shared: { fileId: number; version: string; newer: boolean; identical: boolean } | null; modrinthNewest: string | null; modrinthNewer: boolean; newestOnCurseforge: boolean; modrinthBuild: { version: string; differences: string[] } | null }
type MockCandidate = { name: string | null; url: string | null; authors: string[]; license: string | null; openLicense: boolean; allowlisted: boolean; known: boolean; skew: MockSkew | null; versionsKnown: boolean; locked: boolean }
const candidate = (fields: Partial<MockCandidate>): MockCandidate => ({ name: null, url: null, authors: [], license: null, openLicense: false, allowlisted: false, known: true, skew: null, versionsKnown: true, locked: false, ...fields })
const onModrinthAs = (title: string, evidence: MockSkew['link']['evidence'], rest: Omit<MockSkew, 'link'>): MockSkew => ({ link: { projectId: title.slice(0, 8), title, url: `https://modrinth.com/project/${title.toLowerCase().replace(/[^a-z0-9]+/g, '-')}`, evidence }, ...rest })
const candidates: Record<Platform, Record<string, MockCandidate>> = {
  modrinth: scenario === 'dirty' ? {
    'mods/alltheleaks-1.1.13+1.21.1-neoforge.jar': candidate({ name: 'AllTheLeaks', url: 'https://www.curseforge.com/minecraft/mc-mods/alltheleaks', authors: ['Uncandango'], license: 'MIT License', openLicense: true }),
    'mods/framework-neoforge-1.21.1-0.13.11.jar': candidate({ name: 'Framework', url: 'https://www.curseforge.com/minecraft/mc-mods/framework', authors: ['MrCrayfish'], license: 'All Rights Reserved',
      skew: onModrinthAs('Framework', 'sameFiles', { shared: { fileId: 7200001, version: '0.13.12', newer: true, identical: true }, modrinthNewest: '0.13.12', modrinthNewer: true, newestOnCurseforge: true, modrinthBuild: null }) }),
    // The real Derelict 2.1.0 builds differ only in how one PNG is encoded, which we now count as the
    // same build. This row stands in for builds that really differ.
    'mods/derelict-2.1.0.jar': candidate({ name: "Mim1q's Derelict", url: 'https://www.curseforge.com/minecraft/mc-mods/derelict', authors: ['Mim1q'], license: 'All Rights Reserved',
      skew: onModrinthAs("Mim1q's Derelict", 'sameFiles', { shared: { fileId: 5848521, version: '2.0.0', newer: false, identical: false }, modrinthNewest: '2.1.0', modrinthNewer: false, newestOnCurseforge: true,
        modrinthBuild: { version: '2.1.0', differences: ['assets/derelict/lang/en_us.json', 'assets/derelict/textures/block/fancy_cobweb.png', 'com/github/mim1q/derelict/init/ModBlocks.class', 'META-INF/jars/gimm1q-0.6.1+1.20.1.jar!/fabric.mod.json'] } }) }),
    'mods/ftb-library-neoforge-2101.1.39.jar': candidate({ name: 'FTB Library (NeoForge)', url: 'https://www.curseforge.com/minecraft/mc-mods/ftb-library-forge', authors: ['FTB'], license: 'All Rights Reserved' }),
    'mods/overgrowns-origins-1.4.2.jar': candidate({ name: "Overgrown's Origins", url: 'https://www.curseforge.com/minecraft/mc-mods/overgrowns-origins', authors: ['Overgrown'], license: 'All Rights Reserved', locked: true,
      skew: onModrinthAs("Overgrown's Origins", 'sameSource', { shared: null, modrinthNewest: '2.0.1', modrinthNewer: true, newestOnCurseforge: false, modrinthBuild: null }) }),
    'resourcepacks/FreshAnimations-PT-BR.zip': candidate({}),
    'mods/Prominent-GLOBAL-MC1.21.1-4.1.5.jar': candidate({}),
  } : {},
  curseforge: scenario === 'dirty' ? {
    'mods/sodium-extra-neoforge-0.6.6+mc1.21.1.jar': candidate({ name: 'Sodium Extra', url: 'https://modrinth.com/project/sodium-extra', authors: ['FlashyReese'], license: 'GNU Lesser General Public License v3.0 only', openLicense: true, allowlisted: true }),
    'mods/ravens-patches-1.0.jar': candidate({}),
  } : {},
}
const usingModrinthBuild = new Set<string>()
const choicesOf = (platform: Platform) => (platform === 'curseforge' ? config.curseforge : config.modrinth)
const permittedAuthors = (platform: Platform): string[] => (platform === 'modrinth' ? config.modrinth.allowed_authors : [])
// export::choice_covers and export::any_version_pattern, where only * is a wildcard.
const escapeRegex = (text: string) => text.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')
const covers = (choice: string, path: string) => choice === path || (choice.includes('*') && new RegExp('^' + choice.split('*').map(escapeRegex).join('.*') + '$').test(path))
const anyVersion = (path: string) => {
  const slash = path.lastIndexOf('/')
  const name = path.slice(slash + 1)
  const dot = name.lastIndexOf('.')
  if (dot < 0) return null
  const stem = name.slice(0, dot)
  const byPart = [...stem.matchAll(/[-_+ ]/g)].map((m) => m.index! + 1).find((start) => /\d/.test(stem.slice(start).split(/[-_+ ]/)[0]))
  const firstPart = stem.split(/[-_+ ]/)[0]
  const byDigit = /^[a-z]/i.test(firstPart) ? firstPart.search(/\d/) : -1
  const cut = byPart ?? (byDigit > 0 ? byDigit : !/\d/.test(stem) && /[a-z]/i.test(stem) ? stem.length : undefined)
  return cut === undefined ? null : `${path.slice(0, slash + 1)}${stem.slice(0, cut)}*${name.slice(dot)}`
}
const isChosen = (platform: Platform, path: string) => [...choicesOf(platform).allowed_override_jars, ...choicesOf(platform).exclude].some((choice) => covers(choice, path))
const earlierChoice = (platform: Platform, path: string) => {
  const pattern = anyVersion(path)
  if (!pattern) return null
  const earlier = (list: string[], choice: 'ship' | 'leaveOut') => list.filter((entry) => entry !== path && !entry.includes('*') && covers(pattern, entry)).map((entry) => ({ path: entry, choice }))[0]
  return earlier(choicesOf(platform).allowed_override_jars, 'ship') ?? earlier(choicesOf(platform).exclude, 'leaveOut') ?? null
}
const fileView = (platform: Platform, path: string, author: string | null = null) => {
  const matches = path.includes('*') ? Object.keys(candidates[platform]).filter((file) => covers(path, file)).sort() : []
  const known = candidates[platform][matches[0] ?? path]
  return { path, name: known?.name ?? null, license: known?.license ?? null, openLicense: known?.openLicense ?? false, allowlisted: known?.allowlisted ?? false, author, anyVersion: path.includes('*') ? null : anyVersion(path), matches }
}
const overrideChoices = (platform: Platform) => ({
  shipped: choicesOf(platform).allowed_override_jars.map((path) => fileView(platform, path)),
  byAuthor: permittedAuthors(platform).map((author) => ({
    author,
    files: Object.keys(candidates[platform])
      .filter((path) => candidates[platform][path].authors.includes(author) && !isChosen(platform, path))
      .map((path) => fileView(platform, path, author)),
  })),
  keptOff: choicesOf(platform).exclude.map((path) => fileView(platform, path)),
})
const notOn = (platform: Platform) =>
  Object.keys(candidates[platform]).filter(
    (path) =>
      !isChosen(platform, path) &&
      !(platform === 'modrinth' && usingModrinthBuild.has(path)) &&
      !candidates[platform][path].authors.some((author) => permittedAuthors(platform).includes(author)),
  )
// Like export::override_files_for, the files in the pack that a choice covers, not the choices.
const decidedFiles = (platform: Platform, list: 'allowed_override_jars' | 'exclude') =>
  Object.keys(candidates[platform]).filter((path) => choicesOf(platform)[list].some((choice) => covers(choice, path))).map((path) => fileView(platform, path))
const candidateView = (platform: Platform, path: string) => ({ path, ...candidates[platform][path], anyVersion: anyVersion(path), earlier: earlierChoice(platform, path) })

const modChange = (name: string, from: string | null, to: string | null) => ({ name, url: `https://www.curseforge.com/minecraft/mc-mods/${name.toLowerCase().replace(/[^a-z0-9]+/g, '-')}`, from, to, inModList: true })
const modDiff = {
  since: scenario === 'empty' ? null : 'v0.1.0',
  baseline: false,
  added: scenario === 'empty' ? [] : [modChange('Iron\'s Spells', null, null)],
  updated:
    scenario === 'empty'
      ? []
      : [
          modChange('Sodium', 'sodium-neoforge-0.6.13.jar', 'sodium-neoforge-0.6.15.jar'),
          modChange('Apotheosis', 'Apotheosis-1.21.1-8.1.1.jar', 'Apotheosis-1.21.1-8.1.2.jar'),
          // Add `manyupdates` to the URL for a release that updates hundreds of mods.
          ...Array.from({ length: mockOptions.has('manyupdates') ? 380 : 0 }, (_, i) => modChange(`Example Mod ${i + 1}`, `example-mod-${i + 1}-1.21.1-2.${i}.0.jar`, `example-mod-${i + 1}-1.21.1-2.${i}.1.jar`)),
        ],
  removed: scenario === 'empty' ? [] : [modChange('Better Clouds', null, null)],
}

let notes = scenario === 'empty' ? '' : '## Highlights\n\n- New dragon fights in the End\n- Rebalanced early armor tiers\n'

// Mirrors changelog::render in the backend.
function renderChangelog(text = notes) {
  type Change = (typeof modDiff.added)[number]
  const link = (c: Change) => (c.url ? `[${c.name}](${c.url})` : c.name)
  const sections = [
    modDiff.added.length ? `\n### Added\n${modDiff.added.map((c) => `- ${link(c)}\n`).join('')}` : '',
    modDiff.updated.length ? `\n### Updated\n${modDiff.updated.map((c) => `- ${link(c)}: ${changedParts(c.from ?? '?', c.to ?? '?').join(' to ')}\n`).join('')}` : '',
    modDiff.removed.length ? `\n### Removed\n${modDiff.removed.map((c) => `- ${link(c)}\n`).join('')}` : '',
  ].join('')
  if (!sections) return text.trimEnd()
  return `${text.trimEnd()}${text.trim() ? '\n\n' : ''}## Mod changes\n${sections}`
}

const serverSides: { path: string; key: string | null; name: string; url: string | null; side: string; reason: string; override: string; requiredBy: string[] }[] =
  scenario === 'empty'
    ? []
    : [
        { path: 'mods/sodium-neoforge-0.6.15.jar', key: 'cf:394468', name: 'Sodium', url: 'https://www.curseforge.com/minecraft/mc-mods/sodium', side: 'client', reason: 'Modrinth: server unsupported', override: 'auto', requiredBy: [] },
        { path: 'mods/iris-neoforge-1.8.1.jar', key: 'cf:455508', name: 'Iris Shaders', url: 'https://www.curseforge.com/minecraft/mc-mods/irisshaders', side: 'client', reason: 'Modrinth: server unsupported', override: 'auto', requiredBy: [] },
        { path: 'mods/shouldersurfing-neoforge-4.5.0.jar', key: 'cf:243190', name: 'Shoulder Surfing Reloaded', url: null, side: 'client', reason: 'Marked client-only', override: 'client', requiredBy: [] },
        { path: 'mods/Apotheosis-1.21.1-8.1.2.jar', key: 'cf:313970', name: 'Apotheosis', url: null, side: 'both', reason: 'CurseForge: tagged Client and Server', override: 'auto', requiredBy: [] },
        { path: 'mods/athena-neoforge-1.21-4.0.2.jar', key: 'cf:841890', name: 'Athena', url: null, side: 'both', reason: 'Required by Chipped, which is needed on the server (Modrinth: server unsupported)', override: 'auto', requiredBy: ['Chipped'] },
        { path: 'mods/chipped-neoforge-1.21.1-4.0.2.jar', key: 'cf:456956', name: 'Chipped', url: null, side: 'both', reason: 'Modrinth: runs on both', override: 'auto', requiredBy: [] },
        {
          path: 'mods/sliblib-neoforge-1.21.1-3.0.1.jar',
          key: 'cf:1173405',
          name: 'S-Lib',
          url: null,
          side: 'both',
          reason: 'Required by Mutant Skeleton Armor Tweaks, Quests & Teams Fixes and 2 other server mods (Modrinth: server unsupported)',
          override: 'auto',
          requiredBy: ['Mutant Skeleton Armor Tweaks', 'Quests & Teams Fixes', 'Simply Bows', 'Simply Swords'],
        },
        { path: 'mods/simplytooltips-neoforge-1.21.1-0.1.5.jar', key: 'cf:1035547', name: 'Simply Tooltips', url: null, side: 'client', reason: "Marked client-only, but Simply Bows and Simply Swords require it, so the server won't start", override: 'client', requiredBy: ['Simply Bows', 'Simply Swords'] },
        ...(mockOptions.has('manymods')
          ? Array.from({ length: 400 }, (_, i) => {
              const n = String(i + 1).padStart(3, '0')
              return {
                path: `mods/synthetic-mod-${n}-neoforge-1.21.1-1.0.0.jar`,
                key: `cf:${9000000 + i}`,
                name: `Synthetic Mod ${n}`,
                url: null,
                side: i % 5 === 0 ? 'client' : 'both',
                reason: i % 5 === 0 ? 'Modrinth: server unsupported' : 'Modrinth: runs on both',
                override: 'auto',
                requiredBy: [],
              }
            })
          : []),
      ]

// A logo drawn inline, so the view never waits on CurseForge's image CDN.
const logo = (letter: string, color: string) =>
  `data:image/svg+xml,${encodeURIComponent(`<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 28 28"><rect width="28" height="28" rx="4" fill="${color}"/><text x="14" y="19" font-family="sans-serif" font-size="14" font-weight="700" fill="#fff" text-anchor="middle">${letter}</text></svg>`)}`

const authorsOf: Record<number, string[]> = {
  313970: ['Shadows_of_Fire'],
  283644: ['Shadows_of_Fire'],
  394468: ['jellysquid3', 'IMS'],
  455508: ['coderbot', 'IMS'],
  855414: ['iron431'],
  238222: ['mezz'],
  243190: ['Exopandora'],
  438180: ['Qendolin'],
  453763: ['FreshLX'],
  627557: ['EminGT'],
  328085: ['simibubi'],
  688231: ['IThundxr', 'Slimeist'],
  486392: ['Jozufozu'],
}

type MockMod = { path: string; projectId: number; fileId: number; name: string; url: string | null; logo: string; releaseType: string; requires: number[]; newer: { fileId: number; fileName: string; releaseType: string; fileDate: null }[] }
const newer = (fileId: number, fileName: string, releaseType = 'release') => ({ fileId, fileName, releaseType, fileDate: null })
const cfUrl = (slug: string) => `https://www.curseforge.com/minecraft/mc-mods/${slug}`
let installedMods: MockMod[] =
  scenario === 'empty'
    ? []
    : [
        { path: 'mods/Apotheosis-1.21.1-8.1.2.jar', projectId: 313970, fileId: 8826922, name: 'Apotheosis', url: cfUrl('apotheosis'), logo: logo('A', '#7a4b2a'), releaseType: 'release', requires: [283644], newer: [newer(8993983, 'Apotheosis-1.21.1-8.9.0.jar')] },
        { path: 'mods/Placebo-1.21.1-9.9.1.jar', projectId: 283644, fileId: 8800001, name: 'Placebo', url: cfUrl('placebo'), logo: logo('P', '#5b6b8a'), releaseType: 'release', requires: [], newer: [] },
        { path: 'mods/sodium-neoforge-0.6.15.jar', projectId: 394468, fileId: 8591792, name: 'Sodium', url: cfUrl('sodium'), logo: logo('S', '#3f6e4e'), releaseType: 'beta', requires: [], newer: [newer(8756580, 'sodium-neoforge-0.8.13+mc1.21.1.jar')] },
        { path: 'mods/iris-neoforge-1.8.1.jar', projectId: 455508, fileId: 8700000, name: 'Iris Shaders', url: cfUrl('irisshaders'), logo: logo('I', '#6a3f8a'), releaseType: 'release', requires: [394468], newer: [] },
        ...(scenario === 'dirty'
          ? [{ path: 'mods/iris-neoforge-1.8.0.jar', projectId: 455508, fileId: 8600500, name: 'Iris Shaders', url: cfUrl('irisshaders'), logo: logo('I', '#6a3f8a'), releaseType: 'release', requires: [394468], newer: [] }]
          : []),
        { path: 'mods/irons_spellbooks-1.21.1-3.4.0.jar', projectId: 855414, fileId: 8600000, name: "Iron's Spells 'n Spellbooks", url: cfUrl('irons-spells-n-spellbooks'), logo: logo('I', '#8a3f3f'), releaseType: 'release', requires: [], newer: [newer(8990000, 'irons_spellbooks-1.21.1-3.5.0-beta.2.jar', 'beta'), newer(8950001, 'irons_spellbooks-1.21.1-3.4.2.jar')] },
        // A compat mod that needs both Apotheosis and Iron's, so disabling Placebo reaches it through Apotheosis.
        { path: 'mods/irons_apothic_invaders_1.0.0.jar', projectId: 1137522, fileId: 8610000, name: "Iron's Apothic Invaders", url: cfUrl('irons-apothic-invaders'), logo: logo('I', '#5f3f7f'), releaseType: 'release', requires: [313970, 855414], newer: [] },
        { path: 'mods/jei-1.21.1-neoforge-19.21.0.247.jar', projectId: 238222, fileId: 8650000, name: 'Just Enough Items (JEI)', url: cfUrl('jei'), logo: logo('J', '#4a6a2a'), releaseType: 'release', requires: [], newer: [] },
        { path: 'mods/shouldersurfing-neoforge-4.5.0.jar', projectId: 243190, fileId: 8500000, name: 'Shoulder Surfing Reloaded', url: null, logo: logo('S', '#2a5a6a'), releaseType: 'release', requires: [], newer: [] },
        { path: 'mods/betterclouds-neoforge-1.3.2.jar.disabled', projectId: 438180, fileId: 8400000, name: 'Better Clouds', url: cfUrl('better-clouds'), logo: logo('B', '#5a7a9a'), releaseType: 'release', requires: [], newer: [newer(8800500, 'betterclouds-neoforge-1.3.4.jar')] },
        { path: 'resourcepacks/FreshAnimations_v1.9.4.zip', projectId: 453763, fileId: 8300000, name: 'Fresh Animations', url: cfUrl('fresh-animations'), logo: logo('F', '#9a6a2a'), releaseType: 'release', requires: [], newer: [] },
        { path: 'shaderpacks/ComplementaryReimagined_r5.5.1.zip', projectId: 627557, fileId: 8200000, name: 'Complementary Shaders - Reimagined', url: cfUrl('complementary-reimagined'), logo: logo('C', '#2a4a7a'), releaseType: 'release', requires: [], newer: [newer(8950000, 'ComplementaryReimagined_r5.6.zip')] },
        ...(mockOptions.has('manymods')
          ? Array.from({ length: 450 }, (_, i) => {
              const n = String(i + 1).padStart(3, '0')
              const projectId = 9000000 + i
              return {
                path: `mods/synthetic-mod-${n}-neoforge-1.21.1-1.0.${i % 10}.jar`,
                projectId,
                fileId: 9100000 + i,
                name: `Synthetic Mod ${n}`,
                url: cfUrl(`synthetic-mod-${n}`),
                logo: logo('M', '#4d6b2f'),
                releaseType: 'release',
                requires: [],
                newer: [],
              }
            })
          : []),
      ]

// The empty scenario is a fresh pack without Better Compatibility Checker, so it has no version yet.
// Ready has bumped past the last release; dirty still reports it, so publishing would reuse the tag.
const bcc = { installed: scenario !== 'empty', version: scenario === 'empty' ? null : scenario === 'ready' ? '0.2.0' : (fx.version as string | null) }

// A copy of version_problem in pack.rs.
function versionProblem(raw: string) {
  const version = raw.trim()
  if (!version) return 'Enter a version.'
  if (/[\s\p{Cc}]/u.test(version)) return "Versions can't contain spaces."
  if (/[~^:?*[\\"<>|/]/.test(version)) return 'Versions can\'t contain any of ~ ^ : ? * [ \\ " < > | /.'
  if (version.includes('..') || version.includes('@{')) return "Versions can't contain .. or @{."
  if (version.endsWith('.') || version.endsWith('.lock')) return "Versions can't end in . or .lock."
  return null
}

function mockJob(job: string, lines: string[], message: string, change: () => void) {
  emit('job-state', { job, state: 'running', message: null })
  lines.forEach((text, i) => setTimeout(() => emit('job-log', { job, stream: 'info', text }), 150 * (i + 1)))
  setTimeout(() => {
    change()
    emit('job-state', { job, state: 'done', message })
  }, 150 * (lines.length + 2))
}

// Mirrors Jobs::enqueue: a change you ask for mid-run joins the run, which ends once none are left.
const modChanges: { id: number; lines: string[]; message: string; change: () => void }[] = []
let modsRunning = false
let nextChangeId = 1

function queueModChange(lines: string[], message: string, change: () => void): number {
  const id = nextChangeId++
  modChanges.push({ id, lines, message, change })
  if (modsRunning) return id
  modsRunning = true
  emit('job-state', { job: 'mods', state: 'running', message: null })
  const messages: string[] = []
  const next = () => {
    const item = modChanges.shift()
    if (!item) {
      modsRunning = false
      emit('job-state', { job: 'mods', state: 'done', message: messages.join(' ') })
      return
    }
    emit('job-item', { job: 'mods', id: item.id, state: 'started' })
    item.lines.forEach((text, i) => setTimeout(() => emit('job-log', { job: 'mods', stream: 'info', text }), 150 * (i + 1)))
    setTimeout(() => {
      item.change()
      emit('job-item', { job: 'mods', id: item.id, state: 'finished' })
      if (item.message) messages.push(item.message)
      next()
    }, 150 * (item.lines.length + 2))
  }
  next()
  return id
}

function cancelModChange(id: number): boolean {
  const index = modChanges.findIndex((c) => c.id === id)
  if (index >= 0) modChanges.splice(index, 1)
  return index >= 0
}

type MockProject = { projectId: number; name: string; summary: string; authors: string[]; downloads: number; updated: string; kind: string; fileName: string | null; releaseType?: string; requires?: number[] }
// prettier-ignore
const catalog: MockProject[] = [
  { projectId: 313970, name: 'Apotheosis', summary: 'All things that should have been.', authors: ['Shadows_of_Fire'], downloads: 135562157, updated: '2026-10-04T05:31:43Z', kind: 'mods', fileName: 'Apotheosis-1.21.1-8.9.0.jar', requires: [283644] },
  { projectId: 328085, name: 'Create', summary: 'Aesthetic technology that empowers the player.', authors: ['simibubi'], downloads: 162400000, updated: '2026-09-30T12:00:00Z', kind: 'mods', fileName: 'create-1.21.1-6.0.6.jar', requires: [486392] },
  { projectId: 688231, name: "Create: Steam 'n' Rails", summary: 'Adding depth to Create\'s rail network & steam system.', authors: ['IThundxr', 'Slimeist'], downloads: 41800000, updated: '2026-09-18T09:00:00Z', kind: 'mods', fileName: 'Steam_Rails-1.7.0+neoforge-mc1.21.1.jar', requires: [328085] },
  { projectId: 486392, name: 'Flywheel', summary: 'An overhauled rendering engine for Minecraft mods.', authors: ['Jozufozu'], downloads: 98000000, updated: '2026-09-12T09:00:00Z', kind: 'mods', fileName: 'flywheel-neoforge-1.21.1-1.0.4.jar' },
  { projectId: 238222, name: 'Just Enough Items (JEI)', summary: 'View items and recipes.', authors: ['mezz'], downloads: 389000000, updated: '2026-10-10T09:00:00Z', kind: 'mods', fileName: 'jei-1.21.1-neoforge-19.21.0.247.jar' },
  { projectId: 520110, name: 'Farmer\'s Delight', summary: 'A gentle expansion to farming and cooking in Minecraft.', authors: ['vectorwing'], downloads: 120000000, updated: '2026-08-20T09:00:00Z', kind: 'mods', fileName: 'FarmersDelight-1.21.1-1.2.9.jar' },
  { projectId: 551736, name: 'Distant Horizons', summary: 'See farther without turning your game into a slide show.', authors: ['James Seibel'], downloads: 24000000, updated: '2026-10-08T09:00:00Z', kind: 'mods', fileName: 'DistantHorizons-2.4.0-b-1.21.1-fabric-neoforge.jar', releaseType: 'beta' },
  { projectId: 404465, name: 'FTB Quests', summary: 'Questing mod that lets pack authors write a quest book.', authors: ['FTB'], downloads: 87000000, updated: '2026-07-01T09:00:00Z', kind: 'mods', fileName: null },
  { projectId: 855414, name: "Iron's Spells 'n Spellbooks", summary: 'Upgrade your magic with 80+ spells, scrolls and spellbooks.', authors: ['iron431'], downloads: 61000000, updated: '2026-10-01T09:00:00Z', kind: 'mods', fileName: 'irons_spellbooks-1.21.1-3.5.0.jar' },
  { projectId: 453763, name: 'Fresh Animations', summary: 'Breathing new life into the mobs of Minecraft.', authors: ['FreshLX'], downloads: 18000000, updated: '2026-09-01T09:00:00Z', kind: 'resourcepacks', fileName: 'FreshAnimations_v1.9.4.zip' },
  { projectId: 1015157, name: 'Paxi (NeoForge) [1.20.4 - 1.21.1 ONLY]', summary: 'Load data packs and resource packs globally, in every world.', authors: ['YUNGNICKYOUNG'], downloads: 9800000, updated: '2026-06-02T09:00:00Z', kind: 'mods', fileName: 'Paxi-1.21.1-NeoForge-5.1.3.jar', requires: [1015100] },
  { projectId: 1015100, name: "YUNG's API (NeoForge) [1.20.4 - 1.21.1 ONLY]", summary: "Common code for YUNG's mods.", authors: ['YUNGNICKYOUNG'], downloads: 41000000, updated: '2026-06-02T09:00:00Z', kind: 'mods', fileName: 'YungsApi-1.21.1-NeoForge-5.1.9.jar' },
  { projectId: 354339, name: 'Open Loader', summary: 'Load data and resource packs from a global folder.', authors: ['Darkhax'], downloads: 21000000, updated: '2026-05-11T09:00:00Z', kind: 'mods', fileName: 'OpenLoader-neoforge-1.21.1-21.1.3.jar' },
  { projectId: 627557, name: 'Complementary Shaders - Reimagined', summary: 'Complementary with the classic looks.', authors: ['EminGT'], downloads: 32000000, updated: '2026-09-21T09:00:00Z', kind: 'shaderpacks', fileName: 'ComplementaryReimagined_r5.6.zip' },
]
const colors = ['#7a4b2a', '#5b6b8a', '#3f6e4e', '#6a3f8a', '#8a3f3f', '#4a6a2a', '#2a5a6a', '#9a6a2a', '#2a4a7a']
const projectLogo = (p: MockProject) => logo(p.name[0], showcaseTile(p.projectId) ?? colors[p.projectId % colors.length])

// The mock keeps CurseForge's numeric IDs inside and speaks the app's cf: and mr: keys at its edge.
const fileOf = (request: { file?: string; project?: string }) =>
  request.file ? Number(request.file.replace(/^cf:/, '')) : Number(String(request.project).replace(/^(cf|mr):/, '')) * 10
const toFile = (f: { fileId: number; fileName: string | null; releaseType: string; fileDate: string | null }, onModrinth: boolean | null = null) => ({
  file: `cf:${f.fileId}`,
  fileName: f.fileName,
  releaseType: f.releaseType,
  fileDate: f.fileDate,
  onModrinth,
})
// In the dirty scenario, Modrinth hasn't caught up with the newest file of Iron's Spells, only the one before it.
const behindOnModrinth = new Set(scenario === 'dirty' ? ['mods/irons_spellbooks-1.21.1-3.4.0.jar'] : [])

function searchMods(request: { platform: Platform; text: string; kind: string; category: string | null; sort: string; index: number }) {
  const text = request.text.trim().toLowerCase()
  const sorted = catalog
    .filter((p) => p.fileName && p.kind === request.kind && (!text || p.name.toLowerCase().includes(text) || p.summary.toLowerCase().includes(text)))
    .sort((a, b) => (request.sort === 'updated' ? b.updated.localeCompare(a.updated) : b.downloads - a.downloads))
  const modrinth = request.platform === 'modrinth'
  const results = sorted.slice(request.index, request.index + 8).map((p) => {
    const slug = p.name.toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-|-$/g, '')
    return {
      key: `${modrinth ? 'mr' : 'cf'}:${p.projectId}`,
      name: p.name,
      slug,
      summary: p.summary,
      authors: p.authors,
      downloads: p.downloads,
      updated: p.updated,
      logo: projectLogo(p),
      url: modrinth ? `https://modrinth.com/project/${slug}` : cfUrl(slug),
      // Modrinth's search doesn't name a file, so packraven picks one when you install.
      file: modrinth ? null : toFile({ fileId: p.projectId * 10, fileName: p.fileName, releaseType: p.releaseType ?? 'release', fileDate: null }),
    }
  })
  const nextIndex = request.index + 8 < sorted.length ? request.index + 8 : null
  return new Promise((resolve) => setTimeout(() => resolve({ results, nextIndex }), 250))
}

// Mirrors mod_updates::plan's dependency walk over the mock catalog.
function installPlan(fileIds: number[]) {
  const present = new Set(installedMods.map((m) => m.projectId))
  const wanted = fileIds.map((id) => catalog.find((p) => p.projectId * 10 === id)!)
  wanted.forEach((p) => present.add(p.projectId))
  const dependencies: MockProject[] = []
  for (let i = 0; i < wanted.length + dependencies.length; i++) {
    const project = [...wanted, ...dependencies][i]
    for (const id of project.requires ?? []) {
      if (present.has(id)) continue
      present.add(id)
      dependencies.push(catalog.find((p) => p.projectId === id)!)
    }
  }
  return { wanted, dependencies }
}

const names = (projects: MockProject[]) => projects.map((p) => p.name).join(', ').replace(/, ([^,]*)$/, ' and $1')

function changeMods(requests: { fileId: number; replaces: string | null }[]): number {
  // Installs and updates both name files by number inside the mock.
  const installs = installPlan(requests.filter((r) => !r.replaces).map((r) => r.fileId))
  const added = [...installs.wanted, ...installs.dependencies]
  const message = [
    installs.wanted.length ? `Installed ${names(installs.wanted)}.` : '',
    installs.dependencies.length ? `Added ${names(installs.dependencies)} as required.` : '',
  ]
  return updateMods(
    requests.filter((r) => r.replaces).map((r) => ({ path: r.replaces!, fileId: r.fileId })),
    added.flatMap((p) => [`Downloading ${p.kind}/${p.fileName}`, `Placed ${p.kind}/${p.fileName}`]),
    message,
    () => {
      for (const p of added) {
        installedMods.push({ path: `${p.kind}/${p.fileName}`, projectId: p.projectId, fileId: p.projectId * 10, name: p.name, url: null, logo: projectLogo(p), releaseType: p.releaseType ?? 'release', requires: p.requires ?? [], newer: [] })
      }
      installedMods.sort((a, b) => a.name.localeCompare(b.name))
    },
  )
}

function updateMods(requests: { path: string; fileId: number }[], extraLines: string[] = [], extraMessage: string[] = [], extraChange = () => {}): number {
  const files = requests.map((r) => {
    const mod = installedMods.find((m) => m.path === r.path)!
    const file = mod.newer.find((f) => f.fileId === r.fileId) ?? { fileId: r.fileId, fileName: `${mod.name.replace(/\W+/g, '')}-${r.fileId}.jar` }
    return { mod, file }
  })
  return queueModChange(
    [...files.flatMap(({ mod, file }) => [`Downloading ${mod.path.slice(0, mod.path.indexOf('/'))}/${file.fileName}`, `Removed ${mod.path}`, `Placed ${file.fileName}`]), ...extraLines],
    [files.length ? (files.length <= 4 ? `Updated ${names(files.map(({ mod }) => ({ name: mod.name }) as MockProject))}.` : `Updated ${files[0].mod.name}, ${files[1].mod.name} and ${files.length - 2} more.`) : '', ...extraMessage].filter(Boolean).join(' '),
    () => {
      extraChange()
      for (const { mod, file } of files) {
        const folder = mod.path.slice(0, mod.path.indexOf('/'))
        mod.path = `${folder}/${file.fileName}${mod.path.endsWith('.disabled') ? '.disabled' : ''}`
        mod.fileId = file.fileId
        mod.newer = mod.newer.filter((f) => f.fileId > file.fileId)
      }
    },
  )
}

const preflight = {
  dirty: [
    "mods/raven_tweaks-1.2.jar isn't on CurseForge or Modrinth. In Changes, add it to Git or move it to the trash.",
    "The mods folder has two versions of one mod: iris-neoforge-1.8.0.jar and iris-neoforge-1.8.1.jar. In Mods, remove the one you don't want.",
  ],
  ready: [],
  empty: ['Set a CurseForge or Modrinth project ID in Pack settings.'],
  nopack: [],
  newerlock: [],
}[scenario]

type MockEntry = { name: string; path: string; isDir: boolean; size: number; ignored: boolean }

function addEntry(path: string, isDir: boolean) {
  const index = path.lastIndexOf('/')
  const dir = index < 0 ? '' : path.slice(0, index)
  const list = (fx.dirs[dir] ??= listDir(dir)) as MockEntry[]
  if (list.some((e) => e.path === path)) throw `${path} already exists`
  list.push({ name: path.slice(index + 1), path, isDir, size: 0, ignored: false })
  list.sort((a, b) => Number(b.isDir) - Number(a.isDir) || a.name.localeCompare(b.name))
  if (isDir) fx.dirs[path] ??= []
}

function removeEntries(paths: string[]) {
  for (const dir of Object.keys(fx.dirs)) fx.dirs[dir] = (fx.dirs[dir] as MockEntry[]).filter((e) => !paths.includes(e.path))
}

function moveEntry(from: string, to: string) {
  const entry = Object.values(fx.dirs)
    .flat()
    .find((e) => (e as MockEntry).path === from) as MockEntry | undefined
  removeEntries([from])
  addEntry(to, entry?.isDir ?? false)
  for (const dir of Object.keys(fx.dirs)) {
    if (dir !== from && !dir.startsWith(`${from}/`)) continue
    fx.dirs[to + dir.slice(from.length)] = (fx.dirs[dir] as MockEntry[]).map((e) => ({ ...e, path: to + e.path.slice(from.length) }))
    if (dir !== to) delete fx.dirs[dir]
  }
}

// A pretend mod jar, so you can try archive browsing, the image viewer and decompiling.
const jar: Record<string, [string, boolean][]> = {
  '': [['assets', true], ['com', true], ['data', true], ['META-INF', true], ['fabric.mod.json', false], ['README.md', false]],
  assets: [['example', true]],
  'assets/example': [['lang', true], ['textures', true]],
  data: [['example', true]],
  'data/example': [['recipe', true]],
  'data/example/recipe': [['fire_charge.json', false], ['stone_bricks.json', false]],
  'assets/example/lang': [['en_us.json', false]],
  'assets/example/textures': [['block', true]],
  'assets/example/textures/block': [['fire.png', false], ['fire.png.mcmeta', false], ['stone.png', false]],
  com: [['example', true]],
  'com/example': [['ExampleMod$Inner.class', false], ['ExampleMod.class', false]],
  'META-INF': [['MANIFEST.MF', false]],
}

function splitArchive(path: string) {
  const parts = path.split('/')
  const end = parts.findIndex((p) => /\.(jar|zip)$/i.test(p))
  return end < 0 ? null : { archive: parts.slice(0, end + 1).join('/'), inner: parts.slice(end + 1).join('/') }
}

function listDir(path: string) {
  const inside = splitArchive(path)
  if (inside) {
    return (showcaseJarDir(inside.archive, inside.inner) ?? jar[inside.inner] ?? []).map(([name, isDir]) => ({ name, path: `${path}/${name}`, isDir, size: 1024, ignored: false, archive: false, archived: true }))
  }
  const fallback: Record<string, MockEntry[]> = {
    mods: [{ name: 'example-mod.jar', path: 'mods/example-mod.jar', isDir: false, size: 40960, ignored: false }],
    logs: [
      { name: '2026-10-13-1.log.gz', path: 'logs/2026-10-13-1.log.gz', isDir: false, size: 812, ignored: true },
      { name: 'latest.log', path: 'logs/latest.log', isDir: false, size: 4096, ignored: true },
    ],
  }
  const fixture = [...((fx.dirs[path] as MockEntry[] | undefined) ?? fallback[path] ?? [])]
  const listed = showcaseDir(path, fixture) ?? fixture
  if (path === '' && !showcase && !listed.some((e) => e.name === 'huge-recipes.json')) listed.push({ name: 'huge-recipes.json', path: 'huge-recipes.json', isDir: false, size: 72e6, ignored: false })
  if (path === '' && !listed.some((e) => e.name === 'README.md')) listed.push({ name: 'README.md', path: 'README.md', isDir: false, size: 2048, ignored: false })
  return listed.map((e) => ({ ...e, archive: !e.isDir && /\.(jar|zip)$/i.test(e.name), archived: false }))
}

const packLoaderIds = { paxi: [418881, 515708, 1015157], openloader: [354339], globalpacks: [317134], kubejs: [238086] }

// The fixtures list the pack folders in resourcepacks without their contents, so we count every
// folder there as a pack, and pretend options.txt turns on only Raven's Resources.
const enabledResourcePacks = new Set(["Raven's Resources"])

function normalizeMockVersion(value: string | null | undefined): string | null {
  if (!value) return null
  const trimmed = value.trim().replace(/^v/i, '').trim()
  return trimmed || null
}

let mockTaskSyncedAt = Date.now() - 18_000
let mockTaskUnpushed = 0
let mockColumns: TaskColumn[] = [
  { id: 'todo', title: 'To do', done: false },
  { id: 'doing', title: 'In progress', done: false },
  { id: 'done', title: 'Done', done: true },
]
const mockCollaborators = ['muon-rw', 'kestrel', 'rowan']
const mockNow = Date.now()
const mockPriorityRank = { critical: 0, high: 1, normal: 2, low: 3 } as const
const mockIsDone = (status: string) => mockColumns.find((c) => c.id === status)?.done ?? status === 'done'
const mockTasks: Task[] =
  scenario === 'empty'
    ? []
    : scenario === 'ready'
      ? [
          {
            id: '019500000101-7f2a',
            code: '#7f2a',
            title: 'Audit FTB Quests chapter 3 rewards for multiplayer scaling',
            notes: 'Deferred until after the next release.',
            status: 'todo',
            priority: 'normal',
            tags: ['balance', 'content'],
            targetVersion: null,
            assignee: null,
            order: 'n',
            links: [{ kind: 'file', target: 'config/ftbquests/quests/chapters/' }],
            subtasks: [],
            changelogged: false,
            archived: false,
            createdBy: 'muon-rw',
            createdAt: mockNow - 86_400_000,
            updatedAt: mockNow - 3_600_000,
          },
          {
            id: '019500000102-8b3c',
            code: '#8b3c',
            title: 'Rebalance early iron & leather armor tiers',
            notes: 'Smoothed progression gap between leather and iron in early dungeons.',
            status: 'done',
            priority: 'normal',
            tags: ['balance'],
            targetVersion: fx.version,
            assignee: 'kestrel',
            order: 'o',
            links: [],
            subtasks: [],
            changelogged: true,
            archived: false,
            createdBy: 'kestrel',
            createdAt: mockNow - 172_800_000,
            updatedAt: mockNow - 7_200_000,
          },
        ]
      : [
          {
            id: '019500000001-4a9e',
            code: '#4a9e',
            title: 'Fix dedicated server crash from Sound Physics Remastered',
            notes: 'Dedicated server threw NoClassDefFoundError on a client class during chunk sound tick. Added client-only override in Server; needs a 10-minute test run with two clients.',
            status: 'doing',
            priority: 'critical',
            tags: ['bug'],
            targetVersion: fx.version,
            assignee: 'muon-rw',
            order: 'n',
            links: [
              { kind: 'mod', target: 'Sound Physics Remastered' },
              { kind: 'file', target: 'packraven.toml' },
            ],
            subtasks: [
              { id: 's1', text: 'Mark mod as client-only in Server overrides', done: true },
              { id: 's2', text: 'Rebuild server pack and boot offline test server', done: true },
              { id: 's3', text: 'Join with test client and verify cave reverb still works', done: false },
            ],
            changelogged: false,
            archived: false,
            createdBy: 'muon-rw',
            createdAt: mockNow - 86_400_000 * 2,
            updatedAt: mockNow - 900_000,
          },
          {
            id: '019500000002-9c12',
            code: '#9c12',
            title: 'Resolve duplicate Iris Shaders jar in mods folder',
            notes: 'CurseForge rejects uploads when two versions of the same mod exist in mods/. Keep iris-neoforge-1.8.1.jar and drop the older copy.',
            status: 'todo',
            priority: 'critical',
            tags: ['bug'],
            targetVersion: fx.version,
            assignee: null,
            order: 'n',
            links: [{ kind: 'mod', target: 'Iris Shaders' }],
            subtasks: [],
            changelogged: false,
            archived: false,
            createdBy: 'rowan',
            createdAt: mockNow - 86_400_000,
            updatedAt: mockNow - 1_800_000,
          },
          {
            id: '019500000003-2d71',
            code: '#2d71',
            title: 'Rebalance End dragon & bastion loot tables',
            notes: 'Mythic Apotheosis drops from the dragon let players skip mid-tier progression. Swap for arcane essence and replace vanilla netherite template in bastions.',
            status: 'doing',
            priority: 'high',
            tags: ['balance'],
            targetVersion: fx.version,
            assignee: 'kestrel',
            order: 'o',
            links: [{ kind: 'file', target: 'kubejs/server_scripts/end_loot.js' }],
            subtasks: [
              { id: 's4', text: 'Remove mythic material from ender_dragon table', done: true },
              { id: 's5', text: 'Tune bastion_treasure mold weights', done: false },
              { id: 's6', text: 'Check JEI loot preview in-game', done: false },
            ],
            changelogged: false,
            archived: false,
            createdBy: 'kestrel',
            createdAt: mockNow - 86_400_000 * 3,
            updatedAt: mockNow - 3_600_000,
          },
          {
            id: '019500000004-6f08',
            code: '#6f08',
            title: "Add KubeJS recipe bridge for Create brass & Iron's Spells",
            notes: 'Allow pressing arcane ingots on a mechanical press so magic and tech paths connect in chapter 2.',
            status: 'doing',
            priority: 'normal',
            tags: ['content'],
            targetVersion: fx.version,
            assignee: 'muon-rw',
            order: 'p',
            links: [{ kind: 'file', target: 'kubejs/server_scripts/recipes_bridge.js' }],
            subtasks: [
              { id: 's7', text: 'Add mechanical press recipe', done: true },
              { id: 's8', text: 'Verify no recipe ID conflicts in server log', done: false },
            ],
            changelogged: false,
            archived: false,
            createdBy: 'muon-rw',
            createdAt: mockNow - 86_400_000 * 2,
            updatedAt: mockNow - 5_400_000,
          },
          {
            id: '019500000005-b14c',
            code: '#b14c',
            title: `Draft ${fx.version} highlights & Discord announcement copy`,
            notes: 'Summarize new End dragon fights, early armor rebalance, and server pack availability.',
            status: 'todo',
            priority: 'normal',
            tags: ['content'],
            targetVersion: fx.version,
            assignee: 'rowan',
            order: 'o',
            links: [{ kind: 'file', target: 'changelog.md' }],
            subtasks: [],
            changelogged: false,
            archived: false,
            createdBy: 'rowan',
            createdAt: mockNow - 43_200_000,
            updatedAt: mockNow - 7_200_000,
          },
          {
            id: '019500000006-e3a0',
            code: '#e3a0',
            title: 'Profile Sodium 0.6.15 beta frametimes with Complementary Unbound',
            notes: 'Check water reflections and chunk border flicker before moving off Sodium 0.6.13.',
            status: 'todo',
            priority: 'high',
            tags: ['performance', 'bug'],
            targetVersion: fx.version,
            assignee: 'rowan',
            order: 'p',
            links: [{ kind: 'mod', target: 'Sodium' }],
            subtasks: [
              { id: 's9', text: 'Launch client with Complementary Unbound enabled', done: true },
              { id: 's10', text: 'Fly across 3 biomes and check frametime stability', done: false },
            ],
            changelogged: false,
            archived: false,
            createdBy: 'muon-rw',
            createdAt: mockNow - 86_400_000,
            updatedAt: mockNow - 2_400_000,
          },
          {
            id: '019500000007-5c2b',
            code: '#5c2b',
            title: 'Audit FTB Quests chapter 3 rewards for multiplayer scaling',
            notes: 'Deferred so it does not hold up the current build.',
            status: 'todo',
            priority: 'low',
            tags: ['balance', 'content'],
            targetVersion: null,
            assignee: null,
            order: 'q',
            links: [{ kind: 'file', target: 'config/ftbquests/quests/chapters/' }],
            subtasks: [],
            changelogged: false,
            archived: false,
            createdBy: 'kestrel',
            createdAt: mockNow - 86_400_000 * 4,
            updatedAt: mockNow - 86_400_000,
          },
          {
            id: '019500000008-1e7f',
            code: '#1e7f',
            title: 'Rebalance early iron & leather armor tiers',
            notes: 'Smoothed progression gap between leather and iron in early dungeons.',
            status: 'done',
            priority: 'normal',
            tags: ['balance'],
            targetVersion: fx.version,
            assignee: 'kestrel',
            order: 'n',
            links: [{ kind: 'file', target: 'kubejs/startup_scripts/armor_tiers.js' }],
            subtasks: [],
            changelogged: true,
            archived: false,
            createdBy: 'kestrel',
            createdAt: mockNow - 86_400_000 * 5,
            updatedAt: mockNow - 86_400_000 * 2,
          },
          {
            id: '019500000009-3b8d',
            code: '#3b8d',
            title: 'Trim unused EMI recipe categories from 0.0.9',
            notes: 'Completed and archived from the previous release.',
            status: 'done',
            priority: 'low',
            tags: ['performance'],
            targetVersion: '0.0.9',
            assignee: 'muon-rw',
            order: 'o',
            links: [],
            subtasks: [],
            changelogged: true,
            archived: true,
            createdBy: 'muon-rw',
            createdAt: mockNow - 86_400_000 * 14,
            updatedAt: mockNow - 86_400_000 * 10,
          },
        ]

function mockTaskBoard(): TaskBoard {
  const collaborators = [...new Set([...mockCollaborators, ...mockTasks.map((t) => t.assignee).filter((a): a is string => !!a)])]
  return {
    columns: structuredClone(mockColumns),
    tasks: structuredClone(mockTasks).sort((a, b) => a.order.localeCompare(b.order) || a.createdAt - b.createdAt),
    collaborators,
    me: 'muon-rw',
    sync: {
      hasGit: true,
      hasRemote: scenario !== 'empty',
      remoteName: scenario !== 'empty' ? 'origin' : null,
      unpushed: mockTaskUnpushed,
      syncedAt: scenario !== 'empty' ? mockTaskSyncedAt : null,
      offline: false,
      error: null,
    },
  }
}

function packFolder(path: string, canCreate = true) {
  const isPack = (e: MockEntry) => e.isDir && (path === 'resourcepacks' || listDir(e.path).some((f) => f.name === 'pack.mcmeta'))
  const packs = fx.dirs[path] ? listDir(path).filter((e) => isPack(e) || /\.zip$/i.test(e.name)) : []
  const enabled = (name: string) => (path === 'resourcepacks' ? enabledResourcePacks.has(name) : undefined)
  return { path, exists: !!fx.dirs[path], canCreate, packs: packs.map((e) => ({ path: e.path, name: e.name, zipped: !e.isDir, enabled: enabled(e.name) })) }
}

function packLoaders(kind: 'data' | 'resource') {
  const installed = (id: keyof typeof packLoaderIds) =>
    (id === 'kubejs' && !!fx.dirs['kubejs']) || installedMods.some((m) => packLoaderIds[id].includes(m.projectId))
  const folders = {
    paxi: kind === 'data' ? ['config/paxi/datapacks'] : ['config/paxi/resourcepacks'],
    openloader: kind === 'data' ? ['config/openloader/data'] : ['config/openloader/resources'],
    globalpacks: kind === 'data' ? ['global_packs/required_data', 'global_packs/optional_data'] : ['global_packs/required_resources'],
  }
  const names = { paxi: 'Paxi', openloader: 'Open Loader', globalpacks: 'Global Packs' }
  const standard = (Object.keys(names) as (keyof typeof names)[]).map((id) => ({
    id,
    name: names[id],
    installed: installed(id),
    projectIds: packLoaderIds[id],
    folders: folders[id].map((f) => packFolder(f)),
  }))
  return [
    ...standard,
    {
      id: 'kubejs' as const,
      name: 'KubeJS',
      installed: installed('kubejs'),
      projectIds: packLoaderIds.kubejs,
      folders: [
        {
          path: kind === 'data' ? 'kubejs/data' : 'kubejs/assets',
          exists: !!fx.dirs['kubejs'],
          canCreate: false,
          packs: [{ path: 'kubejs', name: 'KubeJS', zipped: false }],
        },
      ],
    },
  ]
}

function ensureDir(path: string, created: string[]) {
  const parts = path.split('/')
  for (let end = 1; end <= parts.length; end++) {
    const dir = parts.slice(0, end).join('/')
    const parent = parts.slice(0, end - 1).join('/')
    if (listDir(parent).some((e) => e.path === dir)) continue
    addEntry(dir, true)
    created.push(dir)
  }
}

function copyIntoPack(sources: string[], pack: string, create: boolean) {
  const created: string[] = []
  const exists = (path: string) => listDir(path.slice(0, path.lastIndexOf('/'))).some((e) => e.path === path)
  const isKubejs = pack.replace(/^\/+|\/+$/g, '') === 'kubejs'
  if (!isKubejs && !exists(`${pack}/pack.mcmeta`)) {
    if (!create) throw `${pack} isn't a pack: it has no pack.mcmeta`
    ensureDir(pack, created)
    addEntry(`${pack}/pack.mcmeta`, false)
    const text = JSON.stringify({ pack: { description: pack.split('/').pop(), pack_format: 48 } }, null, 2) + '\n'
    fx.files[`${pack}/pack.mcmeta`] = { text, size: text.length, unreadable: null, crlf: false, bom: false, archived: false, compressed: false, large: false }
  }
  const innerFiles = (inner: string): string[] => (jar[inner] ? jar[inner].flatMap(([name, isDir]) => (isDir ? innerFiles(`${inner}/${name}`) : [`${inner}/${name}`])) : [inner])
  let existing = 0
  const paths: string[] = []
  for (const source of sources) {
    const inside = source.slice(source.lastIndexOf('.jar/') + 5)
    paths.push(`${pack}/${inside}`)
    for (const file of innerFiles(inside)) {
      const target = `${pack}/${file}`
      if (exists(target)) {
        existing++
        continue
      }
      ensureDir(target.slice(0, target.lastIndexOf('/')), created)
      addEntry(target, false)
      if (!created.includes(pack)) created.push(target)
      fx.files[target] = { ...(readFile(source.slice(0, source.lastIndexOf('.jar/') + 5) + file) as object), archived: false }
    }
  }
  return new Promise((resolve) => setTimeout(() => resolve({ paths, created, existing }), 200))
}

// Exercises headings, tables, task lists, raw HTML, relative images and every kind of link.
const sampleReadme = [
  '<p align="center"><img src="mods/example-mod.jar/assets/example/textures/block/stone.png" width="64" alt="Pack icon"></p>',
  '',
  "# Raven's High Fantasy",
  '',
  'A **fantasy** pack with _dragons_, dungeons and `kubejs` tweaks. See [Installing](#installing) or the [config notes](config/apotheosis/apotheosis.cfg).',
  '',
  '![Fire](mods/example-mod.jar/assets/example/textures/block/fire.png) ![Badge](https://img.shields.io/badge/minecraft-1.21.1-green)',
  '',
  '## Installing',
  '',
  '1. Install the CurseForge app',
  '2. Import the pack',
  '   - Give it **8 GB** of memory',
  '',
  '## Roadmap',
  '',
  '- [x] Dragons',
  '- [ ] More dungeons',
  '',
  '| Mod | Version |',
  '| --- | --- |',
  '| Apotheosis | 8.1.2 |',
  '| Iron\'s Spells | 3.4.0 |',
  '',
  '> Report bugs on [GitHub](https://github.com/muon-rw/Ravens-High-Fantasy/issues).',
  '',
  '<script>alert("no")</script>',
  '',
  '```js',
  "ServerEvents.recipes(event => event.remove({ id: 'minecraft:stick' }))",
  '```',
  '',
  ...Array.from({ length: 40 }, (_, i) => `Filler paragraph ${i + 1} so the preview scrolls.\n`),
].join('\n')

function readFile(path: string) {
  const shown = showcaseFile(path)
  if (shown) return shown
  const archived = !!splitArchive(path)?.inner
  if (path.endsWith('README.md')) return { text: sampleReadme, size: sampleReadme.length, unreadable: null, crlf: false, bom: false, archived, compressed: false, large: false }
  if (path.endsWith('.gz')) {
    const log = '[12:00:00] [main/INFO] [net.minecraft.server.Main/]: Starting server\n[12:00:01] [main/WARN] [mixin/]: Reference map not found\n'
    return { text: log, size: 120, unreadable: null, crlf: false, bom: false, archived: false, compressed: true }
  }
  const binary = { text: null, size: 2048, unreadable: "This is a binary file, so packraven can't edit it.", crlf: false, bom: false, archived }
  if (path.endsWith('fire.png.mcmeta')) return { text: '{ "animation": { "frametime": 4, "interpolate": true } }', size: 60, unreadable: null, crlf: false, bom: false, archived }
  if (path.endsWith('.mcmeta') && archived) throw `${path} isn't in the archive`
  if (/\/recipe\/[^/]+\.json$/.test(path)) {
    const recipe = { type: 'minecraft:crafting_shapeless', ingredients: ['minecraft:blaze_powder', 'minecraft:coal', 'minecraft:gunpowder'], result: { id: 'minecraft:fire_charge', count: 3 } }
    const text = JSON.stringify(recipe, null, 2) + '\n'
    return (fx.files[path] as object | undefined) ?? { text, size: text.length, unreadable: null, crlf: false, bom: false, archived, compressed: false, large: false }
  }
  if (/\.(png|jar|zip|nbt|dat|class|ogg|mp4)$/.test(path)) return binary
  return (fx.files[path] as object | undefined) ?? { text: `// ${path}\n`, size: 0, unreadable: null, crlf: false, bom: false, archived }
}

// Draws a 16 px texture, or for fire.png a strip of four frames, as a PNG data URL.
// A small pixel-art landscape, drawn at 16px and scaled up the way a pack author's icon often is.
function mockServerIcon() {
  const shown = showcaseServerIcon()
  if (shown) return shown
  const canvas = document.createElement('canvas')
  canvas.width = canvas.height = 64
  const context = canvas.getContext('2d')!
  context.imageSmoothingEnabled = false
  for (let y = 0; y < 16; y++) {
    for (let x = 0; x < 16; x++) {
      const hill = 10 - Math.round(2 * Math.sin(x / 2.5))
      context.fillStyle = y < hill ? (y < 4 ? '#20291b' : '#463b1c') : y === hill ? '#7f9b5c' : (x + y) % 3 ? '#4d6b2f' : '#3c5524'
      if (y >= 3 && y <= 5 && x >= 10 && x <= 12) context.fillStyle = '#e3c46f'
      context.fillRect(x * 4, y * 4, 4, 4)
    }
  }
  return canvas.toDataURL('image/png')
}

let serverIcon: string | null = scenario === 'empty' ? null : 'pending'
let serverReadme = false
let datapackProbed = showcase
let stopMockProbe: (() => void) | null = null

// We fill the default template the app ships, the way the backend does, so the preview can't drift from it.
function mockServerReadme() {
  const downloads = !config.server.bundle_mods
  const loaderVersion = String(fx.loader).replace(/^neoforge-/, '')
  const pickLoader = `In your host's startup settings, select NeoForge ${loaderVersion} for Minecraft ${fx.minecraft}.`
  const values: Record<string, string> = {
    name: pack.name,
    version: String(fx.version),
    minecraft: String(fx.minecraft),
    loader: 'NeoForge',
    loader_version: loaderVersion,
    setup: downloads ? 'downloads our mods and installs NeoForge and Minecraft' : 'installs NeoForge and Minecraft',
    where_are_the_mods: downloads ? 'WHERE ARE THE MODS?\nThey get downloaded automatically when you start the server.' : '',
    jar_only_hosts: downloads
      ? `1. Start the server on your own computer once (see HOW TO START above) so the mods download, then stop it.\n2. Upload everything in this folder, mods included, to your host's server folder.\n3. ${pickLoader}`
      : `1. Upload everything in this folder to your host's server folder.\n2. ${pickLoader}`,
    packraven_folder: 'The run scripts use the files in the packraven folder to set up the server.',
  }
  const placeholder = /\{([a-z_]+)\}/g
  const out: string[] = []
  let dropped = false
  for (const line of defaultServerReadme.split(/\r?\n/).filter((line) => !line.trimStart().startsWith('//'))) {
    if (dropped && !line.trim()) {
      dropped = false
      continue
    }
    const filled = line.replace(placeholder, (found, key: string) => values[key] ?? found)
    dropped = !filled.trim() && /\{[a-z_]+\}/.test(line) &&!line.replace(placeholder, '').trim()
    if (!dropped) out.push(filled)
  }
  return `${out.join('\n').trim().replace(/\n/g, '\r\n')}\r\n`
}
// A fresh setup hasn't accepted the Minecraft EULA or signed in to Minecraft yet.
let eulaAccepted = scenario !== 'empty'
const javaByMajor: Record<string, string> = {}
let javaDownloadCancelled = false
// A machine with CurseForge's Java 17 and 21, a few JDKs of its own, and no Java 25.
const mockJavas = [
  { path: 'C:/curseforge/minecraft/Install/java/java-runtime-delta/bin/java.exe', major: 21, version: '21.0.8', distribution: 'Temurin', source: 'curseForge', foreignArch: null },
  { path: 'C:/Program Files/Java/graalvm-jdk-21.0.7+8.1/bin/java.exe', major: 21, version: '21.0.7', distribution: 'GraalVM', source: 'path', foreignArch: null },
  { path: 'C:/Program Files/Eclipse Adoptium/jdk-21.0.1.12-hotspot/bin/java.exe', major: 21, version: '21.0.1', distribution: 'Temurin', source: 'system', foreignArch: null },
  { path: 'C:/Users/you/.jdks/corretto-19.0.2/bin/java.exe', major: 19, version: '19.0.2', distribution: 'Corretto', source: 'intelliJ', foreignArch: null },
  { path: 'C:/curseforge/minecraft/Install/java/java-runtime-gamma/bin/java.exe', major: 17, version: '17.0.8', distribution: 'Temurin', source: 'curseForge', foreignArch: null },
  { path: 'C:/Program Files/Eclipse Adoptium/jdk-17.0.16.8-hotspot/bin/java.exe', major: 17, version: '17.0.16', distribution: 'Temurin', source: 'javaHome', foreignArch: null },
  { path: 'C:/Users/you/.gradle/jdks/eclipse_adoptium-17-amd64-windows/jdk-17.0.16+8/bin/java.exe', major: 17, version: '17.0.16', distribution: 'Temurin', source: 'gradle', foreignArch: null },
]
type MockAccount = { name: string; uuid: string }
type MockSlot = 'first' | 'second'
const mockAccountsBySlot: Record<MockSlot, MockAccount> = {
  first: { name: 'muonr', uuid: '0f6c1e5a2b3d4c5e8f9a0b1c2d3e4f50' },
  second: { name: 'RavenAlt', uuid: '7a1b2c3d4e5f60718293a4b5c6d7e8f9' },
}
const minecraftAccounts: Record<MockSlot, MockAccount | null> = {
  first: scenario === 'empty' ? null : mockAccountsBySlot.first,
  second: scenario !== 'empty' && mockOptions.get('accounts') === '2' ? mockAccountsBySlot.second : null,
}
const SIGN_IN_FIRST: Record<MockSlot, string> = {
  first: 'Sign in to Minecraft to launch the client.',
  second: 'Sign in a second Minecraft account under App settings to launch a second client.',
}
const GIB = 2 ** 30

function mockMemoryWarning(server: boolean, clients: MockSlot[]) {
  if (mockOptions.get('memory') !== 'low') return null
  const launches = [
    ...(server ? [{ process: 'server', heap: 6 * GIB }] : []),
    ...clients.map((slot) => ({ process: slot === 'first' ? 'client' : 'secondClient', heap: 8 * GIB })),
  ]
  return { available: 11.4 * GIB, needed: launches.reduce((sum, l) => sum + l.heap + GIB, 0), launches }
}
let autoUpdate = true
let discordPresence = true
let discordShowsPack = true
let discordActivity: { specific: string | null; generic: string | null } = { specific: null, generic: null }
let pickedImages = 0
let pendingAnnouncementImages: string[] = []
// The ready scenario's changelog is too long with its links, so Publish and Releases show the note about it.
// Mirrors discord::compose in the backend, without its length limits.
const composedAnnouncement = (version: string, images: string[], text = notes) => {
  const { discord } = config
  const fileUrl = `https://www.curseforge.com/minecraft/modpacks/ravens-high-fantasy/files/${7100000 + version.length}`
  const fill = (template: string) => template.replaceAll('{project_name}', pack.name).replaceAll('{name}', pack.name).replaceAll('{version}', version).replaceAll('{file_url}', fileUrl).replaceAll('{project_url}', 'https://www.curseforge.com/minecraft/modpacks/ravens-high-fantasy').trim()
  const linksStripped = scenario === 'ready'
  let rawMarkdown = renderChangelog(text).trim()
  if (discord.condense_mod_updates) {
    rawMarkdown = rawMarkdown.replace(/### Updated\n((?:- [^\n]+\n?)+)/, (_, items: string) => {
      const n = items.trim().split('\n').filter(Boolean).length
      return `Updated ${n} ${n === 1 ? 'mod' : 'mods'}\n`
    }).trimEnd()
  }
  const markdown = rawMarkdown.split('\n').map((line) => line.replace(/^#+ (.*)$/, '**$1**')).join('\n')
  const plain = linksStripped ? markdown.replace(/\[([^\[\]\n]+)\]\([^()\s]+\)/g, '$1') : markdown
  const truncated = plain.length > 3600
  const changelog = truncated ? `${plain.slice(0, plain.lastIndexOf('\n', 3600))}\n\n[Read the full changelog on CurseForge](${fileUrl})` : plain
  const description = [fill(discord.header), changelog || 'A new version is out.', fill(discord.footer)].filter(Boolean).join('\n\n')
  const attachments = images.map((path) => ({ path, filename: (path.split(/[\\/]/).pop() ?? path).replace(/[^\w.-]/g, '_') }))
  const role = discord.role_id.trim()
  const embed = {
    title: fill(discord.title) || `${pack.name} ${version}`,
    url: fileUrl,
    description,
    color: parseInt(discord.color.replace('#', ''), 16) || 0x4d6b2f,
    footer: { text: `Minecraft ${fx.minecraft}, NeoForge` },
    timestamp: new Date().toISOString(),
    thumbnail: { url: logo('R', '#4d6b2f') },
    ...(discord.show_author ? { author: { name: 'MuonR', url: 'https://www.curseforge.com/members/muonr', icon_url: logo('M', '#694d0b') } } : {}),
    ...(attachments[0] ? { image: { url: `attachment://${attachments[0].filename}` } } : {}),
  }
  const embeds = [
    embed,
    ...attachments.slice(1, 4).map((a) => ({ url: fileUrl, image: { url: `attachment://${a.filename}` } })),
  ]
  return {
    payload: {
      username: pack.name,
      // packraven leaves the webhook's own avatar alone, which only the site's captures need to show.
      ...(showcase ? { avatar_url: logo('R', '#2f5f5a') } : {}),
      content: role ? `<@&${role}>` : '',
      allowed_mentions: { parse: [], roles: role ? [role] : [] },
      embeds,
      ...(attachments.length ? { attachments: attachments.map((a, id) => ({ id, filename: a.filename })) } : {}),
    },
    attachments,
    linksStripped,
    truncated,
  }
}
// The dirty scenario has an update waiting, so screenshots cover the rail's restart button.
const mockPackravenReleases = [
  {
    version: '0.2.0',
    publishedAt: '2026-10-28',
    body: "### Added\n- Sign in to Minecraft right from the Run view\n\n### Changed\n- Test servers now use the `online-mode` from your pack's server.properties",
  },
  {
    version: '0.1.9',
    publishedAt: '2026-10-27',
    body: '### Fixed\n- Reduced number of permission prompt popups on macOS',
  },
  {
    version: '0.1.0',
    publishedAt: '2026-10-19',
    body: '### Added\n- First public build of packraven',
  },
]
let updatedFrom: string | null = new URLSearchParams(location.search).get('updated')
let currentVersion = updatedFrom ? '0.2.0' : '0.1.0'
let updatePhase: Record<string, unknown> = scenario === 'dirty' && !updatedFrom ? { phase: 'ready', version: '0.2.0' } : { phase: 'upToDate' }
const updateView = () => ({ current: currentVersion, auto: autoUpdate, supported: true, blocked: null, updatedFrom, status: updatePhase })
let cancelSignIn = () => {}

function mockImage(path: string, older = false) {
  const canvas = document.createElement('canvas')
  const frames = path.includes('fire') ? 4 : 1
  // The older version of a changed texture has a moss corner, so the image diff has a few changed pixels to show.
  canvas.width = 16
  canvas.height = 16 * frames
  const context = canvas.getContext('2d')!
  const colors = ['#d9480f', '#f08c00', '#fcc419', '#e8590c']
  for (let f = 0; f < frames; f++) {
    for (let y = 0; y < 16; y++) {
      for (let x = 0; x < 16; x++) {
        if (frames === 1) context.fillStyle = older && x < 6 && y < 6 ? ((x + y) % 3 ? '#4d6b2f' : '#7f9b5c') : (x + y) % 4 < 2 ? '#868e96' : '#495057'
        else context.fillStyle = (x * 7 + y * 3 + f * 5) % 6 < 3 ? colors[f] : 'transparent'
        context.fillRect(x, f * 16 + y, 1, 1)
      }
    }
  }
  return canvas.toDataURL('image/png')
}

function dataUrlBytes(url: string) {
  return Uint8Array.from(atob(url.split(',')[1]), (c) => c.charCodeAt(0)).buffer
}

// A short NeoForge log that grows by a line on each read, so you can watch the viewer follow it.
const sampleLog = [
  '[12:00:00] [main/INFO] [cpw.mods.modlauncher.Launcher/MODLAUNCHER]: ModLauncher running',
  '[12:00:01] [main/DEBUG] [mixin/]: Registering new injector for @SugarWrapper',
  '[12:00:02] [main/WARN] [mixin/]: Reference map \'example.refmap.json\' for example.mixins.json could not be read',
  '[12:00:03] [Render thread/ERROR] [net.minecraft.client.Minecraft/]: Failed to load texture',
  'java.io.FileNotFoundException: example:textures/block/missing.png',
  '\tat net.minecraft.server.packs.resources.ResourceManager.getResourceOrThrow(ResourceManager.java:25)',
  '\tat net.minecraft.client.renderer.texture.SimpleTexture.load(SimpleTexture.java:40)',
  '[12:00:04] [main/INFO] [net.neoforged.fml.loading.moddiscovery.ModDiscoverer/SCAN]: Mod List:',
  '\t\tName Version (Mod Id)',
  '\t\t[NoCube\'s] Realm RPG: Treasure Balloons 1.0.0 (realmrpg_balloons)',
  '[12:00:05] [Server thread/INFO] [net.minecraft.server.MinecraftServer/]: Done (3.2s)!',
]
const sampleKubejsLog = [
  '[12:00:01] [Server thread/INFO] [KubeJS Server/]: Loaded server scripts in 18 ms',
  '[12:00:02] [Server thread/ERROR] [KubeJS Server/]: ! Line 2: ReferenceError: "badVar" is not defined (server_scripts:recipes.js#2)',
  '[12:00:03] [INFO] recipes.js#5: Removed 3 recipes',
]

const mockProbejsFiles = [
  {
    path: 'kubejs/server_scripts/jsconfig.json',
    text: JSON.stringify({ compilerOptions: { allowJs: true, checkJs: false }, include: ['../probe/generated/**/*.d.ts', '**/*.js'] }),
  },
  {
    path: 'kubejs/probe/generated/events.d.ts',
    text: [
      "type SpecialItemId = 'minecraft:diamond' | 'minecraft:stick' | 'minecraft:iron_ingot' | 'minecraft:oak_planks';",
      'interface RecipeFilter { output?: SpecialItemId; input?: SpecialItemId; mod?: string; id?: string; }',
      'interface RecipeEventJS {',
      '  /** Removes all recipes matching the filter. */',
      '  remove(filter: RecipeFilter): void;',
      '  /** Registers a shaped crafting table recipe. */',
      '  shaped(output: SpecialItemId, pattern: string[], key: Record<string, SpecialItemId>): void;',
      '  /** Registers a shapeless crafting table recipe. */',
      '  shapeless(output: SpecialItemId, ingredients: SpecialItemId[]): void;',
      '}',
      'declare const ServerEvents: {',
      '  /** Fired when recipes are loaded or reloaded on the server. */',
      '  recipes(handler: (event: RecipeEventJS) => void): void;',
      '};',
    ].join('\n'),
  },
]

let logReads = 0

const sampleNbt = {
  compression: 'gzip',
  rootName: '',
  root: {
    type: 'compound',
    value: [
      [
        'servers',
        {
          type: 'list',
          value: {
            itemType: 'compound',
            items: [
              {
                type: 'compound',
                value: [
                  ['name', { type: 'string', value: 'Raven Test Server' }],
                  ['ip', { type: 'string', value: 'localhost:25565' }],
                  ['acceptTextures', { type: 'byte', value: 1 }],
                ],
              },
            ],
          },
        },
      ],
      ['DataVersion', { type: 'int', value: 3955 }],
      ['Seed', { type: 'long', value: '-1234567890123456789' }],
      ['Heights', { type: 'longArray', value: { length: 600, items: ['0', '1', '2'] } }],
    ],
  },
}

const callbacks = new Map<number, (message: unknown) => void>()
const listeners: { event: string; handler: number }[] = []

// Lets you fake backend events from the console, such as a file drag from Explorer:
// __mockEmit('tauri://drag-over', { position: { x: 300, y: 200 } })
function emit(event: string, payload: unknown) {
  for (const l of listeners.filter((l) => l.event === event)) callbacks.get(l.handler)?.({ event, id: l.handler, payload })
}

// The mock's server and client stand in for processes: they run until you stop or kill them.
let serverRunning = false
const clientRunning: Record<MockSlot, boolean> = { first: false, second: false }
const clientJob = (slot: MockSlot) => (slot === 'first' ? 'client' : 'second-client')

function startMockServer() {
  serverRunning = true
  emit('test-event', { kind: 'server-started', detail: '' })
  setTimeout(() => {
    emit('job-log', { job: 'server', stream: 'info', text: 'Done (4.213s)! For help, type "help"' })
    emit('test-event', { kind: 'server-ready', detail: '' })
  }, 400)
}

function stopMockServer() {
  serverRunning = false
  emit('test-event', { kind: 'server-stopped', detail: '' })
}

function startMockClient(slot: MockSlot = 'first') {
  clientRunning[slot] = true
  emit('test-event', { kind: 'client-started', detail: clientJob(slot) })
}

function resolvePlayer(slot: MockSlot) {
  emit('test-event', { kind: slot === 'first' ? 'player-resolved' : 'second-player-resolved', detail: minecraftAccounts[slot]!.name })
}

const noRunArgs = () => ({ clientJvmArgs: [] as string[], clientArgs: [] as string[], serverJvmArgs: [] as string[], serverArgs: [] as string[] })
let runArgs = noRunArgs()
let appRunArgs = noRunArgs()

type MockTextQuery = { pattern: string; regex: boolean; matchCase: boolean; wholeWord: boolean; include: string; exclude: string; includeIgnored: boolean; replace: string | null }
let lastReplace: { label: string; before: Record<string, string> } | null = null

function textRegex(q: MockTextQuery) {
  let body = q.regex ? q.pattern : q.pattern.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')
  if (q.wholeWord) body = `\\b(?:${body})\\b`
  try {
    return new RegExp(body, q.matchCase ? 'gu' : 'giu')
  } catch (e) {
    throw `That isn't a valid regex: ${(e as Error).message.replace(/^.*: /, '').toLowerCase()}.`
  }
}

function mockGlob(list: string) {
  const patterns = list.split(',').map((p) => p.trim().replace(/^\.?\//, '').replace(/\/$/, '')).filter(Boolean)
  const toRegex = (p: string) => new RegExp(`(^|/)${p.replace(/[.+^${}()|[\]\\]/g, '\\$&').replace(/\*\*/g, '\0').replace(/\*/g, '[^/]*').replace(/\0/g, '.*')}(/|$)`, 'i')
  return patterns.length ? patterns.map(toRegex) : null
}

function textFiles(q: MockTextQuery) {
  const include = mockGlob(q.include)
  const exclude = mockGlob(q.exclude)
  const entries = Object.values(fx.dirs).flat() as MockEntry[]
  const ignored = (path: string) => entries.some((e) => e.ignored && (path === e.path || path.startsWith(`${e.path}/`)))
  return [...new Set([...entries.filter((e) => !e.isDir).map((e) => e.path), ...Object.keys(fx.files)])]
    .filter((path) => (q.includeIgnored || !ignored(path)) && (!include || include.some((r) => r.test(path))) && !exclude?.some((r) => r.test(path)))
    .map((path) => ({ path, text: (readFile(path) as { text: string | null }).text }))
    .filter((file): file is { path: string; text: string } => file.text !== null)
    .sort((a, b) => a.path.toLowerCase().localeCompare(b.path.toLowerCase()))
}

function textMatches(text: string, q: MockTextQuery) {
  const regex = textRegex(q)
  return text.split('\n').flatMap((line, index) =>
    [...line.matchAll(regex)]
      .filter((m) => m[0])
      .map((m) => {
        const indent = line.length - line.trimStart().length
        const from = m.index! - Math.min(indent, m.index!) > 30 ? m.index! - 30 : Math.min(indent, m.index!)
        const prefix = from > Math.min(indent, m.index!) ? '…' : ''
        return {
          line: index + 1,
          column: m.index!,
          length: m[0].length,
          preview: prefix + line.slice(from, from + 250) + (from + 250 < line.length ? '…' : ''),
          start: prefix.length + m.index! - from,
          end: prefix.length + m.index! - from + m[0].length,
          replacement: q.replace === null ? null : m[0].replace(new RegExp(regex.source, regex.flags.replace('g', '')), q.regex ? q.replace : q.replace.replace(/\$/g, '$$$$')),
        }
      }),
  )
}

const handlers: Record<string, (args: Record<string, unknown>) => unknown> = {
  search_text: (a) => {
    const q = a.query as MockTextQuery
    if (!q.pattern) return { files: [], total: 0, truncated: false, searched: 0, tooLarge: 0 }
    const files = textFiles(q)
    const found = files.map((f) => ({ path: f.path, matches: textMatches(f.text, q) })).filter((f) => f.matches.length)
    return { files: found, total: found.reduce((n, f) => n + f.matches.length, 0), truncated: false, searched: files.length, tooLarge: 0 }
  },
  replace_text: (a) => {
    const q = a.query as MockTextQuery
    const before: Record<string, string> = {}
    let replaced = 0
    let missed = 0
    for (const target of a.targets as { path: string; matches: [number, number][] }[]) {
      const text = (readFile(target.path) as { text: string | null }).text ?? ''
      const wanted = new Set(target.matches.map(([line, column]) => `${line}:${column}`))
      const lines = text.split('\n')
      let hits = 0
      const next = lines.map((line, index) => {
        let out = ''
        let copied = 0
        for (const m of textMatches(line, q)) {
          if (!wanted.has(`${index + 1}:${m.column}`)) continue
          out += line.slice(copied, m.column) + m.replacement
          copied = m.column + m.length
          hits++
        }
        return out + line.slice(copied)
      })
      missed += wanted.size - hits
      if (!hits) continue
      before[target.path] = text
      fx.files[target.path] = { ...(readFile(target.path) as object), text: next.join('\n') }
      replaced += hits
    }
    const files = Object.keys(before)
    const label = `Replace in ${files.length === 1 ? files[0].slice(files[0].lastIndexOf('/') + 1) : `${files.length} items`}`
    if (files.length) lastReplace = { label, before }
    return { label, files, replaced, missed, undoable: true }
  },
  list_packs: () => (scenario === 'nopack' ? { active: null, packs: [], instancesRoot: 'C:/Instances' } : { active: activePack, packs: [pack, otherPack], instancesRoot: 'C:/Instances' }),
  switch_pack: (a) => (activePack = String(a.dir)),
  change_pack_folder: (a) => (activePack = String(a.dir)),
  resync_mod_list: () => null,
  overview: () => {
    if (scenario === 'newerlock') throw "A newer version of packraven wrote this pack's mods.lock.json. Update packraven in App settings, then try again."
    return {
      name: activePack === otherPack.dir ? otherPack.name : pack.name,
      version: bcc.version,
      bccInstalled: bcc.installed,
      kubejsInstalled: scenario !== 'empty',
      kubejsLogs: scenario !== 'empty' ? ['logs/kubejs/startup.log', 'logs/kubejs/server.log'] : [],
      minecraft: fx.minecraft,
      loader: fx.loader,
      lockCount: fx.lockCount,
      addons: scenario === 'empty' ? { mods: 0, resourcePacks: 0, shaderPacks: 0, dataPacks: 0, other: 0 } : { mods: fx.lockCount - 14, resourcePacks: 9, shaderPacks: 2, dataPacks: 3, other: 0 },
      unhosted: scenario === 'dirty' ? ['mods/raven_tweaks-1.2.jar'] : [],
      notOnCurseforge: notOn('curseforge').map((path) => candidateView('curseforge', path)),
      notOnModrinth: notOn('modrinth').map((path) => candidateView('modrinth', path)),
      modrinthError: null,
      releasesMissingModrinth: releases.filter((r) => r.modrinthMissing).length,
      releasesMissingServerPack: releases.filter((r) => r.serverPackMissing).length,
      modListError: null,
      watchError: null,
      curseforgeUnlisted: mockOptions.has('unlisted') && activePack === pack.dir,
      branch: currentBranch,
      ahead: scenario === 'dirty' && currentBranch === 'master' ? 1 : 0,
      behind: 0,
      incoming: null,
      changed: fx.changed,
      openTasks: mockTasks.filter((t) => !t.archived && !mockIsDone(t.status)).length,
      lastVersion: releases.at(-1)?.version ?? null,
      lastTag: releases.at(-1) ? `v${releases.at(-1)!.version}` : null,
      devJars: scenario === 'dirty' ? ['raven_core-dev.jar'] : [],
      projectId: config.curseforge.project_id,
      modrinthProjectId: config.modrinth.project_id,
      runningJobs: [],
      serverRunning,
      clientRunning: clientRunning.first,
      secondClientRunning: clientRunning.second,
      hooks: 'current',
    }
  },
  start_test: ({ connect, secondClient }) => {
    const clients: MockSlot[] = connect ? (secondClient ? ['first', 'second'] : ['first']) : []
    for (const slot of clients) if (!minecraftAccounts[slot]) throw SIGN_IN_FIRST[slot]
    clients.forEach(resolvePlayer)
    if (clients.includes('second')) mockJob('second-client', ['Syncing changed files to the second client\'s copy of the instance', 'Waiting for the test server to finish starting'], '', () => startMockClient('second'))
    mockJob('test', ['Syncing changed files to the test server folder'], 'Server starting', () => {
      emit('test-event', { kind: 'server-online', detail: 'true' })
      startMockServer()
      if (connect) startMockClient()
    })
    return mockMemoryWarning(true, clients)
  },
  start_client: ({ slot }) => {
    const which = (slot ?? 'first') as MockSlot
    if (!minecraftAccounts[which]) throw SIGN_IN_FIRST[which]
    resolvePlayer(which)
    mockJob(clientJob(which), [which === 'second' ? 'Launching the second client' : 'Launching the client'], '', () => startMockClient(which))
    return mockMemoryWarning(false, [which])
  },
  server_command: ({ line }) => {
    emit('job-log', { job: 'server', stream: 'info', text: `> ${line}` })
    if (line === 'stop') setTimeout(stopMockServer, 300)
  },
  reload_kubejs_server: () => {
    if (!serverRunning) throw 'the server is not running'
    emit('job-log', { job: 'server', stream: 'info', text: 'Synced KubeJS server files (1 updated, 0 removed) and sent /reload' })
    emit('job-log', { job: 'server', stream: 'out', text: '[12:00:08] [Server thread/INFO] [KubeJS Server/]: Reloaded with no KubeJS errors!' })
    return { updated: 1, removed: 0, unchanged: 0, startupChanged: false, clientChanged: false }
  },
  kubejs_context: () => ({ eventSides: {} }),
  kill_process: ({ which }) => {
    if (which === 'server') stopMockServer()
    else {
      const slot: MockSlot = which === 'second-client' ? 'second' : 'first'
      clientRunning[slot] = false
      emit('test-event', { kind: 'client-stopped', detail: clientJob(slot) })
    }
  },
  accept_minecraft_eula: () => {
    eulaAccepted = true
  },
  minecraft_accounts: () => ({ ...minecraftAccounts }),
  minecraft_sign_in: async ({ slot }) => {
    const cancelled = await new Promise<boolean>((resolve) => {
      cancelSignIn = () => resolve(true)
      setTimeout(() => resolve(false), 1500)
    })
    if (cancelled) return null
    const which = slot as MockSlot
    minecraftAccounts[which] = mockAccountsBySlot[which]
    return minecraftAccounts[which]
  },
  minecraft_sign_in_cancel: () => cancelSignIn(),
  minecraft_sign_out: ({ slot }) => {
    minecraftAccounts[slot as MockSlot] = null
  },
  get_settings: () => ({ instanceDir: pack.dir, packs: [pack.dir], installDir: 'C:/curseforge/minecraft/Install', javaByMajor: { ...javaByMajor }, defenderExcluded: [], defenderDismissed: false, minecraftEulaAccepted: eulaAccepted, editorAskMb: 50, editorMaxMb: 100, gitName: '', gitEmail: '', autoUpdate, discordPresence, discordShowsPack, runArgs: appRunArgs }),
  save_settings: (a) => {
    const saved = a.settings as { runArgs: typeof appRunArgs; javaByMajor: Record<string, string> }
    appRunArgs = saved.runArgs
    for (const major of Object.keys(javaByMajor)) delete javaByMajor[major]
    Object.assign(javaByMajor, saved.javaByMajor)
  },
  update_status: () => updateView(),
  check_for_update: () => updateView(),
  install_update: () => {
    // We play a short download so you can see the progress bar, then act as if the restart finished.
    for (let percent = 0; percent <= 100; percent += 10) {
      setTimeout(() => {
        if (percent < 100) {
          updatePhase = { phase: 'downloading', version: '0.2.0', percent }
        } else {
          updatedFrom = currentVersion
          currentVersion = '0.2.0'
          updatePhase = { phase: 'upToDate' }
        }
        emit('self-update-changed', updateView())
      }, percent * 30)
    }
  },
  set_discord_presence: ({ enabled }) => {
    discordPresence = enabled as boolean
  },
  set_discord_shows_pack: ({ enabled }) => {
    discordShowsPack = enabled as boolean
  },
  set_discord_activity: ({ specific, generic }) => {
    discordActivity = { specific: (specific as string | null) ?? null, generic: (generic as string | null) ?? null }
    void discordActivity
  },
  set_auto_update: ({ enabled }) => {
    autoUpdate = enabled as boolean
    emit('self-update-changed', updateView())
  },
  update_changelog: ({ since, through }) => {
    const s = String(since)
    const t = String(through)
    return mockPackravenReleases.filter((r) => (s && s < t ? r.version > s && r.version <= t : r.version === t))
  },
  dismiss_update_changelog: () => {
    updatedFrom = null
  },
  github_identity: () => ({ name: 'Muon', email: '1234567+muon-rw@users.noreply.github.com' }),
  git_pull_preview: () => {
    if (merging) throw 'A merge is already in progress. Finish or abort it in Git first.'
    const dirtyFiles = staged.length + unstaged.length
    return {
      incoming: { added: 1, updated: 3, removed: 0 },
      conflicts: [{ name: 'sodium-neoforge-0.6.13.jar', mine: 'sodium-neoforge-0.6.14.jar', theirs: 'sodium-neoforge-0.6.15.jar' }],
      diverged: scenario === 'dirty' || currentBranch === 'master',
      dirtyFiles,
    }
  },
  tasks_load: () => mockTaskBoard(),
  tasks_sync: () => {
    mockTaskSyncedAt = Date.now()
    mockTaskUnpushed = 0
    emit('tasks-changed', null)
    return mockTaskBoard()
  },
  task_create: (a) => {
    const input = a.input as NewTask
    const title = input.title.trim()
    if (!title) throw 'Write a task title first.'
    const now = Date.now()
    const hex = Math.floor(Math.random() * 0xffff)
      .toString(16)
      .padStart(4, '0')
    const task: Task = {
      id: `${now.toString(16)}-${hex}`,
      code: `#${hex}`,
      title,
      notes: (input.notes ?? '').trim(),
      status: input.status && mockColumns.some((c) => c.id === input.status) ? input.status : mockColumns.find((c) => !c.done)?.id ?? 'todo',
      priority: input.priority ?? 'normal',
      tags: [...new Set((input.tags ?? []).map((t) => t.trim().toLowerCase()).filter(Boolean))],
      targetVersion: normalizeMockVersion(input.targetVersion ?? null),
      assignee: input.assignee?.trim() || null,
      order: `z${mockTasks.length.toString().padStart(3, '0')}`,
      links: input.links ?? [],
      subtasks: (input.subtasks ?? []).map((text, i) => ({ id: `${hex}-${i}`, text, done: false })),
      changelogged: false,
      archived: false,
      createdBy: 'muon-rw',
      createdAt: now,
      updatedAt: now,
    }
    mockTasks.push(task)
    mockTaskSyncedAt = Date.now()
    emit('tasks-changed', null)
    return { task, board: mockTaskBoard() }
  },
  task_update: (a) => {
    const id = String(a.id)
    const patch = a.patch as TaskPatch
    const task = mockTasks.find((t) => t.id === id)
    if (!task) throw `Task ${id} wasn't found.`
    if (patch.title !== undefined) task.title = patch.title.trim()
    if (patch.notes !== undefined) task.notes = patch.notes
    if (patch.status !== undefined) task.status = patch.status
    if (patch.priority !== undefined) task.priority = patch.priority
    if (patch.tags !== undefined) task.tags = [...new Set(patch.tags.map((t) => t.trim().toLowerCase()).filter(Boolean))]
    if ('targetVersion' in patch) task.targetVersion = normalizeMockVersion(patch.targetVersion ?? null)
    if ('assignee' in patch) task.assignee = patch.assignee?.trim() || null
    if (patch.order !== undefined) task.order = patch.order
    if (patch.links !== undefined) task.links = patch.links
    if (patch.subtasks !== undefined) {
      task.subtasks = patch.subtasks
        .filter((s) => s.text.trim())
        .map((s, idx) => ({ id: s.id || `sub-${Date.now()}-${idx}`, text: s.text.trim(), done: s.done }))
    }
    if (patch.changelogged !== undefined) task.changelogged = patch.changelogged
    if (patch.archived !== undefined) task.archived = patch.archived
    task.updatedAt = Date.now()
    mockTaskSyncedAt = Date.now()
    emit('tasks-changed', null)
    return mockTaskBoard()
  },
  task_delete: (a) => {
    const id = String(a.id)
    const idx = mockTasks.findIndex((t) => t.id === id)
    if (idx >= 0) mockTasks.splice(idx, 1)
    mockTaskSyncedAt = Date.now()
    emit('tasks-changed', null)
    return mockTaskBoard()
  },
  tasks_defer: (a) => {
    const ids = a.ids as string[]
    const target = normalizeMockVersion((a.targetVersion as string | null) ?? null)
    for (const task of mockTasks) {
      if (ids.includes(task.id)) {
        task.targetVersion = target
        task.updatedAt = Date.now()
      }
    }
    mockTaskSyncedAt = Date.now()
    emit('tasks-changed', null)
    return mockTaskBoard()
  },
  tasks_archive: (a) => {
    const ids = a.ids as string[]
    const archived = Boolean(a.archived)
    for (const task of mockTasks) {
      if (ids.includes(task.id)) {
        task.archived = archived
        task.updatedAt = Date.now()
      }
    }
    mockTaskSyncedAt = Date.now()
    emit('tasks-changed', null)
    return mockTaskBoard()
  },
  tasks_set_columns: (a) => {
    const cols = (a.columns as TaskColumn[])
      .map((c) => ({ id: String(c.id), title: String(c.title).trim(), done: Boolean(c.done) }))
      .filter((c) => c.title)
    if (cols.length) {
      mockColumns = cols
      const valid = new Set(mockColumns.map((c) => c.id))
      const fallback = mockColumns.find((c) => !c.done)?.id ?? mockColumns[0].id
      for (const task of mockTasks) {
        if (!valid.has(task.status)) task.status = fallback
      }
    }
    mockTaskSyncedAt = Date.now()
    emit('tasks-changed', null)
    return mockTaskBoard()
  },
  tasks_for_version: (a) => {
    const wanted = normalizeMockVersion(String(a.version ?? ''))
    if (!wanted) return []
    return mockTasks
      .filter((t) => !t.archived && !mockIsDone(t.status) && matchesVersionFilter(t.targetVersion, wanted, false))
      .sort((a, b) => mockPriorityRank[a.priority] - mockPriorityRank[b.priority] || a.order.localeCompare(b.order))
  },
  task_add_to_changelog: (a) => {
    const task = mockTasks.find((t) => t.id === String(a.id))
    if (!task) throw `Task ${a.id} wasn't found.`
    const bullet = `- ${task.title.trim()}`
    if (!notes.split('\n').some((l) => l.trim() === bullet)) {
      notes = `${notes}${notes && !notes.endsWith('\n') ? '\n' : ''}${bullet}\n`
    }
    task.changelogged = true
    task.updatedAt = Date.now()
    emit('tasks-changed', null)
    return mockTaskBoard()
  },
  get_pack_config: () => config,
  // The real backend reclassifies every mod; the mock only settles the one you changed.
  set_side_override: (a) => {
    const mod = serverSides.find((m) => m.key === a.key)
    if (!mod || a.mode === 'auto') return
    Object.assign(mod, a.mode === 'keep' ? { side: 'both', reason: 'Kept on the server', override: 'keep' } : { side: 'client', reason: 'Marked client-only', override: 'client' })
  },
  set_condense_mod_updates: (a) => void (config.discord.condense_mod_updates = a.condense as boolean),
  save_pack_config: (a) => Object.assign(config, a.config),
  // Add `noicon` to the URL for a pack whose project has no icon.
  pack_icon: () => (mockOptions.has('noicon') ? null : activePack === pack.dir ? mockServerIcon() : logo('O', '#694d0b')),
  get_server_icon: () => (serverIcon === 'pending' ? (serverIcon = mockServerIcon()) : serverIcon),
  set_server_icon: () => (serverIcon = mockServerIcon()),
  use_project_logo_as_server_icon: () => (serverIcon = mockServerIcon()),
  remove_server_icon: () => (serverIcon = null),
  server_readme: () => ({ text: mockServerReadme(), custom: serverReadme, unknownPlaceholders: [] }),
  customize_server_readme: () => {
    serverReadme = true
  },
  server_launch: () => {
    const args = `@libraries/net/neoforged/neoforge/${fx.loader.replace(/^neoforge-/, '')}`
    return { windows: `${args}/win_args.txt`, unix: `${args}/unix_args.txt` }
  },
  // Add `nowebhook` to the URL for a pack that doesn't post to Discord.
  get_webhook: () => (mockOptions.has('nowebhook') ? null : 'https://discord.com/api/webhooks/0000/example'),
  git_version: () => '2.56.0.windows.2',
  credentials_status: () => ({ builtInApiKey: true, upload: { source: { kind: 'env', name: 'CURSEFORGE_TOKEN' }, present: true }, modrinth: { source: { kind: 'stored' }, present: scenario !== 'empty' }, github: { source: { kind: 'stored' }, present: true }, keychain: 'Windows Credential Manager' }),
  env_var_names: () => ['APPDATA', 'CF_DOWNLOAD_TOKEN', 'CURSEFORGE_TOKEN', 'PATH'],
  defender_status: () => ({ active: true, exclusionsReadable: false, missing: [], prompt: false }),
  git_overview: () => ({ status: gitStatus(), commits: fx.commits, stashes: listMockStashes() }),
  git_status: () => gitStatus(),
  git_branches: () => ({
    hasGit: true,
    hasCommits: scenario !== 'empty',
    detached: false,
    current: currentBranch,
    local: scenario === 'empty' ? [] : [currentBranch, ...localBranches.filter((b) => b !== currentBranch)],
    upstreams: { ...branchUpstreams },
    remote: remoteBranches.filter((r) => !localBranches.includes(r.name)),
  }),
  git_switch_branch: (a) => {
    const target = String(a.branch ?? '').trim()
    const isRemote = Boolean(a.remote)
    const shouldStash = Boolean(a.stash)
    if (!target) throw 'Choose a branch to switch to.'
    if (merging) throw 'Finish or abort the merge in Git before switching branches.'
    const dirty = staged.length + unstaged.length > 0
    if (target === 'quest-rework' && dirty && !shouldStash) {
      throw `You have uncommitted changes that would be overwritten by switching to ${target}. Stash them, or commit or discard them in Git first.`
    }
    let stashed = false
    if (shouldStash && dirty) {
      mockStashes.unshift({
        message: `WIP on ${currentBranch} before switching to ${target}`,
        when: 'just now',
        staged: staged.splice(0),
        unstaged: unstaged.splice(0),
        changed: fx.changed.splice(0),
      })
      stashed = true
    }
    if (isRemote) {
      const found = remoteBranches.find((r) => r.full === target)
      if (!found) throw `Branch "${target}" doesn't exist.`
      if (!localBranches.includes(found.name)) localBranches.push(found.name)
      branchUpstreams[found.name] = found.full
      currentBranch = found.name
    } else {
      if (!localBranches.includes(target)) throw `Branch "${target}" doesn't exist.`
      currentBranch = target
    }
    return { branch: currentBranch, restoredMods: false, stashed }
  },
  git_create_branch: (a) => {
    if (scenario === 'empty') throw 'Make a first commit in Git before creating a branch.'
    const name = String(a.name ?? '').trim()
    if (!name) throw 'Enter a branch name.'
    if (name === 'HEAD') throw 'HEAD is reserved by git. Choose another name.'
    if (/[\s~^:?*[\]\\]|\.\.|\/\/|@\{|^-|^\/|\/$|\/\.$|\.$|\.lock$/.test(name)) throw `"${name}" isn't a valid git branch name.`
    if (localBranches.some((b) => b.toLowerCase() === name.toLowerCase())) throw `A branch named "${name}" already exists.`
    localBranches.push(name)
    currentBranch = name
    return name
  },
  git_rename_branch: (a) => {
    const oldName = String(a.oldName ?? '').trim()
    const newName = String(a.newName ?? '').trim()
    const idx = localBranches.indexOf(oldName)
    if (idx < 0) throw `Branch "${oldName}" doesn't exist.`
    if (!newName) throw 'Enter a branch name.'
    if (newName === 'HEAD') throw 'HEAD is reserved by git. Choose another name.'
    if (/[\s~^:?*[\]\\]|\.\.|\/\/|@\{|^-|^\/|\/$|\/\.$|\.$|\.lock$/.test(newName)) throw `"${newName}" isn't a valid git branch name.`
    if (newName.toLowerCase() !== oldName.toLowerCase() && localBranches.some((b) => b.toLowerCase() === newName.toLowerCase())) {
      throw `A branch named "${newName}" already exists.`
    }
    localBranches[idx] = newName
    if (branchUpstreams[oldName]) {
      branchUpstreams[newName] = branchUpstreams[oldName]
      delete branchUpstreams[oldName]
    }
    if (currentBranch === oldName) currentBranch = newName
    return newName
  },
  git_delete_branch: (a) => {
    const name = String(a.name ?? '').trim()
    const force = Boolean(a.force)
    const deleteRemote = Boolean(a.deleteRemote)
    if (name === currentBranch) throw `Switch to another branch before deleting ${name}.`
    const idx = localBranches.indexOf(name)
    if (idx < 0) throw `Branch "${name}" doesn't exist.`
    if (name === 'quest-rework' && !force) {
      return { deleted: false, unmerged: true, remoteDeleted: false, remoteWarning: null }
    }
    localBranches.splice(idx, 1)
    const hadUpstream = !!branchUpstreams[name]
    delete branchUpstreams[name]
    return { deleted: true, unmerged: false, remoteDeleted: deleteRemote && hadUpstream, remoteWarning: null }
  },
  git_merge_preview: (a) => {
    const source = String(a.branch ?? '').trim()
    if (merging) throw 'A merge is already in progress. Finish or abort it in Git first.'
    if (staged.length + unstaged.length > 0) throw `Commit or stash your uncommitted changes before merging ${source}.`
    if (source === currentBranch) throw `Can't merge ${source} into itself.`
    if (source === '1.21.1-balance') {
      return {
        source,
        target: currentBranch,
        alreadyUpToDate: false,
        fastForward: false,
        incoming: { added: 1, updated: 1, removed: 0 },
        conflicts: [{ name: 'Sodium', mine: 'sodium-neoforge-0.6.15.jar', theirs: 'sodium-neoforge-0.6.16.jar' }],
      }
    }
    return { source, target: currentBranch, alreadyUpToDate: false, fastForward: source !== 'quest-rework', incoming: null, conflicts: [] }
  },
  git_merge_branch: (a) => {
    const source = String(a.branch ?? '').trim()
    const prefer = a.prefer as string | null
    if (merging) throw 'A merge is already in progress. Finish or abort it in Git first.'
    if (staged.length + unstaged.length > 0) throw `Commit or stash your uncommitted changes before merging ${source}.`
    if (source === '1.21.1-balance' && !prefer) {
      throw 'Both branches changed Sodium. Choose whose versions to keep, then merge again.'
    }
    if (source === 'quest-rework') {
      merging = true
      mergeMessage = `Merge branch '${source}' into ${currentBranch}`
      conflictedFiles = [{ path: 'config/fml.toml', origPath: null, status: 'U' }]
      return { outcome: 'conflicts', conflictedFiles: ['config/fml.toml'], restoredMods: false }
    }
    return { outcome: source === '1.21.1-balance' ? 'merged' : 'fastForward', conflictedFiles: [], restoredMods: source === '1.21.1-balance' }
  },
  git_resolve_conflict: (a) => {
    const path = String(a.path ?? '')
    conflictedFiles = conflictedFiles.filter((c) => c.path !== path)
    if (!staged.some((c) => c.path === path)) staged.push({ path, status: 'M' })
    return false
  },
  git_abort_merge: () => {
    merging = false
    mergeMessage = null
    conflictedFiles = []
    return false
  },
  git_stash_push: (a) => {
    if (staged.length + unstaged.length === 0) throw 'There are no uncommitted changes to stash.'
    const msg = String(a.message ?? '').trim() || `Changes on ${currentBranch}`
    mockStashes.unshift({ message: msg, when: 'just now', staged: staged.splice(0), unstaged: unstaged.splice(0), changed: fx.changed.splice(0) })
    return false
  },
  git_stash_apply: (a) => {
    const ref = String(a.reference ?? '')
    const match = /^stash@\{(\d+)\}$/.exec(ref)
    const idx = match ? Number(match[1]) : 0
    const entry = mockStashes[idx]
    if (!entry) throw `Stash ${ref} doesn't exist.`
    for (const item of entry.staged) if (!staged.some((c) => c.path === item.path)) staged.push({ ...item })
    for (const item of entry.unstaged) if (!unstaged.some((c) => c.path === item.path)) unstaged.push({ ...item })
    for (const path of entry.changed) if (!fx.changed.includes(path)) fx.changed.push(path)
    if (a.pop) mockStashes.splice(idx, 1)
    return { conflicts: [], restoredMods: false }
  },
  git_stash_drop: (a) => {
    const ref = String(a.reference ?? '')
    const match = /^stash@\{(\d+)\}$/.exec(ref)
    const idx = match ? Number(match[1]) : 0
    if (!mockStashes[idx]) throw `Stash ${ref} doesn't exist.`
    mockStashes.splice(idx, 1)
  },
  git_stage: (a) => {
    const paths = (a.paths as string[]) ?? []
    for (const path of paths) {
      conflictedFiles = conflictedFiles.filter((c) => c.path !== path)
      const idx = unstaged.findIndex((c) => c.path === path)
      if (idx >= 0) {
        const [item] = unstaged.splice(idx, 1)
        if (!staged.some((c) => c.path === path)) staged.push(item)
      } else if (!staged.some((c) => c.path === path)) {
        staged.push({ path, status: 'M' })
      }
    }
  },
  git_unstage: (a) => {
    const paths = (a.paths as string[]) ?? []
    for (const path of paths) {
      const idx = staged.findIndex((c) => c.path === path)
      if (idx >= 0) {
        const [item] = staged.splice(idx, 1)
        if (!unstaged.some((c) => c.path === path)) unstaged.push(item)
      }
    }
  },
  git_commit: (a) => {
    const msg = String(a.message ?? '').trim() || 'Commit'
    staged.splice(0)
    merging = false
    mergeMessage = null
    conflictedFiles = []
    fx.commits.unshift({ hash: 'deadbeef1234', short: 'deadbee', author: 'muon-rw', when: 'just now', subject: msg.split('\n')[0] })
    mockJob('git', [`git commit -m "${msg.split('\n')[0]}"`], `Committed "${msg.split('\n')[0]}"`, () => {})
  },
  git_sync: (a) => {
    const action = String(a.action ?? 'fetch')
    const stash = Boolean(a.stash)
    const prefer = a.prefer as string | null
    mockJob('git', [`git ${action}`], action === 'push' ? 'Pushed' : action === 'pull' ? 'Pulled' : 'Fetched', () => {
      if (action === 'push') {
        branchUpstreams[currentBranch] = `origin/${currentBranch}`
      } else if (action === 'pull') {
        if (stash && staged.length + unstaged.length > 0) {
          mockStashes.unshift({
            message: `WIP on ${currentBranch} before pulling`,
            when: 'just now',
            staged: staged.splice(0),
            unstaged: unstaged.splice(0),
            changed: fx.changed.splice(0),
          })
        }
        if (prefer === 'theirs') {
          merging = true
          mergeMessage = `Merge branch '${currentBranch}' of origin into ${currentBranch}`
          conflictedFiles = [{ path: 'config/fml.toml', origPath: null, status: 'U' }]
        }
      }
    })
  },
  git_diff: (a) => diffFor(String(a.path), Boolean(a.staged)),
  git_commit_detail: (a) => {
    const hash = String(a.hash ?? '')
    const found = (fx.commits as { hash: string; short: string; author: string; when: string; subject: string }[]).find((c) => c.hash === hash)
    return {
      hash,
      short: found?.short ?? hash.slice(0, 7),
      author: found?.author ?? 'muon-rw',
      when: found?.when ?? 'recently',
      subject: found?.subject ?? 'Commit',
      body: '',
      truncated: false,
      files: [
        {
          path: 'config/shouldersurfing-client.toml',
          origPath: null,
          status: 'M',
          patch:
            'diff --git a/config/shouldersurfing-client.toml b/config/shouldersurfing-client.toml\n--- a/config/shouldersurfing-client.toml\n+++ b/config/shouldersurfing-client.toml\n@@ -10,4 +10,4 @@\n [camera]\n-offset_x = 0.75\n+offset_x = 0.65\n offset_y = 0.0\n',
          binary: false,
          truncated: false,
          omitted: false,
        },
        {
          path: 'mods.lock.json',
          origPath: null,
          status: 'M',
          patch:
            'diff --git a/mods.lock.json b/mods.lock.json\n--- a/mods.lock.json\n+++ b/mods.lock.json\n@@ -140,3 +140,3 @@\n     "name": "Sodium",\n-    "file": "sodium-neoforge-0.6.13.jar"\n+    "file": "sodium-neoforge-0.6.15.jar"\n   }\n',
          binary: false,
          truncated: false,
          omitted: false,
        },
      ],
    }
  },
  git_blob: (a) => dataUrlBytes(mockImage(String(a.path), a.version === 'head' || String(a.path).includes('feather'))),
  git_apply_lines: (a) => console.info('[mock] applied lines', a.action, a.path, a.selected),
  list_dir: (a) => listDir(String(a.path)),
  read_file: (a) =>
    String(a.path).endsWith('huge-recipes.json')
      ? a.allowLarge
        ? { text: '[\n' + '  {"type": "minecraft:crafting_shaped"},\n'.repeat(20000) + '  {}\n]\n', size: 72e6, unreadable: null, crlf: false, bom: false, archived: false, compressed: false, large: true }
        : { text: null, size: 72e6, unreadable: 'This file is 72.0 MB, over the 50.0 MB you set to ask about. You can open it in a simplified editor without checking or folding.', crlf: false, bom: false, archived: false, compressed: false, large: true }
      : readFile(String(a.path)),
  write_file: (a) => {
    const path = String(a.path)
    const text = String(a.text ?? '')
    fx.files[path] = { text, size: text.length, unreadable: null, crlf: Boolean(a.crlf), bom: Boolean(a.bom), archived: false, compressed: false, large: false }
  },
  read_bytes: (a) => dataUrlBytes(mockImage(String(a.path))),
  read_nbt: () => sampleNbt,
  read_log: (a) => {
    const path = String(a.path)
    if (!a.offset) {
      const lines = path.startsWith('logs/kubejs/') ? sampleKubejsLog : sampleLog
      return { text: `${lines.join('\n')}\n`, offset: 1, reset: true, truncated: false, followable: !path.endsWith('.gz') }
    }
    logReads++
    return { text: `[12:00:${String(5 + logReads).padStart(2, '0')}] [Server thread/INFO] [net.minecraft.server.MinecraftServer/]: Tick ${logReads}\n`, offset: 1 + logReads, reset: false, truncated: false, followable: true }
  },
  probejs_status: () => ({
    available: true,
    fileCount: mockProbejsFiles.length,
    totalBytes: mockProbejsFiles.reduce((sum, f) => sum + f.text.length, 0),
    typeCount: 12,
    stringEntries: 6,
    loadMs: 8,
    failedFiles: [],
  }),
  probejs_complete: (a) => {
    const text = String(a.text ?? '')
    const offset = Number(a.offset ?? 0)
    const shown = showcaseProbejsComplete(text, offset)
    if (shown) return shown
    const before = text.slice(0, offset)
    const strMatch = /['"]([^'"]*)$/.exec(before)
    if (strMatch) {
      const typed = strMatch[1]
      const from = offset - typed.length
      const items = ['minecraft:diamond', 'minecraft:diamond_sword', 'minecraft:iron_ingot', 'minecraft:stone', '#forge:ingots/iron']
        .filter((id) => id.toLowerCase().includes(typed.toLowerCase()))
        .map((label) => ({ label, kind: 'text', detail: 'item', signature: null, docs: null, insertText: null }))
      return { from, to: offset, items, inString: true }
    }
    const dotMatch = /([A-Za-z0-9_$]+)\.([A-Za-z0-9_$]*)$/.exec(before)
    if (dotMatch) {
      const [, receiver, partial] = dotMatch
      const from = offset - partial.length
      const members =
        receiver === 'ServerEvents'
          ? [
              { label: 'recipes', kind: 'method', detail: null, signature: 'ServerEvents.recipes(handler: (event: Internal.RecipesEventJS) => void): void', docs: 'Register or modify crafting recipes.', insertText: null },
              { label: 'tags', kind: 'method', detail: null, signature: 'ServerEvents.tags(type: string, handler: (event: TagEvent) => void): void', docs: 'Edit item, block, or fluid tags.', insertText: null },
            ]
          : [
              { label: 'shapeless', kind: 'method', detail: 'RecipeJS', signature: 'shapeless(output: Special.Item, inputs: InputItem_[]): RecipeJS', docs: null, insertText: null },
              { label: 'remove', kind: 'method', detail: 'void', signature: 'remove(filter: { output?: Special.Item }): void', docs: null, insertText: null },
            ]
      return { from, to: offset, items: members.filter((m) => m.label.toLowerCase().includes(partial.toLowerCase())), inString: false }
    }
    return { from: offset, to: offset, items: [], inString: false }
  },
  probejs_hover: (a) => {
    const text = String(a.text ?? '')
    const offset = Number(a.offset ?? 0)
    const idx = text.indexOf('recipes')
    if (idx >= 0 && offset >= idx && offset <= idx + 7) {
      return { from: idx, to: idx + 7, signature: 'ServerEvents.recipes(handler: (event: Internal.RecipesEventJS) => void): void', docs: 'Register or modify crafting recipes.' }
    }
    return null
  },
  datapack_status: () => ({
    available: true,
    minecraft: '1.21.1',
    loader: 'NeoForge 21.1.265',
    symbolCount: 2114,
    registryEntries: datapackProbed ? 18420 : 12450,
    codeSource: datapackProbed ? 'probeRaven' : 'probeJs',
    probeAvailable: true,
    loadMs: 14,
    error: null,
    rootFolders: [],
    rootFiles: [],
  }),
  datapack_probe: () => {
    const job = 'datapack-probe'
    emit('job-state', { job, state: 'running', message: null })
    const steps: [string, string][] = [
      ['info', 'Preparing headless registry dump for Minecraft 1.21.1 (NeoForge 21.1.265)'],
      ['info', 'Synced 412 files (38 changed)'],
      ['info', 'Launching headless server to dump registries, tags, and block states'],
      ['out', '[main/INFO] [cpw.mods.modlauncher.Launcher/MODLAUNCHER]: ModLauncher running'],
      ['out', '[main/INFO] [net.neoforged.fml.loading.moddiscovery.ModDiscoverer/SCAN]: Found 312 mods'],
      ['out', '[modloading-worker-0/INFO] [Create/]: Create 6.0.4 initializing'],
      ['err', '[modloading-worker-3/WARN] [mixin/]: @Mixin target net.minecraft.Foo was not found'],
      ['out', '[main/INFO] [proberaven/]: Dumping 117 registries'],
      ['out', '[main/INFO] [proberaven/]: Wrote .proberaven/dump.json.next'],
    ]
    const timers = steps.map(([stream, text], i) => setTimeout(() => emit('job-log', { job, stream, text }), 700 * (i + 1)))
    timers.push(
      setTimeout(() => {
        datapackProbed = true
        emit('job-state', { job, state: 'done', message: 'Dumped 117 registries (18420 entries), 1004 tags, and 1060 block states.' })
      }, 700 * (steps.length + 2)),
    )
    stopMockProbe = () => {
      timers.forEach(clearTimeout)
      setTimeout(() => emit('job-state', { job, state: 'failed', message: 'Stopped the registry dump.' }), 300)
    }
  },
  datapack_probe_stop: () => {
    stopMockProbe?.()
    stopMockProbe = null
  },
  datapack_lint: (a) => {
    const text = String(a.text ?? '')
    const shown = showcaseLint(text)
    if (shown) return shown
    const diags: { from: number; to: number; severity: 'error' | 'warning' | 'info'; message: string }[] = []
    const badCount = /"count"\s*:\s*(0|-\d+)/.exec(text)
    if (badCount) {
      const start = badCount.index + badCount[0].length - badCount[1].length
      diags.push({ from: start, to: start + badCount[1].length, severity: 'error', message: 'Expected a number in range 1..99.' })
    }
    const badKey = /"bogus_key"/.exec(text)
    if (badKey) {
      diags.push({ from: badKey.index, to: badKey.index + badKey[0].length, severity: 'warning', message: 'Unknown key "bogus_key".' })
    }
    return diags
  },
  datapack_complete: (a) => {
    const text = String(a.text ?? '')
    const offset = Number(a.offset ?? 0)
    const shown = showcaseComplete(text, offset)
    if (shown) return shown
    const before = text.slice(0, offset)
    const strMatch = /"([^"]*)$/.exec(before)
    if (strMatch) {
      const typed = strMatch[1]
      const from = offset - typed.length
      const after = text.slice(offset)
      const closeIdx = after.indexOf('"')
      const replaceTo = closeIdx > 0 ? offset + closeIdx : undefined
      const items = ['minecraft:diamond', 'minecraft:stick', 'create:brass_ingot', '#c:ingots/iron']
        .filter((id) => id.toLowerCase().includes(typed.toLowerCase()))
        .map((label) => ({ label, kind: 'constant', detail: 'item', signature: null, docs: null, insertText: null }))
      return { from, to: offset, replaceTo, items, inString: true, slotHasChoices: true }
    }
    return { from: offset, to: offset, items: [], inString: false }
  },
  datapack_hover: (a) => {
    const text = String(a.text ?? '')
    const offset = Number(a.offset ?? 0)
    const shown = showcaseHover(text, offset)
    if (shown) return shown
    const idx = text.indexOf('"result"')
    if (idx >= 0 && offset >= idx && offset <= idx + '"result"'.length) {
      return {
        from: idx,
        to: idx + '"result"'.length,
        signature: '"result": struct { id: #[id="item"] string, count?: int @ 1..99 }',
        docs: 'Output item stack produced by the recipe.',
      }
    }
    return null
  },
  media_path: (a) => `${pack.dir}/${a.path}`,
  pack_loaders: (a) => new Promise((resolve) => setTimeout(() => resolve(packLoaders(a.kind as 'data' | 'resource')), 150)),
  pack_folder: (a) => packFolder(String(a.path).replace(/^\/+|\/+$/g, '')),
  copy_into_pack: (a) => copyIntoPack((a.sources as string[]) ?? [], String(a.pack), Boolean(a.create)),
  decompile_class: (a) =>
    new Promise((resolve) =>
      setTimeout(() => resolve(`package com.example;\n\n// Decompiled from ${a.path}\npublic class ExampleMod {\n    public static final String ID = "example";\n\n    static class Inner {\n    }\n}\n`), 600),
    ),
  extract_archive: (a) => {
    if (String(a.path).endsWith('.gz')) {
      const file = String(a.path).slice(0, -3)
      addEntry(file, false)
      return file
    }
    const folder = String(a.path).replace(/\.(jar|zip)$/i, '')
    addEntry(folder, true)
    return folder
  },
  compress_paths: (a) => {
    const first = (a.paths as string[])[0]
    const zip = `${first.replace(/\.[^./]+$/, '')}.zip`
    addEntry(zip, false)
    return zip
  },
  absolute_path: (a) => `${pack.dir}/${a.path}`,
  create_file: (a) => addEntry(String(a.path), false),
  create_dir: (a) => addEntry(String(a.path), true),
  trash_paths: (a) => removeEntries(a.paths as string[]),
  rename_path: (a) => moveEntry(String(a.from), String(a.to)),
  rename_paths: (a) => {
    const pairs = (a.renames as [string, string][]).map(([from, name]): [string, string] => [from, `${from.includes('/') ? from.slice(0, from.lastIndexOf('/') + 1) : ''}${name}`])
    // Renames can swap names, so we move everything aside before giving out the new names.
    pairs.forEach(([from], i) => moveEntry(from, `${from}.renaming-${i}`))
    pairs.forEach(([from, to], i) => moveEntry(`${from}.renaming-${i}`, to))
    return pairs
  },
  move_paths: (a) =>
    (a.paths as string[]).map((from) => {
      const to = `${a.dir ? `${a.dir}/` : ''}${from.slice(from.lastIndexOf('/') + 1)}`
      moveEntry(from, to)
      return [from, to]
    }),
  git_ignore: () => [],
  git_ignore_options: (a) => {
    const paths = a.paths as string[]
    return [
      { label: paths.length === 1 ? 'Only this file' : `Only these ${paths.length} files`, patterns: paths.map((p) => `/${p}`) },
      { label: 'All .json files anywhere', patterns: ['*.json'] },
    ]
  },
  git_ignore_preview: (a) => ({ untracked: (a.patterns as string[]).filter((p) => p.trim()).map((p) => p.replace(/^\//, '')), tracked: ['config/tracked.json'] }),
  git_untrack_preview: (a) => {
    const paths = a.paths as string[]
    return { ignored: paths.filter((p) => trackedIgnored.includes(p)), uncovered: paths.filter((p) => !trackedIgnored.includes(p)) }
  },
  git_keep_tracking: (a) => {
    trackedIgnored = trackedIgnored.filter((p) => !(a.paths as string[]).includes(p))
    return []
  },
  git_untrack: (a) => {
    trackedIgnored = trackedIgnored.filter((p) => !(a.paths as string[]).includes(p))
  },
  copy_files: () => null,
  copy_paths: (a) => console.info('[mock] copied paths', a),
  open_with_default_app: (a) => console.info('[mock] opened', a.path),
  default_app: (a) => ({ png: 'Photos', zip: 'Windows Explorer' })[String(a.extension)] ?? null,
  index_files: () => ({
    paths: Object.values(fx.dirs)
      .flat()
      .map((e) => ((e as MockEntry).isDir ? `${(e as MockEntry).path}/` : (e as MockEntry).path)),
    truncated: false,
  }),
  import_paths: (a) => ({
    created: (a.sources as string[]).map((source) => {
      const path = `${a.dir ? `${a.dir}/` : ''}${source.split(/[\\/]/).pop()}`
      addEntry(path, false)
      return path
    }),
    moved: [],
  }),
  drag_out: () => null,
  file_history: () => ({ undo: lastReplace?.label ?? 'Rename options.txt', redo: null }),
  file_undo: () => {
    if (!lastReplace) return null
    const { label, before } = lastReplace
    lastReplace = null
    for (const [path, text] of Object.entries(before)) fx.files[path] = { ...(readFile(path) as object), text }
    return { label, moved: [], removed: [], added: [], changed: Object.keys(before) }
  },
  paste_files: () => {
    throw 'The clipboard has no files to paste.'
  },
  releases: async (a) => {
    const newestFirst = [...releases].reverse()
    const offset = typeof a.offset === 'number' ? a.offset : 0
    const limit = typeof a.limit === 'number' ? a.limit : newestFirst.length
    if (slowOlderReleases && offset > 0) await new Promise((resolve) => setTimeout(resolve, 250))
    if (failOlderReleases && offset > 0) {
      failOlderReleases = false
      throw 'CurseForge did not answer'
    }
    return { releases: newestFirst.slice(offset, offset + limit), total: newestFirst.length }
  },
  get_notes: () => notes,
  save_notes: ({ text }) => {
    notes = String(text ?? '')
  },
  changelog_preview: () => ({ diff: modDiff, markdown: renderChangelog(), modChanges: renderChangelog('') }),
  publish_preflight: () => {
    const stem = `${pack.name.replace(/[^\w -]/g, '').trim().replace(/ /g, '-')}-{version}`
    const tagTaken = scenario !== 'empty' && !!bcc.version && releases.some((r) => r.version === bcc.version)
    const invalid = bcc.version === null ? null : versionProblem(bcc.version)
    const blocker =
      bcc.version === null
        ? 'Install Better Compatibility Checker in Changes. packraven keeps the pack version in its config.'
        : invalid
          ? `${invalid} Change the version to publish.`
          : tagTaken
            ? `You already released ${bcc.version} (tag v${bcc.version} exists). Change the version to publish a new release.`
            : null
    const blockedOn = (platform: Platform, name: string) => {
      const blocked = notOn(platform)
      if (!blocked.length) return []
      return blocked.length === 1 ? [`${blocked[0]} isn't on ${name}. Include it in the ${name} pack or leave it out, below.`] : [`${blocked.length} files aren't on ${name}. Include them in the ${name} pack or leave them out, below.`]
    }
    const modrinth = [...blockedOn('curseforge', 'CurseForge'), ...blockedOn('modrinth', 'Modrinth')]
    const shown = showcasePreflight()
    return {
      problems: shown?.problems ?? [...(blocker ? [blocker] : []), ...preflight, ...modrinth],
      tagTaken,
      warnings: shown?.warnings ?? (scenario === 'dirty' ? ['betterclouds-neoforge-1.3.2.jar is disabled, so packraven leaves it out of the export.'] : []),
      untested: shown?.untested ?? (scenario === 'dirty' ? { kind: 'changed', mods: 3, minecraft: false, loader: false } : scenario === 'empty' ? { kind: 'never' } : null),
      client: { displayName: `${pack.name} {version}`, fileName: `${stem}.zip` },
      server: { displayName: 'Server Pack {version}', fileName: `${stem}-server.zip` },
      modrinthFile: `${stem}.mrpack`,
      modrinthShipped: decidedFiles('modrinth', 'allowed_override_jars').concat(overrideChoices('modrinth').byAuthor.flatMap((group) => group.files)),
      modrinthLeftOut: decidedFiles('modrinth', 'exclude'),
      curseforgeShipped: decidedFiles('curseforge', 'allowed_override_jars'),
      curseforgeLeftOut: decidedFiles('curseforge', 'exclude'),
    }
  },
  build_modrinth_export: () =>
    mockJob('modrinth-export', ['Modrinth pack: 391 Modrinth files, 4 override files'], `C:/Users/you/AppData/Roaming/dev.muon.packraven/builds/${bcc.version ?? 'dev'}/pack.mrpack`, () => {}),
  upload_release_server_pack: (a) =>
    mockJob('publish', ['Uploading the server pack', 'Uploaded the server pack as file 7300001'], `Uploaded the ${a.version} server pack to CurseForge as file 7300001`, () => {
      const release = releases.find((r) => r.version === a.version)!
      release.serverPackMissing = null
      release.curseforge = { ...release.curseforge!, serverStatus: 'Not public yet', serverPackLinked: false, serverPage: 'https://authors.curseforge.com/#/projects/1234567/files/7300001' }
    }),
  upload_release_to_modrinth: (a) =>
    mockJob('publish', ['Uploading the pack to Modrinth', 'Uploaded Modrinth version'], `Uploaded ${a.version} to Modrinth`, () => {
      const release = releases.find((r) => r.version === a.version)!
      release.modrinth = modrinthRelease(String(a.version))
      release.modrinthMissing = null
    }),
  set_override_choice: (a) => {
    const paths = a.paths as string[]
    const lists = choicesOf(a.platform as Platform)
    const keep = (list: string[]) => list.filter((entry) => !paths.some((path) => covers(path, entry)))
    lists.allowed_override_jars = [...keep(lists.allowed_override_jars), ...(a.choice === 'ship' ? paths : [])].sort()
    lists.exclude = [...keep(lists.exclude), ...(a.choice === 'leaveOut' ? paths : [])].sort()
  },
  look_up_override_candidates: () => {},
  override_choices: (a) => overrideChoices(a.platform as Platform),
  set_modrinth_author: (a) => {
    const author = String(a.author)
    const others = config.modrinth.allowed_authors.filter((x) => x !== author)
    config.modrinth.allowed_authors = a.allowed ? [...others, author].sort() : others
  },
  // Like the lock entry, the file Modrinth hosts drops it from the files to decide about.
  use_modrinth_build: (a) => {
    if (a.using) usingModrinthBuild.add(String(a.path))
    else usingModrinthBuild.delete(String(a.path))
  },
  modrinth_project_title: (a) => (String(a.id) === 'ravens-high-fantasy' ? "Raven's High Fantasy" : null),
  unfinished_releases: () =>
    [...releases]
      .reverse()
      .filter((r) => r.serverPackMissing || r.modrinthMissing || unfinishedSteps.has(r.version))
      .map((r) => ({
        version: r.version,
        displayName: r.displayName,
        serverPackMissing: r.serverPackMissing,
        modrinthMissing: r.modrinthMissing,
        modrinthError: r.modrinthMissing ? 'Modrinth rejected the upload (502 Bad Gateway)' : null,
        pending: unfinishedSteps.get(r.version)?.pending ?? [],
        packChanged: unfinishedSteps.get(r.version)?.packChanged ?? false,
      })),
  // Like the backend, the client pack's problem comes first.
  release_attention: (a) => {
    const curseforge = releases.find((r) => r.version === a.version)?.curseforge
    const needsYou = (state: string | null) => !!state && ['manualReview', 'changesRequired', 'rejected', 'malwareDetected', 'failedPublishing', 'deleted'].includes(state)
    if (!curseforge) return null
    if (needsYou(curseforge.state)) return { file: 'client', state: curseforge.state }
    return needsYou(curseforge.serverState) ? { file: 'server', state: curseforge.serverState } : null
  },
  abort_release: (a) => {
    const version = String(a.version)
    const index = releases.findIndex((r) => r.version === version)
    if (index >= 0) releases.splice(index, 1)
    unfinishedSteps.delete(version)
    return {
      version,
      tag: version.startsWith('v') ? version : `v${version}`,
      localTagDeleted: true,
      remoteTagDeleted: false,
      remoteTagWarning: null,
      notesRestored: false,
    }
  },
  replace_curseforge_file: (a) =>
    mockJob('publish', ['CurseForge no longer has the old file', 'Building the server pack again', 'Uploaded the server pack as file 7300002'], `Uploaded the ${a.version} server pack to CurseForge as file 7300002`, () => {
      const release = releases.find((r) => r.version === a.version)!
      release.curseforge = { ...release.curseforge!, serverStatus: 'Processing', serverPackLinked: false, serverState: 'processing', serverUploaded: new Date().toISOString(), serverPage: 'https://authors.curseforge.com/#/projects/1234567/files/7300002' }
    }),
  mark_server_pack_uploaded: (a) => {
    const release = releases.find((r) => r.version === a.version)!
    const raw = typeof a.link === 'string' ? a.link.trim() : ''
    let fileId: number | null = null
    if (raw) {
      if (/^\d+$/.test(raw) && Number(raw) > 0) {
        fileId = Number(raw)
      } else {
        const cdn = raw.match(/^https?:\/\/(?:[\w-]+\.)?forgecdn\.net\/files\/(\d+)\/(\d{1,3})(?:\/|$)/i)
        const page = raw.match(/^https?:\/\/(?:[\w-]+\.)?curseforge\.com\/(?:[^#]*\/)?files\/(\d+)(?:[/?#]|$)/i)
        if (cdn && Number(cdn[2]) < 1000) fileId = Number(cdn[1]) * 1000 + Number(cdn[2])
        else if (page) fileId = Number(page[1])
      }
      if (!fileId) throw new Error("That doesn't look like a CurseForge download link or file ID.")
      if (release.curseforge && fileId === release.curseforge.fileId) {
        throw new Error("That's the client pack's file. Copy the download link from the server pack instead.")
      }
    }
    release.serverPackMissing = null
    if (fileId !== null) {
      release.curseforge = {
        ...release.curseforge!,
        serverStatus: 'Processing',
        serverState: 'processing',
        serverUploaded: new Date().toISOString(),
        serverPage: `https://authors.curseforge.com/#/projects/${release.curseforge!.projectId}/files/${fileId}`,
      }
    } else {
      release.curseforge = { ...release.curseforge!, serverStatus: 'Uploaded by you' }
    }
    return fileId
  },
  finish_release: (a) => {
    const release = releases.find((r) => r.version === a.version)!
    // Like the backend, finishing leaves a server pack too large for the upload API to you.
    const leftToYou = !!release.serverPackMissing?.tooLarge
    const message = leftToYou
      ? `Finished publishing ${a.version}, except its server pack, which is more than packraven can upload to CurseForge. Upload it yourself on CurseForge's website`
      : `Finished publishing ${a.version}`
    const serverLines = release.serverPackMissing && !leftToYou ? ['Uploading the server pack', 'Uploaded the server pack as file 7300001'] : []
    return mockJob('publish', [...serverLines, `Committed "Release ${a.version}" and tagged v${a.version}`, 'Pushed the release commit and tag'], message, () => {
      if (release.serverPackMissing && !leftToYou) {
        release.curseforge = { ...release.curseforge!, serverStatus: 'Not public yet', serverPackLinked: false, serverPage: 'https://authors.curseforge.com/#/projects/1234567/files/7300001' }
        release.serverPackMissing = null
      }
      if (release.modrinthMissing) release.modrinth = modrinthRelease(String(a.version))
      release.modrinthMissing = null
      unfinishedSteps.delete(String(a.version))
    })
  },
  published_to: (a) => {
    const release = releases.find((r) => r.version === a.version)
    return release ? { curseforge: !!release.curseforge, modrinth: !!release.modrinth, serverPackMissing: release.serverPackMissing, serverPackPage: release.curseforge?.serverPage ?? null, modrinthError: null } : null
  },
  publish: (a) => {
    const version = (a.options as { version: string }).version
    const fileId = 7200000 + releases.length
    const serverFails = serverPackFails || serverPackUnconfirmed
    const serverMissing = serverFails || serverPackLarge
    const failure = serverPackUnconfirmed ? unconfirmedUpload : 'CurseForge rejected the upload (502 Bad Gateway)'
    const serverLines = serverPackLarge
      ? [`${tooLargeForApi}, so you'll upload it on CurseForge's website`]
      : ['Uploading the server pack', serverFails ? "Couldn't upload the server pack" : `Uploaded the server pack as file ${fileId + 1}`]
    const summary = serverPackLarge
      ? `Published ${version}: CurseForge file ${fileId}, without its server pack. ${tooLargeForApi}, so upload it yourself as an additional file on CurseForge's website, where CurseForge accepts modpack files up to about 5 GB.`
      : serverFails
        ? `Published ${version}: CurseForge file ${fileId}, without its server pack. The server pack upload failed, so upload it yourself as an additional file on CurseForge: ${failure}`
        : `Published ${version}: CurseForge file ${fileId}, server pack ${fileId + 1}.`
    mockJob(
      'publish',
      ['Uploading the client pack', `Uploaded the client pack as file ${fileId}`, ...serverLines, `Committed "Release ${version}" and tagged v${version}`],
      summary,
      () => {
        releases.push({
          version,
          publishedAt: new Date().toISOString(),
          announce: true,
          announcedAt: null,
          announcementImages: ((a.options as { announcementImages?: string[] }).announcementImages ?? []).slice(),
          displayName: `${pack.name} ${version}`,
          releaseType: config.curseforge.release_type,
          modrinth: config.modrinth.project_id ? modrinthRelease(version) : null,
          modrinthMissing: null,
          serverPackMissing: serverPackLarge
            ? unsentServerPack(version, fileId, tooLargeForApi, { tooLarge: true })
            : serverFails
              ? unsentServerPack(version, fileId, failure, { unconfirmed: serverPackUnconfirmed })
              : null,
          curseforge: { projectId: 1234567, fileId, status: 'Not public yet', serverStatus: serverMissing ? 'Not uploaded' : 'Not public yet', serverPackLinked: serverMissing ? null : false, state: null, serverState: null, uploaded: null, serverUploaded: null, page: `https://authors.curseforge.com/#/projects/1234567/files/${fileId}`, serverPage: serverMissing ? null : `https://authors.curseforge.com/#/projects/1234567/files/${fileId + 1}` },
          packChanged: false,
          clientZipPresent: true,
          updateChecker: (a.options as { updateChecker: UpdateType | null }).updateChecker ? { updateType: (a.options as { updateChecker: UpdateType }).updateChecker } : null,
        })
      },
    )
  },
  // Add `nompuc` to the URL for a pack without Modpack Update Checker, `mpucgitlab` for one packraven can't add releases to,
  // or `changelogs` for a pack with Modpack Changelogs instead.
  update_checker_setup: () =>
    new URLSearchParams(location.search).has('nompuc')
      ? null
      : new URLSearchParams(location.search).has('mpucgitlab')
        ? { kind: 'unsupported', modName: 'Modpack Update Checker', reason: "packraven can only add releases to a GitHub repository. Set updateCheckerId in Modpack Update Checker's config to a https://raw.githubusercontent.com/ address to use one.", configPath: 'config/modpack-update-checker/config.json' }
        : {
            kind: 'github',
            modName: mockOptions.has('changelogs') ? 'Modpack Changelogs' : 'Modpack Update Checker',
            repo: { owner: 'muon-rw', name: 'MPUC', branch: 'main', folder: '', page: 'https://github.com/muon-rw/MPUC/tree/main/' },
            usesUpdateTypes: !mockOptions.has('changelogs'),
            forceCompatible: !mockOptions.has('changelogs'),
          },
  // Add `mpucnotoken` to the URL for a pack whose GitHub token can't write to its update checker repo.
  update_checker_problem: () =>
    new URLSearchParams(location.search).has('mpucnotoken') ? "Your GitHub token can't write to muon-rw/MPUC. Give it Contents: Read and write access to that repository." : null,
  add_to_update_checker: (a) => {
    const release = releases.find((r) => r.version === a.version)
    if (release) release.updateChecker = { updateType: release.updateChecker?.updateType ?? config.update_checker.update_type, addedAt: new Date().toISOString() }
    return `Added ${a.version} to muon-rw/MPUC`
  },
  discover_instances: () => [pack, { ...pack, dir: 'C:/Instances/Shared Pack', name: 'Shared Pack', addonCount: 0, hasGit: false, hasLock: false, remote: null, added: false }],
  server_sides: () => serverSides,
  installed_mods: () => ({
    mods: installedMods.map(({ path, projectId, fileId, name, url, logo }) => ({
      path,
      key: `cf:${projectId}`,
      keys: [`cf:${projectId}`, `mr:${projectId}`],
      file: `cf:${fileId}`,
      name,
      slug: url?.split('/').filter(Boolean).at(-1) ?? name.toLowerCase().replace(/[^a-z0-9]+/g, '-'),
      url,
      logo,
      authors: authorsOf[projectId] ?? [],
    })),
    locked: config.updates.locked,
    channel: config.updates.channel,
  }),
  set_mods_enabled: (a) =>
    (a.paths as string[]).map((path) => {
      const mod = installedMods.find((m) => m.path === path)!
      mod.path = a.enabled ? mod.path.replace(/\.disabled$/, '') : mod.path.endsWith('.disabled') ? mod.path : `${mod.path}.disabled`
      return mod.path
    }),
  mod_changelog: (a) =>
    new Promise((resolve) =>
      setTimeout(
        () =>
          resolve({
            markdown: false,
            body:
            `<h3>Changes in file ${a.file}</h3><ul><li>Fixed a crash with <strong>Iris</strong> when a shader pack reloads while the player is in a dimension with custom fog</li><li>Updated translations</li></ul>` +
              (Number(String(a.file).replace(/^cf:/, '')) % 2
                ? `<h3>Compatibility</h3><ul>${['Sodium 0.6 and newer', 'Embeddium', 'Create 6', 'Distant Horizons LOD rendering', 'ModernFix dynamic resources', 'FerriteCore'].map((m) => `<li>Works with ${m}</li>`).join('')}</ul><h3>Technical</h3><p>Moved chunk mesh uploads off the render thread and batched them per region, which cuts frame-time spikes on large render distances. Config files from 1.x migrate on first launch; back up <code>config/</code> if you edit them by hand.</p><ul>${Array.from({ length: 8 }, (_, i) => `<li>Internal cleanup ${i + 1}: removed a deprecated API path that other mods no longer call</li>`).join('')}</ul>`
                : '') +
              `<p>Full notes on <a href="https://github.com/example/changelog">GitHub</a>.</p>`,
          }),
        200,
      ),
    ),
  mod_description: (a) =>
    new Promise((resolve) =>
      setTimeout(
        () =>
          resolve({
            markdown: false,
            body: `<h1>About</h1><p class="center"><img src="${logo('A', '#7a4b2a')}" width="64" height="64" alt="Logo"></p><p>${installedMods.find((m) => `cf:${m.projectId}` === a.key)?.name ?? 'This mod'} is a <strong>content mod</strong> with <span style="color: red; text-align: center">styled</span> text. See the <a href="https://github.com/example/wiki">wiki</a>.</p><ul><li>First feature</li><li>Second feature</li></ul><iframe src="https://www.youtube.com/embed/x"></iframe><script>alert(1)</script>`,
          }),
        250,
      ),
    ),
  mod_details: (a) => {
    const key = String(a.key ?? '')
    const slug = key.replace(/^(cf|mr):/, '')
    const shot = (title: string, bg: string, accent: string) =>
      `data:image/svg+xml,${encodeURIComponent(`<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 640 360"><rect width="640" height="360" fill="${bg}"/><circle cx="520" cy="90" r="70" fill="${accent}" opacity="0.35"/><rect x="48" y="230" width="240" height="18" rx="4" fill="${accent}" opacity="0.75"/><text x="48" y="295" font-family="system-ui,sans-serif" font-size="28" font-weight="700" fill="#f7f5ef">${title}</text></svg>`)}`
    return new Promise((resolve) =>
      setTimeout(
        () =>
          resolve({
            links: {
              discord: `https://discord.gg/${slug}`,
              source: `https://github.com/example/${slug}`,
              wiki: `https://github.com/example/${slug}/wiki`,
              issues: `https://github.com/example/${slug}/issues`,
            },
            gallery: [
              { url: shot('Overworld Showcase', '#2b3d28', '#a7bd7f'), thumbnail: shot('Overworld Showcase', '#2b3d28', '#a7bd7f'), title: 'Overworld Showcase', description: 'In-game view with default lighting.' },
              { url: shot('Crafting Station', '#3b2d1f', '#e3c46f'), thumbnail: shot('Crafting Station', '#3b2d1f', '#e3c46f'), title: 'Crafting Station', description: 'Custom workstation and recipe UI.' },
              { url: shot('Boss Arena', '#2d2336', '#d68ba0'), thumbnail: shot('Boss Arena', '#2d2336', '#d68ba0'), title: 'Boss Arena', description: null },
            ],
          }),
        200,
      ),
    )
  },
  check_mod_updates: () =>
    new Promise((resolve) =>
      setTimeout(
        () =>
          resolve(
            installedMods.map(({ path, projectId, logo, releaseType, requires, newer }) => ({
              path,
              key: `cf:${projectId}`,
              logo,
              releaseType,
              requires: requires.map((id) => `cf:${id}`),
              newer: newer.map((f, i) => toFile(f, config.modrinth.project_id ? i > 0 || !behindOnModrinth.has(path) : null)),
            })),
          ),
        400,
      ),
    ),
  mod_versions: (a) => {
    const mod = installedMods.find((m) => m.path === a.path)
    if (!mod) {
      const id = String(a.key ?? '').replace(/^(cf|mr):/, '')
      const prefix = String(a.key ?? '').startsWith('mr:') ? 'mr' : 'cf'
      return [{ file: `${prefix}:${id}0`, fileName: `${id}-1.21.1.jar`, releaseType: 'release', fileDate: new Date(Date.UTC(2026, 9, 12)).toISOString(), onModrinth: true }]
    }
    const base = mod.path.slice(mod.path.indexOf('/') + 1).replace(/\.disabled$/, '')
    return [...mod.newer, { fileId: mod.fileId, fileName: base, releaseType: mod.releaseType, fileDate: null as string | null }, { fileId: mod.fileId - 90000, fileName: base.replace(/(\d+)(\.\w+)$/, (_, n, ext) => `${Math.max(0, Number(n) - 1)}${ext}`), releaseType: 'release', fileDate: null }].map((f, i) => ({
      ...toFile({ ...f, fileDate: new Date(Date.UTC(2026, 9, 12 - i * 21)).toISOString() }, config.modrinth.project_id && i === 0 ? !behindOnModrinth.has(mod.path) : null),
    }))
  },
  set_update_channel: (a) => (config.updates.channel = String(a.channel)),
  set_mod_locked: (a) => {
    config.updates.locked = config.updates.locked.filter((key) => key !== a.key)
    if (a.locked) config.updates.locked.push(String(a.key))
  },
  set_version: (a) => {
    const problem = versionProblem(String(a.version))
    if (problem) throw problem
    bcc.version = String(a.version).trim()
  },
  version_problem: (a) => versionProblem(String(a.version)),
  set_up_version_checker: (a) => {
    const placeConfig = () => (bcc.version ??= String(a.version).trim())
    if (bcc.installed) return placeConfig()
    const file = 'BetterCompatibilityChecker-neoforge-5.1.4+1.21.1.jar'
    mockJob('mods', [`Downloading mods/${file}`, `Placed ${file}`], 'Installed Better Compatibility Checker.', () => {
      bcc.installed = true
      placeConfig()
    })
  },
  change_mods: (a) => {
    const requests = (a.requests as { file?: string; project?: string; replaces: string | null }[]).map((r) => ({ fileId: fileOf(r), replaces: r.replaces }))
    // Switching a mod Changes lists for Modrinth swaps it for the version both platforms have.
    const switches = requests.filter((r) => r.replaces && candidates.modrinth[r.replaces]?.skew)
    if (!switches.length) return changeMods(requests)
    return queueModChange(
      switches.map((r) => `Placed ${candidates.modrinth[r.replaces!].skew!.shared?.version}`),
      `Updated ${switches.map((r) => candidates.modrinth[r.replaces!].name).join(', ')}.`,
      () => switches.forEach((r) => delete candidates.modrinth[r.replaces!]),
    )
  },
  cancel_mod_change: (a) => cancelModChange(a.id as number),
  search_mods: (a) => searchMods(a.request as Parameters<typeof searchMods>[0]),
  mod_categories: (a) => (a.kind === 'mods' ? ['Adventure and RPG', 'Magic', 'Storage', 'Technology', 'World Gen'] : ['16x', 'Animated']).map((name, id) => ({ id: String(id), name })),
  // Every other popular project in the catalog is on Modrinth too.
  modrinth_counterparts: (a) =>
    (a.keys as string[]).filter((key) => Number(key.replace(/^cf:/, '')) % 2 === 0).map((key) => ({ key, url: `https://modrinth.com/project/${key.replace(/^cf:/, '')}` })),
  // Every other Modrinth project in the catalog is on CurseForge too.
  curseforge_counterparts: (a) =>
    (a.keys as string[]).filter((key) => Number(key.replace(/^mr:/, '')) % 2 === 0).map((key) => ({ key, url: cfUrl(key.replace(/^mr:/, '')) })),
  preview_mods: (a) => {
    const requests = a.requests as { file?: string; project?: string }[]
    const prefix = requests[0]?.project?.startsWith('mr:') ? 'mr' : 'cf'
    const { wanted, dependencies } = installPlan(requests.map(fileOf))
    const projects = [...wanted.map((p) => `${prefix}:${p.projectId}`), ...dependencies.map((p) => `cf:${p.projectId}`)]
    return new Promise((resolve) => setTimeout(() => resolve({ dependencies: dependencies.map((p) => p.name), unavailable: [], projects }), 300))
  },
  remove_mods: (a) => (installedMods = installedMods.filter((m) => !(a.paths as string[]).includes(m.path))),
  // Shows the browser's confirm in place of the native dialog, and answers with the label of the button you chose.
  'plugin:dialog|message': (a) => {
    const buttons = a.buttons as { OkCancelCustom?: [string, string] } | string | undefined
    const [ok, cancel] = (typeof buttons === 'object' && buttons.OkCancelCustom) || (buttons === 'YesNo' ? ['Yes', 'No'] : ['Ok', 'Cancel'])
    return confirm(`${a.title ? `${a.title}\n\n` : ''}${a.message}`) ? ok : cancel
  },
  discohook_link: () => 'https://discohook.app/?share=example',
  discohook_preview: () => 'https://discohook.app/?share=example',
  compose_announcement: (a) => composedAnnouncement(a.version as string, releases.find((r) => r.version === a.version)?.announcementImages ?? []),
  compose_draft_announcement: (a) => composedAnnouncement(a.version as string, a.images as string[], (a.notes as string | null) ?? undefined),
  check_announcement_images: () => null,
  get_pending_announcement_images: () => pendingAnnouncementImages.slice(),
  set_pending_announcement_images: (a) => {
    pendingAnnouncementImages = (a.images as string[]).slice()
    return pendingAnnouncementImages.slice()
  },
  set_announcement_images: (a) => {
    const release = releases.find((r) => r.version === a.version)
    if (release) release.announcementImages = (a.images as string[]).slice()
    return (a.images as string[]).slice()
  },
  'plugin:dialog|open': (a) => {
    const options = a.options as { directory?: boolean; multiple?: boolean; filters?: { extensions: string[] }[] } | undefined
    if (options?.directory && mockOptions.has('unlisted')) return otherPack.dir
    const wantsImages = options?.multiple && options.filters?.some((f) => f.extensions.includes('png'))
    return wantsImages ? [`${pack.dir}/screenshots/picked ${++pickedImages}.png`] : null
  },
  get_pack_java: () => null,
  get_run_args: () => runArgs,
  set_run_args: (a) => (runArgs = a.args as typeof runArgs),
  pack_java_default: () => ({ major: 21, path: javaByMajor['21'] ?? mockJavas.find((j) => j.major === 21)?.path ?? null, error: null }),
  scan_java: () => ({
    installs: mockJavas,
    automatic: Object.fromEntries([...new Set(mockJavas.map((j) => j.major))].map((major) => [major, mockJavas.find((j) => j.major === major)!.path])),
    downloads: { 17: 21, 21: 21, 25: 25 },
    needed: [21],
  }),
  // Plays a short download so you can see the progress bar, then adds GraalVM as if it had unpacked.
  download_java: async ({ major }) => {
    const graalvm = major === 25 ? 25 : 21
    const total = 324_662_676
    javaDownloadCancelled = false
    for (let step = 1; step <= 20; step++) {
      await new Promise((resolve) => setTimeout(resolve, 150))
      if (javaDownloadCancelled) throw 'Download cancelled.'
      emit('java-download', { graalvm, received: (total * step) / 20, total })
    }
    // A second download stands in for Oracle's newer build, replacing the first like the backend does.
    const ours = (j: (typeof mockJavas)[number]) => j.source === 'packraven' && j.major === graalvm
    const patch = mockJavas.some(ours) ? 5 : 4
    const java = { path: `C:/Users/you/AppData/Roaming/dev.muon.packraven/java/graalvm-jdk-${graalvm}.0.${patch}+7.1/bin/java.exe`, major: graalvm, version: `${graalvm}.0.${patch}`, distribution: 'GraalVM', source: 'packraven', foreignArch: null }
    const superseded = mockJavas.filter(ours).map((j) => j.path)
    mockJavas.splice(0, mockJavas.length, java, ...mockJavas.filter((j) => !ours(j)))
    if (graalvm !== major) javaByMajor[String(major)] = java.path
    for (const [slot, path] of Object.entries(javaByMajor)) if (superseded.includes(path)) javaByMajor[slot] = java.path
    return java
  },
  // Treats the first GraalVM you download in the mock as out of date, so you can try the update.
  outdated_graalvms: () => [...new Set(mockJavas.filter((j) => j.source === 'packraven' && j.version.endsWith('.0.4')).map((j) => j.major))],
  cancel_java_download: () => {
    javaDownloadCancelled = true
  },
  set_icon_theme: () => null,
  'plugin:window|set_theme': () => null,
  'plugin:autostart|is_enabled': () => false,
  'plugin:event|listen': (a) => {
    listeners.push({ event: String(a.event), handler: Number(a.handler) })
    return Math.floor(Math.random() * 1e9)
  },
  'plugin:event|unlisten': () => null,
}

export function installMock() {
  let callbackId = 0
  const w = window as unknown as Record<string, unknown>
  w.__TAURI_EVENT_PLUGIN_INTERNALS__ = { unregisterListener: () => {} }
  w.__mockEmit = emit
  // Changes a task the way a collaborator's sync would, without going through this window.
  w.__mockRemoteTask = (id: string, change: Partial<(typeof mockTasks)[number]> | null) => {
    const index = mockTasks.findIndex((t) => t.id === id)
    if (change) Object.assign(mockTasks[index], change)
    else mockTasks.splice(index, 1)
    emit('tasks-changed', null)
  }
  w.__mockDiscordActivity = () => discordActivity
  w.__TAURI_INTERNALS__ = {
    metadata: { currentWindow: { label: 'main' }, currentWebview: { windowLabel: 'main', label: 'main' } },
    transformCallback: (callback: (message: unknown) => void) => {
      callbacks.set(++callbackId, callback)
      return callbackId
    },
    unregisterCallback: () => {},
    convertFileSrc: (path: string) => showcaseMedia(path) ?? (/\.(png|jpe?g|gif|webp)$/i.test(path) ? mockImage(path) : path),
    invoke: async (cmd: string, args: Record<string, unknown> = {}) => {
      const handler = handlers[cmd]
      if (handler) return handler(args)
      console.info('[mock] unhandled command', cmd, args)
      return null
    },
  }
}
