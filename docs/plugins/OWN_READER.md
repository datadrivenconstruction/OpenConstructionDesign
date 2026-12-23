# Own readers

A program of yours that reads your own file format, added to the editor without rebuilding it.
It writes the exchange form of [BRIDGE_PROTOCOL.md](BRIDGE_PROTOCOL.md) (§2 to §5) to stdout:
elements, meshes and their properties.

## Adding one

Import window → **Own readers…** → choose the program (on Windows an `.exe`), for an interpreted
reader also the script, and name the file extensions. Extensions the editor already reads are
refused. The list is `own_readers.json` in your settings folder.

## What happens when such a file is opened

Nothing starts by itself. The Import window shows the program, the script and the file, and you
press **Run this program**. A project file cannot add or start a reader, and neither can the
assistant.

- The program gets `--protocol 1 --minor <n> --input <file>`, after the script if there is one.
- Small environment (no keys or tokens), `PATH` = system folders, working directory = the
  program's folder.
- Ends after 10 minutes, after 120 s of silence, above 512 MiB of output, or on **Cancel**.
  Its child processes end with it (a job on Windows, its process group on Linux and macOS; a
  child that starts a group of its own is not reached there). Memory is capped on Windows only.
- A broken or untrue stream imports nothing. A good one is one step that Undo takes back.
- The program and script are remembered by SHA-256. After a change the window says so and asks
  again; the new fingerprint is stored only when you allow it. Other files it loads are not checked.

A reader is not signed and not confined: it can do whatever you can. Add only programs you trust.
For readers to hand to others use a signed bridge package.

## Example

`own_reader_example.py` reads a text file of boxes (`x y z width depth height name` per line).
Add your Python interpreter as the program, the file as the script, and `boxes` as the extension.
