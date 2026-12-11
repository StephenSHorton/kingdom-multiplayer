# Morning report: kingdom-multiplayer 0.1.0 release candidate (2026-12-11)

## The short version

- Release 0.1.0 is built and **installed in your game folder**. Nothing is published or pushed.
  - Zip: `dist/kingdom-multiplayer-0.1.0.zip`. Its `version.dll` sha256 is `07a13d28...106e0f`, the same file the final live runs used.
- On one PC, with 5 game copies over the mod's own transport, these all worked: joining (one player joined late, mid-game), distinct skins and steeds, recruiting and building from player 4, waves scaled to the player count, and a leave and rejoin.
- Losing a crown ended the game on every copy:
  - In the 5-copy run, three crowns (the host's among them) were lost naturally at night.
  - In a separate 3-copy run, only player 3 lost a crown while the host and player 2 kept theirs. That crown was taken by the test command, not by enemies in play.
- **The final check found a bug that would have broken the release for real players, and I fixed it.**
  - Outside the test rig, the mod's per-frame co-op work never ran. Every earlier proof ran with a test profile, which forces that work on, so none of them could catch it.
  - On top of that, co-op was off by default (`coop_hooks = false`), and your `kmp.toml` has no such line. So the mod as installed before this pass could not host anyone at all.
  - Now the per-frame work runs whenever co-op is on, and co-op is on by default. This fix has unit tests, but a normal (non-rig) launch has **not run live**, because no agent may launch against your real save.
- **The one test only you can do:** a real join between two Steam accounts on two PCs. The steps are below.

## What you need to do

1. **Your config needs nothing.** Your `%LOCALAPPDATA%\kingdom-multiplayer\kmp.toml` is untouched. Co-op is now on by default when the file has no `coop_hooks` line.
   - To keep the game fully vanilla for a session, add `coop_hooks = false` or `enabled = false`.
2. **First normal launch** (just start the game through Steam). Then check `%LOCALAPPDATA%\kingdom-multiplayer\logs\kmp.log` for:
   - `contract check: 239/239 ok` (or `N/N ok` with nothing required missing);
   - `coop seam: 11 hooks installed (pass-through until host/join)`;
   - `coop pump: 3 main-thread hooks (co-op work runs every frame; pass-through until host/join)` (3 with your `tick_methods` line; any number above 0 is fine);
   - `steam: NetworkBigBoss.NetworkProtocolVersion 9 -> 1263337737`.

   Solo play should behave exactly like vanilla. The only change is that vanilla players can no longer join you online.
3. **Real Steam test with a friend.** The full steps are in `docs/TESTING.md`, "Real Steam test (two accounts, two PCs)". The friend installs the same zip with `Install.bat`. In short:
   1. Host a campaign through the game's online co-op menu.
   2. Invite the friend; the friend accepts.
   3. Both walk, pay and drop coins.
   4. The friend leaves and rejoins. Your session must survive.
   5. Try a vanilla friend: they must be refused.
   6. Set `max_players = 2` and check that a third player gets "game is full".

   Send me both PCs' `kmp.log` and `Player.log` (`%USERPROFILE%\AppData\LocalLow\noio\KingdomTwoCrowns\Player.log`).
4. **Publishing decisions** (nothing was published):
   - where to publish (GitHub release, Nexus, Thunderstore);
   - whether to make the repo public, and under which name;
   - whether to wait for the island-travel fix and the two-PC test before a public release. I recommend waiting for both.

   The README already has the AI disclosure, the "unofficial" notice and the "don't promote in official Kingdom spaces" request.

## What works (evidence)

### Run 1: 5 instances over the UDP backend (run-1797018857)

Setup: loader `07a13d28`, max_players 6, fresh campaigns. Logs are in `%LOCALAPPDATA%/kingdom-multiplayer/final-rc/runs/`.

**Joins**
- The host started and 3 players joined in turn, each loading the world in 8-9 s.
- Every copy showed every player with a different skin (models 1-4). Each player had their own steed object (host type 8, the others type 9).

**Movement**
- After all four moved, every copy agreed on every position within 0.04.

**Recruit and build from player 4 (slot 3)**
- Player 4 picked up the 12 camp coins.
- Player 4 dropped a coin next to beggars: beggars went 8 to 7 and peasants 0 to 1 on all copies, and player 4's wallet went 12 to 11 on all copies.
- Player 4 paid at the campfire: the castle appeared at x -8 on every copy, and the wallet went 11 to 8 everywhere.

**Late joiner**
- Player 5 joined after the castle existed. They loaded the world in 9.2 s, picked their skin and saw the castle, the 2 peasants and the 6 beggars, the same as everyone else.

**Leave and rejoin**
- Player 3 left. The host removed that monarch and freed its slot, and the other copies dropped it.
- Player 3 started a new game and rejoined while two others were moving. They got the same slot again, and every copy agreed on all 5 positions.
- The id table on the host was clean: only 800/801, 810/811 and 820/821.

**Waves scaled to the player count**
- The natural night-1 waves were built for 4 players at 1.5x: 3 trolls per side instead of vanilla's 2.
- For the same debug wave, `wavecalc` gave 20 enemies at 2 players, 32 at 4 and 35 at 5.

**Any crown lost means game over for everyone**
- On night 1, trolls took the crowns of players 1, 2 and 5. Players 3 and 4 still had theirs, so vanilla would have played on (vanilla count 1, ours 0).
- The game itself never told its clients. 5.0 s later the mod's backup message reached all 4 clients within 1 ms, and each ran the game's own game-over. Player 5 (the late joiner) showed "No Crown, No King" on screen.
- This is the first live run of the 5-second backup; the earlier proof used 45 s.

**Clean counters**
- Host: dispatch exceptions 0, invariant fires 0, route fallbacks 0, id-window violations 0, kmp violations 0, send errors 0, "already in pool" 0.
- Every kmp.log had 0 ERRORs and 0 panics. The host's only WARN was the expected one from the lose backup.

**Isolation:** 0 save-tree changes, registry restored, audio peak 0.0000, no game process left.

### Run 3: 3 instances, only player 3 loses a crown (run-1797020268)

**Crown dropped:** player 3's crown was dropped on the ground (`crownloss drop`). The game kept running, which is correct, because a dropped crown can still be picked up again.

**Crown stolen:** an enemy then took that crown (`crownloss steal`, a test command that forces the steal). The host and player 2 still wore their crowns, so vanilla's count was 2 and ours was 0.
- The game sent its own game-over message this time. The mod's message went to both clients in the same frame, and the clients ignored the duplicate.
- Both clients reached game over within 3 ms.
- Player 3's screen shows "No Crown, No King" with the two crowned monarchs still standing.
- Not proven: enemies taking only a player 3+ crown in normal play, without the test command.

**Isolation:** clean.

### Run 2: 2 instances, Steam lobby flow (run-1797019434)

**Idle before hosting**
- In a solo campaign on both copies, no session existed, and every Steam-flow and P2P hook had 0 calls.
- The only change from vanilla was the protocol version, 9 to 1263337737.

**Hosting**
- `steamhost` created a real friends-only lobby with cap 4 and every tag, and the game pointed at the mod's own stand-in lobby id.

**Join through the lobby gates**
- The game's own handshake logged "Client joined with correct game protocol version: 1263337737".
- Both copies agreed on positions.

**Client leave, then rejoin into the same host session.** This was never run before.
- After the leave, the host kept its lobby and its session (`inLobby`, `lobbyHost`, online host).
- The rejoin went through the same lobby (protocol line logged twice, panel showed `rcs1  2/4`).
- Steam sent no P2P-failure callback this time, so the M7 guard for that case is still unexercised.

**Isolation:** clean.

### Release
- `tools/release.ps1` passed everything:
  - build;
  - game-code overlap check: 0 shared;
  - contract check;
  - unit tests: workspace green, kmp-loader 61;
  - installer tests: 35/35.
- `tools/install.ps1` put the release in your game folder: it replaced our previous test build and wrote an install record, with no backup needed.

## Not verified

1. A real two-account Steam join, Steam transport packets, invites through the overlay, a vanilla friend being refused, and a real "game is full" refusal. Only you can run these (step 3 above).
2. A normal launch with no test profile, meaning the pump fix running live. It is covered by code and unit tests only.
3. Sailing to the next island with 3 or more players. Every boat test so far sailed forever, including a 2-player baseline, which points at how the test boat was made. The world re-sync broadcast for players 3+ on arrival is not built.
4. The dog going only to the host: this campaign had no dog spawn. The rule is unit-tested only.
5. Finishing a castle upgrade paid by player 3+. Payment into the upgrade was not conclusive this run, because the upgrade was not offered yet.
6. Player 3+ swapping steeds at a stable, and player 3+ on special steeds.
7. Gameplay with more than 6 players: 7 to 12 players were tested joining and walking only.
8. The M7 P2P-failure guard, a host leaving and re-hosting on this build, and the protocol-mismatch refusal.

## Open issues, ranked

1. **Island travel for 3+ players:** not built or proven (item 3 above). It is the biggest gameplay gap before a public release.
2. **Two-PC Steam test:** not done (item 1 above).
3. **Steam leave cleanup:** when a client leaves through the Steam flow, its stand-in monarchs wait for the scene change instead of being removed at once.
4. **"No object with that ID" lines** (ids 934/935, 1-3 per client). The game catches them and nothing visible breaks, but the cause is not fixed.
5. **Errors that come from the test tools, not real play:**
   - an `UpdatePayState` NRE when the test driver holds pay through a castle build;
   - `Boss.SendLevelChange` and Crusher "pool not found" errors when the test spawns a debug wave early;
   - a `CommonCoreHost` NRE when hosting through the rig's shortcut instead of the menu.
6. **Status panel:** with nobody else in the lobby, the panel line reads `--  1/4`.
7. **Difficulty:** 5 idle players lost on night 1 to 1.5x waves, but nobody defended, so this says nothing about whether the scaling is fair. It needs a real play session.

## Commits (master, not pushed)
- `4a8c660`:
  - the co-op pump runs in normal launches;
  - `coop_hooks` on and `tick_hooks` off by default;
  - the steed-ride slot is reset even if the game throws inside `Ride`.
- `ced35c0`: README for 0.1.0 (host/join, config table, known limitations, troubleshooting, uninstall).
- A STATUS commit containing this report, then a follow-up with run 3 and doc fixes.

## Install state
- Game folder `version.dll` = `07a13d288000d30dea44a291ccc593a89da9fca911563702f426fc428c106e0f` (release 0.1.0), with the record in `kingdom-multiplayer.install.json`.
- To remove it, run `Uninstall.bat` from the zip, or delete `version.dll`.
- Your `kmp.toml` is unchanged (sha `2dd3bc78...`).
- No game copies are running.
