# Native release archive

Created 2026-11-29T13:07:53+01:00 (Europe/Amsterdam). Baseline 8b8ebf95b.
The preview packager recursively copies local build caches. The executable
cannot locate sibling resources when launched outside the archive.
Package tracked resource files from the working tree, exclude development
artifacts, and support the existing flat archive layout in resource discovery.
A blacklist alone would allow the next cache to leak. Pin the root Cargo
dependency resolution. Test with an untracked cache, repeated packaging,
checksum verification and execution from an unrelated directory. Record
the Ubuntu build separately before accepting a stable candidate. Preserve
the installed share directory and explicit environment override.

The fixture archive is repeatable and excludes its untracked Cargo target.
Both relocatability tests passed with BRIEV_HOME unset. On the development
host the extracted 11 MiB archive (352 entries) compiled hello and the
kiosk parser from an external project directory and a fresh cache.
Candidate CI builds twice and compares archives. Its consumer job starts
in an Ubuntu 24.04 container without checking out the repository.
