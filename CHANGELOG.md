# Changelog

## [0.4.0](https://github.com/reisraff/supreme/compare/v0.3.0...v0.4.0) (2026-12-11)


### Features

* add Linux desktop entry, icon, and install script ([#19](https://github.com/reisraff/supreme/issues/19)) ([58dbf4a](https://github.com/reisraff/supreme/commit/58dbf4a5b9cc221e8b1d31f2c045a03b1061e33a))

## [0.3.0](https://github.com/reisraff/supreme/compare/v0.2.0...v0.3.0) (2026-12-11)


### Features

* add Help → About with the version and release name ([b505c21](https://github.com/reisraff/supreme/commit/b505c21765983e42cf8e663e1e7a1fcf95c4cdc2))
* lay out JSON one value per line when formatting ([db2299a](https://github.com/reisraff/supreme/commit/db2299a3de0be22dd8923fea80727cacdaa1f5a9))

## [0.2.0](https://github.com/reisraff/supreme/compare/v0.1.0...v0.2.0) (2026-12-11)


### Features

* add Format File and Format Selection ([#15](https://github.com/reisraff/supreme/issues/15)) ([1ea86df](https://github.com/reisraff/supreme/commit/1ea86df534ab94f78d5040d8f225b818ebc55ae7))

## [0.1.0](https://github.com/reisraff/supreme/compare/v0.1.0-beta.7...v0.1.0) (2026-12-10)


### Features

* draw bold text in the editor and terminals ([3d2824c](https://github.com/reisraff/supreme/commit/3d2824c4e9f9b590b1cdc2628ab338a2cd2a268c))
* fall back to system fonts for Chinese, Japanese, Korean and emoji ([3d2824c](https://github.com/reisraff/supreme/commit/3d2824c4e9f9b590b1cdc2628ab338a2cd2a268c))
* open files over 1 MB read-only, with Edit Anyway ([3d2824c](https://github.com/reisraff/supreme/commit/3d2824c4e9f9b590b1cdc2628ab338a2cd2a268c))
* open Windows-1252 and UTF-16 files and keep their encoding ([3d2824c](https://github.com/reisraff/supreme/commit/3d2824c4e9f9b590b1cdc2628ab338a2cd2a268c))
* protect files and finish the 0.1.0 essentials ([#13](https://github.com/reisraff/supreme/issues/13)) ([3d2824c](https://github.com/reisraff/supreme/commit/3d2824c4e9f9b590b1cdc2628ab338a2cd2a268c))
* recover unsaved tabs after a crash ([3d2824c](https://github.com/reisraff/supreme/commit/3d2824c4e9f9b590b1cdc2628ab338a2cd2a268c))
* reopen the open files, cursors and folders after a restart ([3d2824c](https://github.com/reisraff/supreme/commit/3d2824c4e9f9b590b1cdc2628ab338a2cd2a268c))
* replace in folder with a preview, search unsaved tabs, and add Save All ([3d2824c](https://github.com/reisraff/supreme/commit/3d2824c4e9f9b590b1cdc2628ab338a2cd2a268c))
* use the system file dialogs for Open File, Add Folder and Save As ([3d2824c](https://github.com/reisraff/supreme/commit/3d2824c4e9f9b590b1cdc2628ab338a2cd2a268c))
* write a crash log and report it on the next start ([3d2824c](https://github.com/reisraff/supreme/commit/3d2824c4e9f9b590b1cdc2628ab338a2cd2a268c))


### Bug Fixes

* keep CRLF line endings on save ([3d2824c](https://github.com/reisraff/supreme/commit/3d2824c4e9f9b590b1cdc2628ab338a2cd2a268c))
* notice files changed by other programs, reloading clean tabs and asking before overwriting ([3d2824c](https://github.com/reisraff/supreme/commit/3d2824c4e9f9b590b1cdc2628ab338a2cd2a268c))
* save through a temporary file and a rename, so a crash or a full disk never leaves a half-written file ([3d2824c](https://github.com/reisraff/supreme/commit/3d2824c4e9f9b590b1cdc2628ab338a2cd2a268c))
* send sidebar deletes to the Recycle Bin or Trash ([3d2824c](https://github.com/reisraff/supreme/commit/3d2824c4e9f9b590b1cdc2628ab338a2cd2a268c))

## [0.1.0-beta.7](https://github.com/reisraff/supreme/compare/v0.1.0-beta.6...v0.1.0-beta.7) (2026-12-10)


### Builds and CI

* attach plain binaries and SHA256SUMS to releases ([#10](https://github.com/reisraff/supreme/issues/10)) ([a340408](https://github.com/reisraff/supreme/commit/a3404089b86bc7077a0e570955b7248f097f9ea1))
* publish full releases and list ci/docs changes ([#11](https://github.com/reisraff/supreme/issues/11)) ([a820206](https://github.com/reisraff/supreme/commit/a8202061fbb8716f47f3aaf8bf032de8764c595c))

## [0.1.0-beta.6](https://github.com/reisraff/supreme/compare/v0.1.0-beta.5...v0.1.0-beta.6) (2026-12-10)


### Features

* add macOS support including installation script and launcher updates ([0ab09bf](https://github.com/reisraff/supreme/commit/0ab09bfb3ba3253d93e6214b02ed23d208333036))
* improve IME text input support ([0d1c20d](https://github.com/reisraff/supreme/commit/0d1c20d882643e4c37c673a3615a410ccc040b70))


### Bug Fixes

* force dark theme preference to prevent unwanted light mode styling on macOS ([073cc12](https://github.com/reisraff/supreme/commit/073cc124b1f6dcb6824da5bbed9caa93b45c8e35))
