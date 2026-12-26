# The Android app

A small Java shell around the Rust client. No Gradle and no libraries.

| Java | What it is | Rust side |
|---|---|---|
| `GameActivity` | the only screen: the game's view, fingers, the line to write in, and the screens over the game | |
| `Game`, `Native` | the thread the client lives on, and the calls into it | `app/src/android.rs` |
| `DownloadView`, `Words` | the download's screen, and what it says | |
| `Fetch`, `Web`, `FetchService` | the download, its HTTPS, and what keeps it alive when the app is left | `fetch/src/android.rs` |
| `WorldView`, `Scanner` | the first screen, the world's way to and from a PC, earlier worlds; the camera | `app/src/transfer.rs` |
| `SaveService` | what keeps the app until the world is saved and sealed for the backup | `app/src/backup.rs` |
| `Tilt` | how the phone is held, for races steered that way | `app/src/input.rs` |
| `Focus` | the game among the phone's other sounds | `sound/src/output.rs` |

**No real device has run it.** On 24 December 2026 an emulator ran the download, the game with a race, a battle, a house and a
Flash game, and the backup with all its cases. So did the transfer from a PC, with a test program as
the PC. The sound and reading a code with the camera were not tried there.

- Android 10 or later, arm64, Vulkan 1.1. Both landscape directions, full screen; buttons and texts keep clear of notches.
  Tablets, foldables and split screens give the game a new size or density while it runs.
- Leaving the screen saves the world; `SaveService` keeps the app alive until that is done, without holding up the screen. Coming back gives the client a new window.
- Back closes the screen on top; in the world it puts the app in the background.
- **Game files**: the downloaded ones, else those the player copied into `Android/data/<app id>/files` with a computer.
  Without either, or with files of an older version, the download is offered.
- **Download**: on networks that cost nothing, unless the player agrees to mobile data. Each connection is bound to the
  network that was looked at. It goes on when the app is left, with a service (`dataSync`), for which Android demands a
  notification. The app does not ask to show it, so from Android 13 on it is only in the list of active apps. After six
  hours a day (Android 15) or when the app is swiped away it stops, and goes on when the player comes back.
- **The world's way to a PC** starts on the first screen or in the game's menu under "World". The camera is asked for only
  when the player presses "Use the camera"; the code can always be typed or pasted. The camera's picture stays in memory.
- **Sound**: the game never stops another app's music. Its own is silent then and its effects go on. A call silences all.
  Pulled headphones are noticed by looking at the devices twice a second, and when the stream breaks off.
- **A sudden end** costs up to five seconds of walking. The server in the app writes everything else at the moment it
  happens. From Android 14 on the phone does not say that its memory runs short, so the app looks every five seconds.
  While memory is short it lets go of what it can load again, once a minute, and the view stays shorter.
- **Backup**: Android's own backup and its move to a new phone take the folder `files/backup` and nothing else: no game
  files, no keys. The game writes one sealed copy of the world there when it starts, when the player leaves it and when
  it stops (`app/src/backup.rs`, the same as on an iPhone). So it does not matter whether the game runs when Android
  makes its backup, which ends the app: Android's own copier takes the files as they are. A phone that finds a sealed
  world and none of its own asks whether to continue it, and makes keys of its own. That this is another phone is told by
  Android's number for the app on this phone (`ANDROID_ID`), which stays on the phone. Earlier worlds are too many for
  the cloud's 25 MB, as are sealed worlds that could not be read, so from Android 12 on both go along only when a phone is moved directly to a new one.

Permissions: `INTERNET` (Android wants it for every socket, the solo server inside the app included),
`ACCESS_NETWORK_STATE`, `FOREGROUND_SERVICE`, `FOREGROUND_SERVICE_DATA_SYNC`, `WAKE_LOCK`, and `CAMERA`, the only one that a
player is asked for.

## Build it

You need a JDK (17 or later), the Android SDK with `build-tools` and `platforms;android-36`, the NDK (r28 or later),
Python 3.11 or later, and Rust with the target `aarch64-linux-android`.

```sh
ANDROID_HOME=<sdk> ANDROID_NDK_HOME=<ndk> python mobile/android/build.py
```

It prints the path of `FreeRealms-debug.apk`. The head of the script lists its settings. The scripts and staff commands
for tests are not in it. `--release` makes `FreeRealms-unsigned.apk`, which nobody can debug, for the real key.
The screen "Licences" names the commit that the app was built from. Before one goes out: `mobile/README.md`, "Giving it out".

The script stops when the NDK is too old, when the library would not fit phones with 16 KB pages, or when it names a folder
of this computer. After a change to `Cargo.lock`, `python3 packaging/licenses.py phone` writes the list that the game shows
under "Licences".

## Try it

```sh
adb install -r FreeRealms-debug.apk
adb shell am start -n org.freerealmsrevival.client.dev/org.freerealmsrevival.client.GameActivity
adb logcat -s FreeRealms AndroidRuntime
```

Then download the files, or copy them and press "I have the files", "Look for them":

```sh
adb push client server /sdcard/Android/data/org.freerealmsrevival.client.dev/files/
```

Start the app once before the copy, so the folder is the app's own.

**The download from this computer.** `build.py --test-download` makes an app for tests that reads `test-sources` (see
`fetch/src/net.rs`) in its download folder. The files must still match the plan and the release's signature.

```sh
adb reverse tcp:8000 tcp:8000
adb shell "run-as org.freerealmsrevival.client.dev sh -c 'mkdir -p no_backup/game; echo host http://127.0.0.1:8000 > no_backup/game/test-sources'"
```

The server answers `/chunks/...`, `/releases/<tag>/...` and `/upstream/<tag>/...`. Start the app again after a change.

**Graphics that claim too much**, such as an emulator's: a debug build started with `--ez no_bc true` after the activity's
name decodes the textures itself. The app must not run yet (`adb shell am force-stop <app id>`).

**The backup**: `adb shell bmgr backupnow <app id>`, then uninstall, install and look for the world. On an emulator without
an account choose the local transport first: `adb shell bmgr transport com.android.localtransport/.LocalTransport`.

To check first on a real device: the world starts (sockets, file locks), the save is there after a swipe out of the recent
apps, the picture comes back after Home and after the screen was locked, the text line and the keyboard, memory with
decoded textures (most Android phones have no BC support; see `mobile/README.md`), and speed on Mali and Adreno.

## What is missing

- **A folder of the player's choice.** Android's folder picker gives documents, not paths, and the client opens paths. The
  files would have to be copied in. A cable works; many file managers cannot open `Android/data`.
- **A change of the system's look before Android 15.** When the system switches a resource overlay (its theme or colours, or
  the test overlay of a camera cut-out), Android builds the screen anew and the player is back at the characters. Nothing is
  lost. From Android 15 on, `assetsPaths` in the manifest's `configChanges` avoids it; older versions do not know the word.
- **Room.** Only space that is free now counts. Android could make more by clearing other apps' caches (`allocateBytes`). An
  update copies the files that stay the same, so for a while it needs their size once more.
- **Endless headers** of a hostile host are not cut off here, as they are on iOS. The hosts are fixed and HTTPS only.
- **Music of another app** that starts or ends while the game shows is noticed when it starts, but its end only after the game
  was left and opened again.
- **Local network.** Android 17 is to ask for a permission (`ACCESS_LOCAL_NETWORK`) once the app targets it.
- **A store** wants a reason for the `dataSync` service, an app bundle, a real key, and the final app id and icon.
