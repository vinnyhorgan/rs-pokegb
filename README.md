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
to be checked rather than believed. Over an 8000-frame scripted playthrough:

```
F screen       8000/8000 frames identical
T vram         8000/8000 frames identical
O oam          8000/8000 frames identical
R video regs   8000/8000 frames identical
W wram         7998/8000 frames identical   (frames 1-2: RAM Blue has not written yet)
P apu regs     8000/8000 frames identical

1207631 of the 1207631 overlapping APU events are identical in kind, channel and value
1207627 of those land on the same 2 MHz APU tick

rendered audio: gain ratio 0.9992, waveform correlation 0.9894 over 37 s
```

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
