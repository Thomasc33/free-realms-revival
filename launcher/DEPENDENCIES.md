# W86 dependency inventory

These are direct dependencies, pinned in `Cargo.toml`. They are not a complete
transitive licence audit. The full `Cargo.lock` now resolves offline and the
Windows GUI builds (W86b, 2026-10-16).

| Dependency | Version | Declared licence | Reason |
|---|---|---|---|
| eframe (includes egui) | 0.33.3 | MIT OR Apache-2.0 | Native window, widgets, focus, OpenGL renderer, accessibility |
| gilrs | 0.11.0 | MIT OR Apache-2.0 | Requested controller API; XInput backend on Windows |
| image | 0.25.9 | MIT OR Apache-2.0 | Decode PNG artwork and JPEG scenery frames; save renderer screenshots |
| log | 0.4.34 | MIT OR Apache-2.0 | Opt-in eframe/glutin/winit diagnostics; already present transitively, no additional package resolved |
| serde | 1.0.229 | MIT OR Apache-2.0 | Reuse the existing controller layout schema |
| serde_json | 1.0.151 | MIT OR Apache-2.0 | Read existing `scripts/launcher/gamepad.json` |

`vendor/glutin` is glutin 0.32.3 (Apache-2.0) as published on crates.io, used through `[patch.crates-io]`, with
one addition in `src/api/wgl/context.rs`: when the OpenGL 3.3 core context that eframe asks for is refused, and the
launcher runs in Wine, it takes a plain context instead. Wine on macOS always refuses the first one, and eframe has
no setting for it. In Windows the code path is the same as before.

eframe/gilrs/image metadata: [eframe](https://docs.rs/crate/eframe/0.33.3),
[gilrs](https://docs.rs/crate/gilrs/0.11.0),
[image](https://docs.rs/crate/image/0.25.9).
serde/serde_json licences were also read from the private registry's cached
Cargo.toml files. This workspace already uses the serde/serde_json family; these
exact versions are present in its private Cargo cache.

## macOS and Linux (2026-12-23)

None of these is in the Windows builds, which keep WinHTTP and CNG.

| Dependency | Version | Declared licence | Reason |
|---|---|---|---|
| ureq | 2.12 | MIT OR Apache-2.0 | HTTPS downloads. Brings rustls (Apache-2.0 OR ISC OR MIT), ring (Apache-2.0 AND ISC) and webpki-roots (CDLA-Permissive-2.0): Mozilla's certificates, not the system's |
| sha2, md-5 | 0.10 | MIT OR Apache-2.0 | Hashes that CNG makes in Windows |
| libc | 0.2 | MIT OR Apache-2.0 | umask, user id, computer name and kind, opening files without following links |
| objc2, objc2-app-kit (macOS only) | 0.6, 0.3 | MIT; Zlib OR Apache-2.0 OR MIT | The room between menu bar and Dock (`platform::window_room`); already in the lockfile through eframe |

On Linux eframe also gets its x11 and wayland features, and gilrs needs the system's libudev.

The client-preparation core uses std and one documented Kernel32 function.
W100 adds authentication below; there is no regex
crate, HTTP client crate in Windows, async runtime, Python runtime or game-content dependency.

## The world on the phone (2026-12-23)

| Dependency | Version | Declared licence | Reason |
|---|---|---|---|
| playcount (`../playcount`, ours) | 0.1.0 | AGPL-3.0-or-later | When a player who said yes is counted, and with which file (`docs/Player-Count.md`). Has no dependency |
| savesync (`../savesync`, ours) | 0.1.0 | AGPL-3.0-or-later | The player's own world on their other device. Brings snow (Apache-2.0 OR MIT) for the connection, chacha20poly1305 (Apache-2.0 OR MIT), argon2 (MIT OR Apache-2.0), sha2 |
| qrcode, by kennytm | 0.15.0 | MIT OR Apache-2.0 | The code that the phone reads. Without its default features it has no dependency of its own; the launcher draws the squares itself |

All new packages in `Cargo.lock` (macOS graph) allow MIT, Apache-2.0 or BSD-3-Clause.
`fiat-crypto` (MIT OR Apache-2.0 OR BSD-1-Clause, read in the published 0.3.0 package) is only named there:
curve25519-dalek uses it with a build setting that we do not set, so no build of ours contains it.

## Game sandbox (2026-12-21)

`windows-sys` 0.61.2 (MIT OR Apache-2.0) is a direct, Windows-only dependency of
`src/sandbox.rs`: raw declarations of the token, job, permission and process calls,
about sixty items that are unsafe to write out by hand. It was already locked
through eframe, so no package was added.

## W121 patching (2026-10-16)

No Cargo dependency added or updated; Cargo.toml/Cargo.lock are unchanged.
`getrandom` remains locked at 0.2.17. The HTTP-client crate allowance was not
needed: installed Windows WinHTTP handles HTTPS, certificate validation and
range GETs; Windows CNG (Bcrypt.dll) supplies streaming SHA-256. These are native
OS APIs, not vendored or redistributed libraries. The pinned llvm-mingw target
already supplies `libwinhttp.a` and `libbcrypt.a` import libraries. No dlltool,
hand-written TLS/crypto, external downloader or new tool installation is used.

Primary API references: [WinHTTP option flags](https://learn.microsoft.com/en-us/windows/win32/winhttp/option-flags),
[WinHttpSendRequest](https://learn.microsoft.com/en-us/windows/win32/api/winhttp/nf-winhttp-winhttpsendrequest),
[BCryptCreateHash](https://learn.microsoft.com/en-us/windows/win32/api/bcrypt/nf-bcrypt-bcryptcreatehash).
Local ABI declarations/constants were checked against the installed pinned
llvm-mingw `include/winhttp.h` and actual local-server integration tests.
W121 introduces a Windows-only patch module, consistent with this launcher's
existing Windows build target. (Since 2026-12-23 macOS and Linux have `src/patch/portable.rs`.)

Before distribution, retain the full lockfile; collect the licences
of the actual Windows dependency closure and bundled default fonts (their font
licences also apply). The existing banner is compiled in from the repository;
this inventory does not assign a new licence to the art. Exact package size is
unmeasured for release. W86b's debug EXE is 119,785,472 bytes (not a release-size
estimate). It retains Glow: no WGPU dependency or toolkit licence change.

The Windows recipe statically links the llvm-mingw unwind runtime rather than
requiring a sidecar `libunwind.dll`. Its unpacked `LICENSE.TXT` identifies Apache
2.0 with LLVM exceptions; retain applicable toolchain/runtime notices when
packaging. A complete runtime/font/transitive distribution audit remains open.

## Server from GitHub Releases (2026-10-26)

No Cargo dependency added or updated; Cargo.toml/Cargo.lock are unchanged. The release
download reuses the W121 WinHTTP adapter, which already speaks HTTPS with Windows
certificate validation (TLS 1.2 minimum). It was checked against the live
`api.github.com` and the `github.com` release redirect to GitHub's CDN
(`cargo test --lib -- --ignored live_github`), so a vendored TLS stack (for example
`ureq` with `rustls`, which would add a TLS stack, a crypto provider and their transitive
crates to a security-sensitive binary) buys nothing here. Two WinHTTP behaviours were
extended in `src/patch.rs`: it follows at most three redirects, only for release URLs and
only to GitHub's own hosts, and it accepts a chunked (no Content-Length) response for
small bounded reads, because GitHub's API answers that way. File downloads still require an
exact Content-Length. WinHTTP is opened without proxy support, as before.

## W86c bundled fonts and art (2026-10-16)

No crate was added or updated. Fonts are compiled in; nothing is fetched at
runtime. Display titles and glossy button captions use **Lilita One Regular**
by Juan Montoreano, unmodified. Body text keeps egui's Ubuntu Light; addresses
use Hack. The two existing emoji fallbacks remain in egui's default definitions.

| Font / asset | Licence / provenance | Included notice |
|---|---|---|
| `assets/fonts/LilitaOne-Regular.ttf` (28,092 bytes) | SIL Open Font License 1.1; Copyright 2011 Juan Montoreano, reserved font name Lilita | `assets/fonts/LilitaOne-OFL.txt` |
| Ubuntu Light (bundled by epaint_default_fonts 0.33.3) | Ubuntu Font Licence 1.0 | `assets/fonts/UFL.txt` |
| Hack Regular (bundled by epaint_default_fonts 0.33.3) | MIT (Source Foundry), Bitstream Vera licence; DejaVu contributions public domain | `assets/fonts/Hack-Regular.txt` |
| Noto Emoji Regular (bundled by epaint_default_fonts 0.33.3) | SIL Open Font License 1.1 | `assets/fonts/OFL.txt` |
| emoji-icon-font (bundled by epaint_default_fonts 0.33.3) | MIT; Copyright 2014 John Slegers | `assets/fonts/emoji-icon-font-mit-license.txt` |
| Launcher W98 controls and panels | Imagegen PNGs in `assets/ui/`, with source hashes and slice boxes in `assets/ui/README.md`; no third-party image input or copied promotional art | `assets/ui/README.md` |
| Existing `../docs/images/banner.png` | Existing project generated art, unchanged; generation brief: `lab/runs/banner/prompt-v6.md`. No separate redistribution grant was found in the repository. This task does not assign rights to game marks/characters. | Inherited art packaging/licensing question for the lead |

Lilita One was read from the primary [Google Fonts directory](https://github.com/google/fonts/tree/main/ofl/lilitaone)
using the connected GitHub reader (shell network access was unavailable).
Content-addressed Git blobs pin the actual downloaded files:

- Font: `fdec368cbd478e437f0476a538c3868723aed296`, SHA-256 `f5b641c45c69d772ee4eda687bc9fda411d5cad6b0b45371491da4580cbc8d59`.
- Licence: `055594f2f330e835940070f2d5944a2331c7c299`, SHA-256 `255d5debbb80eb2ea762644311f266a279e8778f00156655a516e2b7781a63e1`.

The other four notices were copied without modification from the private cache's
`epaint_default_fonts-0.33.3/fonts/` directory, matching the locked renderer.
The font notices are complete for the five fonts compiled into this launcher;
the earlier full transitive/runtime distribution audit remains a separate
packaging gate.

## W100 key-pair authentication (2026-10-16)

Only the four explicitly approved direct dependencies were added. Licence fields
were read from their exact cached registry `Cargo.toml` files, not inferred.

| Dependency | Locked version | Declared licence | Reason |
|---|---|---|---|
| ed25519-dalek | 2.2.0 | BSD-3-Clause | Vetted Ed25519 signing; exactly the server's `std`, `fast`, no-default-features declaration |
| getrandom | 0.2.17 | MIT OR Apache-2.0 | OS CSPRNG for per-profile seeds; remains on 0.2 for gnullvm compatibility |
| subtle | 2.6.1 | BSD-3-Clause | Fixed-width server identity comparison before key loading/signing |
| zeroize | 1.9.1 | Apache-2.0 OR MIT | Wipe seed/reply buffers and the existing SessionToken on drop |

`cargo tree --edges features --invert ed25519-dalek` confirms that `std` enables
`alloc`, which enables dalek's `zeroize` feature in this locked graph. Its signing
key therefore also wipes its seed on drop. No dependency version was changed in
the pre-existing lock graph; additions are the approved crypto closure only.

Private Windows directories/files use documented Advapi32/Kernel32 APIs with
protected OWNER RIGHTS DACLs attached at creation. Existing ACLs are verified,
never silently broadened or rewritten. No extra Windows crate is needed.
`tests/auth_canary.py` is development-only and does not add a launcher runtime.
Scoped gates, limitations and lead handoff are recorded in `tests/W100.md`.

## W98 generated launcher art (2026-10-16)

No crate was added or updated for the image skin. The forest backdrop and icon
sheet were reused from the approved first art attempt. The raised component
sheet and orange vines were generated with the built-in imagegen tool, using
`lab/runs/launcher-art/mockup-a.png`, `sheet-a.png`,
`docs/images/banner.png` and `ref-fr-ui-kit.png` as visual references. No
real-game promotional art was cut out or bundled. The generated source images,
SHA-256 hashes, sampled magenta keys, exact slice boxes and vine root points
are recorded in `assets/ui/README.md` and `assets/ui/slices.json`.

The art direction and vine treatment are reconstructed from the project owner's remembered
launcher traits and marked (R) in the rendering source; they are not recovered
client UI code. Total bundled `assets/ui/*.png` size is reported by the W98
launcher review record. Existing `docs/images/banner.png` remains unchanged and
keeps its prior licensing status above.
