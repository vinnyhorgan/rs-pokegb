# rs-pokegb

A single-file Rust implementation of *just enough emulator to run Pokémon Blue*.
The core structure comes from the original [pokegb](https://github.com/binji/pokegb);
the APU is the DMG half of [SameBoy](https://github.com/LIJI32/SameBoy)'s.

The goal is simple: play one game, Pokémon Blue, and do it freaking well.

One file, ~5200 lines, a third of them comments, no `unsafe`, and four
dependencies — a window, a blitter, a sound device and a ring buffer. None of
them is emulation, and neither is the screenshot encoder or the overlay font.
Of those lines, 2860 are the machine, 1250 are the sound hardware, and 1080 are
the player's side of it: keyboard, save states, rewind, volume, the pause
screen.

Not a general-purpose Game Boy emulator. There is no timer, no serial port, no
STAT interrupt, no CGB games, no MBC beyond the two bank registers Blue writes,
no 8×16 sprites, no `stop` — Blue reaches none of it. (It *can* be a Game Boy
Advance running Blue, because the TAS below is: that is a handful of
`self.agb` branches, not a second machine.) What Blue *does* reach is all
here, link cable aside, down to the DMG's audio glitches.

## Colour

Blue is a DMG game (`$0143` is `$00`) with Super Game Boy enhancement (`$0146`
is `$03`), so there are two different colourings of it and **C** switches
between them:

- **GBC / GBA.** Blue runs in DMG-compatibility mode, and the boot ROM hashes
  the cartridge title to pick one palette for the entire game: blue background,
  red sprites. Nintendo chose it, not Game Freak.
- **Super Game Boy.** The game colours itself. It sends its own palettes over
  the joypad port — one per town, one per Pokémon species, out of the 41 in the
  disassembly's `SuperPalettes` — so Pallet Town, Viridian and Cerulean each
  look different and Charmander is red where Bulbasaur is green. This is the
  only mode whose colour the developers picked.

The window is always the SGB machine, because the game asks once during its own
init and colours the whole run on the answer; C only picks which of the two
palettes gets drawn. The border is not implemented: it needs a 256×224 window,
and the transfers that carry it are received and dropped.

**The SGB path is verified against SameBoy too, and it is the one comparison
that can see a colour** — every other tape here reduces the panel to four
shades, so a palette could be wrong in all of them and nothing would fail. One
was: for months every pixel that was not black or white came out slightly off,
because the 15-bit channels were scaled by bit replication where an SGB uses a
correction curve. `verify/sgb.sh` is the tape, and every column of it is
identical — the palettes, the attribute map, the packet receiver, the rendered
shades and all 9453 colour frames. `plan.md` §8.5 lists the nine faults it
found, every one of them invisible to the other tapes.

## Accuracy

rs-pokegb is as accurate as SameBoy at running Pokémon Blue, and that is meant
to be checked rather than believed. Four tapes, all against SameBoy: the two
below, the Super Game Boy run above, and a second movie described at the end of
this section.

**A 9500-frame scripted playthrough on DMG** (`verify/walk.txt`: five warps,
Oak's cutscene, into his lab):

```
34734080 instructions in lockstep: same cycle, PC, opcode, AF BC DE HL SP,
IME, DIV, LY, STAT mode

screen, VRAM, OAM, video regs, work RAM, APU regs, HRAM, IO, LY/STAT, IE,
CPU, SRAM, MBC                    9500/9500 frames identical, all thirteen
HRAM, IO, LY/STAT, IE, CPU, MBC, work RAM, VRAM, OAM, sampled every
5000 instructions instead of once a frame            6922/6922, all nine

1532747 of the 1532747 overlapping APU events are identical in kind, channel and value
1532745 of those land on the same 2 MHz APU tick
20 of the 20 LCD on/off transitions land on the same tick

rendered audio: gain ratio 0.9991, waveform correlation 0.9956 over 38.6 s
```

Two measurements are not identical, and both are places where SameBoy itself
stops being cycle-exact: it renders a scanline that has objects or a window on
it in one step and then reports mode 3 for a flat 300 dots (1194 of the 6922
STAT samples), and it resolves the sweep unit's overflow check once per APU
block and stamps the mute it causes at the block's first cycle (2 of 1.53M
events). `verify/README.md` has both in full.

**MrWint's world-record TAS, all 317695 frames of it**, replayed on real AGB
firmware from a SameBoy handoff -- the whole game, eight badges, Hall of Fame:

```
game state   frames 198 to 317694, 0 mismatches, same final cycle as the header

screen, vram, oam, video regs, work RAM, APU regs, HRAM, IO, LY/STAT,
IE, CPU, SRAM, MBC               314721/314721 frames identical, all thirteen
```

All thirteen columns are exact over the whole movie, the screen included --
five and a quarter hours of Pokemon Blue played to the credits with no
measurement that separates the two emulators. The screen was the last to fall,
436 frames wrong at the start and none at the end, and getting there meant
replacing the renderer with SameBoy's own machine: a seven-state fetcher and
two pixel FIFOs, stepped one dot at a time. `verify/tas/README.md` has the
movie, the replay, and the analysis; `plan.md` §4 has the six faults it came
down through and the dozen things that were tried and did nothing.

**And a second movie**, the Game End Glitch run — 36057 frames that corrupt
memory and jump into it rather than playing the game. All thirteen columns are
identical over all 35792 of its sampled frames, and 201,523,200 instructions of
lockstep under them. It passed on its first run with no change to the emulator
at all, which is the only evidence here that any of this generalises past the
one movie it was tuned on.

`verify/README.md` explains the two comparisons, accounts for every difference,
and shows how to reproduce them:

```
verify/run.sh /path/to/patched/SameBoy
```

## Playing

```
cargo build --release
./target/release/rs-pokegb purergb.gb
```

With no argument it looks for `purergb.gb` in the working directory — **Pokémon
PureRGB**, the pokered-based romhack this emulator now targets. Stock Blue still
runs, and is still what `verify/` measures against; pass it as an argument. The
battery save is the ROM's name with `.sav` instead, written the moment the game
writes it.

There are no settings, no config file and no key rebinding. **Escape** brings up
a pause screen that lists every key there is, which is the whole of the manual:

| | |
|---|---|
| W A S D | d-pad |
| J / K | A / B |
| Enter / Backspace | Start / Select |
| Shift | 5× speed while held, muted |
| U / I | turbo A / B while held, 15 presses a second |
| Q | rewind, 6× backwards through the last 20 seconds |
| F1 – F4 | save state, to a file beside the ROM |
| 1 – 4 | load state |
| - / = | volume down / up, eleven steps, nought is mute |
| Escape | pause |
| F12 | screenshot, as a 4× PNG beside the ROM |
| Ctrl+R | reset |
| Alt+Enter | fullscreen |
| C | Super Game Boy colours on/off |

Save states are written to `<rom>.state1` … `<rom>.state4` as they are taken, so
they outlive the window; the copy kept in memory is only what makes loading one
instant. Screenshots land beside the ROM too, as `shot-001.png` upwards.

The game keeps running when the window loses focus, and everything held down is
let go of so nothing is stuck when it comes back. It does stop while the window
is *hidden*, because a window manager stops asking a hidden window for frames and
the event loop then stops going round at all — but that is handled where it
happens: more than a quarter of a second of missed time is thrown away rather
than sprinted through, and the sound drains to silence on its own.

`Gb` is one flat struct of plain data, which is why rewind is a ring of clones
of it and a state file is 278 KB of its fields written out in order. The field
lists are written down once and the reader and the writer are generated from
them, so they cannot drift apart — and `PG_STATETEST` in the harness catches a
field left off a list entirely: it saves, runs 240 frames, then restores both a
clone and a state file into the machine that ran on, runs 240 frames from each,
and compares every one against the original — the picture and the sound both, so
that an APU field, whose state never reaches anything the CPU or the panel can
see, is covered as well.
