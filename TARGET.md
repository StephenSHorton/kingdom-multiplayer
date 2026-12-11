# Target build
Kingdom Two Crowns, Steam app 701160, **buildid 27314101** (game version 2.5.3, BuildInfo revision 25987; Steam update applied 2026-12-11, files dated Dec 11; re-pinned 2026-12-11).
Unity 6000.3.8f1 IL2CPP, global-metadata.dat version 39. Plugins: Steamworks.NET, GOG Galaxy, Xbox GDK + PlayFab Party (PartyWin32.dll), Rewired.
Resolve everything by name at runtime; never hardcode RVAs.
4ab99cf565637f1064fd63eb387028311583bfed9a78db4398068d7aa62f2c71 *C:/Program Files (x86)/Steam/steamapps/common/Kingdom Two Crowns/GameAssembly.dll
2646c3c081ca5c0ad8189262cf8c4f92f8cc3ac60f178fa69b7b009d849c42f2 *C:/Program Files (x86)/Steam/steamapps/common/Kingdom Two Crowns/KingdomTwoCrowns_Data/il2cpp_data/Metadata/global-metadata.dat

Static dump of this build: `dump/` (gitignored, research/DUMP.md). What changed from the previous pin: docs/design/BUILD-DIFF-27314101.md.

Every build the loader and the test rig accept is listed in `crates/kmp-loader/data/known_builds.txt` (one `build` line per build, plus `rva` layout self-check lines). Pinning a new build = a new dump, `tools/check_contract.py` clean, then add its lines there and update this file.

## History
- buildid 27257709 (game 2.5.2, BuildInfo revision 25953; files dated Dec 9, checked 2026-12-10). Pinned for M1-M6.
  GameAssembly.dll f627e8278c5f4d2a7cab4c3da50fc5a44d916b98fa591772368dcc7ac4a4b20f
  global-metadata.dat 3bf875a9766dc842a8796c9836bbd845d552b9def4eaf52f93259bc93a8da375
  Its dump is kept in `dump-27257709/` (gitignored); RVAs quoted in research/*.md are for this build.
