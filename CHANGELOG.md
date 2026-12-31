# Changelog

## v0.6.14

- Fixed: LT and RT made the wheel jump to other slots. The mod moved the right stick to have a gun's name written anew; it no longer touches the stick at all.
- Fixed: the picture, the name and the stats of a gun stayed the old ones with LT and RT.
- Fixed: at a vehicle's loadout and at lockers, the first press in a slot could still bring a gun of the other kind.

## v0.6.13

- Cycle Guns (Test): at a vehicle's loadout, the slot at the top only goes through pistols and the one beside it only through SMGs. Both can still be left empty. Every gun is back in the game's own list as soon as the wheel closes.

## v0.6.12

- Fixed: at a vehicle's loadout the mod pressed LT and RT by itself to skip guns of the other kind, and went past the one wanted or on to an empty slot. It no longer presses anything.

## v0.6.11

- Fixed: after a visit to the vehicle's loadout, pistols and SMGs could be in each other's slot. The mod now goes by where the wheel itself says each slot is.
- Fixed: Hide Guns showed the gun strap with loose ends while a long gun was in the hands.
- Cycle Guns (Test): all long guns are in the slot at the left (9 o'clock). The slot at the bottom has your fists.
- Cycle Guns (Test): at a vehicle's loadout and at lockers, LT and RT go on to the next pistol in the slot at the top, and to the next SMG in the one beside it. Both slots can also be left empty. The two slots for long guns stay as they are there, as each is one gun to take along.

## v0.6.10

- Fixed: the slots for guns still didn't show their numbers ("1 / 2") and LT and RT beside them.
- Cycle Guns (Test): the name in the middle changes at once with LT and RT. The mod no longer moves the stick for that, unless the name stays the old one.
- Cycle Guns (Test): a click with each step.

## v0.6.9

- Fixed: the first time the wheel was opened after loading, the slot beside the top could show a pistol until the wheel was opened again.
- Fixed: the slots for guns didn't say which of your guns they show ("2 / 4") when highlighted. The screen wasn't told that the numbers had changed.
- Fixed: the middle of the wheel could keep the name and the numbers of the last pistol after LT or RT.
- Fixed: Cycle Guns (Test) could change what the wheel of a vehicle's loadout shows. It now leaves that wheel alone.
- Fixed: Hide Guns showed the gun strap without a gun while a pistol or an SMG was drawn.

## v0.6.8

- Fixed: in a vehicle, boats too, the slot beside the top of the wheel could show a pistol. Cycle Guns (Test) now works there as well, for pistols and SMGs. Long guns can't be used in a vehicle and stay as they are.

## v0.6.7

- Cycle Guns (Test): the slots for guns say which of your guns they show ("2 / 4"), as the slot for melee weapons does.
- Cycle Guns (Test): the game writes the name and the numbers of the gun you chose with LT and RT. For that the mod points the wheel at the next slot and back, for a moment.
- Fixed: a throw from cover left the hand without a movement. The mod now waits for the game's own throw, and if there is none the weapon stays in your hand.

## v0.6.6

- Fixed: Cycle Guns (Test) had its two slots swapped when the top one had a gun without a place on the body, so the SMG was at the top and the pistol beside it.
- Fixed: after a start it could take most of a minute before the wheel was changed.
- Fixed: LT and RT did nothing on the two slots for long guns. Each of them now goes through every long gun you carry, also one you just picked up, and shows it.
- The game's own name in the middle of the wheel follows the gun you choose with LT and RT, and so does the picture, also after a gun was drawn with the wheel open.
- An empty slot no longer keeps the other one from being filled.
- Fixed: people and police reacted to guns that Hide Guns had made invisible. With your fists out, the guns are now really off your body, and back as soon as you press the button for the wheel.

## v0.6.5

- Fixed: a second long gun stayed in the left hand while another gun, or none, was drawn. With Hide Guns on it is now out of the hand until you open the wheel.
- Cycle Guns (Test) moves a submachine gun off the top of the wheel by drawing guns for a moment. It needs two pistols, and no wanted level.
- Cycle Guns (Test): LT and RT on the wheel go through your guns, pistols at the top, SMGs in the slot beside it, and long guns at the other two. The top slot always shows a pistol, and the one beside it an SMG, or your fists if you carry none.
- Refill Ammo in the menu fills up every gun you carry.
- Fixed: a pistol put away for lack of room counted as left at the vehicle and did not come back.
- A permanent gun is only given back when there is room for it, so it no longer pushes out another gun.

## v0.6.4

- Fixed: the game could crash just after a gun was drawn. More Guns took another gun off the body with the game's own function and left out a step. That call is gone.
- More Guns is now Cycle Guns (Test), off by default: the game itself takes the other gun off.
- If giving a lost weapon back costs ammo, the rounds are returned. Big drops in ammo are written to the log.

## v0.6.2

- The line showing the throw's path is gone. While you are locked on, only the circle on the head is shown.
- Holding the attack button while locked on throws right away, like a tap. The game's own throwing line no longer has time to show, and the throw has its animation.
- More Guns (Test): carry more than two long guns and two sidearms. A gun gets a place on your body when you draw it, also one you pick up: it no longer disappears when you aim.
- With More Guns, pistols take the top of the wheel and compact submachine guns the place beside it.
- A gun you put away at your vehicle stays there until you take it again. Extra Weapon Slots used to bring it back at once.
- Hide Guns hides the gun strap along with the guns.

## v0.6.1

- Guns no longer leave your hand when you aim. The mod marked guns as equipped that the game had no place for. It now only brings back guns the game itself put on your body: two long guns and two sidearms.
- Guns can be added to the Permanent Loadout. Before, only melee weapons could.

## v0.6.0

- **Permanent Loadout**: hold a weapon you found, guns too, and add it in the mod menu. It stays on your weapon wheel, and comes back if you lose it.

## v0.5.2

- The copy left on the ground really goes away now when a melee weapon comes back to you.

## v0.5.1

- A melee weapon that comes back after you drop or throw it no longer leaves a copy on the ground.
- Pipes, spades and other things picked up on the spot can be given back as legendary weapons.
- The legendary weapon has a gold mark on its card in the weapon wheel while you hold it.

## v0.5.0

- **Legendary Weapon**: make the melee weapon in your hand one that always comes back, whether you throw it, drop it or lose it.

## v0.4.0

- Put one gun out of sight: click the left stick on it in the weapon wheel. You go to fists, and it isn't seen on your body until you draw it again. `stow_gun` does it for the gun in hand from a key.

## v0.3.0

- Hide Guns: guns worn on your body are not seen while your fists are out (or always, or never). They stay on the weapon wheel.
- Weapons taken out of the vehicle count as equipped, so a swap is noticed.

## v0.2.1

- Taking a weapon from the vehicle no longer puts away the one you had in that slot: you carry both. One you put away yourself stays away.
- Weapons stuck on you as put away can be drawn again.

## v0.2.0

- Keep Equipped in the mod menu: choose several weapons of the vehicle's loadout to carry at once, also in the same slot.

## v0.1.0

- Animals can be locked and thrown at too (can be turned off); a hit always kills them.
- Lock onto a person while aiming with a melee weapon, and throw the weapon at them with attack.
- The lock is fixed on the target's head: the camera follows it until aim is released, and a flick of the look stick switches target.
- A circular reticle closes in on the target's head: red is a clear throw, amber is blocked.
- Aim is only LT / L2 / right mouse button, throw only RT / R2 / left mouse button while locked.
- The camera snaps to the head at once, and people above or below lock as readily as those on the level.
- An arc shows the throw's path from beside the thrower's head to the target's; it flattens under low ceilings.
- The thrown weapon homes in on the target; walls, vehicles and props stop it, and someone who steps in the way takes the hit.
- Throws hit the head: sharp weapons kill, blunt weapons knock out for a minute. Both can be forced in the menu.
- Throws use the game's own throw, with its animation; the mod guides the weapon once it has left the hand.
- Thrown weapons stay where they land as the game's own dropped weapons, to be picked up like any other.
- Extra weapon slots: carry more weapons per slot, melee included, and an optional key to cycle melee weapons.
- Big melee weapons (bats, pipes, hammers, machetes) are put away instead of dropped when another weapon is drawn.
- While seek is on, markers point at weapons (red), cash and valuables (amber) and collectables (blue) nearby, through walls too.
- Menu for lock range, lock cone, throw speed, impact, partner protection and the marker.
