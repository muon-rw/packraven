// `?showcase` swaps in the files and editor answers the packraven site captures: a tidy pack tree, a
// KubeJS data folder, a resource pack model, a named mod jar, and completions, hovers and diagnostics
// worded the way the real mcdoc engine words them. The e2e tests never set it, so they keep the stubs.

export const showcase = new URLSearchParams(location.search).has('showcase')

type Entry = { name: string; path: string; isDir: boolean; size: number; ignored: boolean }
type Diagnostic = { from: number; to: number; severity: 'error' | 'warning' | 'info'; message: string }

const ironsJar = 'mods/irons_spellbooks-1.21.1-3.4.0.jar'
const ravensPack = "resourcepacks/Raven's Resources"

const recipe = `{
  "type": "minecraft:crafting_shaped",
  "category": "misc",
  "pattern": [
    " F ",
    "EFE",
    " S "
  ],
  "key": {
    "F": { "item": "ravens:raven_feather" },
    "E": { "item": "irons_spellbooks:arcane_essence" },
    "S": { "item": "minecraft:stick" }
  },
  "result": {
    "id": "ravens:arcane_quill",
    "count": 1
  }
}
`

// Two mistakes the schema catches beyond IDs: a pattern letter the key never defines, and a result
// written the pre-1.20.5 way, with "item" where 1.21.1 wants "id".
const banner = `{
  "type": "minecraft:crafting_shaped",
  "category": "misc",
  "pattern": [
    "FFF",
    "FRF",
    " S "
  ],
  "key": {
    "F": { "item": "ravens:raven_feather" },
    "S": { "item": "minecraft:stick" }
  },
  "result": {
    "item": "ravens:raven_banner",
    "count": 1
  }
}
`

const lootTable = `{
  "type": "minecraft:chest",
  "pools": [
    {
      "rolls": { "min": 2, "max": 4 },
      "entries": [
        {
          "type": "minecraft:item",
          "name": "irons_spellbooks:arcane_esence",
          "weight": 6,
          "functions": [
            {
              "function": "minecraft:set_count",
              "count": { "min": 1, "max": 3 },
              "add": "true"
            }
          ]
        },
        {
          "type": "minecraft:item",
          "name": "ravens:raven_feather",
          "weight": 10
        }
      ]
    }
  ]
}
`

const model = `{
  "parent": "minecraft:item/handheld",
  "textures": {
    "layer0": "ravens:item/arcane_qill"
  }
}
`

const jarRecipe = `{
  "type": "minecraft:crafting_shaped",
  "category": "misc",
  "pattern": [
    "MMM",
    "ICI",
    "III"
  ],
  "key": {
    "M": { "item": "irons_spellbooks:magic_cloth" },
    "I": { "tag": "c:ingots/iron" },
    "C": { "item": "minecraft:anvil" }
  },
  "result": {
    "id": "irons_spellbooks:arcane_anvil",
    "count": 1
  }
}
`

const script = `// priority: 10

ServerEvents.recipes(event => {
  event.remove({ output: 'minecraft:ender_eye' })

  event.shaped('minecraft:ender_eye', [
    ' P ',
    'FBF'
  ], {
    P: 'minecraft:ender_pearl',
    F: 'ravens:raven_feather',
    B: 'minecraft:blaze_powder'
  })

  event.re
})
`

const files: Record<string, string> = {
  'kubejs/data/ravens/recipe/arcane_quill.json': recipe,
  'kubejs/data/ravens/recipe/raven_banner.json': banner,
  'kubejs/data/ravens/loot_table/chests/raven_tower.json': lootTable,
  'kubejs/server_scripts/recipes.js': script,
  [`${ravensPack}/assets/ravens/models/item/arcane_quill.json`]: model,
  [`${ironsJar}/data/irons_spellbooks/recipe/arcane_anvil.json`]: jarRecipe,
}

const dir = (path: string): Entry => ({ name: path.slice(path.lastIndexOf('/') + 1), path, isDir: true, size: 0, ignored: false })
const file = (path: string, size = 1024): Entry => ({ name: path.slice(path.lastIndexOf('/') + 1), path, isDir: false, size, ignored: false })

// The folders a pack author keeps, without the caches and tool output of the instance the fixtures came from.
const rootDirs = ['config', 'datapacks', 'defaultconfigs', 'kubejs', 'logs', 'mods', 'resourcepacks', 'saves', 'shaderpacks']
const rootFiles = ['.gitignore', 'mods.lock.json', 'options.txt', 'packraven.toml']

const dirs: Record<string, Entry[]> = {
  kubejs: ['kubejs/assets', 'kubejs/data', 'kubejs/server_scripts', 'kubejs/startup_scripts'].map(dir),
  'kubejs/assets': [],
  'kubejs/data': [dir('kubejs/data/ravens')],
  'kubejs/data/ravens': [dir('kubejs/data/ravens/loot_table'), dir('kubejs/data/ravens/recipe')],
  'kubejs/data/ravens/loot_table': [dir('kubejs/data/ravens/loot_table/chests')],
  'kubejs/data/ravens/loot_table/chests': [file('kubejs/data/ravens/loot_table/chests/raven_tower.json')],
  'kubejs/data/ravens/recipe': [file('kubejs/data/ravens/recipe/arcane_quill.json'), file('kubejs/data/ravens/recipe/raven_banner.json')],
  'kubejs/server_scripts': [file('kubejs/server_scripts/recipes.js')],
  'kubejs/startup_scripts': [],
  mods: [
    file('mods/Apotheosis-1.21.1-8.1.2.jar', 2_400_000),
    file('mods/betterclouds-neoforge-1.3.2.jar', 310_000),
    file('mods/iris-neoforge-1.8.1.jar', 2_100_000),
    file('mods/irons_apothic_invaders_1.0.0.jar', 120_000),
    file(ironsJar, 9_800_000),
    file('mods/jei-1.21.1-neoforge-19.21.0.247.jar', 1_600_000),
    file('mods/Placebo-1.21.1-9.9.1.jar', 640_000),
    file('mods/shouldersurfing-neoforge-4.5.0.jar', 420_000),
    file('mods/sodium-neoforge-0.6.15.jar', 1_200_000),
  ],
  [ravensPack]: [dir(`${ravensPack}/assets`), file(`${ravensPack}/pack.mcmeta`), file(`${ravensPack}/pack.png`)],
  [`${ravensPack}/assets`]: [dir(`${ravensPack}/assets/ravens`)],
  [`${ravensPack}/assets/ravens`]: [dir(`${ravensPack}/assets/ravens/models`), dir(`${ravensPack}/assets/ravens/textures`)],
  [`${ravensPack}/assets/ravens/models`]: [dir(`${ravensPack}/assets/ravens/models/item`)],
  [`${ravensPack}/assets/ravens/models/item`]: [file(`${ravensPack}/assets/ravens/models/item/arcane_quill.json`)],
  [`${ravensPack}/assets/ravens/textures`]: [dir(`${ravensPack}/assets/ravens/textures/item`)],
  [`${ravensPack}/assets/ravens/textures/item`]: [file(`${ravensPack}/assets/ravens/textures/item/arcane_quill.png`), file(`${ravensPack}/assets/ravens/textures/item/raven_feather.png`)],
}

const ironsJarTree: Record<string, [string, boolean][]> = {
  '': [['assets', true], ['data', true], ['io', true], ['META-INF', true]],
  data: [['irons_spellbooks', true]],
  'data/irons_spellbooks': [['loot_table', true], ['recipe', true], ['tags', true]],
  'data/irons_spellbooks/recipe': [['arcane_anvil.json', false], ['inscription_table.json', false], ['scroll_forge.json', false]],
  assets: [['irons_spellbooks', true]],
  'assets/irons_spellbooks': [['lang', true], ['models', true], ['textures', true]],
}

export function showcaseDir(path: string, listed: Entry[]): Entry[] | null {
  if (!showcase) return null
  if (path === '') {
    const keep = listed.filter((e) => (e.isDir ? rootDirs : rootFiles).includes(e.name))
    for (const name of rootDirs) if (!keep.some((e) => e.name === name)) keep.push(dir(name))
    return keep.sort((a, b) => Number(b.isDir) - Number(a.isDir) || a.name.localeCompare(b.name))
  }
  return dirs[path] ?? null
}

export function showcaseJarDir(archive: string, inner: string) {
  if (!showcase || archive !== ironsJar) return null
  return ironsJarTree[inner] ?? []
}

export function showcaseFile(path: string) {
  if (!showcase || !(path in files)) return null
  const text = files[path]
  return { text, size: text.length, unreadable: null, crlf: false, bom: false, archived: path.startsWith(`${ironsJar}/`), compressed: false, large: false }
}

const items: [string, string][] = [
  ['irons_spellbooks:arcane_essence', 'item'],
  ['irons_spellbooks:arcane_ingot', 'item'],
  ['irons_spellbooks:arcane_salvage', 'item'],
  ['irons_spellbooks:arcane_anvil', 'block item'],
  ['irons_spellbooks:magic_cloth', 'item'],
  ['irons_spellbooks:mithril_scrap', 'item'],
  ['irons_spellbooks:mithril_ingot', 'item'],
  ['irons_spellbooks:cinder_essence', 'item'],
  ['ravens:raven_feather', 'item'],
  ['ravens:arcane_quill', 'item'],
  ['minecraft:stick', 'item'],
  ['minecraft:ender_pearl', 'item'],
]

export function showcaseComplete(text: string, offset: number) {
  if (!showcase) return null
  const before = text.slice(0, offset)
  const value = /"(item|id|name)"\s*:\s*"([^"]*)$/.exec(before)
  if (!value) return null
  const typed = value[2]
  const after = text.slice(offset)
  const close = after.indexOf('"')
  return {
    from: offset - typed.length,
    to: offset,
    replaceTo: close >= 0 ? offset + close : undefined,
    items: items
      .filter(([id]) => id.includes(typed.toLowerCase()))
      .map(([label, detail]) => ({ label, kind: 'constant', detail, signature: null, docs: null, insertText: null })),
    inString: true,
    slotHasChoices: true,
  }
}

const hovers: { word: string; signature: string; docs: string }[] = [
  {
    word: '"pattern"',
    signature: 'pattern: [string] @ 1..3',
    docs: 'The crafting grid, one string per row and up to 3 characters per row. Each character is a key from `key`; a space leaves the slot empty.\n\n[Recipe format on the Minecraft Wiki](https://minecraft.wiki/w/Recipe)',
  },
  {
    word: '"layer0"',
    signature: 'layer0?: #[id="texture"] string',
    docs: 'The texture for the first layer of a generated item model, relative to `assets/<namespace>/textures/`.',
  },
]

export function showcaseHover(text: string, offset: number) {
  if (!showcase) return null
  for (const { word, signature, docs } of hovers) {
    const at = text.indexOf(word)
    if (at >= 0 && offset >= at && offset <= at + word.length) return { from: at, to: at + word.length, signature, docs }
  }
  return null
}

const problems: { find: string; severity: Diagnostic['severity']; message: string }[] = [
  { find: '"FRF"', severity: 'error', message: `The key doesn't define "R".` },
  { find: '{\n    "item": "ravens:raven_banner",\n    "count": 1\n  }', severity: 'error', message: 'Missing required key "id".' },
  { find: '"irons_spellbooks:arcane_esence"', severity: 'warning', message: 'Unknown item "irons_spellbooks:arcane_esence".' },
  { find: '"true"', severity: 'error', message: 'Expected a boolean, found a string.' },
  {
    find: '"ravens:item/arcane_qill"',
    severity: 'warning',
    message: `We didn't find texture "ravens:item/arcane_qill" in vanilla or this pack's mods and resource packs.`,
  },
]

export function showcaseLint(text: string): Diagnostic[] | null {
  if (!showcase) return null
  return problems.flatMap(({ find, severity, message }) => {
    const at = text.indexOf(find)
    return at < 0 ? [] : [{ from: at, to: at + find.length, severity, message }]
  })
}

const kubejsMembers = [
  ['shaped', 'shaped(output: OutputItem_, pattern: string[], keys: Map<string, InputItem_>): ShapedRecipeJS', 'Adds a shaped crafting recipe.'],
  ['shapeless', 'shapeless(output: OutputItem_, inputs: InputItem_[]): ShapelessRecipeJS', 'Adds a shapeless crafting recipe.'],
  ['smelting', 'smelting(output: OutputItem_, input: InputItem_): CookingRecipeJS', 'Adds a furnace recipe.'],
  ['remove', 'remove(filter: RecipeFilter_): void', 'Removes every recipe that matches the filter.'],
  ['replaceInput', 'replaceInput(filter: RecipeFilter_, match: ReplacementMatch_, with: InputReplacement_): void', null],
  ['replaceOutput', 'replaceOutput(filter: RecipeFilter_, match: ReplacementMatch_, with: OutputReplacement_): void', null],
  ['custom', 'custom(json: JsonObject): RecipeJS', 'Adds a recipe from raw JSON, for recipe types without a KubeJS helper.'],
  ['recipes', 'recipes: RecipeSchemaRegistry', 'Recipe helpers for every mod in the pack, such as `event.recipes.create.mixing`.'],
] as const

export function showcaseProbejsComplete(text: string, offset: number) {
  if (!showcase) return null
  const member = /\bevent\.([A-Za-z]*)$/.exec(text.slice(0, offset))
  if (!member) return null
  const partial = member[1].toLowerCase()
  return {
    from: offset - member[1].length,
    to: offset,
    items: kubejsMembers
      .filter(([label]) => label.toLowerCase().startsWith(partial))
      .map(([label, signature, docs]) => ({ label, kind: label === 'recipes' ? 'property' : 'method', detail: null, signature, docs, insertText: null })),
    inString: false,
  }
}

// `?review` fills Publish's checks with the problems an upload would be rejected for, worded as
// packraven's preflight words them, so the site can show them together.
const review = showcase && new URLSearchParams(location.search).has('review')

export function showcasePreflight() {
  if (!review) return null
  return {
    problems: [
      'No Chat Reports is in the pack, and CurseForge rejects modpacks that include it. Remove it in Mods before publishing to CurseForge.',
      "The mods folder has two versions of one mod: iris-neoforge-1.8.0.jar and iris-neoforge-1.8.1.jar. In Mods, remove the one you don't want.",
      "mods/raven_tweaks-1.2.jar isn't on CurseForge or Modrinth. In Changes, add it to Git or move it to the trash.",
    ],
    warnings: [
      "Placebo is left off the server, but Apotheosis requires it, so the server pack won't start. Keep it on the server in Server.",
      'betterclouds-neoforge-1.3.2.jar is disabled, so packraven leaves it out of the export.',
    ],
    untested: { kind: 'changed', mods: 3, minecraft: false, loader: false },
  }
}

// Browse results reuse the installed mods' tile colors, and every other project gets its own, so the
// site's capture script can swap each tile for that project's real logo.
const browseTiles: Record<number, string> = {
  313970: '#7a4b2a',
  238222: '#4a6a2a',
  855414: '#8a3f3f',
  453763: '#9a6a2a',
  627557: '#2a4a7a',
  328085: '#3a5f8f',
  688231: '#6f5a3a',
  486392: '#4f7f6f',
  520110: '#a0522d',
  551736: '#3d3d6b',
  404465: '#7f3f5f',
  1015157: '#6b3d5a',
  1015100: '#5a6b3d',
  354339: '#3d6b6b',
}

export const showcaseTile = (projectId: number) => (showcase ? browseTiles[projectId] : undefined)

// Raven's High Fantasy's own screenshots and server icon stand in for the drawn placeholders. The
// site's capture script serves /showcase-media/ from its own public folder, so outside a capture
// these images don't load.
const media: [string, string][] = [
  ['/screenshots/spawn.png', 'terrain.webp'],
  ['/screenshots/nether hub.webp', 'unified-casting.webp'],
]

export function showcaseMedia(path: string) {
  if (!showcase) return null
  const found = media.find(([end]) => path.replace(/\\/g, '/').endsWith(end))
  return found ? `/showcase-media/${found[1]}` : null
}

export const showcaseServerIcon = () => (showcase ? '/showcase-media/server-icon.png' : null)
