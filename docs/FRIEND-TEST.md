# Kingdom Two Crowns multiplayer mod: joining a test session

Thanks for helping test this. Stephen's mod lets more than two people play Kingdom Two Crowns
online together. This is the first test across two real PCs and two Steam accounts, so
something may break. That's what we're looking for, and it's fine.

It takes about 30–45 minutes.

> **For Stephen, before the session:** do step 3 on your own PC first. If your `kmp.log` doesn't have the `coop pump` line, stop: the session won't work.

## What you need

- Kingdom Two Crowns on Steam, fully updated. No beta branch: in Steam, right-click the game,
  then Properties > Betas, and it should say "None".
- To be **Steam friends with Stephen**. The lobby is friends-only.
- To be in voice chat with Stephen while you test, so you can say what you see.

## 1. Back up your saves (1 minute)

The mod doesn't touch your saves, but this is a test build, so keep a copy anyway.

1. Press **Win + R**, paste `%USERPROFILE%\AppData\LocalLow\noio`, and press Enter.
2. Copy the `KingdomTwoCrowns` folder you see there to your Desktop.

## 2. Build and install the mod

1. Install **Git for Windows** (git-scm.com) and **Rust** (rustup.rs: run `rustup-init.exe` and
   take the default). If rustup asks to install the Visual Studio C++ build tools, say yes.
2. Open a **new** PowerShell window and run:

   ```
   git clone https://github.com/StephenSHorton/kingdom-multiplayer
   cd kingdom-multiplayer
   git checkout 68977e8
   powershell -NoProfile -ExecutionPolicy Bypass -File tools\build.ps1 build --release -p kmp-loader
   ```

   It should end with `Finished release`. `68977e8` (0.1.0 plus the join, client-stall and exit-crash fixes) works with the host's 0.1.0. Newer
   work on master may not connect to it.
3. Close Kingdom Two Crowns, then double-click **`Install.bat`** in the `kingdom-multiplayer`
   folder.
   - If Windows says "Windows protected your PC", click **More info**, then **Run anyway**.
   - If your antivirus complains about `version.dll`, that's the mod file. Allow it, or stop and
     tell Stephen.
4. The window should end with a green line:
   `kingdom-multiplayer 0.1.0 installed. Start the game through Steam as usual.`
   - If it says something else, such as "another mod owns version.dll" or "game is running",
     take a screenshot, send it to Stephen and stop here.

## 3. Check the mod loads (2 minutes)

1. Start Kingdom Two Crowns **through Steam**, the normal way.
2. Wait for the main menu, then quit the game.
3. Press **Win + R**, paste `%LOCALAPPDATA%\kingdom-multiplayer\logs`, and press Enter.
4. Open `kmp.log` with Notepad and check that it has these lines (Ctrl+F helps):
   - `contract check: 239/239 ok`
   - `build gate: OK`
   - `coop pump: ` followed by a number above 0 and `main-thread hooks`
   - `NetworkProtocolVersion 9 -> 1263337993` (0.2.0; 0.1.0 showed 1263337737)

   If any of them is missing, send Stephen that `kmp.log` before going on.

## 4. The test

Start the game through Steam and stay on the **main menu**. Stephen hosts and invites you.

Accepting an invite from the main menu hasn't been tested yet. If nothing happens after you accept, start a new campaign, then accept the invite again (or use Join Game from the friends list).

| # | What you do | What should happen | Tell Stephen |
|---|---|---|---|
| 1 | Accept Stephen's Steam invite. It pops up bottom-right, or open the Steam overlay with **Shift+Tab**. If no invite arrives, open your Steam friends list, right-click Stephen, then **Join Game**. | The game loads Stephen's kingdom ("catching up"), then lets you pick a look (skin). | How long loading took, and anything odd. |
| 2 | Pick a skin and play normally. | You see your monarch and Stephen's. Both of you move smoothly on both screens. | Does Stephen move smoothly on your screen? Any jumping or teleporting? |
| 3 | Pick up coins and drop some by beggars or a build spot. | Recruits and builds you pay for show up for both of you, and your coin count looks right. | Anything that appears for one of you and not the other. |
| 4 | Open the pause menu. | A co-op line with Stephen's name and a player count, for example `Stephen  2/8`. | Exactly what it says, or that there's no such line. |
| 5 | Leave the game through the pause menu (back to the main menu). | You leave cleanly. **Stephen's game must keep running**, with no "connection failed" for him. Your monarch may stay standing on Stephen's screen; that's a known issue. | Did leaving go cleanly? |
| 6 | Stephen sends a new invite. Accept it and join again. | You're back in the same kingdom. | Did the rejoin work? |
| 7 | Keep playing together for 10–15 minutes, through at least one night if you can. | Normal play. | Any freeze, error message, crash, or desync (things in different places on each screen). |

If the game crashes or freezes at any point, **don't start it again yet**. Go straight to
step 6 below, "Send the logs", first. The game's own log is overwritten the next time it starts.

## 5. Extra test: a game without the mod (optional, 5 minutes)

This checks that the mod keeps out players who don't have it. Do it only if Stephen asks.

1. Quit the game.
2. Press **Win + R**, paste `%LOCALAPPDATA%\kingdom-multiplayer\kmp.toml`, and press Enter.
   Open it with Notepad.
3. Find the line `coop_hooks = true` and change it to `coop_hooks = false`. Save.
4. Start the game through Steam and accept Stephen's invite.
5. **Expected:** you get stuck in the lobby. After about 20 seconds the game shows its own
   "connection failed" message. Stephen's game keeps running.
6. Quit, change the line back to `coop_hooks = true` and save.

## 6. Send the logs

Quit the game first. Then send Stephen these two files, for example on Discord:

1. `kmp.log`. Open it with Win + R and `%LOCALAPPDATA%\kingdom-multiplayer\logs`.
2. `Player.log`. Open it with Win + R and `%USERPROFILE%\AppData\LocalLow\noio\KingdomTwoCrowns`.
   If there's also a `Player-prev.log`, send that too.

The logs contain your Steam ID and Windows user name. Send them only to Stephen.

## 7. Remove the mod

1. Close the game.
2. Double-click **`Uninstall.bat`** in the `kingdom-multiplayer` folder.

Your game is back to normal. If you ever want to remove it by hand, delete `version.dll` from
the game folder: in Steam, right-click Kingdom Two Crowns, then Manage > Browse local files.

If anything in your own campaign looks wrong after testing, put back the
`KingdomTwoCrowns` folder you backed up in step 1.
