# Headhunter VI

## Hitman's melee throw, in GTA VI

If you've thrown a knife, hammer or wrench in **Hitman: World of Assassination**, you already know how this
works. This mod does basically the same thing in GTA VI on PC:

1. **Aim** with any melee weapon, and the camera **snaps to the target's head**.
2. A **circle on the head** shows that the throw is lined up.
3. **Throw**, and the weapon **homes in on the head**, even if they're moving.
4. **Blades kill, blunt weapons knock out.** Then walk over and pick your weapon up again.

A free, open-source [VIper](https://gitlab.com/viper-mods-group/viper) mod for story mode, game build 1.0.2.1.

## Features

**Throwing**
- **Head lock-on:** the camera snaps to the head and stays on it until you let go of aim. People on
  balconies or down stairs lock just as easily.
- **Circle on the head:** red means a clear throw, amber means something is in the way.
- **Homing throws:** the weapon follows a moving target. Walls, vehicles and bystanders can still stop it.
- **Blades kill, blunt weapons knock out** for a minute. You can force either one in the menu.
- **Quick target switching:** flick the look stick to lock the next person on that side.
- **Animals too:** they can be locked and thrown at. A hit always kills them.
- **Partner protection:** Jason and Lucia are never locked.

**Your weapons**
- **Get them back:** pick a thrown weapon up again like any other, or let it come back by itself (below).
- **Legendary Weapon:** hold a melee weapon and choose this in the menu. Throw it, drop it or lose it, and it is
  back with you about 4 seconds later. Works with things picked up on the spot too, like a pipe. One for Jason
  and one for Lucia, remembered after you quit.
- **Permanent Loadout:** hold any weapon you find, guns too, and add it in the menu. It stays on your weapon
  wheel, and comes back if you lose it. Guns come back only while they fit on your body (two long guns and two
  sidearms), unless Cycle Guns is on.
- **Never two of them:** when a weapon comes back by itself, the one left on the ground goes away.
- **No more dropped bats:** bats, pipes, hammers and machetes are put away when you draw a gun.
- **Extra weapon slots:** carry more weapons per slot, guns included. Take a second one from your vehicle's
  loadout and you keep the first. A weapon you put away yourself stays away.
- **Hide Guns:** the guns on your body aren't seen while your fists are out. They stay on the weapon wheel. You
  can also hide them until you draw them, or turn this off. To hide just one gun, click the left stick on it in
  the weapon wheel.
- **Cycle Guns (Test):** carry more guns and go through them on the wheel with LT and RT. Pistols are at the top,
  SMGs beside it, long guns at the left, also at your vehicle's loadout and at lockers. Off until you turn it on.
- **Refill Ammo:** fills up every gun you carry, from the menu.

**Seek**
- **Finds through walls:** while you use seek (L3 + R3), markers point at things within 60 m. Red is for
  weapons, amber for cash and valuables, blue for collectables.

## Controls

| | Xbox | PlayStation | Mouse |
|---|---|---|---|
| Lock on (hold) | LT | L2 | Right button |
| Throw | RT | R2 | Left button |
| Switch target | Flick the right stick | Flick the right stick | |
| Mod menu | R3 + D-pad down* | R3 + D-pad down* | |

Within 2.5 m, attack is still a normal melee hit.

\* With the `viper.toml` from the download. Without it, the menu is View + D-pad down.

## Settings

Everything is in the mod menu: lock range (10 to 40 m), lock cone, throw speed, impact (Auto, Lethal or
Knockout), camera lock, circle, partner protection, animals, extra slots, weapons to keep equipped,
the Legendary Weapon, the Permanent Loadout, keeping melee weapons, hiding guns, cycling guns and the seek markers.

## Install on LMB

This is the setup the mod was tested on.

1. Download `Headhunter-VI-v0.6.14.zip` from this page's **Releases** and extract it.
2. Close the game.
3. Copy `viper_melee_throw_lock_on.dll` into `%LOCALAPPDATA%\VIper\mods`. Create the folder if it isn't there.
4. Copy `LMB\lmb_throw_loader.dll` into the `mods` folder of your LMB folder, the one with `larp.exe`.
   It is the same file in all my mods. **Replace it if you have one from before 31 December 2026.**
5. Optional: copy `LMB\viper.toml` next to `larp.exe` for the R3 + D-pad down menu. If you already have that
   file, copy the lines over instead.
6. Start the game.

To uninstall, close the game and delete the two DLL files.

**Other runtimes** (Darner, VIctory, LARP and so on) are untested. Install VIper, copy the mod into
`%LOCALAPPDATA%\VIper\mods`, and leave `lmb_throw_loader.dll` out.

**Nothing happens?** Look for `lmb_throw_loader.log` and `viper-melee-throw-lock-on.log` in LMB's `mods`
folder. If they aren't there, check steps 3 and 4. When you report a problem, attach both.

Windows' Smart App Control can block mods like this one, because the files aren't signed. If it does, the mod doesn't
start. Windows then shows a notification, or you can look in Windows Security under App & browser control.

## Known limits

- This is an early version. The seek markers, the animal lock-on, hiding one gun, the Permanent Loadout and
  the gold mark on the Legendary Weapon's card in the wheel have had little testing.
- After you take a weapon from your vehicle, close the wheel for about a second. The one it replaced is only
  equipped again while the wheel is closed.
- Cycle Guns is unfinished. In places where guns are greyed out on the wheel, such as your home, the slot for SMGs
  can still show a pistol, and LT and RT may do nothing there. The numbers and the LT and RT icons don't always show.
- With Hide Guns the gun's sling may still show at times, and Jason may hold his left hand as if he carried a gun.
- Hide Guns takes the guns off your body while your fists are out. Police who are already after you stay after you.
- The Legendary Weapon only comes back: its name, damage and looks stay the same. It may also come back in
  missions that take your weapons away. So may the Permanent Loadout.
- When a melee weapon comes back by itself, any other one exactly like it within 30 m goes away too.
- A weapon still on the ground when the game closes is lost, unless it is your Legendary Weapon.
- Blades, valuables and collectables are recognised by their English names, so some may be missed. If you
  play in another language, set Impact to Lethal or Knockout.
- The game counts a knockout as a death until the person wakes up.
- Mods that change the same weapon limit, such as Unlimited Carry, can undo the extra slots.

## More of my mods

- [Drop Pin Saves QoL](https://github.com/Anonymize242/drop-pin-saves): save anywhere and load right where you were
- [Outfit Swap VI](https://github.com/Anonymize242/outfit-swap-vi): take the clothes of someone who is down, and change on the fly
- [Phone Dialer VI](https://github.com/Anonymize242/phone-dialer-vi): a dial pad on the phone, with police, ambulance, fire and a mechanic
- [Call Vehicle VI](https://github.com/Anonymize242/call-vehicle-vi): have your vehicles brought to you, or put any vehicle next to you

## Building

    rustup target add x86_64-pc-windows-msvc
    cargo build --release --locked

Tests: `cargo test --lib --target <your host target>`. The LMB loader is in `lmb-loader`.

## Credits and licence

GPL-3.0-or-later. Built with [VIper](https://gitlab.com/viper-mods-group/viper), and based in part on its
example mods: `movie/reticle.gfx` comes from `driveby-any-weapon` and `movie/weapons.gfx` from `enemy-marker`.
Their sources are in VIper's `mods/examples`. The pickup search follows `collectibles-highlighter`, the held-weapon lookup
`dual-wield`.

No game files are included. Not affiliated with Rockstar Games, Take-Two Interactive or IO Interactive.
