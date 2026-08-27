# rs-pokegb

A single-file Rust implementation of *just enough emulator to run Pokémon Blue*.
The core structure comes from the original [pokegb](https://github.com/binji/pokegb);
the APU is the DMG half of [SameBoy](https://github.com/LIJI32/SameBoy)'s.

The goal is simple: play one game, Pokémon Blue, and do it freaking well.

Not a general-purpose Game Boy emulator. There is no timer, no serial port, no
STAT interrupt, no CGB, no MBC beyond the two bank registers Blue writes, no
8×16 sprites, no `stop` — Blue reaches none of it. What Blue *does* reach is all
here, link cable aside, down to the DMG's audio glitches.

## Accuracy

rs-pokegb is as accurate as SameBoy at running Pokémon Blue, and that is meant
to be checked rather than believed. Two comparisons, both against SameBoy.

**A 9500-frame scripted playthrough on DMG** (`verify/walk.txt`: five warps,
Oak's cutscene, into his lab):

```
34734080 instructions in lockstep: same cycle, PC, opcode, AF BC DE HL SP, IME, DIV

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
it in one step and then reports mode 3 for a flat 300 dots (1195 of the 6922
STAT samples), and it resolves the sweep unit's overflow check once per APU
block and stamps the mute it causes at the block's first cycle (2 of 1.53M
events). `verify/README.md` has both in full.

**MrWint's world-record TAS, all 317695 frames of it**, replayed on real AGB
firmware from a SameBoy handoff -- the whole game, eight badges, Hall of Fame:

```
game state   317491 frames, 0 mismatches, same final cycle as the movie header

vram, oam, video regs, work RAM, APU regs, HRAM, IO, LY/STAT, IE, CPU,
SRAM, MBC                        314721/314721 frames identical, all twelve
screen                           314407/314721 frames identical
```

Twelve of the thirteen columns are exact over the whole movie. The thirteenth is
the screen, and what is left of it is 314 frames in two named classes: one pixel
at a mid-line boundary, and a band of lines where SameBoy still shows the
previous frame. `verify/tas/README.md` has the movie, the replay, and the
analysis; `plan.md` §4 has the four faults this number came down through and
the eight things that were tried and did nothing.

`verify/README.md` explains the two comparisons, accounts for every difference,
and shows how to reproduce them:

```
verify/run.sh /path/to/patched/SameBoy
```

## Building

```
cargo build --release
```

Put Pokémon Blue next to the binary as `rom.gb`; the save file is `rom.sav`.

| | |
|---|---|
| W A S D | d-pad |
| J / K | A / B |
| Enter / Backspace | Start / Select |
| Left Shift | 5× speed while held |
| Alt+Enter | fullscreen |
