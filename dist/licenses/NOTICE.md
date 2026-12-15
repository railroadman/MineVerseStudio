# Third-party software in MineVerse Studio

MineVerse Studio does not contain the code of the programs below in its own executable (`fvc.exe`).
It starts or loads them from the folders next to it. They keep their own licences.
Ship this folder (`licenses/`) with every distribution.

| Component | Where | Licence | Text |
|---|---|---|---|
| FFmpeg (`ffmpeg`, `ffprobe`, `ffplay`) | `ffmpeg/` | LGPL 2.1+ (LGPL build) or GPL 3 (GPL build, e.g. gyan.dev "essentials") | `LGPL-2.1.txt` / `GPL-3.0-ffmpeg.txt` |
| libvlc / libvlccore (VideoLAN) | `vlc/` | LGPL 2.1+ | `LGPL-2.1.txt` |
| VLC plugins (`vlc/plugins/`) | `vlc/plugins/` | mostly LGPL 2.1+, some GPL 2+ | `GPL-2.0-vlc.txt` |
| Rust crates linked into `fvc.exe` | built in | MIT, Apache-2.0, BSD, Zlib, Unicode-3.0 and similar | `rust-crates.txt` |

## Source code (required by LGPL / GPL)

- FFmpeg source for the exact build shipped: https://ffmpeg.org/download.html (the build's own page, e.g.
  https://www.gyan.dev/ffmpeg/builds/ or https://github.com/BtbN/FFmpeg-Builds, links the matching source).
- VLC / libvlc source: https://www.videolan.org/vlc/ , https://download.videolan.org/pub/videolan/vlc/
- Rust crates: https://crates.io (versions in `Cargo.lock`).
- On request the distributor of this package provides the sources of the shipped FFmpeg and VLC builds
  for at least three years after the release.

## Rules to keep the distribution compliant

1. FFmpeg and libvlc are separate files that the user can replace (dynamic loading / separate process). Keep it so:
   never link them statically into `fvc.exe`, never patch them without publishing the patch.
2. Prefer an **LGPL** FFmpeg build (no `--enable-gpl`, no `--enable-nonfree`). Check with `ffmpeg -version`:
   the configuration line must not contain `--enable-gpl` / `--enable-nonfree`. A GPL build may be shipped
   as a separate program, but then the GPL text and the source offer above are mandatory.
3. Ship only `libvlc.dll`, `libvlccore.dll` and `plugins\`. Do not ship `vlc.exe`, skins or VLC branding.
   Plugins under GPL are loaded into the same process as `fvc.exe`; if every plugin must be LGPL, build or pick a
   VLC with only LGPL plugins, otherwise get legal advice.
4. Do not claim endorsement by FFmpeg, VideoLAN or other authors. "VLC" and the cone logo are trademarks of VideoLAN.
5. Patent-encumbered codecs (H.264, H.265, AAC...) can need patent licences in some countries when distributed
   commercially; this is outside the copyright licences above.
6. `rust-crates.txt` lists crates without a licence file separately; their licence is the one named in `Cargo.toml`
   (MIT / Apache-2.0 texts are included in the same file). Regenerate after dependency changes:
   `python dist/gen_licenses.py`.

This file is a practical checklist, not legal advice.
