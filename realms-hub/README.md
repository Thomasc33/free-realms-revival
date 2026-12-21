# Realms Hub

Personal additions on top of [Free Realms Expanded](https://github.com/FadedSociety/free-realms-expanded), based on v0.1.52. Same licence as the rest of the repository (AGPL-3.0-or-later).

- `RealmsHub.cs`: the desktop menu that opens the three fan launchers. The launchers are not included; the menu expects them in `expanded\`, `evergrove\` and `osfr\` beside it.
- `free-cash-patch\`: turns the shop's add-funds and card screens into 5,000 free Station Cash on a local realm. Needs Python, and an account with the admin role. It edits the copy of `ScriptsBase.bin` already installed on the PC and keeps a backup; no game file is included.
- `housing-fix\`: installs or undoes the server build that brings players in inside a lot's build area. The code change is in `prototype/osfr-tools/src/housing_service.rs`. The built server is not included. Put a release build beside the script as `osfr-gateway.fixed.exe` and set `$fixed` in `housing-fix.ps1` to its SHA-256.

Status: the housing tests pass and the patched server starts. Neither patch has been confirmed in the running game yet.

Never commit game files, saves, or realm keys here.
