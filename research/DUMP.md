# Static IL2CPP dump: Kingdom Two Crowns

Target: buildid 27314101 (re-dumped 2026-12-11 with the same toolchain and command lines; first written for buildid 27257709), Unity 6000.3.8f1, IL2CPP x64, `global-metadata.dat` v39 (20.7 MB), `GameAssembly.dll` 225 MB.
Everything below lives in `dump/` (gitignored). The 27257709 dump is kept in `dump-27257709/` (gitignored, same layout); the RVAs quoted in research/*.md and in the examples below are from that build. `python -I research/tools/build_diff.py <old dump> <new dump> crates/kmp-loader/data/contract.txt` compares two dumps (docs/design/BUILD-DIFF-27314101.md). Re-dump order: Inspector, Cpp2IL diffable-cs, dll_il_recovery, isil, ilspycmd x3, then `pe_exports.py`, `build_index.py`, `usym_index.py`, `resolve.py --annotate` (about two minutes in all on this PC). `index/assembly_type_counts.tsv` was copied from the 27257709 dump: the diffable-cs file set differs only by renumbered compiler-generated names (same counts). Nothing in the game folder was changed, and the game was never started.
Image base 0x180000000, so **RVA = VA - 0x180000000**. RVAs are only good for this build. Mod code resolves things by name at runtime (TARGET.md).

## Result: a usable dump exists

| Path (under `dump/`) | What | Use it for |
|---|---|---|
| `ilspy-cs/<Assembly>/**.cs` | Game assemblies (Assembly-CSharp, Assembly-CSharp-firstpass, Haglet-Assembly-CSharp-02) as C#. One file per type, folders follow namespaces. Each method has `[Address(RVA, Offset, Length)]`, `[Token]`, `[CallerCount]` and `[Calls(Type, Member, ...)]` (a static call graph). Each field has `[FieldOffset]`. The bodies are IL recovered by Cpp2IL. | **Start here.** Find the type, read its fields and offsets, see what each method calls, and get its RVA. Bodies are rough: many `Cpp2ILHelpers.NoteDecompilerIssue("Method not found @...")` lines and fake `throw new NullReferenceException()`. Read them as hints, never as the real logic. |
| `cpp2il-diffable-cs/DiffableCs/<Assembly>/**.cs` | All 107 assemblies as tidy C# signatures with attributes and `//Field offset:` comments. No method RVAs. | Reading engine and library types (mscorlib, UnityEngine.*, Rewired, Steamworks.NET, PlayFab.Party, GalaxyCSharp, XGamingRuntime). |
| `cpp2il-isil-annotated/<Assembly>/<Type>.txt` | **The method bodies as they really are.** For every method in the 3 game assemblies: x64 disassembly plus Cpp2IL ISIL. Call targets and global addresses are tagged `; name` (see below). | Reading the actual logic of a method. Grep `^Method: .*Name(` in the type's file. Nested and compiler-generated types (coroutines `<X>d__N`, lambdas `<>c`) are in `<Type>_NestedType_<...>.txt`. |
| `cpp2il-isil/IsilDump/...` | The same without the tags. | Ignore it unless the tagger got something wrong. |
| `cpp2il-dll-il-recovery/*.dll` | Stub DLLs for all 107 assemblies with recovered IL and the same attributes. | Open in ILSpy/dnSpy. Also a reference set if we ever build C# interop. |
| `inspector/metadata.json` (215 MB) | Il2CppInspectorRedux address map: methodDefinitions (155,401), constructedGenericMethods (139,284), methodInvokers, stringLiterals (22,199), typeInfoPointers, methodInfoPointers, typeRefPointers, il2cpp apis, exports, fieldRvas. | Source for `index/`. |
| `inspector/cpp/appdata/il2cpp-types.h`, `il2cpp-functions.h`, `il2cpp-api-functions*.h` | C++ scaffolding: every managed type as a C struct (`Player__Fields`, ...), and every method as `DO_APP_FUNC(RVA, ret, Type_Method, (args))`. | Struct layouts for native code (Rust `#[repr(C)]` and the like). Check the il2cpp *runtime* structs (Il2CppClass and so on) yourself: Inspector reported "No exact match for IL2CPP APIs" and fell back to 6000.3.0b1 layouts. Managed field offsets come from metadata, so those are reliable. |
| `inspector/il2cpp.py` | IDA/Ghidra script that names functions and applies types. | If anyone loads the binary into Ghidra 11.3+ (PyGhidra) or IDA. |
| `index/methods.tsv` | `va rva kind group dotnet_signature c_signature` for all method defs, generic instances, invokers, il2cpp APIs and exports, sorted by VA. | `rg "Player\tVoid Start\(" dump/index/methods.tsv`, or reverse lookup by address. |
| `index/strings.tsv` | `va rva name string`: every C# string literal and the address of its global. | Find the code that uses a log or UI string: grep the string, take its VA, then grep that VA in `cpp2il-isil-annotated`. |
| `index/globals.tsv` | TypeInfo, MethodInfo and TypeRef pointer globals, field RVAs, g_CodeRegistration and so on. | Tags `lea rcx,[18CAC0960h]`-style operands. |
| `index/usym_funcs.tsv` | Parsed `il2cpp.usym`: one row per native function (157,476), giving RVA range, metadata method index, original C# source file, line range, the metadata name at that start address (if any), and the name of the metadata method with that index. | Naming functions that no other tool names (see below). |
| `index/assembly_type_counts.tsv` | Type counts for all 107 assemblies. | |
| `gameassembly_exports.txt` | All 371 PE exports of GameAssembly.dll with RVAs. | API surface for the runtime hook. |
| `*.log` | Tool logs. | |

### How to look up a method body (the recipe)
1. Find the type: `rg -l "class Player\b" dump/ilspy-cs/Assembly-CSharp`. Read its fields, offsets and `[Calls]` lists there.
2. Find the body: `rg -n "^Method: .*\bStart\(" dump/cpp2il-isil-annotated/Assembly-CSharp/Player.txt`. Read the Disassembly block, where the `; ...` tags name call targets and globals, and the ISIL block below it.
3. Resolve any address by hand: `python -I research/tools/resolve.py dump/index 0x181DB44F0` (VA or RVA). It checks, in order: exact method/API/export, then string-literal/TypeInfo/MethodInfo global, then the usym function that contains the address.
4. From a string to its code: `rg "Controller disconnected" dump/index/strings.tsv` gives VA 0x18CA7A370, then `rg -i "18CA7A370" dump/cpp2il-isil-annotated`.
5. Callers of a method: `rg "Member = \"get_IsP2Active\"" dump/ilspy-cs` (the `[Calls]` attributes), or grep its VA in `cpp2il-isil-annotated`.

### What the analysts must know
- **Calls that point "nowhere" are second copies of real methods, and usym names them.** Many direct calls go to functions that are in no method table, so Cpp2IL prints `Method not found @181DB44F0` and Inspector has no name. My hypothesis is that these are the out-of-line `_inline` bodies that Unity 6 IL2CPP emits for calls within the same assembly. `il2cpp.usym` covers them anyway, and its method index is the global metadata method-definition index. For Assembly-CSharp that index is the token row minus 1: `Player.Start` is token 0x06003371 and usym index 13168.
  - Verified on `Player.Start`: 0x181DB44F0 resolves to usym[13112] = `Player::set_actionState` (token 0x06003339), and 0x181B43750 to usym[13107] = `Player::get_mover` (0x06003334). Together with the named calls, Start's resolved call list matches its `[Calls]` attribute list: `get_hasCrown`, `Managers.get_IsP2Active`, `set_invulnerable`, the two event `add_`s, and `get_damageable`.
  - Tag format in the annotated ISIL: `; usym[<index>] File.cs:line = Type::Method`. 168k such tags are in the 3 game assemblies.
  - **Pitfall:** the first usym record of every function (its prologue) carries the *previous* method's index and line. `usym_funcs.tsv` uses the dominant index of the remaining records. Never name a function from its first usym record.
- Methods over roughly 32 KB were not analysed to ISIL. Their raw disassembly is still in the dump. The big ones that matter: `ProgramDirector+<_Run>d__30::MoveNext` (83 KB), `Farmer+<Behaviour>d__105::MoveNext`, `Worker+<Behaviour>d__116::MoveNext`, `Credits+<_Play>d__24::.ctor`, `Coatsink.Common.HagletDynamicSupportAssembly::GetServers`.
- Calls into `il2cpp_codegen_initialize_runtime_metadata` (0x181617A20) and calls to very low addresses (0x1800xxxxx, ICF-folded thunks) are runtime plumbing. Skip them.
- Rewired is obfuscated (names like `WQQXdRpKxuxvVSxFSbCeVQYKExKCA`). The game's own code is **not** obfuscated.
- The ILSpy and diffable-cs bodies are not the truth. Only the disassembly and ISIL are.

## Tools, versions, command lines

Where things ran from:
- Dumper runs started from the session scratchpad directory, so the tools' `Plugins` lookup did not pick up anything from the project. The exceptions are the first `--help`/`--list-*` calls of the pre-release Cpp2IL, which ran from the project root and loaded no plugins.
- The Cpp2IL source patch (a Python string replace) and `dotnet build` ran inside the clone in `tools-dl/cpp2il-src/Cpp2IL`. That is the clone we build, so it had to.
- Dumper runs, the ILSpy runs and the ISIL annotation went through `hearth run --`. The second (incremental) `dotnet build` and the index scripts ran directly, one at a time.
`G="C:/Program Files (x86)/Steam/steamapps/common/Kingdom Two Crowns"`, `D=C:/Users/4step/projects/kingdom-multiplayer/dump`.

1. **Il2CppInspectorRedux 2026.2** (LukeFZ, commit 6df17ad, release asset `Il2CppInspectorRedux.Legacy.CLI-win-x64.zip`, in `tools-dl/il2cppinspectorredux-legacy-2026.2/`). Its README lists support for "29/29.1/31/35/38/39/104/105/106/...". It loaded v39 fine and found CodeRegistration at 0x18A78C570 and MetadataRegistration at 0x18BE01BE0.
   - C# output (`types.cs`) **crashes**: NullReferenceException in `TypeInfo.GetAllTypeReferences` on a property. See the property bug below.
   - Worked: `Il2CppInspector.exe -i "$G/GameAssembly.dll" -m "$G/KingdomTwoCrowns_Data/il2cpp_data/Metadata/global-metadata.dat" --select-outputs -o $D/inspector/metadata.json -p $D/inspector/il2cpp.py -h $D/inspector/cpp`
   - The non-legacy `Il2CppInspectorRedux.CLI-win-x64.zip` (in `tools-dl/il2cppinspectorredux-2026.2/`) is a web-frontend build. It was not used.
2. **Cpp2IL 2022.1.0-pre-release.21** (SamboyCoding, 58fc404, release exe in `tools-dl/cpp2il-pre21/`). The release notes say "Added support for Il2Cpp metadata versions 35, 38, 39, 104, 105, and 106". It detected Unity 6000.3.8f1 and metadata v39, and mapped 171,559 method pointers. **diffable-cs crashed** on the same property bug.
3. **Cpp2IL development branch at e57e5d5 (2026-11-28), built locally with a 3-file patch** (`research/tools/cpp2il-e57e5d5-kingdom.patch`). Source and build are in `tools-dl/cpp2il-src/`. Exe: `tools-dl/cpp2il-src/Cpp2IL/Cpp2IL/bin/Release/net10.0/win-x64/Cpp2IL.exe` (needs the .NET 10 runtime). The patch:
   - `Il2CppPropertyDefinition.RawPropertyType` / `IsStatic`: return null/false when a property has **neither getter nor setter**, instead of dereferencing null. `PropertyAnalysisContext.DefaultPropertyType` falls back to `System.Object` in that case.
   - `IsilDumpOutputFormat`: optional env var `CPP2IL_ONLY_ASSEMBLIES=a,b,c` limits ISIL output to the listed assemblies.
   - Build: `dotnet build -c Release -f net10.0 -r win-x64` (in `Cpp2IL/`). `dotnet publish` fails on the trim setting, which is harmless.
   - Runs:
     - `Cpp2IL.exe --game-path "$G" --exe-name KingdomTwoCrowns --use-processor attributeanalyzer --output-as diffable-cs --output-to $D/cpp2il-diffable-cs`
     - `Cpp2IL.exe --game-path "$G" --exe-name KingdomTwoCrowns --use-processor attributeanalyzer,attributeinjector,callanalyzer --output-as dll_il_recovery --output-to $D/cpp2il-dll-il-recovery` ("100% of methods successfully decompiled (70674 / 70674)", which only means IL was emitted)
     - `CPP2IL_ONLY_ASSEMBLIES=Assembly-CSharp,Assembly-CSharp-firstpass,Haglet-Assembly-CSharp-02 Cpp2IL.exe --game-path "$G" --exe-name KingdomTwoCrowns --output-as isil --output-to $D/cpp2il-isil`
4. **ilspycmd 9.1.0.7988** (already installed globally): `ilspycmd --disable-updatecheck -p --nested-directories -r $D/cpp2il-dll-il-recovery -o $D/ilspy-cs/<A> $D/cpp2il-dll-il-recovery/<A>.dll` for the 3 game assemblies. ilspycmd 11.2 was also installed to `tools-dl/ilspycmd` but not used.
5. Own scripts in `research/tools/`, run with `python -I`:
   - `pe_exports.py` (PE export table)
   - `build_index.py` (metadata.json -> index/*.tsv)
   - `usym_index.py` (il2cpp.usym -> usym_funcs.tsv)
   - `resolve.py` (address lookup, plus `--annotate` to tag the ISIL dump)

**The property bug.** Both tools crash on properties that have no accessor methods in metadata. Kingdom Two Crowns has these in `Haglet-Assembly-CSharp-02` (types like `AndroidManager+<_InitiateSignIn>d__21_Server`). Cpp2IL issue #471, still open, reports exactly this game ("Kingdom Two Crowns 2.4.0 ... Unity 6000.0.61f1 ... metadata v31", hit through BepInEx 6.0.0-be.788). It is described as "the last thing between BepInEx and working interop assemblies for Unity 6 games". **Likely takeaway: stock BepInEx 6 IL2CPP (Il2CppInterop via Cpp2IL) fails on this game without a fix like ours.** The issue report is macOS and metadata v31, but the same crash reproduced here with Cpp2IL pre-release.21 on Windows and v39. That is another reason to build the runtime layer in-house against the exported C API.

## GameAssembly.dll exports: the il2cpp C API is fully exported, not obfuscated
- 371 exports in total, 241 of them `il2cpp_*` under their normal names. The rest are Unity/Mono helpers (`CloseNLSocket`, `CreateZStream`, `DllGetActivationFactory`, ...).
- All present: `il2cpp_domain_get` (RVA 0x1743A20), `il2cpp_domain_get_assemblies` (0x1743A40), `il2cpp_assembly_get_image`, `il2cpp_image_get_class_count`, `il2cpp_image_get_class`, `il2cpp_image_get_name`, `il2cpp_class_from_name` (0x1743120), `il2cpp_class_get_method_from_name` (0x1743310), `il2cpp_class_get_methods`, `il2cpp_class_get_fields`, `il2cpp_class_get_field_from_name`, `il2cpp_field_get_offset`, `il2cpp_field_static_get_value`, `il2cpp_class_get_properties`, `il2cpp_class_get_nested_types`, `il2cpp_class_get_parent`, `il2cpp_class_instance_size`, `il2cpp_class_for_each`, `il2cpp_method_get_name`, `il2cpp_method_get_class`, `il2cpp_method_get_token`, `il2cpp_method_get_param_count`, `il2cpp_runtime_invoke` (0x1744CF0), `il2cpp_runtime_class_init`, `il2cpp_runtime_object_init`, `il2cpp_object_new`, `il2cpp_object_get_class`, `il2cpp_object_unbox`, `il2cpp_value_box`, `il2cpp_array_new`, `il2cpp_string_new`, `il2cpp_gchandle_new`, `il2cpp_thread_attach` (0x1745500), `il2cpp_thread_detach`, `il2cpp_resolve_icall`, `il2cpp_add_internal_call`, `il2cpp_init`.
- There is no `il2cpp_method_get_pointer` export, but none exists in Unity's API either. In Inspector's `il2cpp-types.h`, `MethodInfo` starts with `methodPointer` (then `virtualMethodPointer`, `invoker_method`, `name`, `klass`, ...). That header fell back to 6000.3.0b1 runtime layouts, so confirm the offset at runtime: compare `methodPointer` of a resolved `MethodInfo*` against the known RVA (e.g. `Player.Start` = RVA 0x1DDAE10) before relying on it.
- So a native mod (Rust DLL through a proxy such as `version.dll`/`winhttp.dll`) can `GetProcAddress` the whole reflection and invoke API by name. No signature scanning is needed for discovery. Hooking a method means: resolve the `MethodInfo*` by name, read `methodPointer`, then detour it.

## Metadata: not encrypted or obfuscated
- Header bytes `AF 1B B1 FA 27 00 00 00`: magic 0xFAB11BAF, version 39.
- Both tools parsed it without any decryption step. Type, method and field names read as plain text (Player, Managers.get_IsP2Active, Kingdom, NetworkBigBoss...).
- Inspector reports the v39 index-size variant `TypeDefinitionIndex2_GenericContainerIndex2_TypeIndex4_ParameterIndex4`.
- Method counts, each measuring something different:
  - 155,401 named method-definition entries in Inspector's address map (every managed method that has a native body, keyed by address).
  - 139,284 constructed generic method instances.
  - 171,559 Il2CppMethodDefinitions that Cpp2IL mapped to pointers.
  - 70,674 methods Cpp2IL emitted IL bodies for in `dll_il_recovery`.

## il2cpp.usym: useful
`KingdomTwoCrowns_Data/il2cpp_data/il2cpp.usym` (66.6 MB) is Unity's IL2CPP line-mapping file, the one used for managed stack-trace line numbers. Format as observed (parser in `research/tools/usym_index.py`):
- Header: `'sym-'`, `u32 version=2`, `u32 lineCount=2,763,604`, then three string offsets: id `FB8817C074404C7A8D2234E1A260E8BB1`, os `Windows`, arch `x64`.
- Then `lineCount` records of `{u64 rva; u32 methodIndex; u32 fileStr; u32 line; i32 parent}` (24 bytes each, sorted by RVA). `0xFFFFFFFF` marks gaps.
- Then a NUL-separated string table with 2,610 source paths, e.g. `D:/AP_Rep/kingdom-two-crowns/kingdom/Assets/Scripts/Player.cs`.

What it gives us:
- (a) Every native instruction range maps to its original C# file and line, so code can be grouped by original source file.
- (b) A usym method index for every range, including the unnamed out-of-line inlined copies described above. That index names them.
- (c) The original project layout: `Assets/Scripts/...` and `Assets/Porting/{PS4,Switch,Apple}`, and package paths under `Library/PackageCache`.

It does not hold native symbol names or C# source text.

## Managed assemblies
The IL2CPP metadata holds 107 assemblies. `ScriptingAssemblies.json` lists 153 names, and the two lists overlap in 95.
- 58 JSON names are not in the metadata: 36 `UnityEngine.*Module`s, a few Unity package assemblies, DemiLib, DOTween50, XInputDotNetPure, XblPCSandbox, System.IO.Hashing and System.Runtime.CompilerServices.Unsafe. All of these were stripped or never compiled in.
- 12 metadata assemblies are not in the JSON: mscorlib, System, System.Core, System.Xml, System.Xml.Linq, System.Data, System.Drawing, System.Numerics, System.Runtime.Serialization, System.Configuration, Mono.Security, and `__Generated`. Counts for all 107 are in `dump/index/assembly_type_counts.tsv`. Type counts come from `cpp2il-diffable-cs`. "Files" is top-level types. "Decls" is a regex count of class/struct/enum/interface declarations including nested types, so treat it as approximate.

| Assembly | files | decls |
|---|---|---|
| Assembly-CSharp | 1595 | 3402 |
| mscorlib | 1432 | 1780 |
| UnityEngine.UIElementsModule | 851 | 1640 |
| Rewired_Core | 591 | 1362 |
| PlayFab | 1267 | 1292 |
| System | 907 | 1166 |
| UnityEngine.CoreModule | 699 | 965 |
| Rewired_Windows | 504 | 775 |
| Unity.RenderPipelines.Core.Runtime | 459 | 759 |
| XGamingRuntime | 469 | 579 |
| Newtonsoft.Json | 273 | 487 |
| com.rlabrecque.steamworks.net | 470 | 484 |
| GalaxyCSharp | 239 | 286 |
| Unity.Networking.Transport | 137 | 278 |
| Playfab.Party | 245 | 277 |
| Haglet-Assembly-CSharp-02 | 247 | 247 |
| Assembly-CSharp-firstpass | 17 | 27 |
| DOTween / DOTween43/46 / DOTweenPro, Unity.* (Burst, Collections, Mathematics, Timeline, TextMeshPro, Purchasing.*, Services.*, 2D.Animation), GDK-Tools, GdkUtilities, SonyPS4SavedGames, System.* | rest | |

**Game code namespaces (Assembly-CSharp):**
- Mostly the **global namespace** (1,248 top-level types), e.g. `Player`, `Managers`, `Kingdom`, `Game`, `ProgramDirector`, `Wallet`, `Steed`, `Farmer`, `Worker`, `Archer`.
- `Coatsink.Common` (119 types: Coatsink's porting and online framework, `Haglet*`, `SingletonMonoBehaviour<T>`, `Routine`, `ReflectionX`).
- `Online`, `Porting.GameCore`, `UI`, `Data`, `CycleData`, `Rewired.*` (the integration glue), `GooglePlayGames`, `nn.hid` (Switch), `Unity.IO`.
- **There is no `noio` namespace.**

**Networking and co-op identifiers to start from** (global namespace unless noted):
- Network layer: `NetworkBigBoss`, `NetworkPostbox`, `NetworkReader`/`NetworkWriter`, `NetworkMessageCodes`, `NetworkMessageParams`, `NetworkCompression`, `NetworkMonitor`, `NetworkSelfRegistration`, `NetworkSoftSimulator`, `NetworkingConnectType`, `NetworkingSearchMode`.
- Connections: `INetworkConnection`, `CustomNetworkConnection`, `SteamNetworkConnection`.
- RPC: `CRPCRouter`/`CRPCMessage`/`CRPCHeader`/`CRPCRoutedId`/`CRPCAutoRegister`, `IRPCable` (implemented by `Player`), `RpcStub`, `StaticRPCMessage`.
- Sync: `PositionSync`, `DirectionSync`, `ParentSync`, `AnimationSync`, `UnitSlotSyncer`, `WorldSyncMessage`, `DateTimeSyncMessage`, `ClientInfoMessage`, `CurrencyOnClientDisconnectHandling`.
- Split screen: `MultiplayerCameraState`, `SplitscreenPositionModifier`, `ISPlitscreenListener`.
- Platform: `PlayfabManager` (+ friends and party UI), `SteamManager`, `SteamPlatformManager`, `XboxSessionData`, `PS4SessionManager`.
- `Managers.get_IsP2Active`: the player-2 checks are a likely place where the game hardcodes 2 players.
- `Haglet-Assembly-CSharp-02` holds `<Type>+<Coroutine>d__N_Server` copies of game coroutines, which look like server/host-side variants of gameplay routines. Look at it closely for the online authority model.

## Fallback (not needed, recorded for completeness)
A static dump exists, so the runtime dumper below is not needed for analysis. It stays in reserve in case a future game update breaks both static tools. The plan:
1. A proxy DLL (`version.dll` or `winhttp.dll`) in the game folder loads our DLL.
2. Our DLL waits for `GameAssembly.dll` and `il2cpp_domain_get`.
3. It calls `il2cpp_thread_attach(domain)`.
4. It walks `il2cpp_domain_get_assemblies` -> `il2cpp_assembly_get_image` -> `il2cpp_image_get_class_count`/`il2cpp_image_get_class` -> `il2cpp_class_get_fields`/`il2cpp_field_get_offset`/`il2cpp_class_get_methods`/`MethodInfo->methodPointer`, plus nested types and properties.
5. It writes the same tables (type, field+offset, method+RVA).

All of those APIs are exported, as shown above. This mechanism is the same one the mod itself will use to resolve names at runtime.
