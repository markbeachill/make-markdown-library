# Markdown Library for Windows

A desktop app that keeps folders of markdown up to date with folders of documents. How to use it is on the [website](https://markbeachill.github.io/make-markdown-library/guides/windows-app/). This page is for developers.

## Parts

| Folder | What it is |
| --- | --- |
| `crates/engine` | Jobs, scanning, change tracking, quality checks, output, history, schedules and folder watching. No converters. |
| `crates/mdlib` | The command line, and the worker process that holds the converters. |
| `app` | The Tauri window. `app/ui` is plain HTML, CSS and JavaScript with no build step. |
| `tools` | Scripts for licences, trying the installer, and comparing converters. |

Converters run in separate worker processes. If a file crashes or hangs one, that file is listed as a problem and the rest of the run carries on.

The window calls one function, `mdlib_engine::api::Api::call`. The interface tests use the same function over HTTP, through the `dev-server` feature.

## Build and test

You need stable Rust, CMake and a C++ compiler. The first build downloads PDFium and compiles Tesseract, so it takes a while. On Windows, first run `vcpkg install zlib:x64-windows-static-md`, with vcpkg in `C:\vcpkg` or the folder named in `VCPKG_ROOT`. If the linker then asks for `zlibstatic.lib`, copy the library vcpkg made to that name.

```
cargo test --release --workspace
```

To build the app on Windows, copy `mdlib.exe` to `app/bin/mdlib-x86_64-pc-windows-msvc.exe` and `pdfium.dll` to `app/bin/`, run `python tools/licences.py app/bin/licences.txt`, then run `npx @tauri-apps/cli@2 build` in `app`. The [Windows app workflow](../.github/workflows/windows-app.yml) has the exact steps.

To test the window in a browser:

```
cargo build --release -p mdlib --features dev-server
node app/tests/window.mjs target/release/mdlib
```

## Release

Change the version in `app/tauri.conf.json`, `app/Cargo.toml` and `Cargo.toml`. When that reaches `main`, the workflow builds, tests and publishes `app-v<version>`.

## Where things are kept

Settings and records are in `%LOCALAPPDATA%\MarkdownLibrary`, or the folder named in `MDLIB_HOME`. Each job has a readable TOML file in `jobs` and a SQLite file in `state`.
