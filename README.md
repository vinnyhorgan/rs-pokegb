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
F screen       9500/9500 frames identical
T vram         9500/9500 frames identical
O oam          9500/9500 frames identical
R video regs   9500/9500 frames identical
W wram         9498/9500 frames identical   (frames 1-2: dead stack below SP)
P apu regs     9500/9500 frames identical

1532747 of the 1532747 overlapping APU events are identical in kind, channel and value
1532744 of those land on the same 2 MHz APU tick
20 of the 20 LCD on/off transitions land on the same tick

rendered audio: gain ratio 0.9991, waveform correlation 0.9901 over 38.6 s
```

**MrWint's world-record TAS, all 317695 frames of it**, replayed on real AGB
firmware from a SameBoy handoff -- the whole game, eight badges, Hall of Fame:

```
game state   317491 frames, 0 mismatches, same final cycle as the movie header
T vram       314721/314721 frames identical
O oam        314721/314721 frames identical
R video regs 314721/314721 frames identical
W wram       314718/314721 frames identical
F screen     314285/314721 frames identical   (436 frames, one pixel each)
```

The 436 are all the same thing: a video register written mid-scanline lands one
pixel late where `SCX & 7` is 0 and the window is off. Closing it needs a real
pixel FIFO. `verify/tas/README.md` has the movie, the replay, and the analysis.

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
