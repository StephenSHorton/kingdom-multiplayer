# Crownkit test version

This is a **test version** of the multiplayer mod, not the public release. It has new things in it
that nobody has played much yet, so expect some rough edges.

The public version is 0.1.3. You can always go back to it: see the end of this page.

## Install

1. Keep a copy of your saves: press **Win + R**, paste `%USERPROFILE%\AppData\LocalLow\noio`, press
   Enter, and copy the `KingdomTwoCrowns` folder to your Desktop.
2. Close the game.
3. Unzip the **whole** zip into its own folder and double-click `Install.bat`.
4. The window should end with a yellow line saying **TEST VERSION** and a green line saying
   `installed`. Start the game through Steam as usual.

You can install it over 0.1.3. Your settings file keeps every line you have; the installer only adds
the new settings, all at their defaults, and keeps a copy of your old file next to it.

**Playing together:** everyone needs **this same zip**. 0.1.3, or another test version, is refused
with "Can't join: host runs Crownkit X, you run Y." Everyone also needs the same mods turned on.

## Your settings file

Press **Win + R**, paste `%LOCALAPPDATA%\kingdom-multiplayer\kmp.toml`, press Enter and open it with
Notepad. Save, then start the game again: changes count from the next start. A line that starts with
`#` is a note.

You can also switch mods without the file: open the game's menu (**Esc**, or **Start** on a pad) and
pick **Mods**, under Options. Press a mod to switch it On or Off, then restart the game. Installed
content packs are listed there too. While you host or have joined a co-op game the switches are
locked. If you had an earlier test version, your file may still say `coinfall = false`: switch
Coinfall on there.

## What is new

### On from the start

| What | How it works | To turn it off |
|---|---|---|
| **Villager counter** | Press **Tab** (on a controller **View/Back**, Share on PlayStation) to see how many of each villager you have. Press it again to hide it. | under `[counter]`: `enabled = false` |
| **Off-screen markers** (co-op) | A small portrait at the screen edge shows where a player is who is off your screen. | under `[offscreen]`: `enabled = false` |
| **New steeds** | A chain-gun warhorse and a grey warhorse. See below for how to get them. | under `[mods]`, add a line `content = false` |

In co-op, a mod that one of you has turned off counts as missing, so switch things off together.

### Coinfall (on for new campaigns)

You draft **writs**, upgrades that last until the run ends: after a landing, a blood moon, a fallen
portal, the first day of winter, or five days without a draft. The harder waves of the **threat
director** come on with it.

Start a **new campaign** and it plays with Coinfall. Campaigns you already have stay as they are.
To play without it, switch **Coinfall** off in the **Mods** screen (or set `coinfall = false` under
`[mods]`).

A draft opens in daylight, inside your walls. **Left and right** pick a card, **hold the pay button**
takes it. The game does not pause: **sprint** puts the draft away at once, and **E** (or **R3**, the
right stick click, on a pad) brings it back anywhere in daylight with the same cards. It also goes
away by itself when greed come close or knock coins out of your bag, and at dusk. A small badge in
the top-left corner shows how many drafts wait. When a crown is lost, the run and its writs
end for everyone.

**Playing together:** everyone needs Coinfall on, or the join is refused. The host's campaign is the
one that counts. Each player drafts their own writs on their own screen and pays from their own purse.
Kingdom-wide cards go to a vote: one coin a vote (free with an empty purse), and if nobody votes by
dusk the first card is taken. Any rider's chain gun fires for everyone to see, and only the host's
copy of the rounds does damage.

### The threat director without Coinfall (off until you turn it on)

Night waves that answer to how strong you are.

1. Under `[mods]`, add the line `director = true` (or take the `# ` away in front of it).
2. Under `[director]`, set `opt_in_new = true`. `tier` picks how hard it is, from 0 to 5.
3. Start a new campaign.

### Getting the new steeds

You cannot find them in the game yet. A small helper gives you one:

1. At the top of `kmp.toml`, change `ctl_port = 0` to `ctl_port = 47100`. This opens a test door into
   the game that only programs on your own PC can reach.
2. Start the game and load a campaign (in co-op: the host does this).
3. Alt-Tab out and double-click `Give test steed.bat` in the unzipped folder.
4. When you are done testing, set `ctl_port` back to `0`.

To fire the chain gun, use your steed's ability: **sprint while standing still** and hold it. After
four seconds it overheats and has to cool down. Its rounds stop at your own walls, so ride out.

## What to look for

- Does the game start, and does your old campaign load and look right?
- Tab counter (View/Back on a controller): are the numbers right? Does it get in the way? Does the controller button work on your pad?
- Coinfall: does the first draft of a new campaign show up? Do the buttons work, also on a gamepad?
  Do the writs do what they say? Does **E** / **R3** bring a draft back after sprint put it away, and
  does it go away by itself when greed come close?
- Chain gun: does it fire from your real key, and how does it sound?
- Co-op: coins, steeds and loading screens on every screen; anything one of you sees and others don't.

If something breaks, quit the game and send `kmp.log` from `%LOCALAPPDATA%\kingdom-multiplayer\logs`
and `Player.log` from `%USERPROFILE%\AppData\LocalLow\noio\KingdomTwoCrowns` **before** you start it
again. They hold your Steam ID and Windows user name, so send them only to the person who gave you
this zip.

## Back to 0.1.3

1. Close the game and double-click `Uninstall.bat` in **this** unzipped folder. It takes out the mod
   and the new steeds, and puts your old `kmp.toml` back. If you changed `kmp.toml` after installing,
   it stays as you left it; 0.1.3 ignores the new settings.
2. Run `Install.bat` from the 0.1.3 zip
   ([download](https://github.com/StephenSHorton/kingdom-multiplayer/releases/tag/v0.1.3)).

Your campaigns stay. A small folder `sidecar` with the writs and steeds of your test campaigns stays
in `%LOCALAPPDATA%\kingdom-multiplayer`; 0.1.3 does not read it. A campaign played with Coinfall goes
on without its writs. If a campaign looks wrong, put back the copy of your saves from step 1.
