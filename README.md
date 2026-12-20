<p align="center"><img src="assets/icon.png" alt="Canopy" width="160"></p>

<h1 align="center">Canopy</h1>

A disk cleaner for Windows, written in Rust. It scans every drive in a few seconds, finds junk and files
left untouched for a long time, and moves them to the Recycle Bin. A local AI, running offline on the
processor, helps decide what can go. The interface is in English or French.

## What it does

- Scans all fixed and removable drives in parallel, with a file view and a folder view.
- Sorts candidates into categories: temporary files, caches, logs and dumps, downloaded installers, build
  artifacts, and files unused for a chosen number of days.
- Only suggests what is really idle: each category has a minimum age (2 days for temporary files and
  logs, 7 for caches, 30 for installers), the folder must have been idle as long (for build artifacts, the
  whole project), and other files only from 1 MB.
- Never suggests the Recycle Bin, Windows, Program Files, ProgramData, browsers, application data and caches (Discord,
  Spotify…), `.exe`/`.dll` files, cloud folders or hidden system files. Games (Steam and others) are not
  scanned at all.
- Sends files to the Recycle Bin, never deletes them outright, and skips any file used again since the scan.
- Learns from your choices: a small logistic regression adjusts its confidence from what you delete or keep.
- Reviews the largest folders with [Qwen3 1.7B](https://huggingface.co/Qwen/Qwen3-1.7B), run locally with
  [candle](https://github.com/huggingface/candle). It can only confirm "delete" for known junk.

## Install

Download `Canopy-Setup-x.y.z.exe` from the [Releases](../../releases). The setup asks for the language,
which you can change later in the app, and downloads the AI model (1.1 GB) during installation, checking
its SHA-256. The setup is not signed: Windows SmartScreen may ask you to confirm with "Run anyway".

## Updates

Canopy updates itself from the GitHub Releases. The setup asks whether to check for updates automatically
at startup; the gear menu at the top right changes that later and has a "Check for updates" button. An
update downloads the new setup, checks its SHA-256 against the one GitHub publishes, installs it silently
and restarts Canopy.

## Build and try

    cargo build --release    # target/release/canopy.exe
    cargo test --release     # the test suite

It needs Rust with the MSVC toolchain, on Windows 10 or 11 x64. The C runtime is linked statically, so the
executable needs no DLL.

To build the setup, install [Inno Setup 6](https://jrsoftware.org/isinfo.php), put
[tokenizer.json](https://huggingface.co/Qwen/Qwen3-1.7B/blob/main/tokenizer.json) in `models/`, then run:

    ISCC.exe installer\canopy.iss    # Canopy-Setup-x.y.z.exe

`assets/make_icon.ps1` draws the icon again.

## Local data

Everything stays on your computer, in `%APPDATA%\Canopy`: the language (`lang.txt`), what the AI learned
and its verdicts (`model.json`), and the model if the app downloaded it itself.

## Licenses

- Canopy's code: MIT, see [LICENSE](LICENSE).
- The Qwen3 model is published by Alibaba under Apache 2.0. It is not part of this repository and is
  downloaded by the setup or the app.
