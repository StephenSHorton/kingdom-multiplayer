# Kingdom Two Crowns: how the existing online co-op works

Target: Steam buildid 27257709 (Unity 6000.3.8f1, IL2CPP, metadata v39). All RVAs are for this build only (RVA = VA - 0x180000000). The mod must resolve everything by name at runtime.

Sources: `dump/ilspy-cs` (signatures, `[Calls]`, offsets), `dump/cpp2il-isil-annotated` (the real method bodies), and `research/tools/resolve.py` (usym names for the calls Cpp2IL could not name).

Tags:
- **CONFIRMED**: read in the ISIL or disassembly of the method named.
- **INFERRED**: taken from names, signatures, or serialized data that cannot be seen statically.

## Verdict

The existing co-op is **hybrid state sync, not lockstep**:

- **The host owns the world.** The host simulates the whole world: AI, spawning, economy, time and weather. It sends events and state to the client as RPCs (CRPC) and as pool spawn and despawn messages.
- **Each peer owns its own monarch.** The client simulates its own monarch (`playerTwo`) from local input, and streams that monarch's position to the host through `PositionSync`.
- **The client asks, the host decides.** World-changing actions taken by the client, such as paying, go to the host, which can refuse them.
- **Input tunnelling is limited to controlled units.** Raw input is sent to the host only while the client is driving a unit through `IUnitControllable`.
- **No deterministic simulation and no seed sync.** No code in the network path calls `Random.InitState` (CONFIRMED by grep over the Assembly-CSharp ISIL). Late join copies the host's save data instead of replaying from a seed.

The whole stack assumes **exactly one remote peer**. "Two players" is hardcoded at the lobby, transport, router, ID-space, player-slot and gameplay layers (see "Two-player hardcodes" below).

| Claim | Status | Evidence |
|---|---|---|
| World simulation is gated on `NetworkBigBoss.HasWorldAuth` | CONFIRMED | `get_HasWorldAuth` (0x1D0F100) is called from 345 Assembly-CSharp types, e.g. `Kingdom` (23 calls), `Archer` (19), `Worker`, `Troll`, `Pool` (`FastSpawn`/`Despawn`), `Director`, `World`. |
| Host stops simulating P2's monarch | CONFIRMED (host receive side only; the client's send side of P2's `PositionSync` is INFERRED) | `NetworkBigBoss.Server_OnClientConnected` (0x1D0D750) gets `Managers.kingdom.playerTwo` and calls `PositionSync.SetLocalSyncState(false, true)` on it, then sets `playerTwo.hasLocalAuthority = false`. |
| Client simulates its own monarch from local input | CONFIRMED | In `Player.IControllable.ReceiveInput` (0x1DCD4B0), when `TunnelInput` is false, it calls `UpdateActionState` and `UpdatePayState` locally and never checks `HasWorldAuth`. |
| Raw input crosses the network only while a unit is controlled | CONFIRMED | Same method: when `TunnelInput` is true, the host (`HasWorldAuth`) feeds `_inputChannel` (`IUnitControllable`) directly. The client calls `SendInputViaTunnel` (0x1DD6F50), which packs an `InputTunnelMask` into a short and calls `SendInput` (0x1DD71F0), a CRPC. The host decodes it in `RecvInput` (0x1DD4AD0) and drives `_inputChannel`. |
| The host validates client payments | CONFIRMED | `Payable.RecvPay` (0x1D796E0) reads int, int, short, byte, checks `HasWorldAuth`, and can log "Denying client (player {0}) payment for {1}" and reply with a deny CRPC. `Payable.SendTransactionStarted` (0x1D7B780) writes the player id into `ByteBuffer` and calls `CallMethodRemotely`. |
| `TunnelInput` naming note | CONFIRMED with a caveat | `Player.get_TunnelInput` (0x1DE20E0 in methods.tsv) returns `this._tunnel` (+0x1C0). `ReceiveInput` calls 0x181DB43B0, which usym also maps to `get_TunnelInput` (Player.cs:254). The two addresses differ, probably because of identical-code folding or a second getter copy. The branch structure holds either way. |
| No fixed-rate snapshot tick | CONFIRMED | Sync is event-driven RPCs plus `PositionSync`'s change-gated sends. Rates are listed under "Tick rate" below. |

## 1. Networking backends

| Backend | In this Steam build | Evidence |
|---|---|---|
| **Steamworks.NET, old `ISteamNetworking` P2P** (`SendP2PPacket`/`ReadP2PPacket`) plus `ISteamMatchmaking` lobbies | **Live: the only online transport on the Steam lobby path.** | CONFIRMED. `SteamNetworkConnection` (implements `INetworkConnection`) calls `SteamNetworking.IsP2PPacketAvailable`, `ReadP2PPacket` (512000-byte buffer), `SendP2PPacket(target, bytes, len, 2 /*k_EP2PSendReliable*/, channel)` and `CloseP2PSessionWithUser`. **No `SteamNetworkingSockets` or `SteamNetworkingMessages` calls exist** anywhere in the game ISIL. |
| **Unity Transport** (`Unity.Networking.Transport`, `NetworkDriver`, UDP) | Present, behind IP connect. | CONFIRMED that it exists: `CustomNetworkConnection` (the second and only other `INetworkConnection`) wraps `NetworkDriver.Create/Bind/Listen/Accept/Connect`. `UNetRouter.FIXED_UNET_PORT = 37200`. `UNetRouter.StartHostingCore` (0x1D56510) creates it as host and `UNetRouter.ConnectToIP` (0x1D4C570) as client. INFERRED: it is a dev, LAN or console path. Steam hosting goes `OnLobbyCreated` -> `CommonCoreHost` (0x1D4C3C0), which sets `isHost` and calls `Server_OnStart` without making a `CustomNetworkConnection`. `StartHostingCore` has `[CallerCount(Count = 0)]` and no ISIL call site, so it is reached only indirectly (delegate or `Haglet`) or not at all. |
| **PlayFab Party** (`Playfab.Party` assembly, `PartyWin32.dll`) | **Stubbed out for transport.** | CONFIRMED. `UNetRouter.ConnectToPlayFabConnectionRoutine` (`<...>d__88.MoveNext`) is an empty coroutine (`yield return null`, then done). Only `UNetRouter+StartHostingXbox` (the GDK/Xbox path, which logs "Failed to initialize PlayFabNetworkConnection and acquire networkId.") references it. No game type calls into `PartyCSharpSDK`. PlayFab itself is used for accounts, cloud saves, friends and analytics (`PlayfabManager`: `LoginWithSteam`, `PlayFabDataAPI.*`, `GetFriendsList`, `ExecuteCloudScript`). |
| **GOG Galaxy** (`GalaxyCSharp`) | No networking. | CONFIRMED. The game ISIL makes zero calls to `GalaxyInstance`/`IMatchmaking`/`INetworking`. `GogManager` holds only DLC checks and purchase. |
| **Nintendo Pia** | Compiled out. | CONFIRMED. `NetworkBigBoss.get_IsPiaSupported` returns constant false. `ChangeToPia`/`CallChangeToPia` remain. `NetworkMessageCodes.PIA_LEAVING_NOTIFY = 21` is a leftover. |
| Photon, Mirror, Netcode for GameObjects, UNET HLAPI | Not used. | CONFIRMED by absence. No such assemblies are among the 107 in the metadata. Despite the names `UNetRouter` and `IsUNetActive`, this is custom code, not Unity UNET. |

`NetworkBigBoss.NetworkingBackends` = {Default, Steam, PlayFab}, and the field `NetworkingBackend` picks one. INFERRED: on Steam it is Steam or Default; the value is a serialized prefab field.

## 2. Architecture (layers)

```
SteamPlatformManager (lobbies, invites, P2P session accept)
        |
NetworkBigBoss (singleton MonoBehaviour: lifecycle, Server_/Client_ callbacks, HasWorldAuth/IsOnline/IsClientPresent)
        |-- NetworkPostbox (object registry + CRPC dispatch, net IDs, catch-up capture)
        |-- StaticPostbox (global "static" RPCs keyed by short code 1003..1153)
        |
UNetRouter (one per game: host/client state, handshake, catch-up, heartbeat, message send/recv per code)
        |
INetworkConnection: SteamNetworkConnection | CustomNetworkConnection
        |
NetworkWriter/NetworkReader (Unity.Collections DataStreamWriter/Reader)
```

- `NetworkBigBoss` (CONFIRMED fields): `_postbox`, `_unetRouter`, `_activeNetRouter`, `p1Model`, `p2Model` (`PlayerModel`), `_clientCampaignStub`, `_clientGlobalStub`, `allowedMultiplayerPlatforms` (`List<RuntimePlatform>`), `NetworkProtocolVersion` (static; `.cctor` sets it to **9**, CONFIRMED).
- `UNetRouter` state (CONFIRMED fields): `isHost`, `host_hasClientConnected` (+0x21), `host_hasClientCaughtUp`, `isClient`, `client_hasCaughtUp`, **a single `INetworkConnection connection`** (`[FieldOffset]` 0x30), `catchupRoutine`, `worldSyncRoutine`, `recWorldSync`, plus heartbeat fields.
- The `Haglet-Assembly-CSharp-02` `*_Server` types (e.g. `UNetRouter+<SendLeaveNowAndDisconnect>d__34_Server`) are **not network servers**. They implement `HagletDynamicSupport.IServer` and belong to Coatsink's coroutine framework (CONFIRMED from the type signature).

## 3. Session, lobby and connect flow (Steam)

**Host**
1. `UNetRouter+<_StartHosting>d__76` calls `SteamPlatformManager.CreateLobby()` (0x1FF8AF0). **CONFIRMED: it calls `SteamMatchmaking.CreateLobby(1 /*k_ELobbyTypeFriendsOnly*/, 2 /*cMaxMembers*/)`** (`mov edx,2` right before `call SteamMatchmaking::CreateLobby`).
2. `OnLobbyCreated` (0x1FFAE00) sets `lobbyHost`, `inLobby` and `activeLobbyID`, then calls `UNetRouter.CommonCoreHost` (`isHost = true`, `NetworkBigBoss.Server_OnStart` -> `NetworkPostbox.AlterAuthState(true)`). On failure it calls `UNetRouter.SteamCreateLobbyFailed`.
3. Invites: `SteamPlatformManager.InviteUser` (0x1FF9EF0) and `DisplayFriendsOverlay`, plus the Steam callbacks `OnLobbyInvited`, `OnLobbyInviteAccepted` (`GameLobbyJoinRequested_t`) and `JoinLobbyFromBoot` (command-line `+connect_lobby`, INFERRED).

**Client**
1. `JoinLobby` (0x1FFA1C0) -> `OnLobbyEntered` (0x1FFB2A0). CONFIRMED: it calls `SteamMatchmaking.GetLobbyOwner(activeLobbyID)`, then `NetworkBigBoss.RegisterPendingConnection(...)`, then `Game.JoinRemoteGame` if `Game.AcceptsMultiplayerInvites`.
2. `UNetRouter.InitiateP2PConnection` (0x1D4D610) -> `RunP2PConnection` (0x1D53280). CONFIRMED: it writes the single byte `STEAM_CONNECT (20)` with `SendP2PPacket(owner, ..., 2)`, polls `IsP2PPacketAvailable`/`ReadP2PPacket` for the reply, checks `GetP2PSessionState`, then calls `ConnectToUnetServerForSteam(owner)` (0x1D4C930). That method creates `SteamNetworkConnection`, calls `SetTargetID(host, isHost=false)`, sets `isClient`, and calls `Client_OnStart` (`AlterAuthState(false)`).

**Host accepts**
- `SteamPlatformManager.OnP2PSessionRequested` (0x1FFC020). CONFIRMED: it requires `HasWorldAuth` and `IsOnline`, plus `IsMemberInSteamLobby(sender)` (0x1FF9FE0, which loops `GetNumLobbyMembers`/`GetLobbyMemberByIndex`). It then calls `AcceptP2PSessionWithUser`, `Menu.SetRemoteUserPanel(local, remote)` (a single remote-user slot) and `CreateP2PConnectionWithPeer` -> `UNetRouter.AcceptP2PConnection` (0x1D4B750). That creates `SteamNetworkConnection`, calls `SetTargetID(peer, isHost=true)` (raising `InvokeServer_OnConnect`), and replies `STEAM_CONNECT (20)` with a `NullMessage`.
- `UNetRouter.Server_HandleOnConnect` (0x1D55AD0). CONFIRMED logic:
  - not host -> error;
  - **if `host_hasClientConnected` -> "An incoming client attempted to join a full game." -> `RejectClient(1)`**;
  - if `!NetworkBigBoss.joinAvailable` -> "Denied incoming join, due to unjoinable activity" -> `RejectClient(4)`;
  - otherwise set `host_hasClientConnected = 1`, then `PrepareHostConnection` and `Server_OnClientConnected`.
- `RejectClient` (0x1D52D00) -> `SendLeaveNowAndDisconnect(conn, reason)` (`LEAVE_NOW = 22`). Reject codes seen: 1 = full, 2 = protocol mismatch, 3 = platform not allowed, 4 = unjoinable segment. `NetworkBigBoss.EnterUnjoinableSegment`/`ExitUnjoinableSegment` toggle `joinAvailable`.

**Handshake and join in progress** (codes are from `NetworkMessageCodes`; the order is CONFIRMED where a method is named, INFERRED otherwise)
1. Client `SendClientHandshake` (0x1D53970) sends `ClientInfoMessage(protocolVersion, Application.platform)` as code **40**.
2. Host `RecvClientHandshake` (0x1D4F7F0). CONFIRMED: protocol version must equal 9, else `RejectClient(2)`; `NetworkBigBoss.AllowedMultiplayerPlatform(clientPlatform)` (0x1D0A360) must pass, else `RejectClient(3)`. It then acks (**41**, INFERRED from the code name) and calls `SendWorldInfo` (0x1D55710), which sends `WorldInfoMessage` (biome, challenge index, custom challenge options string) to `RecvWorldInfo` on the client.
3. **World save transfer comes first.** The client's `ProgramDirector` run coroutine calls `UNetRouter.RequestWorldSync` (`[Calls]` attribute in ProgramDirector.cs), which sends **84** as a `NullMessage`.
   - Host `RecvRequestWorldSync` -> `SendWorldSync` -> `UNetRouter+<SendWorldSyncRoutine>d__61`. CONFIRMED: it logs "Sending world sync to client...", **sets `Time.timeScale = 0` on the host**, and serializes `CampaignSaveData.current.CurrentIsland` with `IslandSaveData.TrySaveToStream`. That save is retried up to 50 times, 0.1 s apart.
   - It then sends chunks of up to 512000 bytes as `WorldSyncMessage` (code **85**). The client paces the chunks with **86** (`RecvWorldSyncNext`, 0x1D52240), INFERRED from the name. Reign info is **87**.
4. **Then catch-up.** The client's `RecvWorldSync` calls `RequestCatchup` (CONFIRMED via `[Calls]`) and `Managers.OnLevelLoaded`. `RequestCatchup` sends **42**, INFERRED from the code name.
   - Host `RecvCatchupRequest` (0x1D4F2B0) starts the `SendCatchup` coroutine (0x1D53730). CONFIRMED call order inside: `SendPoolCatchup`, `SendEmblemData`, `SendTimedateCatchup`, `SendIslandTimedateCatchup`, `SendRedMoonCatchup`, `SendChallengeRankUpMessage`, `Blender.WriteBlenderState` + `StaticPostbox.CallStaticRPCRemotely`, `QuestManager.SendQuestCatchup`, a `WeatherCatchupMessage` loop, a `MusicTrackCatchupMessage` loop, `SendAllowPlayerReroll`, a final `NullMessage`, `Server_OnClientCaughtUp`, `SendCurrentRegionInfo`.
   - The wire code of each step is INFERRED from its name: 110, 44, 80, 83, 120, 81, 82, 60.
5. The final CRPC state comes from `NetworkPostbox.FinalCatchup` (0x1D11560): `CatchupFinalGrabs` replays the last payload stored per (object, function) and `CatchupPoolSpawns` replays pending spawns and despawns. INFERRED: then **45** `INITIAL_CRPC_CATCHUP_COMPLETE`. The client's `ProgramDirector` run coroutine also calls `SendClientReady` (**46**; CONFIRMED call, INFERRED code).
6. Client `Client_OnCaughtUp` (0x1D0B660). CONFIRMED: it sends static RPC **1056** `GAME_CLIENT_CATCHUP_COMPLETE`, calls `Director.OnClientHasCaughtUp` and `World.ForceUpdateAllFoliage`, and plays the join sound.
7. Host `Server_OnClientCaughtUp` (0x1D0D4D0). CONFIRMED: it calls `Game.SetClientConnectingFinished`, hides the curtain, and calls `Game.P2StateChanged(true)`, `Kingdom.CatchupTech` and `Kingdom.CatchupMerchant`.

Join in progress is supported (the client joins a running host game; the host pauses `timeScale` during the save transfer). The client keeps no save of its own: `Client_OnConnected` (0x1D0B8C0) gives it blank `CampaignSaveData`/`GlobalSaveData` stubs.

## 4. Wire format

**Steam packet** (`SteamNetworkConnection.Send` 0x1D3D910 / `SteamSend` 0x1D3DFE0 / `Receive` 0x1D3D650). CONFIRMED:

```
[int16 messageCount] then messageCount * ( [uint8 messageCode] [message payload...] )
```
- Messages are batched into `_outgoingDataBuffer` (the group starts at size 2 for the count) and flushed in `PollMessages`.
- An error is logged when one message exceeds payload capacity.
- `SendP2PPacket` uses send type **2 = `k_EP2PSendReliable`** for everything: there are no unreliable sends.
- `Receive` reads the count, then each byte code, and dispatches through `Dictionary<byte, NetworkMessageDelegate> _handlers` (`RegisterHandler`).
- `PollMessages` (0x1D3D320) drops packets whose sender is not `_targetID` ("Incoming packet from unknown connection: {0}").

**Unity Transport packet** (`CustomNetworkConnection`). It uses the same grouping idea: `MAX_CONCURRENT_MESSAGES = 64`, `MAX_PAYLOAD_CAPACITY = 32768`, with a single `_incomingConnection`/`_outgoingConnection`.

**Primitives** (`NetworkWriter`, over `Unity.Collections.DataStreamWriter`). CONFIRMED:
- byte, bool (as byte), short, int and float are written natively;
- `string` is UTF-8 bytes, then the `byte[]` form;
- `byte[]` is a `ushort` length, or `0xFFFF` followed by an `int` length when large;
- `Color` is 4 floats.

**Message codes** (`NetworkMessageCodes`, CONFIRMED constants):

| Code | Name |
|---|---|
| 20 | STEAM_CONNECT |
| 21 | PIA_LEAVING_NOTIFY |
| 22 | LEAVE_NOW |
| 30 | HEARTBEAT |
| 31 | HEARTBEAT_ACK |
| 40 | INITIAL_CONNECT_CLIENT_HANDSHAKE |
| 41 | INITIAL_CONNECT_CLIENT_HANDSHAKE_ACK |
| 42 | INITIAL_CONNECT_CATCHUP_REQUEST |
| 43 | INITIAL_CONNECT_PLAYER_MODEL |
| 44 | INITIAL_CONNECT_EMBLEM |
| 45 | INITIAL_CRPC_CATCHUP_COMPLETE |
| 46 | INITIAL_CONNECT_CLIENT_READY |
| 50 | NOTIFY_CURRENT_BIOME |
| 51 | NOTIFY_LAND_CHANGED |
| 60 | ALLOW_PLAYER_REROLL |
| 61 | REQUEST_PLAYER_REROLL |
| 62 | SELECT_PLAYER_SKIN |
| 70 | STATIC_ROOT_RPC |
| 80 | WORLD_DATE_UPDATE |
| 81 | WORLD_QUEUED_WEATHER_CATCHUP |
| 82 | WORLD_QUEUED_MUSIC_CATCHUP |
| 83 | WORLD_ISLAND_DATE_UPDATE |
| 84 | WORLD_SYNC_TRANSMISSION_REQUEST |
| 85 | WORLD_SYNC_TRANSMISSION |
| 86 | WORLD_SYNC_TRANSMISSION_NEXT |
| 87 | WORLD_SYNC_REIGN_INFO |
| 90 | WORLD_SEMISTATIC_CRPC |
| 100 | WORLD_DYNAMIC_CRPC |
| 110 | WORLD_POOL_CATCHUP |
| 111 | WORLD_POOL_SPAWN |
| 112 | WORLD_POOL_DESPAWN |
| 120 | CHALLENGE_RANK_UP |
| 130 | CREDITS_ABORT |

Each message has a `MessageBase` subclass with `Serialize`/`Deserialize`/`Size`: `CRPCMessage`, `StaticRPCMessage`, `ClientInfoMessage`, `WorldInfoMessage`, `WorldSyncMessage`, `PoolSpawnMessage`/`PoolDespawnMessage`/`PoolStatusMessage`, `DateTimeMessage`/`DateTimeSyncMessage`, `WeatherCatchupMessage`, `MusicTrackCatchupMessage`, `PlayerModelMessage`, `EmblemMessage`, `SkinSelectMessage`, `ChallengeRankUpMessage`, `MapInfoMessage`, `IntMessage`, `NullMessage`, `ByteBufferMessage`.

## 5. The RPC system (CRPC) and network IDs

**Object kinds** (`CRPCType`: Dynamic = 1, SemiStatic = 2):
- *SemiStatic*: scene-placed objects. `CRPCStamp` (a `Persistent.IBehaviour`) gives them a stable `NetID`, sent with code 90 (INFERRED by symmetry with 100).
- *Dynamic*: pooled or spawned objects, registered at spawn and sent with code 100.
- *Static*: global functions in `StaticPostbox.Codes`, 56 shorts from 1003 to 1153, sent through `STATIC_ROOT_RPC` (70, INFERRED from the name). Examples:
  - `KINGDOM_SPAWNP2 = 1003`
  - `DIRECTOR_HOST_TIME = 1025`
  - `GAME_CLIENT_CATCHUP_COMPLETE = 1056`
  - `MISC_UPDATE_CURRENCY_BAG = 1096`
  - `QUESTMANAGER_*` (1110-1113)

**Registration.** `NetworkPostbox.RegisterObject(GameObject, CRPCType)` (0x1D169E0) creates a `CRPCHeader` (`netID`, `referencedGO`, `List<DynAction> RemoteMethodList`, `List<IRPCable> rpcComponents`). Every `IRPCable` component on the object calls `BeginRegisteringRPCs(header)` and receives a `functionID` (a byte index) from `CRPCHeader.RegisterRPC(DynAction)` (0x1CFF2A0). `CRPCRouter` forwards to a child component. Function IDs are **registration-order indices**, so both peers must run identical component and registration order (INFERRED from the design).

**Arguments** go through the static `ByteBuffer`, an untyped global scratch buffer:
1. The sender calls `ByteBuffer.PrepWriteBuffer()`, then `ByteBuffer.Write(...)`.
2. It calls `CRPCHeader.CallMethodRemotely(functionID)` (0x1CFD6C0).
3. `CRPCMessage(objectID, functionID, snapshotBuffer=true)` copies the buffer into `data`. `Serialize` writes `[int16 objectID][uint8 functionID][byte[] data]`.
4. On receipt, the buffer is loaded and the `DynAction` runs with no arguments; it reads with `ByteBuffer.ReadX()`.

All of this is CONFIRMED (`CRPCMessage..ctor`, `Serialize` 0x1D2E910, `UNetRouter.DynamicCRPC` 0x1D4D0E0 sends code 100, `RecvDynamicCRPC` 0x1D505B0 -> `NetworkPostbox.RecvCRPCDynamic` -> `CallCRPC` 0x1D105C0 -> `CRPCHeader.CallMethodLocally`).

**Send gating** (`CallMethodRemotely`):
- CONFIRMED: the method branches on `HasWorldAuth`, `HasClientCaughtUp`, `IsClientPresent` and `CheckFunctionID`. Its one send site is `NetworkPostbox.CrossCallCRPC`. Its other path calls `NetworkPostbox.OverwriteFinalGrab(type, netID, functionID)` (0x1D13B40), which keeps the latest payload per (object, function) for late-join replay.
- INFERRED: which branch leads where. The ISIL block labels were not decoded. The likely reading: a caught-up peer sends now, and the host records final grabs while the client is absent or still catching up.
- `CrossCallCRPC` (0x1D10B20) routes to `UNetRouter.SemiStaticCRPC`/`DynamicCRPC`.
- RPCs go both ways: there is no "server RPC"/"client RPC" split. Each handler checks `HasWorldAuth` itself, as `Payable.RecvPay` does.

**Net IDs** (`int16`, CONFIRMED):
- Fixed IDs: `Player1ID = 900`, `Player2ID = 901`, `P1DefaultHorseID = 923`, `P2DefaultHorseID = 924`, `DogID1/DogID2`, P1/P2 variants of every ruler ability, steed and item (`P1HeimdalItemID 976` / `P2HeimdalItemID 977` and so on, about 100 constants in `NetworkPostbox`), and `FixedIDStart = 14000`.
- Allocated IDs start at `NextSemiStaticID`/`NextDynamicID = 1000`.
- `ClientIDOffset = 15000`. `NetworkPostbox.IsHostNetId` (0x1D13B00) is literally `netID < 0x3A98 (15000)`. `RefreshStorage` (0x1D14410) seeds the counters with 1000 or 15000 (`0x3E8`/`0x3A98`), and `RegisterObject(obj, id, type)` compares against `0x3E8`, `0x36B0` (14000) and `0x3A98`.
- So the **ID space is split in two: host IDs below 15000, client IDs from 15000 up.**
- When the client spawns something itself, it uses a client-range ID. The host later "reclaims" it: `CallCRPC` sees function `RECLAMATION_FUNCTION_INDEX = 255` and calls `HandleHostReclamation(type, hostNetID, clientNetID)` (0x1D12420), which re-keys the header to the host ID ("Object '{0}' was reclaimed: Went from incorrect local ID {1} -> remote ID {2}") and calls `PositionSync.SetSyncAndRemote`.

**Pool spawn and despawn.** `NetworkPostbox.SendPoolSpawn` / `UNetRouter.SendPoolSpawn` send `PoolSpawn` (pool `syncID`, `netID`, prefab index, position, scale) as code 111, and despawns as 112. `Pool.FastSpawn(..., netID, syncReceipt)` and `Pool.Despawn(clone, syncDespawn)` are gated on `HasWorldAuth` (CONFIRMED). The host spawns world objects and the client mirrors them.

**Authority switching.** `NetworkPostbox.AlterAuthState(bool)` (0x1D0FED0) walks the static `List<IAuthorityReq> AuthorityDependentObjects` and calls `HandleAuthorityChange` on each. About 50 types implement `IAuthorityReq`; `PositionSync.HandleAuthorityChange` (0x1D1D970) sets `shouldSendSync` and the rigidbody body type. The host calls it with true (`Server_OnStart`) and the client with false (`Client_OnStart`). It is CONFIRMED to be a single global flag: one peer has world authority.

## 6. State sync of moving things: `PositionSync`

`PositionSync : MonoBehaviour, IRPCable, IAuthorityReq` (CONFIRMED):
- **Sender** (`Update` 0x1D20B30, `SendPositionUpdate` 0x1D1FF80). The ctor defaults are CONFIRMED; the send condition is INFERRED from the field names and from `Update` reading `HasWorldAuth`/`IsClientPresent`/`HasClientCaughtUp` (CONFIRMED). It sends when the position moved more than `syncDeltaThreshold` (default **0.075**) and at least `syncTimeMinInterval` (default **0.1 s**) has passed, so **at most about 10 Hz per object**. It sends nothing when the object is still.
  - The host sends only when `IsClientPresent && HasClientCaughtUp`.
  - Per-object options: `syncRotation`, `syncZPos`, `syncLocalPos`, `fullAccuracyYSync`, `enforceHeadingSync`, `onConnectPosSync`.
  - Positions are compressed: `Y_POS_DOWNCAST_RANGE = 32`, `Z_POS_DOWNCAST_RANGE = 16` (`NetworkCompression` type).
  - Defaults are set in the ctor; prefabs may override them (INFERRED).
- **Receiver** (`ReceivePositionUpdate` 0x1D1E260). It stores `stampedRecvPos/Time` and `stampedTargetPos/Time` and interpolates in `Update` using `Time.unscaledTime`, with error logs for NaN and lerp-interval problems. A rolling average of 8 past diffs (`numPastDiffs = 8`, `AddDiff`/`AggregateDiffs`) feeds `IPosSyncSpeedListener` so remote animations match speed.
- `SetLocalSyncState(bool, bool)` (0x1D20A80) and `SetSyncAndRemote` (0x1D20AD0) flip an object between sending and receiving.

Remote player state besides position goes through `Player`'s own CRPCs (CONFIRMED index fields): `_staminaRPCIndex`, `_eatRPCIndex`, `_sparkleRPCIndex`, `_rearRPCIndex`, `_sendInput`, `_knockbackRPCIndex`, `SendCurrencyDroppedFromDamage`/`RecvCurrencyDroppedFromDamage`, and `ApplyRemoteKnockback`/`RecvKnockback`. Other sync helpers include `AnimationSync`, `DirectionSync`, `ParentSync`/`ParentCRPC`, `UnitSlotSyncer`, `NetObjectDestroyer` and `SyncedEmittersData` (INFERRED roles from names).

## 7. Tick rate and timing

There is **no fixed network tick** (CONFIRMED); everything is event-driven or change-gated.

| Timing | Value | Status and source |
|---|---|---|
| Receive poll | `Task.Delay(25)` while connected, `Task.Delay(100)` while inactive | CONFIRMED: async `UNetRouter.PollMessages` (0x1D4DB30, `NETWORK_CONNECTED_POLL_DELAY_MS = 25`, `NETWORK_INACTIVE_POLL_DELAY_MS = 100`) |
| Batched send flush | each poll | INFERRED |
| Heartbeat | every 1 s; polled every 0.1 s; disconnect after **60 s** of silence | The constants are CONFIRMED: `timeBetweenHeartBeats = 1f`, `heartBeatPollingInterval = 0.1f`, `heartBeatDisconnectTimeout = 60f`. Their use in `UpdateHeartBeat` is INFERRED. |
| RTT | `GetRTT` / `GetPacketLoss` | `GetRTT` reads `lastHeartBeatRTT`; shown via `OnlinePerformanceIcons` (INFERRED) |
| Position sync | change-gated, at most about 10 Hz per object | CONFIRMED (section 6) |
| Game clock | host-authoritative date and time | `WORLD_DATE_UPDATE (80)`, `DIRECTOR_HOST_TIME (1025)`, `WORLD_SYNC_TIMESCALE (1016)`, `DateTimeSyncMessage` (INFERRED from names) |

`NetworkSoftSimulator` exists and is INFERRED to be a debug lag or packet-loss simulator.

## 8. Disconnect handling

- **Lobby side.** `SteamPlatformManager.OnLobbyChatUpdate` (0x1FFAB30). CONFIRMED calls: it logs "A client has disconnected from the UNET server" and, depending on `HasWorldAuth`, calls `LeaveActiveLobby`, `CloseP2PSessionWithUser` and `UNetRouter.Disconnect(null, true)`. The branch polarity is not decoded.
- **Host side, client leaves.** `UNetRouter.Server_HandleOnDisconnect` (0x1D55CE0) clears `host_hasClientConnected`/`host_hasClientCaughtUp`, stops the catch-up and world-sync routines, and calls `SteamPlatformManager.NotifyClientLeft` and `NetworkBigBoss.Server_OnClientDisconnected` (0x1D0DC70). CONFIRMED, that method:
  - plays the leave sound;
  - on `kingdom.playerTwo`, calls `CancelTransaction`, `DropFloatingCurrency`, `DumpPassenger` and `gameObject.SetActive(false)`;
  - resets client-owned `DroppableCurrency` (`PositionSync.SetLocalSyncState(true)`, `ResetClientState`);
  - calls `Kingdom.CheckCrownsAfterCoop`, resets the remote user panel, and calls `Game.P2StateChanged(false)`.
- **Client side, host leaves.** `Client_OnDisconnected` (0x1D0BB00) calls `NetworkPostbox.RefreshStorage`, hides both wallets' currency bags, drops the client save stubs, and resets `BiomeHolder.biomeIndexOverride`. INFERRED: then it returns to the menu through `ProgramDirector`.
- **Explicit kick.** `RecvLeaveNow` (0x1D50D70) handles `LEAVE_NOW (22)`. `UNetRouter.Disconnect(Action, bool isDisconnectIntentional)` (0x1D4CAA0).
- There is **no host migration**: the client has no save, and world authority is a single global flag.

## 9. Cross-play

- The handshake sends `Application.platform`. The host accepts only platforms in `NetworkBigBoss.allowedMultiplayerPlatforms` (CONFIRMED check; the list contents are serialized data, INFERRED).
- On the lobby path the Steam build can connect only to Steam peers, because it uses Steam P2P plus Steam lobbies (CONFIRMED). The Unity Transport IP path is platform-neutral, but its reachability is unknown.
- PlayFab account linking (Steam/Xbox/PSN/Switch/iOS/Android) and the PlayFab friends UI (`PlayFabFriendsListScreen`, `PlayFabInvitePopup`, `PlayFabRefreshingPartyOverlay`) suggest cross-play via PlayFab Party on other storefronts (INFERRED). The PlayFab transport is stubbed in this build (section 1).

## 10. Two-player hardcodes (what a 3+ player mod has to replace)

All CONFIRMED unless marked:

| Layer | Hardcode | Where |
|---|---|---|
| Lobby | `SteamMatchmaking.CreateLobby(FriendsOnly, 2)` | `SteamPlatformManager.CreateLobby` 0x1FF8AF0 |
| Lobby to host | Client connects to `GetLobbyOwner` only (star topology, no client-to-client) | `OnLobbyEntered`, `RunP2PConnection` |
| Transport | One `CSteamID _targetID` per connection; packets from anyone else dropped | `SteamNetworkConnection.PollMessages` 0x1D3D320 |
| Transport (UTP) | One `_incomingConnection` | `CustomNetworkConnection.PollAsHost` 0x1D03530 |
| Router | One `INetworkConnection connection`, `bool host_hasClientConnected`, `host_hasClientCaughtUp`, one `catchupRoutine`/`worldSyncRoutine` | `UNetRouter` fields |
| Router | Second join -> `RejectClient(1)` "attempted to join a full game" | `UNetRouter.Server_HandleOnConnect` 0x1D55AD0 |
| Router API | `IsClientPresent`/`HasClientCaughtUp` are single bools; `SendP2SelectSkin`, `RequestP2ApperanceReroll`, `SendPlayerData`/`RecvPlayerData` assume "the other player = P2" | `UNetRouter`, `NetworkBigBoss` |
| Net IDs | Host/client split at 15000: only two ID owners | `NetworkPostbox.IsHostNetId` 0x1D13B00, `RefreshStorage` |
| Net IDs | `Player1ID 900` / `Player2ID 901`, plus 24 P1/P2-specific constants (default horse, warhorse/wolf/griffin/stag steeds, `DogID1`/`DogID2`, ruler abilities, item abilities, Heimdal/Loki items) | `NetworkPostbox` consts |
| Player slots | `Kingdom.playerOne` / `Kingdom.playerTwo`; `Player.SetupAsPlayer` logs "Expect 0 or 1" for other IDs | `Player.SetupAsPlayer` 0x1DD8A20 |
| Host model of remote | `Server_OnClientConnected` / `Server_OnClientDisconnected` touch `kingdom.playerTwo` directly | 0x1D0D750 / 0x1D0DC70 |
| Models | `NetworkBigBoss.p1Model` / `p2Model` | fields |
| Static RPC | `KINGDOM_SPAWNP2 = 1003` (`Kingdom.RecvSpawnP2`) | `StaticPostbox.Codes` |
| UI | `Menu.SetRemoteUserPanel(local, remote)`, a single remote-name slot | `OnP2PSessionRequested` |
| Local co-op | `Menu.HandleCoopToggle` (0x1C9EB90) -> `Game.SendSecondaryInputTo(playerTwo)`, `CameraMarshaller.StartSplitCameras(1)`; `Managers.get_IsP2Active` (0x1C91290) mixes `IsOnline`/`IsClientPresent`/`HasWorldAuth` | Menu, Managers |
| Gameplay (INFERRED, not yet enumerated) | `Kingdom.GetGhost(bool playerTwo)`, `Kingdom.GetPlayer(int)` (0x1BC5BC0), wallets and crowns per P1/P2 (`CheckCrownsAfterCoop`), `MultiplayerCameraState`, `SplitscreenPositionModifier` | Kingdom, cameras |

## 11. What this means for a 3+ player design (notes, not a plan)

- The host-authoritative world (`HasWorldAuth`, about 345 gated types) is the part most likely to scale. Extra clients would observe the world and own their own monarch. The transport, router, ID, per-peer-state and player-slot layers must change. Gameplay code that assumes P1/P2 (wallets, crowns, ghosts, cameras, payables keyed by player id) is not yet enumerated, so world logic may still need targeted changes.
- Two ways to get there:
  - **Inside the game's stack:** a mod with N connections in `UNetRouter` (a list of `SteamNetworkConnection`s, or one connection that fans out by `CSteamID`), a lobby of N, and broadcast of host CRPCs to all caught-up clients.
  - **Through an in-house relay layer:** our own Rust transport (for example `ISteamNetworkingMessages` or our own sockets) that presents one `INetworkConnection` to the host's `UNetRouter` per client.
- **Late join as designed is per-client.** Each extra client needs its own catch-up and world-sync run, and the host freezes `timeScale` during each world sync.
- **Relaying client-owned state.** Each client's monarch `PositionSync`, payments and knockbacks reach only the host today. With 3+ players the host must relay one client's monarch state to the other clients. CRPCs from a client are not echoed today.
- **Player-specific CRPC objects for P3+.** They need new fixed IDs (the 900-999 block is full, and 14000+ is "fixed"), new `Player` instances beyond `playerOne`/`playerTwo`, and a third ID range beyond the 15000 host/client split (or host-assigned IDs only).

## Not determined statically

- The runtime values of `NetworkingBackend`, `allowedMultiplayerPlatforms`, `enabledModes` (`NetworkingSearchMode`) and per-prefab `PositionSync` overrides. These are serialized data, readable from the asset bundles or by a runtime probe.
- The Steam P2P channel argument of `SendP2PPacket` (the last stack arg, not decoded here).
- The exact bit layout of `Player.InputTunnelMask` and of `PositionSync`'s compressed payload (`NetworkCompression`).
- Whether `StartHostingCore` and the Unity Transport IP path are reachable in retail Steam builds, for example through a debug menu or command-line argument.

## Verification

An adversarial re-check against the dump: `dump/cpp2il-isil-annotated`, `dump/ilspy-cs` and `dump/index`. Each item names the method read and gives its status. Nothing here changes the headline verdict: **hybrid, host-authoritative state sync over old Steam P2P, with no lockstep.**

### Refuted (in part)

- **"There is no fixed network tick; everything is event-driven or change-gated" (§7 and the Verdict table).** One stream is periodic.
  - `Director.Update` (on the host, under `HasWorldAuth`) calls `Director.SendCurrentTime` every frame.
  - `SendCurrentTime` requires `IsClientPresent && HasClientCaughtUp`. It throttles on `_nextSendTimeTime` vs `Time.time` plus `_sendTimeInterval`. The ctor sets `_sendTimeInterval = 0.5f`, read in `Director..ctor`.
  - It then sends static RPC `DIRECTOR_HOST_TIME (1025)`.
  - So the host broadcasts its clock at **2 Hz** for as long as a caught-up client is present. CONFIRMED.
  - The client side, `Director.RecvHostTime`, divides `_receivedTimeTarget` by `_sendTimeInterval` to smooth the clock.
  - Still true: there is no snapshot tick for world state. The "Game clock" row in §7 moves from INFERRED to CONFIRMED (periodic, 0.5 s).

### Downgraded

- **"No deterministic simulation and no seed sync" (Verdict).** Keep "no deterministic simulation". Drop "no seed sync" as written.
  - Level layout is procedural and seeded:
    - `LevelLayout..ctor(..., int desiredSeed)` builds a `CountedRandom(seed)`. With no seed it rolls one with `Random.Range`.
    - `Level.GenerateCurrentConfig(int seed)` and `GenerateInternal` drive it.
  - The seed is part of save state: `World.Persistent.IBehaviour.ApplyData` (RVA 0x215A090) calls `Level.OverwriteCachedLevelSeed`.
  - The client receives the island save in world sync (`IslandSaveData.LoadWorldFromHostStream` 0x1F56600 -> `CreateFromStream`, `TryPopObjectsToSceneClient`). So the layout seed **does** travel to the client, inside the save.
  - Not decoded: whether the client regenerates the layout from that seed, or only pops the saved objects.
  - Either way, SemiStatic net IDs (`CRPCStamp`) and CRPC function indices still need both peers to build an identical scene (already INFERRED in §5).
  - Correct statement: **world state is not simulated in lockstep; procedural layout is seed-based and the seed ships with the save.**

### Upgraded (INFERRED -> CONFIRMED)

- **The client's send side of P2's `PositionSync`** (Verdict table, row 2). `Kingdom.RecvSpawnP2` (0x1BD0A30) is the handler for static RPC 1003. Only the host sends 1003: see `CatchupPlayers` below. So the handler runs on the client. Its body:
  1. reads a float x from `ByteBuffer`;
  2. moves `playerTwo` (raw `[kingdom+0x88]`) and calls `PositionSync.SendFullPos`;
  3. calls `playerTwo.SetActive(true)`;
  4. calls `CameraMarshaller.GetCamera(0).SetTarget(playerTwo)`;
  5. calls **`Game.SendInputTo(playerTwo)`, which is primary input, not secondary**;
  6. calls `PositionSync.SetLocalSyncState(true, true)` on playerTwo.
  - Result: the client's own monarch is the `playerTwo` object, driven by Rewired player 0 on camera 0, and it sends its own position. CONFIRMED.
  - If P2 is not registered yet, the handler logs "Asked to move P2's position, but P2 isn't registered yet".
- **Catch-up order (§3 step 4) was missing a step.** `UNetRouter.CatchupPlayers` is called from `UNetRouter+<SendCatchup>d__98` (ilspy `[Calls]`). Its body:
  - checks `playerOne` (raw `+0x80`) and `playerTwo` (raw `+0x88`);
  - calls `playerTwo.SetActive(true)`;
  - writes one float and sends **static RPC 1003 `KINGDOM_SPAWNP2`**;
  - calls `PositionSync.SetLocalSyncState(false, true)` on the host's copy.
  - This is where the client's monarch is spawned. The message carries **no player index**. CONFIRMED.
- **`RulerAbility.UpdateControllerInput` input source.** Order of the checks:
  - If `player.hasLocalAuthority` (+0x220) is false, no controller is set.
  - Else, if `!HasWorldAuth` (online client), it uses `ReInput.players.GetPlayer(0)`.
  - Else it uses `ReInput.players.GetPlayer(player.playerId)` (+0x2A4).
  - CONFIRMED. See TWO-PLAYER-ASSUMPTIONS D10.

### Re-checked and holding

| Claim | Re-check |
|---|---|
| Lobby of 2 | `SteamPlatformManager.CreateLobby` disasm: `mov edx,2` / `mov ecx,1` -> `SteamMatchmaking.CreateLobby`. The game ISIL also has **no** `SetLobbyMemberLimit`/`SetLobbyJoinable` call. The full list of `SteamMatchmaking` calls is `CreateLobby`, `JoinLobby`, `LeaveLobby`, `GetLobbyOwner` x2, `GetNumLobbyMembers`, `GetLobbyMemberByIndex` and `InviteUserToLobby`. |
| Old `ISteamNetworking` only | The `SteamNetworking` calls are `SendP2PPacket` x2, `ReadP2PPacket` x2, `IsP2PPacketAvailable` x2, `AcceptP2PSessionWithUser`, `CloseP2PSessionWithUser` x2 and `GetP2PSessionState`. The only `SteamNetworkingSockets` tags are in `Credits_NestedType___Play_d__24.txt`. They sit at 0x1824DA326 and above, past the next method boundary in `methods.tsv` (`Credits+<_Play>d__24` .ctor at 0x24D4F30, next entry 0x24D67C0). They are a disassembly overrun into Steamworks.NET, not game calls. The claim holds. Side note for DUMP.md: the "large" `Credits+<_Play>d__24::.ctor` is probably the same overrun, not a real >32 KB method. |
| GOG has no networking | Zero `GalaxyInstance`/`Galaxy.Api` references in the game ISIL. |
| PlayFab Party stubbed | `PlayFabNetworkConnection`/Party names appear only in `UNetRouter+<StartHostingXbox>d__87`. |
| Haglet `*_Server` are not network servers | e.g. `AnimationX+<TriggerAnimationRoutine>d__1_Server : HagletDynamicSupport.IServer<...>`. |
| Second joiner rejected | `UNetRouter.Server_HandleOnConnect` ISIL: "An incoming client attempted to join a full game." -> `RejectClient(1)`; `get_joinAvailable` false -> `RejectClient(4)`; else `host_hasClientConnected = 1`, `PrepareHostConnection`, `Server_OnClientConnected`. |
| Host hands P2 to the client | `NetworkBigBoss.Server_OnClientConnected`: `playerTwo.GetComponent<PositionSync>().SetLocalSyncState(false, true)`, `playerTwo.hasLocalAuthority = false`. It **also** calls `Wallet.SetCurrencyBagVisible(playerTwo.wallet, false)`, which the original did not mention, then `PlayfabAnalytics.EventCoopStarted` and `CameraMarshaller.RefreshCamTargets`. |
| Host/client ID split | `NetworkPostbox.IsHostNetId`: `cmp eax,3A98h`. |
| No viewport split | The only viewport call in the game is `SetViewport` inside `KingdomRenderPipeline.RenderHeatHaze`. No `Camera.rect`/`pixelRect` writes. |

### Newly found network-layer assumptions

| Site | What | Status |
|---|---|---|
| `UNetRouter.CatchupPlayers` / `Kingdom.RecvSpawnP2` / static RPC 1003 | The spawn message for the remote monarch has no player index. The receiver hardwires `playerTwo`, primary input and camera 0. | CONFIRMED (above) |
| `Director.SendCurrentTime` (1025) | 2 Hz clock stream gated on the single-client bools `IsClientPresent`/`HasClientCaughtUp`. | CONFIRMED |
| `RulerAbility.ManageObjectOnNetworkUsingPlayerId` | Has explicit `playerId == 0` and `playerId == 1` arms, each registering the ability under its P1 or P2 net ID (`NetworkPostbox.RegisterObject(..., id, 1)`), and a `playerId == -1` early-out. The ISIL shows no arm for other IDs. | CONFIRMED arms; INFERRED that P3+ get no net ID |
| `DogSpawn.Awake` | `dogIndex = dogSpawns.Count`. If >= 2, it logs "Added more than 2 dogspawners, this is bad!" and clamps to 1. This pairs with `DogID1`/`DogID2`. | CONFIRMED |
| `CurrencyBagHandler.SendUpdateCurrencyBag` (static RPC 1096) | Sends only a bag type, gated on `HasWorldAuth && HasClientCaughtUp`. It is global rather than per player, so it needs no change for N. | CONFIRMED (ilspy body + calls) |
| `Texts` "Disabling online co-op will eject the currently connected client. Continue?" | UI wording for a single client. | CONFIRMED (string) |

### Still open (not re-checked here)

- `Payable.RecvPay` and its arguments; `CallMethodRemotely` branch polarity; heartbeat use; `OnLobbyChatUpdate` polarity. All are carried over unchanged.
