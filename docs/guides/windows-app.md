# Windows app

Markdown Library for Windows keeps folders of markdown up to date with your documents. Choose the folders and file types once. After that, each run converts only what is new or changed.

It does not need Python. Everything happens on your PC, and your original files are only read, never changed.

![The Windows app showing two jobs](../images/windows-app-jobs.png)

## Install it

1. [Download the installer](https://github.com/markbeachill/make-markdown-library/releases/download/app-v1.0.0/Markdown-Library-setup.exe) and open it.
2. If Windows says it protected your PC, choose **More info**, then **Run anyway**. This appears because the app is new and is not signed.
3. Follow the installer. It installs for your account only, so you do not need to be an administrator.

If you cannot install programs, download the [portable version](https://github.com/markbeachill/make-markdown-library/releases/download/app-v1.0.0/Markdown-Library-portable.zip). Unzip it into a folder of its own and open `Markdown Library.exe`.

It needs 64-bit Windows 10 or 11.

## Make your first job

1. Choose **New job** and give it a name.
2. Add one or more folders to read.
3. Choose where the markdown goes. This must be outside the folders being read.
4. Tick the file types you want.
5. Choose **Preview** to see what would happen, without converting anything.
6. Choose **Create and run**.

The output has the same layout as the originals:

```text
Papers\2019\Minutes\march.docx   becomes   Markdown\Papers\2019\Minutes\march.docx.md
Papers\2019\accounts.xlsx        becomes   Markdown\Papers\2019\accounts.xlsx.md
Papers\archive.zip               becomes   Markdown\Papers\archive.zip\...
```

Each document starts with the location, date, size and fingerprint of its original, and the tool that converted it.

Very long file and folder names are shortened, because many Windows programs cannot open a path of 260 characters or more. The full original name is still in the document and the index. You can turn this off in the job's settings.

## What it reads

| Kind | Types |
| --- | --- |
| PDF | Including scanned pages, and pages scanned sideways |
| Word and similar | doc, docx, docm, odt, rtf, wpd |
| PowerPoint and similar | ppt, pptx, pptm, odp |
| Excel and tables | xls, xlsx, xlsm, ods, csv, tsv |
| Web pages and e-books | html, htm, epub |
| Email | msg, eml |
| Text | txt, md and any other plain text type you add |
| Pictures | png, jpg, tif, bmp, gif, webp: the words in them are read |
| ZIP files | Opened and treated as folders |

Handwriting cannot be read reliably. If a scanned page is hard to read, the document says so, keeps the lines that were clear and shows a picture of the page.

## Choose the conversion tools

Each job has a quality setting:

- **Fast** uses the first tool that gives a good result.
- **Balanced** reads each PDF with two tools and keeps the better text.
- **Thorough** reads each PDF with every tool you have. It is much slower.

If a result is empty, garbled or has words run together, the next tool is tried. You can also write your own rules, such as using LibreOffice first for `Minutes/**/*.doc`.

| Tool | Good for | Included |
| --- | --- | --- |
| Xberg | Office files, old Word and PowerPoint, email, web pages, PDFs | Yes |
| LiteParse | PDFs, tables and scanned pages | Yes |
| Plain text | Text files, including old Windows ones | Yes |
| Whole web page | Saved web pages where other tools drop too much | Yes |
| LibreOffice | Very old or unusual Office files | Install it yourself |
| MarkItDown | The converter used by the Python tool | Install it yourself |
| Docling | Difficult layouts, using AI models on your PC | Install it yourself |
| Your own | Any program that turns a file into text | Add it in the app |

**Compare tools** runs up to four tools on one file and shows the results side by side.

## Pictures, charts and diagrams

All of these work without the internet, and each can be turned on or off:

- Save pictures next to the document, linked from the place where they appeared.
- Read the words in pictures.
- Turn Office charts into tables of their numbers.
- Turn Office diagrams into text, with connected shapes as a Mermaid flowchart.
- Leave out logos and repeated decoration.
- Put all of a document's pictures on one numbered sheet, which is handy to give to an AI.
- Save a picture of PDF pages that are mostly graphics, such as maps and plans.
- Describe pictures with an AI model running on your PC, through a program such as LM Studio or Ollama. Online addresses are refused.

## When originals change or are deleted

| What happens | What the app does | Other choices |
| --- | --- | --- |
| An original changes | Replaces the markdown | Keep the earlier version in a dated `_history` folder |
| An original is deleted | Keeps the markdown, and marks it as deleted at the source | Move it to `_history`, or delete it too |

If a folder or drive cannot be reached, its markdown is left alone. If you edit a markdown file yourself, your copy is moved to `_history` before it is replaced.

## Run it automatically

In a job, open **Settings**, then **Keeping and schedule**.

- **A schedule** runs every day, on chosen days, or every so many minutes. Windows starts it, so the app does not have to be open. You need to be signed in. A run missed while the PC was off starts when you are next signed in.
- **When files change** runs shortly after files are added or saved, while the app is open or in the notification area. To have it always ready, turn on **Start with Windows** in **Tools and settings**.

If a run is interrupted, the next one carries on from where it stopped.

## Read, search and give it to an AI

![Searching the text of the documents in the Windows app](../images/windows-app-search.png)

The **Documents** page shows the library and searches all of its text. For an AI, these files in the output folder are useful:

- `_index.md` lists every document, for people and AI tools.
- `_index.json` holds the same details for programs.
- `_library.md` is one combined file, if you turn it on. It opens in the [Markdown Library Viewer](markdown-library-viewer.md).

## If a file is not converted

The **Problems** page lists files that could not be converted, says why, and shows which tools were tried. It also lists results that look thin and are worth checking.

- A file open in another program is tried again on the next run.
- For a PDF with a password, add the password under **Converting** in the job's settings.
- For anything else, try the file in **Compare tools**.

## Use it from a command line

The installer includes `mdlib.exe`, in the same folder as the app. For example:

```powershell
& "$env:LOCALAPPDATA\Markdown Library\mdlib.exe" jobs
```

It also has `run`, `preview`, `problems`, `tools`, `show` and `import`. Add `--help` to see how each one works.

## Remove it

Uninstall **Markdown Library** in Windows Settings, under **Apps**. This removes the app and its schedules. Your documents, your markdown and your job settings stay. The settings are in `%LOCALAPPDATA%\MarkdownLibrary`, which you can delete.

## App or Python tool?

| Use the Windows app | Use the Python tool |
| --- | --- |
| You want folders kept up to date | You want one library file from one command |
| You want a window, schedules and search | You want to script it on Mac, Linux or Windows |
| You have old, scanned or mixed files | You already use its index files |
