# Changelog

We record notable changes to packraven here. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and packraven uses [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.9.2] - 2027-01-01
### Added
- Warn when the open pack's folder isn't connected to any CurseForge instance
- **Modpack Changelogs** support: packraven adds your releases to its GitHub repository, as it does for Modpack Update Checker
- Pack icon and a button to open the pack folder in the sidebar
- Live preview in **Changes** of the Discord post including mod changes

### Changed
- Opening a card in **Tasks** squeezes columns instead of hiding them. Cards can also open in a larger dialog, which smaller windows use by default
- **Changes** view now uses the condensed update format
- Moved the setting that condenses updated mods on Discord from **Pack settings** to **Changes**
- New packs' `.gitignore` covers the new `.cache/jij/` added by Neoforge

### Fixed
- Errors disappearing right away when a task couldn't be saved
- Closing a task writing its old title and notes over a collaborator's newer ones
- **Mods** list getting squished while a client is open, especially with a low memory warning

## [0.9.1] - 2026-12-21
### Fixed
- Git LFS failing on macOS when `git-lfs` is installed via Homebrew or another package manager outside the default GUI `PATH`

## [0.9.0] - 2026-12-21
### Added
- **Tasks** view (`Ctrl+6`) for tracking pack TODOs with collaborators:
- - Drag-and-drop project board with columns, or a grouped list view
- - Tasks sync over your pack's Git remote without adding commits or files to your branch
- - **Publish** warns you if tasks targeting the about-to-release version are still open
- Expanded Git functionality:
- - Click **Branch** in the sidebar (or the branch name in **Git**) to switch, create, rename, delete, or merge branches
- - Mod-aware branch merges and inline conflict resolution (open in **Files**, keep yours/theirs, mark resolved, or abort)
- - Stash and pop changes, or one-click **Stash & switch** prompt if uncommitted changes are preventing a branch switch
- - Recent commits are now clickable, which shows their diffs

### Changed
- Moved **Pack settings** to `Ctrl+0`, and `Changes`, `Publish`, and `Releases` to `Ctrl+7` thru `Ctrl+9`

## [0.8.0] - 2026-12-18
### Added
- JSON schema validation, autocomplete, and hover docs for mod config files outside `data/` (starting with Reliable Remover, Reliable Recipes, and Iron's Spellbooks spell configs in `config/`).

### Changed
- Performance improvements when clicking around in files

## [0.7.8] - 2026-12-16
### Fixed
- Packs with mods that CurseForge flagged addonId `-1` (not available) being undetectable by setup, ever since the performance changes in 0.6.1

## [0.7.7] - 2026-12-16
### Changed
- Improved responsiveness of file approval detection for server packs or when uploads took a very long time
- Create logs folder in cloned test runs before starting

## [0.7.6] - 2026-11-25
### Fixed
- A noticeable app-wide lag spike (~.1-.5s) every 30s, if you had a lot of modpacks set up in packraven

## [0.7.5] - 2026-11-25
### Changed
- Improved Discord Rich Presence for activities throughout the app
- Discord Presence can now be entirely disabled

### Fixed
- (Harmless) error appearing when overriding an entire folder in a data or resource pack, rather than an individual file
- Catch a few more modded recipe fields for autocomplete

## [0.7.4] - 2026-11-23
### Added
- Resource pack/assets validation, autocomplete, and hover docs *(again, mostly relying on misode's excellent [vanilla mcdoc](https://github.com/SpyglassMC/vanilla-mcdoc))*:
- - For now, covers models, block states, item definitions, equipment, atlases, fonts, particles, `sounds.json`, lang files, texture `.mcmeta`, shaders, post effects, and waypoint styles.
- - All types/ids are checked against your pack version's assets, including the game version and all mods you have installed. *One limitation: runtime resource packs that add new assets are not yet detected. This might be added later if needed)*
- Datapack support extended to include advancement criteria, block state variants, SNBT, NBT paths, entity selectors, and commands inside JSON.
- - Not yet covered: `.mcfunction` files. Soon!
- More dynamic keys autocomplete/validate like recipe keys: advancement criteria, model texture slots, translation keys, block and fluid state properties, scoreboard objectives, item slots, and component removals.
- Small notice on files in folders your Minecraft version doesn't load.
- Hover docs now render formatting and links, and also now work in read-only files such as when viewing inside zips.
- Deprecated fields and values are now rendered with ~~strikethrough~~ in autocomplete.

## [0.7.3] - 2026-11-23
### Added
- Support for mcdoc dynamic keys in recipes, so the `key` fields will suggest letters you've already entered in the `pattern`. Much more to come here, to support other dynamically keyed fields.

### Changed
- Greatly improve the responsiveness of autocomplete, especially for very large packs with a lot of registry entries

### Fixed
- Autocomplete not working for some keys that were valid until you had already typed the full key.

## [0.7.2] - 2026-11-22
### Fixed
- New mcdocs not working in the editor until you clicked **Schemas**. (They're now downloaded on app startup and periodically checked)

## [0.7.1] - 2026-11-22
### Added
- New mods supported for JSON autocomplete/validation: 
- - Better Combat
- - Dynamic Difficulty
- - Iron's Spellbooks/Jewelry
- - Legendary Survival Overhaul
- - Farmer's Delight
- - Tiered / TieredZ / Tierify
- - Loot Integrations
- - Curios / Accessories / Trinkets 
- - Global Loot Modifiers (Forge/Neoforge/Porting Lib, not covered by the existing partner schemas)

## [0.7.0] - 2026-11-22
### Added
- Autocomplete, suggestions, hover docs, and error validation for datapack JSON, powered by packraven's own (fast!) engine for [mcdoc](https://github.com/SpyglassMC/vanilla-mcdoc) (the schemas behind misode's datapack website):
- - Vanilla datapack and `pack.mcmeta` schemas for each Minecraft version
- - NeoForge, Forge, and Fabric load conditions, NeoForge biome/structure modifiers and data maps, and `fabric.mod.json`
- - Various modded schemas (maintained in [muon-rw/mcdocs](https://github.com/muon-rw/mcdocs)), plus [misode's partner schemas](https://misode.github.io/partners/) for installed mods like Apotheosis, Create, Ars Nouveau, and Lychee
- New companion mod `proberaven` bundled, covers 1.20.1 Forge/Fabric and 1.21.1, 1.21.11, 26.1.2, 26.2, and 26.3 NeoForge/Fabric:
- - Click `Dump registries` in the editor toolbar to export modded registries, tags, and block states from your pack, and validate against registry ids actually present in your instance! 
- - packraven will refresh this registry dump on every Test Server launch and `/reload`, or you can run `/proberaven dump` yourself
- - `.proberaven/` is automatically gitignored

## [0.6.1] - 2026-11-21
### Added
- Performance improvements. Various pages (notably Mods, Files) now load more quickly, especially after the first time you open them.

## [0.6.0] - 2026-11-20
### Added
- Native KubeJS and ProbeJS support:
- - Autocomplete and hover docs from ProbeJS 6 (`kubejs/probe/`) and ProbeJS 7 (`.probe/`) dumps, powered by a native Rust indexer
- - Rhino and KubeJS linting for unsupported JS syntax, wrong-folder event hooks, and script header directives
- - Treat KubeJS as a resource loader (you can quick-copy mod `data/` and `assets/` files into `kubejs/data` and `kubejs/assets`)
- - Client-only KubeJS folders are excluded from server packs and ProbeJS/Rhino caches are added to `.gitignore`
- - One-click Reload KubeJS on the running test server, quick links to `logs/kubejs/`, and clickable script links in logs that jump straight to the file and line

### Changed
- If an author forgot to tag only the most recent version as Client-only on Curseforge, still exclude it from server packs automatically (can still be overridden)
- The bottom problems panel in the file editor is now resizeable 

### Fixed
- Launching with Neoforge on packs that had not yet been run once in Curseforge. 

## [0.5.4] - 2026-11-19
### Added
- Universal back/forward navigation, throughout the app. Power users rejoice! 
- Multiple Microsoft logins, with multi-client test workflows
- Option to set a server pack changelog.

### Fixed
- Occasional flickering on the publish screen while checking for changes

## [0.5.3] - 2026-11-19
### Added
- Many features for the Browse tab:
- - Added support for gallery view, website, wiki, and discord/source links if mods have them
- - Right-click a mod or version anywhere to copy a cursemaven/modrinth snippet
- - Ctrl+click to open a mod page in your browser rather than viewing it in-app

### Changed
- Improved responsiveness of opening the Releases tab once your pack had several versions released

## [0.5.2] - 2026-11-18
### Changed
- Show progress of client/server pack zipping during publish
- Block/warn publishing when a curseforge upload would contain NoChatReports
- Improve responsiveness when a published pack is rejected

## [0.5.1] - 2026-11-18
### Changed
- Prompt to input the download link after you manually uploaded the server pack, so it can be tracked instantly
- Java4shell mitigations:
- - Auto-update server pack's Java version when they start.
- - On packs using Java 16+ (Minecraft 1.17+), add `-XX:-UseBASE64Intrinsics` to the server pack's default flags and to test run clients
- - Prompt to update GraalVM downloaded by packraven when Oracle publishes a newer build

### Fixed
- Approval status updating every 5 minutes instead of 30 seconds if you manually uploaded the server pack

## [0.5.0] - 2026-11-16
### Added
- In-app discord webhook viewer
- Attach images to discord webhooks

### Changed
- Discord header/footer editing is now more visible 
- Footers are now always preserved when a changelog is cutoff
- Settings pages were split into tabs

## [0.4.9] - 2026-11-10
### Added
- Added an option to include whole mod files inside Server Packs, instead of downloading them on server start.
- Since CurseForge rejects API uploads over 1GB, if your server pack is larger than that, you'll be prompted to open the authors portal to upload it.
- Uploads now show their progress, are streamed directly from files rather than loaded into memory, and alert you if there's an error. This was necessary, since you can now have huge uploads.

### Changed
- Minor tweaks to serverpacks' default README for clarity, and to accomodate the changes above

### Fixed
- On MacOS, the app not being reopenable from the Dock after you closed the window, even though it stayed in the Dock

## [0.4.8] - 2026-11-06

### Changed
- Warn that the serverpack additional file is not tagged as a Server Pack, and offer a link to the file to change it. (It's currently impossible to set the Server Pack flag with the API)

### Fixed
- `.webp` Curseforge logos not rendering in Discord webhooks

## [0.4.7] - 2026-11-05
### Added
- Improved the serverpack readme to be easier to understand. 
- Packmakers can change the readme wording for their own serverpacks in server settings. 

## [0.4.6] - 2026-11-04
### Changed
- No longer copy the entire client changelog into the server pack's changelog
- Publish now warns if your mods changed since your last successful end to end launch (server with a client join)

## [0.4.5] - 2026-11-04
### Added
- Discord Rich Presence. Show people how hard you're working!

## [0.4.4] - 2026-11-03
### Fixed
- Improved the responsiveness of detecting when Curseforge has approved a file

## [0.4.3] - 2026-11-03
### Added
- Modpack Update Checker support (https://www.curseforge.com/minecraft/mc-mods/modpack-update-checker) 

## [0.4.2] - 2026-11-02
### Changed
- Mod update sections of changelogs now only show the part of the version that changed

### Fixed
- Minor issues with Discord webhook integration

## [0.4.1] - 2026-11-01
### Added
- Releases now detects when an uploaded client or server pack needs attention on CurseForge, like a file held for manual review, rejected, or deleted, and offers to replace it. For files held for review, you can also choose to keep waiting.
- Releases describes every CurseForge file status in plain words.
- Publish now points you to Releases when a version you already released has a file that needs attention.
- Server packs include a short README on how to start the server.

### Changed
- Server packs now download their mods with scripts instead of a jar, since CurseForge always flags unknown jars for manual review.
- Moved files only packraven's run scripts use into a `packraven` subfolder, so a freshly unzipped serverpack only has the bare minimum files to prevent user confusion. 

### Fixed
- Publish's checks no longer take several seconds every time they run.

## [0.4.0] - 2026-11-01

### Added
- Tracking for publishing completion state. packraven will offer to finish mid-completion publishes if it detects something is missing. 
- When a server pack upload fails, packraven will finish the rest of the publish then offer to reupload or open CurseForge's upload page and show you the server pack zip.
- Publish and Releases will keep flagging a release that's missing its server pack or Modrinth upload, so you can come back and finish it any time.
- Publishing now stops before uploading anything if the client or server pack is over CurseForge's 1 GB upload limit.
- Server packs now download their mods from CurseForge and Modrinth on first start, instead of uploading several hundred MB of jars.
- **WARNING**: *The mods downloader has not been confirmed to be approved by CurseForge's file processor. Server packs might get flagged for manual review.*

### Changed
- Made packraven's built-in server mod exclusions more reliable, and tested against several large modpacks. You should now need far fewer manual overrides.

### Fixed
- A publish error from one pack no longer shows in Publish after you switch to another pack.

## [0.3.4] - 2026-10-31
### Added
- Twin matching (modrinth equivalents of curseforge files) now offers a fallback option to ship same-named but hash-mismatched versions to each platform export, if packraven couldn't produce an exact match

### Changed
- Twin matching now also compares images whose metadata may have changed but whose contents are identical. Fixes Derelict 2.1.0 not being matched.
- Improved Publish responsiveness at larger window widths (still condensed to a column, to prevent overseparation)
- The CurseForge allowlist warning on Publish now only shows if the file wasn't found on the allowlist
- Various other improvements to Publish view's ux

## [0.3.3] - 2026-10-30
### Added
- You can now select multiple files within a mod jar at a time for the "override in a {data/resource}pack" feature

## [0.3.2] - 2026-10-29
### Added
- After updating packraven, you'll now see a changelog popup with what's new. (hi)

### Fixed
- Switching modpacks while the previous modpack was checking for updates resulting in a stale update list until you manually clicked Check for Updates
- Improved performance of mod update checks for packs that publish to both CurseForge and Modrinth
- Returning to packraven with the Mods view already open now rechecks for updates when the last check is stale
- You can now click and drag rail tabs directly into a side-by-side window view
- Fixed the right click context menu for rail tabs closing instantly while an active log was on-screen

## [0.3.1] - 2026-10-29
### Changed
- Having a too-old packraven version for your pack no longer locks you out of Files and Git view
- Added optional fuzzy file name matching for mod overrides, used to always include future versions of a mod in exports
- All settings now auto-save, removed manual settings save buttons

## [0.3.0] - 2026-10-29
### Added
- You can now build and publish Modrinth packs, alongside CurseForge or on their own. Set the Modrinth project in Pack settings and add a Modrinth token in App settings to get started
- Added browse page to add mods from Modrinth
- packraven tries very very hard to find Modrinth's equivalent version of each file or its project page, if one exists.
- Warning list for mods which are on CF but not Modrinth, companion the existing warning for files not on CurseForge.  
- Added UI to manually include unmatched files in CF or modrinth exports, rather than having to edit packraven.toml directly.
- When Modrinth has a mod but not your version of it, packraven will offer to switch to the newest version both platforms have
- Update checks, versions, changelogs and descriptions for mods from Modrinth

### Changed
- Updated the pack list format version. If you're collaborating on a pack, everyone must update.

### Fixed
- Failing to find Fabric install even after you'd launched the instance from CurseForge
- BCC file detection on older versions
- Versions that started with a v, like v4.1.5, always got a second v in the release's git tag (vv4.1.5)

## [0.2.1] - 2026-10-28

### Changed
- packraven now records a format version in mods.lock.json. If a newer version of packraven wrote the mod list you're trying to use, we'll prompt you to update before changing anything

## [0.2.0] - 2026-10-28

### Added
- Sign in to Minecraft right from the Run view

### Changed
- Launching a client now requires a Microsoft sign-in with an account that owns Java Edition (Mojang requires this).
- Test servers now use the `online-mode` from your pack's server.properties instead of packraven overriding it

### Removed
- Offline test runs, along with the "Offline username" pack setting and the "Run test servers in online mode" app setting

### Fixed
- The browser said you were signed in even when Minecraft refused the sign-in
- An expired Microsoft sign-in now signs you out with a clear message, instead of silently falling back to an offline run
- Fixed a potential issue on Windows introduced in packraven 0.1.9, where packraven could run out of space to store credentials

## [0.1.9] - 2026-10-27
### Fixed
- Reduced number of permission prompt popups on MacOS.
- Note: Until packraven is officially signed (it costs money), you'll still have security warnings when installing

## [0.1.8] - 2026-10-26

### Added
- Warning in Changes when packraven can't watch the pack folder
- Once CurseForge approves a jar you uploaded, packraven picks it up within about a minute and clears its "not on CurseForge" warning

### Changed
- Clicking on a mod name in "Browse" view now renders the description in-app rather than opening a browser window
- Cleaner layout for subviews (descriptions/changelog) in Mods and Browse
- Improved responsiveness to changes from external git
- Reduced performance impact (~33%) of background scanning for changes

### Fixed
- Mod descriptions/changelog text rendering in tiny boxes with lots of space available at larger window sizes
- Mod list could stay out of date if the file watcher missed a change; packraven now re-checks the mods folder when you switch back to it
- Background `git status` could make your own git commands fail with "index.lock: File exists"

## [0.1.7] - 2026-10-26
### Added
- "Stop Tracking" + warning for when `.gitignored` files are still tracked

### Changed
- Template gitignore now also ignores `.bak.n` files (JEI)

## [0.1.6] - 2026-10-26

### Added
- Ability to create datapacks/resourcepacks targeting a file when viewing inside a mod
- Side-by-side view panes! Right click a tab on the left to open more than one at a time. 

### Fixed
- Pulling remote mod changes on Windows always saying you had local mod changes, even if you didn't.

## [0.1.5] - 2026-10-25
### Added
- Individual rows in git view can now be unstaged
- Git diff windows can now be scrolled horizontally
- Images now show their before/after state in the git view, rather than a binary file warning
- Added Find in Files/Find and Replace in Files (Ctrl+Shift+F/Ctrl+Shift+H)
- Added Bulk Rename Files
- Added Quick Format (Alt+Shift+F in editor)

### Changed
- Disabled mods can now be enabled while the test client is running

## [0.1.4] - 2026-10-21
### Added
- Can now add JVM flags and arguments for test runs of the client and server, under Pack settings -> Test runs, or for every pack under App settings -> Java. These are not shipped.

## [0.1.3] - 2026-10-20
### Fixed
- File editor's view pane jumping around to incorrect locations when typing at certain window sizes

## [0.1.2] - 2026-10-20
### Added
- Improved search within log view, adding jump-to and surrounding lines.
- Java settings list the Javas packraven finds on this computer (CurseForge, JAVA_HOME, PATH, installed JDKs, IntelliJ, Gradle, Prism and Modrinth), so you pick one instead of typing a path
- When no Java of a version a pack needs is installed, packraven offers to download Oracle GraalVM for it
- Test runs fall back to any installed Java of the right version when CurseForge hasn't installed one or it wasn't detected
- You can launch and kill the test client from Mods, and start, restart and stop the test server from Server
- Server and Run tell you when the test server stops on its own, such as when a mod crashes it
- If the test server takes too long to stop, Stop server in the Server view turns into Kill server

### Changed
- Renamed the Test view to Run

### Fixed
- Mod version locks set in packraven now properly lock in Curseforge
- Opening or refreshing an instance in CurseForge no longer clears locks you only set in packraven

## [0.1.1] - 2026-10-20

### Added
- Mod updates and installs can be queued while others download
- Queued mod changes can be cancelled (cancelling one row cancels everything you started with it)
- Mods can be added while the test client runs, and load on its next launch

### Changed
- Join server is now unticked by default, and saves your choice when you leave Test
- The previous run's logs are cleared when you start a test server or client
- Test start buttons wait for mod changes to finish
- Unavailable mod controls now say why on hover

### Fixed
- Launching a client without Join server showed the box ticked
- Mods list missed changes from outside packraven (CurseForge app, git pull), hiding update flags. Check for updates now reloads it too
- Rail showed a spinner next to the status dot of a busy view

## [0.1.0] - 2026-10-19

### Added
- packraven can now keep itself up to date
- Mods tab: browse CurseForge and install with dependencies
- Update, roll back, lock, disable and remove mods, one-at-a-time or in bulk
- Review pending updates and their changelogs before Update all
- Resource packs, shaders and data packs can now be disabled
- Mod version locks now sync automatically with the CurseForge app
- Server Mods tab: Renamed to Server, added `server.properties` editor, JVM flag and arg presets
- Client and server publish uploads can now be renamed
- Pack version can now be edited from the rail
- Added Microsoft sign-in for test clients and online test servers. **NOTE: This doesn't work until Mojang approves our API access request. Hopefully soon!** 
- Can now horizontally resize panes in Files, Git and Test

### Changed
- Mods is now the default view
- Test servers now require accepting the Minecraft EULA
- Offline test servers now only accept local connections (for Mojang license compliance)
- Publishing is blocked while two versions of one mod are enabled (CurseForge rejects manifests with these)

### Fixed
- Java detection for CurseForge's new install folders
- Mod updates skip jars Minecraft is currently holding open instead of stopping partway
- Failed downloads will retry up to three times

[Unreleased]: https://github.com/muon-rw/packraven/compare/v0.9.2...HEAD
[0.9.2]: https://github.com/muon-rw/packraven/compare/v0.9.1...v0.9.2
[0.9.1]: https://github.com/muon-rw/packraven/compare/v0.9.0...v0.9.1
[0.8.0]: https://github.com/muon-rw/packraven/compare/v0.7.8...v0.8.0
[0.7.8]: https://github.com/muon-rw/packraven/compare/v0.7.7...v0.7.8
[0.7.7]: https://github.com/muon-rw/packraven/compare/v0.7.6...v0.7.7
[0.7.6]: https://github.com/muon-rw/packraven/compare/v0.7.5...v0.7.6
[0.7.5]: https://github.com/muon-rw/packraven/compare/v0.7.4...v0.7.5
[0.7.4]: https://github.com/muon-rw/packraven/compare/v0.7.3...v0.7.4
[0.7.3]: https://github.com/muon-rw/packraven/compare/v0.7.2...v0.7.3
[0.7.2]: https://github.com/muon-rw/packraven/compare/v0.7.1...v0.7.2
[0.7.1]: https://github.com/muon-rw/packraven/compare/v0.7.0...v0.7.1
[0.7.0]: https://github.com/muon-rw/packraven/compare/v0.6.1...v0.7.0
[0.6.1]: https://github.com/muon-rw/packraven/compare/v0.6.0...v0.6.1
[0.6.0]: https://github.com/muon-rw/packraven/compare/v0.5.4...v0.6.0
[0.5.4]: https://github.com/muon-rw/packraven/compare/v0.5.3...v0.5.4
[0.5.3]: https://github.com/muon-rw/packraven/compare/v0.5.2...v0.5.3
[0.5.2]: https://github.com/muon-rw/packraven/compare/v0.5.1...v0.5.2
[0.5.1]: https://github.com/muon-rw/packraven/compare/v0.5.0...v0.5.1
[0.5.0]: https://github.com/muon-rw/packraven/compare/v0.4.9...v0.5.0
[0.4.9]: https://github.com/muon-rw/packraven/compare/v0.4.8...v0.4.9
[0.4.8]: https://github.com/muon-rw/packraven/compare/v0.4.7...v0.4.8
[0.4.7]: https://github.com/muon-rw/packraven/compare/v0.4.6...v0.4.7
[0.4.6]: https://github.com/muon-rw/packraven/compare/v0.4.5...v0.4.6
[0.4.5]: https://github.com/muon-rw/packraven/compare/v0.4.4...v0.4.5
[0.4.4]: https://github.com/muon-rw/packraven/compare/v0.4.3...v0.4.4
[0.4.3]: https://github.com/muon-rw/packraven/compare/v0.4.2...v0.4.3
[0.4.2]: https://github.com/muon-rw/packraven/compare/v0.4.1...v0.4.2
[0.4.1]: https://github.com/muon-rw/packraven/compare/v0.4.0...v0.4.1
[0.4.0]: https://github.com/muon-rw/packraven/compare/v0.3.4...v0.4.0
[0.3.4]: https://github.com/muon-rw/packraven/compare/v0.3.3...v0.3.4
[0.3.3]: https://github.com/muon-rw/packraven/compare/v0.3.2...v0.3.3
[0.3.2]: https://github.com/muon-rw/packraven/compare/v0.3.1...v0.3.2
[0.3.1]: https://github.com/muon-rw/packraven/compare/v0.3.0...v0.3.1
[0.3.0]: https://github.com/muon-rw/packraven/compare/v0.2.1...v0.3.0
[0.2.1]: https://github.com/muon-rw/packraven/compare/v0.2.0...v0.2.1
[0.2.0]: https://github.com/muon-rw/packraven/compare/v0.1.9...v0.2.0
[0.1.9]: https://github.com/muon-rw/packraven/compare/v0.1.8...v0.1.9
[0.1.8]: https://github.com/muon-rw/packraven/compare/v0.1.7...v0.1.8
[0.1.7]: https://github.com/muon-rw/packraven/compare/v0.1.6...v0.1.7
[0.1.6]: https://github.com/muon-rw/packraven/compare/v0.1.5...v0.1.6
[0.1.5]: https://github.com/muon-rw/packraven/compare/v0.1.4...v0.1.5
[0.1.4]: https://github.com/muon-rw/packraven/compare/v0.1.3...v0.1.4
[0.1.3]: https://github.com/muon-rw/packraven/compare/v0.1.2...v0.1.3
[0.1.2]: https://github.com/muon-rw/packraven/compare/v0.1.1...v0.1.2
[0.1.1]: https://github.com/muon-rw/packraven/compare/v0.1.0...v0.1.1
[0.1.0]: https://github.com/muon-rw/packraven/releases/tag/v0.1.0
