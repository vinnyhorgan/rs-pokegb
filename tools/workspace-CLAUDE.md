# ~/blue — workspace notes for Claude Code

A Game Boy emulation workspace built around one goal: **make a small, readable
emulator run Pokémon Blue exactly as the most accurate emulator in existence
runs it, and prove it.** That goal has been met. `rs-pokegb/` holds the result
and all the durable knowledge; this file only says what is where.

## What is here

| path | what it is | state |
|---|---|---|
| `rs-pokegb/` | **the project.** Single-file Rust emulator, Blue only, cycle-identical to SameBoy over both tapes. Its own `CLAUDE.md` is the contract — read it before touching anything | git repo, clean |
| `SameBoy/` | the reference emulator, **patched** | modified, see below |
| `gambatte-core/` | `pokemon-speedrunning` fork, the core BizHawk ships; the TAS's own reference | modified, see below |
| `pokegb/` | the original 68-line-ish C++ emulator rs-pokegb is a port of, plus earlier accuracy work of its own | git repo, has local commits |
| `pokered/` | the disassembly. The authority on what the game is *trying* to do — read it before guessing at a symbol or an address | upstream |
| `jitboy/` | a JIT Game Boy emulator, reference reading only | upstream |
| `pokemon_blue.gb` | the ROM. **Never commit it anywhere** | — |
| `cgb_agb_boot.bin` | AGB boot ROM; required for every TAS run | — |
| `blue_317695.bk2` | MrWint's world-record TAS, the source of `rs-pokegb/verify/tas/wr.txt` | — |

## The two modified trees

Neither has its changes committed upstream, and **neither should be committed
in**. Both are captured as patches inside `rs-pokegb`, which is the copy that
survives:

- `SameBoy/` → `rs-pokegb/verify/sameboy.patch`, base commit `213a12c`.
  Regenerate with `cd ~/blue/SameBoy && git diff 213a12c > …/verify/sameboy.patch`.
  It has local commits *and* uncommitted work, so a plain `git diff` silently
  drops half of it — that mistake was live in the repo for weeks.
- `gambatte-core/` → `rs-pokegb/verify/tas/gambatte.patch`, base `5a41a68`.

If either patch and its tree ever disagree, the tree is the truth and the patch
is stale. Regenerate, verify with `git apply --check -R`, and commit the patch
in **rs-pokegb**.

Build SameBoy's tester with `cd ~/blue/SameBoy && make -j8 tester`; the binary
lands at `build/bin/tester/sameboy_tester`. `--length` is in **seconds**.

## Starting work

Everything operational — the verification loops, the instruments, the traps, the
list of plausible changes that were measured and did nothing — is in
`rs-pokegb/CLAUDE.md` and `rs-pokegb/plan.md`. Read both. The single most
important line in them: **never commit a change without measuring both tapes**,
because the most expensive error of the project was a change measured on one.

`~/blue` itself is not a git repository, so this file is not backed up by
anything. Keep it short and keep the real knowledge in `rs-pokegb/`.
