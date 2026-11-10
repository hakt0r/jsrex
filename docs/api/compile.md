# `rt:compile` — one self-contained executable

The built-in modules and `vendor/` are already compiled into the `jsrex` binary.
This module collects your application files and asks the runtime to append them
to a copy of that binary.

```js
import { addBlob, addFile, addDir, reset, readBlob, readText, compile } from 'rt:compile'
```

## Build

```js
import { addBlob, addFile, addDir, compile } from 'rt:compile'

await addBlob('main.mjs', "console.log('hi')")
await addFile('data.bin', blob)                        // File or Blob
await addDir('assets', new Map([['x.txt', 'hello']]))  // handle, Map or object

await compile({ entry: 'main.mjs', out: './app' })
```

```sh
./app
```

Path arguments are normalized relative to the virtual root; `..` is rejected, so
a bundle cannot escape it.

## `addBlob(virtualPath, blob)`

Add one in-memory file. `blob` may be a string, `Uint8Array`, `ArrayBuffer`,
`File`/`Blob`, or an array of bytes.

## `addFile(virtualPath, file)`

`addBlob` for a `File` or `Blob`.

## `addDir(virtualPath, folder)`

Add a tree. `folder` may be a `FileSystemDirectoryHandle`, a `Map`, or a plain
object. A directory handle is walked recursively.

## `compile({ entry, out, importMap })`

Write the executable.

| Key | Meaning |
| --- | --- |
| `entry` | The module the program starts (must have been added) |
| `out` | Output path; defaults to the entry stem |
| `importMap` | Optional import map object or JSON string |

Resolves to the output path.

## Reading back

At runtime the app can read embedded files:

```js
const bytes = await readBlob('assets/x.txt')   // Uint8Array | null
const text = await readText('assets/x.txt')    // string | null
```

Both return `null` for a missing path.

## `reset()`

Drop everything collected so far. Useful in a build script that emits several
targets.

## Notes

- Unreachable application modules are dropped; vendored packages and non-code
  assets are kept.
- The import map travels with the binary, so relative imports keep working.
- `jsrex compile ./app/main.mjs --out ./app` is the CLI form of the same
  builder.
