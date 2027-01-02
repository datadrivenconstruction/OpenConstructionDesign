# Browser version

The browser version is the same editor as the desktop application, compiled to WebAssembly. There
is one codebase: `ddc-app` builds for the desktop with its default feature `desktop`, and for the
browser (`wasm32-unknown-unknown`) with the feature `web`. The crate `crates/web-editor` wraps it
for the browser with wasm-bindgen, and `tools/web` holds the page entry, the build script and the
release tools.

Its main user is OpenConstructionERP: the Design section of the ERP downloads the signed bundle
once and opens the editor inside the ERP page, next to the estimate. You can also build and run it
on your own machine.

## What differs from the desktop editor

The model, the change journal, the checks, the generators, IFC import and export and the ERP
revision package all work as on the desktop. The `.ddc` project is the same SQLite file, held in
the page's memory.

Left out in the browser, because a web page cannot do them or should not:

- Lua scripts (they answer "desktop only"); recipes that ship as data still work
- a folder for My library: families a person keeps lie in this browser's own storage under
  `ddc.library`, written by that click only; clearing the site data removes them
- operating system file dialogs, file associations and the autosave folder
- the update check and the title bar
- the local AI keys and the MCP server; AI requests go through the host page instead, so keys
  never reach the browser
- the converters for closed formats that run as separate programs
- the system clipboard; copy and paste work inside the editor

Saving an opened IFC puts the edits into the original, as on the desktop, so data the editor does
not hold stays in the file. The page needs the original for it: the file chosen since the page was
loaded, up to 1 GB. A reloaded page, an opened `.ddc` or a project from a host has none; the editor
then asks to choose the original again or to write a new file, before anything is downloaded.
The commands that name an IFC version always write a new file.

Unsaved work survives a closed tab or a crash: before every save to the ERP, and when the tab is
hidden, the editor keeps one copy per project in the browser's IndexedDB (at most 32 MiB, 30 days).
The ERP taking the draft removes the copy. At the next open the editor asks "Restore unsaved
work?" (English, German, Spanish, Arabic, Japanese and more) and changes nothing before the answer.
Where IndexedDB is blocked, nothing is kept locally.

A page without a host (the demo) keeps the copy itself, also in IndexedDB (`crates/app/src/web_keep`):
about 20 seconds after the last copy, in a quiet moment, and at once when the page is hidden. Two
copies stay, in parts of 1 MiB whose head is written last, so a copy cut short does not count. The
next page offers the newest ("Open" / "Discard") unless the page that wrote it is still open; saving
into a file the person picked drops them, and so do 30 days; after a download they stay, because the
page cannot tell whether the file arrived. A copy that cannot be opened is asked about once (download,
later, delete) and stays listed in the autosave window; it goes 30 days after the answer. A copy of a
newer version is announced, asked about in the same way once it is 30 days old, and goes 30 days
after that answer. All these times are looked at only when the editor is opened. When the storage is
full, copies of downloaded work go first, the oldest at the start, and the editor says which; the
newest copy of work that was not downloaded stays, and so does all work of another open tab. Over
plain http a page cannot ask which tabs are open: there each page stamps the time in local storage,
and work of a tab that fell silent without being closed is offered after 3 minutes, but not deleted
for a day. Nothing is sent anywhere. The browser asks before such a page is closed with edits no copy
holds yet, and the editor says when the storage is full or refused.
If the editor stops on an internal error, the page says so over the picture and offers a reload.
`tools/web/stop_test.py PKG` checks all of this, and that edits past the autosave interval do not
stop the editor; `tools/web/wasm-lints` lists in CI the calls that would.

The online demo (`/app/`) opens without a network after one visit: `sw.js`, written by
`bundle_manifest.py site`, keeps the page, the editor and the sample, and languages and fonts once
used. Online the page always comes from the server; each file is checked against its SHA-256; an
open tab is told when a newer version is ready and reloads only on a click. With little browser
storage left no new copy is made: offline then opens the earlier version. When a site is uploaded
file by file, `index.html` and `sw.js` go last. Deleting `sw.js` from the server does not switch it
off; deploying this one in its place does:

```js
self.addEventListener("install", () => self.skipWaiting());
self.addEventListener("activate", (e) => e.waitUntil((async () => {
  for (const k of await caches.keys()) if (k.startsWith("ddc-app:")) await caches.delete(k);
  await self.registration.unregister();
})()));
```

The editor itself (model, drawing, recalculation) runs on the page's one thread, so a long step
holds the page for its length. What can leave that thread does: the check of a draft package
(SHA-256 of up to 64 MiB) runs in a Web Worker, which reports its progress and takes a stop.
Reading the project files, building the package and loading the model show a progress card with
the step and a Cancel button (also Esc); a step that cannot be stopped says so on the button. A
step shorter than 0.4 s shows no card. Cancelling an open leaves the stored model untouched and
turns saving off until the page is reloaded; cancelling a save keeps the edits on screen and they
are saved with the next change. Where a worker cannot start, the same check runs on the page in
2 MiB slices. The card speaks English, German, Spanish, Arabic, Japanese and Russian (other
languages: English). Drawing uses WebGL2, or WebGPU where the browser has it. On a touch device without
a mouse, trackpad or pen the editor opens view only (`tools/web/device.js`, one rule for every page) and says
so in a line with an "Edit anyway" button; the size of the window or screen does not count. The build writes
that file into `ddc-editor.js`, so a host needs no further file for it. The database itself refuses every write in that mode, with one
exception for a person who may edit the project: the touch sheet.

The touch sheet appears at the bottom when elements are selected. It lists their properties (common
ones for a multi-selection, "varies" where they differ), edits one value at a time (typed, with
units, one undo step; a refused text says why and writes nothing) and takes a remark for the
selection. The remark is the text property `Remark.Note`, so it travels with the draft and shows in
the desktop Properties panel. Element identity rows are never listed. Every change is a draft edit
saved to the ERP like any other. Two fingers pinch (zoom) and pan, a long press opens the context
menu; the sheet's controls are at least 44 px high and its text is 16 px. The sheet speaks English,
German, Spanish, Arabic, Japanese and Russian (other languages: English). The editor's own panels
and tools keep their desktop sizes and stay view only on these screens.

## Build and run locally

Prerequisites:

- Rust with the wasm target: `rustup target add wasm32-unknown-unknown`
- clang and llvm-ar that can target wasm32 (SQLite and zstd are C and are compiled for the
  browser). On Ubuntu or Debian: `sudo apt-get install clang llvm`. On macOS, the Homebrew
  `llvm` package. On Windows, the LLVM installer, or set `CC_wasm32_unknown_unknown` and
  `AR_wasm32_unknown_unknown` to another compiler that targets wasm32.
- the wasm-bindgen command line tool in exactly the version that `Cargo.lock` names for the
  `wasm-bindgen` crate. The build script prints the install command when it is missing, for
  example `cargo install wasm-bindgen-cli --version 0.2.130 --locked`.
- Python 3 for the manifest tool
- optional: `wasm-opt` from binaryen, which makes the wasm smaller

Build the bundle (bash; on Windows use Git Bash):

```bash
bash tools/web/build_bundle.sh
```

The build uses the size-optimised cargo profile `web`; `BUNDLE_PROFILE=release` gives the desktop
profile, whose wasm is much bigger. The bundle lands in `dist/web-editor/`: the wasm, its JavaScript glue, the entry module
`ddc-editor.js`, `manifest.json` with the size and SHA-256 of every file, and the locale catalogs
and fonts that are loaded on demand. The previous bundle is kept as `dist/web-editor.prev/`.

To try it without the ERP, serve the simple test page with the bundle beside it:

```bash
mkdir -p tools/web/pkg && cp -r dist/web-editor/* tools/web/pkg/
python3 -m http.server 8080 -d tools/web
```

Then open `http://localhost:8080/`. Options in the address: `?empty` starts without the sample
house, `?webgpu` uses WebGPU, `?view` and `?edit` force view only or editing. The test page loads
a limited set of languages; the others need the full entry module, as the ERP uses it.

A web server that packs files on the fly sends about a third more than it has to. The release zip
holds every file packed in advance; this adds those copies, and the `.htaccess` that serves them
(Apache, LiteSpeed), to a site folder with the bundle in `editor/` and models in `samples/`:

```bash
python3 tools/web/bundle_manifest.py site OpenConstructionDesign-v<version>-web.zip <folder>
```

Run it again after every change of a file there: it removes the old copies first, and `site-check
<folder>` fails when a packed copy does not unpack to its file.

To check that the code still compiles for the browser without building a bundle:

```bash
CC_wasm32_unknown_unknown=clang AR_wasm32_unknown_unknown=llvm-ar \
  cargo check --locked -p ddc-web-editor --target wasm32-unknown-unknown
```

CI runs this check on every change, and the workflow `web-bundle` builds the bundle on demand.

The gate also builds the bundle and drives it in a real Chromium (`web-editor-tests.yml`,
`tools/web/editor_test.py PKG`): the demo project loads, a click on a wall opens its properties,
plan and 3D switch, the project tree folds, the AI panel opens without sending anything, a big file
asks first. The canvas has no DOM, so the test reads what the last frame painted through
`WebEditor.watch_screen(true)` and `WebEditor.screen()` (text with its place, in CSS pixels).

## How the ERP talks to the editor

The ERP imports `ddc-editor.js` and calls `mount(element, host)`. Every message in both directions
follows the bridge `ddc-web-bridge/1` (`crates/io/contract/schemas/web-bridge.schema.json`). The
page fetches nothing except its own bundle files: models arrive from the host, drafts go back to
the host as `.ddcrev` packages, and AI requests are answered by the host with the ERP's own AI
settings. The ERP session stays with the ERP.

## How the ERP installs and updates it

1. A browser release is built by the workflow `web-erp-release` (run by hand with a version such
   as `1.2.0-web.1`). It builds the bundle, packs it into
   `OpenConstructionDesign-v<version>-web.zip` with precompressed copies of each file, writes the
   feed `latest-web.json` (`ddc-web-release/1`: version, bridge, zip URL, size and SHA-256), signs
   the zip with minisign and checks the result with the ERP's own installer code.
2. The zip and its `.minisig` signature are attached to the GitHub release `v<version>`, and the
   feed is committed to `erp-link/release/latest-web.json` on `main`.
3. The ERP reads that feed (by default from
   `https://raw.githubusercontent.com/datadrivenconstruction/OpenConstructionDesign/main/erp-link/release/latest-web.json`,
   cached for ten minutes). The first time someone opens the editor it streams the zip to disk,
   checks size and SHA-256 against the feed, verifies the signature against the public key
   shipped with the ERP (key id `BF094D8BDEC11250`), and unpacks the bundle into
   `<ERP data dir>/design/web-editor/`. Without a public key the ERP downloads nothing.
4. To update, publish a newer release and feed. The ERP picks up the new feed, installs the new
   bundle the same way and removes the previous one. A bundle whose bridge version the ERP does
   not speak is not installed, and the ERP keeps working with what it has.

ERP administrators can change the feed URL, the key and the folder with the settings
`OE_DESIGN_WEB_FEED_URL`, `OE_DESIGN_WEB_RELEASE_PUBKEY` and `OE_DESIGN_WEB_EDITOR_DIR`; an empty
feed URL turns the full editor off.
