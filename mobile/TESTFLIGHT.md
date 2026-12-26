# TestFlight texts

What testers and Apple's review read, to paste into App Store Connect. Check it against the build before each upload.

| Export with | Who can test |
|---|---|
| `ios/ExportOptions.plist` (the default) | Members of the team only. Such a build can never be given to others. |
| `ios/ExportOptions-external.plist` | Invited testers from outside too, after Apple's beta review. |

The commit that a build is made from must be public before anybody outside gets it: see "Giving it out" in `README.md`.

## What the app is (Beta App Description)

> Free Realms Revival is an unofficial, non-commercial fan project. It lets you play the 2009 online game Free Realms,
> whose servers closed in 2014, on an iPhone or iPad. You play alone in a world of your own that runs on your device.
> Your own world needs no account. There is no advertising and nothing to buy: every coin in it is play money.
>
> It is independent of Daybreak Game Company and Sony. Free Realms and its trademarks belong to their owners. The app has
> none of the original game's files in it, only nine pictures that this project recorded in the running game. It shows
> them while it downloads the files from a server that the fan community runs, and from the releases of this project and
> of the project it builds on, on GitHub.
>
> Before you start: the download is 3.52 GB, over Wi-Fi. It needs 5.64 GB of free space and takes 5.33 GB of it.

## What to test

> This is an early test version. Your world can get lost, so do not grow too fond of it.
>
> 1. Press Download and stay on Wi-Fi. If it stops, open the app again: it goes on where it was.
> 2. Press New world, make a character, choose a name (not your real one) and enter the world.
> 3. Left thumb: walk. Drag on the right side: look around. Two fingers there: closer or farther away. The round buttons
>    do what is possible where you stand, such as TALK.
> 4. Follow the quest at the top right. In a fight, keep tapping the weapon or hold it; who stands still is knocked out.
> 5. Close the app in the middle and open it again. You should be where you were.
>
> Please tell us about: crashes, a hot device or a fast draining battery, a stuttering picture, text you cannot read,
> a quest that does not go on, a place you cannot leave. Say which iPhone or iPad you have.
>
> Known gaps:
> - An iPhone shows the game in landscape only.
> - Some games and group activities say "This game is not on the phone yet".
> - Menu, World, "Continue from my PC" needs a version of the PC launcher that is not out yet.
> - Many games open only with the right job or level.
> - Most of it was only tried in simulators, so a real device may be slow, get hot or run out of memory.

## Reporting a problem

> Take a screenshot in the app, tap Done and choose Share Beta Feedback, or open TestFlight, choose Free Realms and Send
> Beta Feedback. Apple gets it, and so does everybody who works on this app in App Store Connect. It is not public.
> After a crash, TestFlight offers to send a report.

The form in this repository (Issues, "Report a problem") also works, but everything there is public for good. Nobody
should put a name, an age or an address into it.

## Notes for Apple's review

> No sign-in is needed: the player's own world has no accounts. Only a world that another
> person hosts asks for an account name.
>
> 1. Use Wi-Fi and a device with 6 GB of free space.
> 2. Open the app and press Download (3.52 GB). It contains the original game's art, sound, text, maps and its Flash
>    minigames. The minigames' scripts run inside an interpreter built into the app. What the app downloads is a
>    fixed set of files, each checked against a checksum. A player may instead choose a folder with their own copy of
>    the game, which is not checked that way. No native code in it is run.
> 3. Press New world. Pick a look, press Next, then Surprise me for a name, and Enter the world.
> 4. Walk with the left thumb and press TALK next to somebody. The world runs on the device itself.
>
> Camera: only for "Continue from my PC", to read a code. It is not needed, and no picture is kept.
> Local network: only to copy a world from the player's own PC, or to visit a world that somebody hosts there.
> "Play with others" is optional. It first asks for the month and year of birth, stays closed under 16, and then needs the
> details of a world that a friend hosts. The first time, the app reads a key out of a part of the old Windows program,
> 2.5 MB; that part is not kept and never runs. There is no public chat in the player's own world.
> Buying with coins or "Station Cash" is part of the old game and uses play money only. The app has no purchases.

To fill in by hand in App Store Connect, never here: the contact's name, phone number and email, the feedback email and
the address of the privacy page.
