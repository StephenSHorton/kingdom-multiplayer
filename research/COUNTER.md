# COUNTER: dump answers for ECOSYSTEM mod 2a (world query) and 2b (overlay primitive)

Static research for the villager counter (docs/design/ECOSYSTEM.md "Mod 2: villager counter"). It covers:
- which `Kingdom` collections to read for each unit type, with their types and offsets;
- whether the game's friendly `Stats` counters are live or lifetime;
- which HUD objects draw the game's own text, and how the day counter and coin purse are drawn;
- where unit sprites usable as icons live.

Nothing was built or run. The power reader for the director (research/DIRECTOR-D1.md §2) uses the same sets, so build one shared reader.

**Labels:** **CONFIRMED** = seen in the build 27314101 dump (file named). **INFERRED** = follows from it, but a branch, an asset or a runtime fact was not seen. Offsets come from `dump/cpp2il-diffable-cs/DiffableCs/Assembly-CSharp/<Class>.cs` unless noted. Mod code resolves fields by name (`il2cpp_class_get_field_from_name` + `il2cpp_field_get_offset`). The offsets are for checking and logs.

---

## 1. 2a: where each unit lives

### 1.1 The path

`Managers` is a singleton (`SingletonMonoBehaviour<Managers>.Inst`). Its fields (CONFIRMED, `Managers.cs`):
- `kingdom` at 0x58;
- `stats` at 0x70;
- `holder` at 0x48;
- `game` at 0x80;
- `director` at 0x30.

### 1.2 Unit table (`Kingdom` fields, CONFIRMED)

| Counter row | `Kingdom` field | Offset | Type | Public getter | Filled by / emptied by (CONFIRMED caller attributes) | Friendly `Stat` (live, §2) |
|---|---|---|---|---|---|---|
| Archers | `_archers` | 0x200 | `HashSet<Archer>` | `Archers` (ICollection), `ArcherCount` | `Archer.OnEnable` / `OnDisable` | `Archers` = 64 |
| Builders (workers) | `_workers` | 0x210 | `HashSet<Worker>` | `Workers` | `Worker.OnEnable` / `OnDisable` | `Workers` = 7 |
| Farmers | `_farmers` | 0x228 | `HashSet<Farmer>` | `Farmers` | `Farmer.OnEnable` / `OnDisable` | `Farmers` = 3 |
| Knights (with squires) | `_knights` | 0x218 | `HashSet<Knight>` | `Knights`, `KnightCount` | `Knight.OnEnable` / `OnDisable` | `Knights` = 4 |
| Pikemen | `_pikemen` | 0x2C8 | `HashSet<Pikeman>` | `Pikemen` | `Pikeman.OnEnable` (host / solo only, §1.3) / `OnDisable` | `Pikemen` = 45 |
| Javelin throwers | `_javelinThrowers` | 0x208 | `HashSet<JavelinThrower>` | `JavelinThrowers`, `JavelinThrowerCount` | `JavelinThrower.OnEnable` / `OnDisable` | none incremented (the `JavelinThrowers` = 202 entry exists, but `JavelinThrower.OnEnable` does not call `IncrementFriendlyStat`) |
| Berserkers | `_berserkers` | 0x2D0 | `List<Berserker>` | `Berserkers` | `Berserker.OnEnable` / `OnDisable` | `Berserkers` = 163 |
| Beggars (vagrants) | `_beggars` | 0x230 | `HashSet<Beggar>` | `Beggars` | `Beggar.OnEnable` / `OnDisable` | `Beggars` = 2 |
| Stable keepers | `_stableKeepers` | 0x220 | `List<StableKeeper>` | none | `StableKeeper.OnEnable` / `OnDisable` | none |
| Peasants (jobless) | no set: scan `_characters` | 0x1F8 | `HashSet<Character>` | `characters` (IEnumerable) | `Character.OnEnable` / `OnDisable` (every citizen) | `Peasants` = 5 |
| Ninjas | no set: scan `_characters` for `Ninja` | 0x1F8 | (as above) | | `Ninja : Fisher`, so also in `fishingTracker` 0x270 | `Ninjas` = 162 |
| Vagrant camps | `<BeggarCamps>k__BackingField` | 0x2C0 | `HashSet<BeggarCamp>` | `BeggarCamps` | `BeggarCamp.Start` | n/a |

Other per-kingdom lists that a counter could show (CONFIRMED fields):
- `dogs` 0xA0 (`List<Dog>`) and `cats` 0xA8 (`List<Cat>`);
- `hermits` 0x170 (`List<Hermit>`);
- `spawnedSteeds` 0x160 (`List<Steed>`);
- `_greedArchers` 0x238 and `_greedGolems` 0x240 (the Greed's own units, not villagers).

### 1.3 Facts the reader must respect

- **Sets hold enabled instances.** Every `Add*` above is called from the unit's `OnEnable` (or `Start`), and every `Remove*` from its `OnDisable` (CONFIRMED, `ilspy-cs/Assembly-CSharp/Kingdom.cs` `CalledBy` attributes for both). Pooled, despawned or replaced objects drop out by themselves. No dedupe or liveness check is needed beyond Unity's own null for destroyed objects.
- **Peasants:** `Peasant` is a separate `MonoBehaviour` with no `Kingdom` set (CONFIRMED: `Peasant__Fields` derives from `MonoBehaviour`, and no `Kingdom` field has that type). Count them as the members of `_characters` whose GameObject has a `Peasant` component. A `Character` tag test (`"Peasant"`) may be cheaper. That tag string was not seen in `Character.Professions` (ECO-CONTENT §1.4), so it is INFERRED; check once live.
- **Pikemen on clients:** `Pikeman.OnEnable` disables the component and skips `AddPikeman` when `NetworkBigBoss.IsOnline && !HasWorldAuth` (CONFIRMED calls; polarity from jump order, INFERRED). On a client, `_pikemen` is empty. This matches ECOSYSTEM 2c: the counter is host / single player only until the host broadcasts counts.
- **Client getters:** `ArcherCount`, `KnightCount` and `JavelinThrowerCount` return host-sent `_received*Count` values on a client (0x3A8, 0x3B0, 0x3AC) and the set's `Count` on the host (CONFIRMED getter bodies). These three are already correct on clients. Everything else is not.
- **Builders on siege engines:** they stay `Worker`s in `_workers`, so the "builders" row includes them (INFERRED). Splitting them out needs the worker's current `Workable` (`Worker` derives from `Actor<Workable>`; the actor's target field was not traced) and an `IsA` check against `Ballista` / `Catapult`.
- **Squires:** a squire is a `Knight` component on a GameObject tagged `"Squire"` (CONFIRMED: `Character.OnEnable` calls `CompareTag("Squire")`). To show squires separately, split `_knights` by that tag.
- **Base types** (CONFIRMED, `inspector/cpp/appdata/il2cpp-types.h`):
  - `Worker : Actor<Workable>`;
  - `Farmer : Actor<Forageable>`;
  - `Fisher : Actor<Fishable>`;
  - `Pikeman : Fisher`, `Ninja : Fisher`;
  - every other unit class derives straight from `MonoBehaviour`.
  
  So `_characters` scans must use `GetComponent<T>` per class, not one base type.

### 1.4 Reading `Count` without managed calls

The safest read is to invoke the collection's `get_Count` through the il2cpp API. For a raw read, the field layouts are (CONFIRMED in `il2cpp-types.h`; that header used a fallback runtime layout, so verify once live):
- `List<T>`: `_items` at 0x10, **`_size` at 0x18**, `_version` at 0x1C.
- `HashSet<T>`: `_buckets` 0x10, `_slots` 0x18, **`_count` at 0x20**, `_lastIndex` 0x24, `_freeList` 0x28.
  - `_count` counts live entries; removed slots go to the free list.
  - Iterating a HashSet raw means walking `_slots` up to `_lastIndex` and skipping entries whose hash code is negative (standard .NET layout, INFERRED).

---

## 2. 2a: are the friendly `Stats` counters live or lifetime?

**Live.** Each of 15 unit classes calls `Stats.IncrementFriendlyStat(stat)` in its `OnEnable` and `Stats.DecrementFriendlyStat(stat)` with the same stat in its `OnDisable` (CONFIRMED in each class's annotated ISIL). The classes are Archer, Banker, Beggar, Berserker, Cat, Dog, Farmer, Hermit, Knight, Merchant, Mule, Ninja, Peasant, Pikeman and Worker; the stat values are in the table above. The friendly/character helpers also move a shared total (`Stat` 42, `TotalCharacters`) up and down. `Increment` and `Decrement` are read, add or subtract 1, then `SetStat` (CONFIRMED).

Caveats, why the counter should still read `Kingdom` sets and treat `Stats` as a cross-check only:
- **No stat at all** for javelin throwers and stable keepers (CONFIRMED: their `OnEnable` is not among the 15 callers).
- **Reload risk (INFERRED):** `Stats.OnLevelLoaded` calls `UpdateFromCampaign`, which parses the saved stat strings from `CampaignSaveData` back into the live array. If the units enable before that copy, the saved value overwrites the live one. If they enable after, the saved value and the live increments add up. Which happens depends on scene load order, which was not traced. The sets have no such issue.
- `Stat.Day` (1) is set to `Director.CurrentIslandDays` and `Stat.TotalDays` (127) to `TotalDaysInReign` in `Kingdom.OnLevelLoaded` (CONFIRMED). These are handy for a day readout.

---

## 3. 2b: how the game draws its HUD text and numbers

### 3.1 The game's text components

- **`LocalizedText`** (CONFIRMED fields) is the game's text wrapper:
  - `textID` 0x28, `fontCategory` 0x30, `maxWidth` 0x34, `currentTextValue` 0x38;
  - one of three backends, resolved by `GetComponent` in `Initialize`: `_textMesh` 0x48 (`UnityEngine.TextMesh`), `_text` 0x50 (`UnityEngine.UI.Text`, legacy uGUI) or `_textMeshProUGUI` 0x58 (`TMPro.TextMeshProUGUI`).
  
  `SetTextAndFormat` writes through whichever backend is present (CONFIRMED).
- **Fonts are legacy `UnityEngine.Font` assets chosen per language** (CONFIRMED):
  - `Language.current` returns a `Texts` asset with five `FontSettings`: `regularFont` 0x18, `bigTextFont` 0x20, `menuFont` 0x28, `menuAltFont` 0x30, `menuSmallFont` 0x38. These match `LocalizedText.FontCategory` (Regular 0, BigText 1, Menu 2, MenuAlt 3, MenuSmall 4).
  - `FontSettings` = `font` 0x18 (`Font`), `size` 0x20, `allCaps` 0x24, `characterSize` 0x28.
  - `LocalizedText.UpdateText` reads these per category.
  - There is no `TMP_FontAsset` anywhere in `FontSettings`, so TMP is not where the game's pixel font lives (INFERRED).
- **TMP is used only in menus:** `TextMeshProUGUI` / `TMP_Text` appear in five Assembly-CSharp types only: `Engagement`, `LocalizedText`, `LoginScreens`, `Menu` and `SaveWarningScreen` (CONFIRMED by type search). The in-game HUD does not use it.
- **Correction to ECOSYSTEM 2b:**
  - `TMP_Text.set_text` is the wrong primitive for in-game overlay text. Clone a **legacy uGUI `Text`** (or a `LocalizedText` on top of one) and set `UnityEngine.UI.Text.set_text`. For world-space text, use a `TextMesh`.
  - Choose fonts by `FontCategory` from `Language.current`, so other languages keep their own font.
  - `Text` font rendering is Unity's dynamic or bitmap font path. Whether the Kingdom font asset is a bitmap font or a TTF imported with point sampling is an asset question (open, §5). Either way, it is the game's own font at the game's own size.

### 3.2 The day counter

- `InterfaceOverlay` (CONFIRMED fields) is reached through `Game.interfaceOverlay` (backing field 0x68; `Managers.game` 0x80). Its parts:
  - `dayCounter` 0x28 (**`UnityEngine.UI.Text`**) inside `dayCounterPanel` 0x40 (`CanvasGroup`);
  - `gameOverDays` 0x30 and `gameOverText` 0x38 (`Text`);
  - `_gameIntroLocalizedText` 0x88 and `_gameOverMessage` 0x98 (`LocalizedText`);
  - `textGlow` 0x68 and `textDark` 0x78 (`Color`).
- How the counter shows a day (CONFIRMED, `InterfaceOverlay+<DayCounterShow>d__42.MoveNext`):
  1. It turns the number into **roman numerals** (`Util.RomanNumeral(int)`), **lower-cased** (`ToLowerInvariant`).
  2. It writes that string to `dayCounter.text`.
  3. It tints the text with `Director.GetColorByCurrentDayType()` (normal, boss or recovery day colour: `Director.normalDayColor` 0x64, `bossDayColor` 0x74, `recoveryDayColor` 0x84).
  4. It fades the panel in and out with DOTween `DOFade` on the `CanvasGroup`.
  
  `Kingdom.Update` starts it at dawn from island day 2 on (research/AUG-HOOKS.md §15.4).
- **The day counter never draws Arabic digits.** That the Kingdom font draws lower-case letters as roman-numeral glyphs is INFERRED from the lower-casing. **Whether the font has glyphs for 0-9 is open.** A counter that needs digits must check this first (§5). If digits are missing, show counts in lower-case roman numerals, as the game does, or as rows of unit icons.
- Cloning recipe (INFERRED, the 2b proof):
  1. Instantiate `dayCounter`'s GameObject under the same canvas. This keeps the font, size, material and canvas scaling.
  2. Set its `CanvasGroup` alpha (a cloned panel) or `Text.color` directly.
  3. Set `text`.
  4. Position it on whole pixels of the overlay canvas.
  
  No tween: set the alpha at once, or fade in fixed steps if the game's own fade must be matched.

### 3.3 The coin purse

- **The purse has no digits.** It is a physical bag of coin sprites (CONFIRMED fields):
  - `CurrencyBag` has `_front` 0x20, `_back` 0x28 and `_closed` 0x30 (`SpriteRenderer`), `_currencyObjects` 0x60 (`List<BagCurrency>`), pools and `_currentCurrency` 0x70 (`CurrencyMap<int>`), `OwningPlayerId` 0x48 and `CachedInterfaceCam` 0x50.
  - Each coin is a `BagCurrency` with a `Rigidbody2D` (0x50), colliders, `SpriteRendererFX` (0x48) and a `colors` array (0x28). The coins are simulated, falling into the bag.
- `CurrencyBagHandler` holds the bag variants: `_regularBags` 0x20, `_hermesBags` 0x28, `_BigEgyptsBags` 0x30, `_eggBaskets` 0x38 and `_currentPlayerBags` 0x40 (CONFIRMED).
- `CurrencyIndicator` is the coin-slot sprite over a payable: `_renderer` 0x40, `_lockIconSprite` 0x48, `_payable` 0x50, `_index` 0x58, `_playerId` 0x5C (CONFIRMED). It is also a sprite, not a number.
- So the game's in-play HUD has exactly one text readout (the roman day counter) plus intro and game-over text. Every other quantity is shown as sprites. An overlay that wants to "look like the game" should lean on icons and sprite rows, with text only in the day-counter style.

### 3.4 Colour driven by lighting

`BlenderControlledUIColor` drives a UI `Image` only (fields `_parameter` 0x20 (`BlenderColorReference`), `_cameraID` 0x28, `_saturationStrength` 0x2C, `_valueStrength` 0x30, `_valueOffset` 0x34, `_image` 0x38; CONFIRMED). It has no `Text` field, so it tints panel and icon images, not text. The day counter's colour comes from `Director.GetColorByCurrentDayType` instead. For overlay text, copy that colour, or take `textGlow` / `textDark` from `InterfaceOverlay` (INFERRED use).

---

## 4. 2b: unit sprites that can serve as icons

| Source | What | How to reach it | Notes |
|---|---|---|---|
| Live units | the unit's current frame | `SpriteRenderer.sprite` via each class's renderer field: `Archer._spriteRenderer` 0x140, `Worker` 0xA8, `Farmer` 0x88, `Knight` 0xD8, `Pikeman` 0xC8, `JavelinThrower` 0x128, `Beggar` 0x78, `Peasant` 0x50 (CONFIRMED offsets) | Animated frames change every tick. Copy the `Sprite` once while the unit is idle, or use the prefab (next row). `Berserker`, `StableKeeper`, `Ninja` and `Character` have no `SpriteRenderer` field of their own: use `GetComponent<SpriteRenderer>`. |
| Character prefabs | the prefab's serialized default sprite (normally an idle frame, INFERRED) | `Holder` (`Managers.holder` 0x48): `tagCharacterPairs` 0x38 (`Dictionary<string, Character>`), `GetCharacterByTag(string)`. Tags = the job tags in `Character.Professions` (Archer, Worker, Farmer, Knight, Squire, Pikeman, JavelinThrower, Ninja, Berserker, BerserkerLeader, StableKeeper; ECO-CONTENT §1.4) | Prefab `SpriteRenderer.sprite` read through `GetComponent`. Stable across frames, with no live unit needed. Best default for counter icons. |
| `LockIndicator` icons | small purpose-made UI icons drawn in the game's style | `Holder.lockIndicator` 0x78 (prefab). Fields: `_needsPassengerKnight` 0x30, `_needsPassengerHorse` 0x38, `_needsPassengerBallista` 0x40, `_needsPassengerHorn` 0x48, `_needsPassengerBaker` 0x50, `_needsPassengerFarmer` 0x58, `_fleetBoatRequired` 0x60, `_stoneRequiredIcon` 0x20, `_ironRequiredIcon` 0x28 (CONFIRMED) | Already icon-sized and made for HUD bubbles. Covers knight, farmer, horse, ballista and baker. No archer or builder icon here. |
| `UIReferences` | enemy-type icons | `Resources.Load("Data/UIReferences")` (`UIReferences.Inst`, CONFIRMED string and call). Fields: `uiTrollWeak` 0x18, `uiToughTroll` 0x20, `uiOgre` 0x28, `uiSquid` 0x30, `uiBoss` 0x38, `uiKillerBoss` 0x40, `uiStealer` 0x48, `uiBossWithStealer` 0x50, `uiGauntletBoss` 0x58, `uiGreedKnight` 0x60, `uiGreedArcher` 0x68, `uiGreedCrusher` 0x70, `uiUnknownGreed` 0x78, `uiExplosion` 0x80; `GetEnemyTypeSprite(EnemyType)` | Used by the map timeline (`MapTimelineMenu` → `UIReign.SetData`). Loadable at any time with no scene object. Ideal for the director's forecast (the omen) and an enemy row. |

Icons must keep `filterMode = Point`, no mipmaps and the source sprite's pixels-per-unit (ECOSYSTEM 2b, CLAUDE.md art rules). Reusing the game's own `Sprite` objects satisfies this by construction. A copied texture must copy those settings too.

---

## 5. Open

1. Does the in-game font (`Texts.regularFont.font` / `bigTextFont.font` for the current language) have digit glyphs, and is it a bitmap font? Check live (`Font.HasCharacter('0')`) or in the asset pass. This decides between digits and roman numerals for counts.
2. Is the `"Peasant"` tag on peasant GameObjects (a cheaper scan than `GetComponent<Peasant>`)?
3. Scene load order of `Stats.UpdateFromCampaign` versus unit `OnEnable` (only matters if `Stats` is used).
4. The `Actor<Workable>` target field on `Worker`, to split siege crews out of builders.
5. Which `FontCategory` the `dayCounter` `Text` is set up with. It is a plain `Text`, not a `LocalizedText`, so its font is whatever the prefab serialized. Read it live from the clone.
