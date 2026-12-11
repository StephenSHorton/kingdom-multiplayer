# STATUS (resume point for any fresh session)

Read research/RESEARCH.md and memory note kingdom-multiplayer-project first.

## Decisions (Stephen, 2026-12-11)
- N players, as many as it holds (configurable cap, set from soak). Difficulty scales with player count (host-side knobs, config, conservative default).
- Online only, no split screen. Lose when ANY crown lost (reuse game's challenge rule path). ALL players aboard to sail. Only one player (host) gets dog + special steed; P3+ get default mounts.
- Hybrid architecture (RESEARCH.md option C): game replication kept, Rust version.dll loader + own transport/session/router under UNetRouter.
- Public release eventually: pitt-style AI disclosure, no game code in repo, overlap checker. Do NOT push / create GitHub repo until Stephen says.
- In-house: own detours + il2cpp bindings (no retour/BepInEx deps).

## Rules for agents
- cargo ONLY via `tools/build.ps1` (global mutex, 4 jobs, low priority).
- Game launches ONLY via the rig (tools/rig) holding the rig lock; muted, windowed small, isolated saves; kill by PID after.
- Real saves backed up at ~/Backups/k2c-saves-2026-12-11 (LocalLow/noio + Steam userdata 701160). Never write to real save slots; Steam Auto-Cloud syncs LocalLow/noio/KingdomTwoCrowns/Release.
- If GameAssembly.dll hash changes from buildid 27257709, STOP and report.

## Milestones
- [ ] M1 loader: loads in real game, MethodInfo layout verified, one hook fires, contract check passes
- [ ] M2 rig: localhost command channel, multi-instance launcher, save isolation, cloud/achievement stubs in test mode, per-instance RAM measured
- [ ] M3 vanilla 2P over our transport (loopback) + traffic capture
- [ ] M4 third peer: per-peer catch-up flags + playerTwo swap spike
- [ ] M5 relay + puppet monarchs, N players
- [ ] M6 rules: any-crown loss, all-aboard boat, dog/steed host only, difficulty scaling
- [ ] M7 Steam lobby + ISteamNetworkingMessages transport + isolation handshake
- [ ] M8 fake-client soak -> player cap; installer/uninstaller; docs/README disclosure; overlap checker; release zip (not published)
