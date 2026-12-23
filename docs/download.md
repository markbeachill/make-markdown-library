# Download Make Markdown Library

There are two versions. You do **not** need to download the source repository for either of them.

## Windows app

A desktop app that keeps folders of markdown up to date with your documents. It does not need Python.

- [Download the installer: `Markdown-Library-setup.exe`](https://github.com/markbeachill/make-markdown-library/releases/download/app-v1.0.0/Markdown-Library-setup.exe)
- [Download the portable version: `Markdown-Library-portable.zip`](https://github.com/markbeachill/make-markdown-library/releases/download/app-v1.0.0/Markdown-Library-portable.zip)

Windows may say it protected your PC, because the app is new and is not signed. Choose **More info**, then **Run anyway**. See [Windows app](guides/windows-app.md) for how to use it.

## Python tool

For Windows, Mac and Linux. Download the Python installer package:

- [Download installer: `make_markdown_library-0.4.0-py3-none-any.whl`](https://github.com/markbeachill/make-markdown-library/releases/download/v0.4.0/make_markdown_library-0.4.0-py3-none-any.whl)

This is the file used by the Windows install guide. Your browser may not know how to open a `.whl` file. That is normal. Do **not** double-click it. Install it from PowerShell.

## Install the Python tool after downloading

If the file is in your Downloads folder, run this in PowerShell:

```powershell
py -m pip install --user "$env:USERPROFILE\Downloads\make_markdown_library-0.4.0-py3-none-any.whl"
```

Then check the install:

```powershell
py -m make_markdown_library --version
```

For the full step-by-step Windows instructions, use:

- [Install on Windows](guides/windows-install.md)


## Download the viewer

The viewer is separate from the Python tool. Use it when you only want to open and browse a generated `markdown-library.md` file.

- [Open the online viewer](https://markbeachill.github.io/make-markdown-library/viewer/)
- [Download the standalone viewer: `view-markdown-library.html`](https://markbeachill.github.io/make-markdown-library/view-markdown-library.html)

The standalone viewer is one HTML file. It does not install anything. Save it anywhere, double-click it, then choose a Markdown file from your computer.

## Alternative: open the GitHub release page

If the direct link to the Python tool does not work, open the release page and download the `.whl` file from the **Assets** section:

- [Open release v0.4.0](https://github.com/markbeachill/make-markdown-library/releases/tag/v0.4.0)
- [Open latest release](https://github.com/markbeachill/make-markdown-library/releases/latest)

The release page also shows GitHub’s automatic source-code downloads. Those are for developers. Normal users should choose the `.whl` installer file.

## What should I download?

| File | Use it for |
| --- | --- |
| `Markdown-Library-setup.exe` | Installing the Windows app |
| `Markdown-Library-portable.zip` | Using the Windows app without installing it |
| `make_markdown_library-0.4.0-py3-none-any.whl` | Installing the Python tool |
| `Source code (zip)` | Reading or modifying the repository source |
| `Source code (tar.gz)` | Reading or modifying the repository source on Unix-like systems |

## After installing the Python tool

You can delete the downloaded `.whl` file after installation. The tool is installed into Python’s user package area, not into your Downloads folder.
