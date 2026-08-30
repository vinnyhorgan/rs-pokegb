
// ---------------------------------------------------------------------------
// Headless harness.  Everything above this line is rs-pokegb's own source,
// sliced out of src/main.rs by mkharness.py with a handful of one-line hooks
// spliced in; everything below replaces the window and the audio device with
// a scripted input tape and two log streams to diff against SameBoy.
// ---------------------------------------------------------------------------

static mut FRAME: i64 = 0;
// The PC the per-frame sample is taken at: the top of the game's v-blank
// handler, which is the one place both emulators reach on the same instruction.
// Pokemon Blue puts it at $2024, and every tape here uses that.  A romhack built
// from the same disassembly moves it -- pureRGB, for one, is at $1df3 -- and
// with the wrong address nothing is ever sampled, the frame counter never moves
// and PG_FRAMES never ends the run.  PG_VBL is that address in hex.
static mut VBL_PC: u16 = 0x2024;
// A rolling hash of the raw RGBA the panel was actually given.  The shade
// reduction below throws colour away before it is hashed -- deliberately, since
// SameBoy renders its own palette and the AGB boot ROM tints it -- so nothing in
// the two-emulator comparison can see which of PALETTE's two ramps a pixel came
// from.  This is a golden self-comparison instead: the number is checked in, and
// any change to what rs-pokegb puts on screen moves it.
static mut RGBA_HASH: u64 = FNV0;
static mut RGBA_FRAMES: i64 = 0;
static mut RGBA_ON: bool = false;
static mut NEXT: i64 = 1 << 40;
static mut LIMIT: i64 = 1 << 40;
static mut IDX: usize = 0;
static mut SCRIPT: Vec<(String, String)> = Vec::new();
static mut TICK: u64 = 0;
static mut PREV: [u8; 4] = [0; 4];
static mut APULOG: Option<std::io::BufWriter<std::fs::File>> = None;
static mut LCDLOG: Option<std::io::BufWriter<std::fs::File>> = None;
static mut WAV: Option<std::fs::File> = None;
static mut OUT: Option<std::io::BufWriter<std::io::Stdout>> = None;
static mut DUMP: Vec<i64> = Vec::new();

// ---------------------------------------------------------------------------
// BizHawk movie playback.
//
// A movie frame is not "one v-blank": with EqualLengthFrames=false BizHawk runs
// Gambatte for one frame's worth of cycles and stops early if Gambatte blits
// first, and Gambatte's blit schedule moves whenever LCDC bit 7 is written.
// See verify/tas/README.md; this is the same clock the SameBoy harness runs.
// ---------------------------------------------------------------------------
const FRAME_CYCLES: u64 = 70224;
const MODE1_CYCLE: u64 = 144 * 456 - 2;

static mut HWFRAME: i64 = 0;
static mut FRAME_START: u64 = 8;
static mut BLIT_TIME: u64 = 70232;
static mut BLANKLCD: bool = false;
static mut TAS: Vec<(i64, String)> = Vec::new();
static mut TAS_IDX: usize = 0;
static mut TRACE: Option<std::io::BufWriter<std::fs::File>> = None;
/* Instruction-level trace, for finding the first cycle two emulators part. */
static mut EXEC: Option<std::io::BufWriter<std::fs::File>> = None;
static mut EXEC_FROM: i64 = 0;
static mut EXEC_TO: i64 = -1;
static mut HWLIMIT: i64 = 1 << 40;
/* The same records, rolled into one hash per BLOCK_SIZE instructions.  A full
   run of the movie is about 1.4 billion instructions, which is 80 GB as text
   and 21000 lines as block hashes; find the first bad block, then re-run with
   the full trace gated to it. */
const BLOCK_SIZE: u64 = 65536;
static mut BLOCK: Option<std::io::BufWriter<std::fs::File>> = None;
// Both runs start in different places -- SameBoy runs the boot ROM, rs-pokegb
// does not -- so block hashing is armed at the first instruction whose PC is
// PG_BLOCK_AT (default $100, the boot handoff).
static mut BLOCK_ANCHOR: u16 = 0x100;
// PG_EXEC_BLOCK gates the full trace to one block of the block-hash stream and
// its two neighbours, which is how a bad block found by the cheap pass gets read
// at instruction resolution without writing out the other 21000.
static mut EXEC_BLOCK: i64 = -1;
static mut BLOCK_ARMED: bool = false;
static mut BLOCK_HASH: u64 = FNV0;
static mut BLOCK_INDEX: u64 = 0;
static mut BLOCK_CYCLES: u64 = 0;
static mut BLOCK_COUNT: u64 = 0;
static mut LAST_CYCLE: u64 = 0;

// The APU is run lazily, so TICK alone lags the CPU by up to an instruction.
fn now_cycles(gb: &Gb) -> u64 {
    unsafe { TICK * 2 + gb.cycles.wrapping_sub(gb.apu.prev_cycles) as u64 }
}

fn tas_apply(gb: &mut Gb, frame: i64) {
    unsafe {
        while TAS_IDX < TAS.len() && frame >= TAS[TAS_IDX].0 {
            let cmd = &TAS[TAS_IDX];
            let mut k = [false; 8];
            for (i, c) in "DULRSTBA".chars().enumerate() {
                k[i] = cmd.1.contains(c);
            }
            gb.set_keys(k);
            TAS_IDX += 1;
        }
    }
}

fn tas_trace(gb: &Gb, frame: i64) {
    unsafe {
        let Some(f) = &mut TRACE else { return };
        let w = |a: usize| gb.work_ram[a - 0xC000];
        let dex: u32 = (0..19).map(|i| w(0xD2F7 + i).count_ones()).sum();
        let money = (0..3).fold(0u32, |m, i| {
            let b = w(0xD347 + i);
            m * 100 + (b >> 4) as u32 * 10 + (b & 15) as u32
        });
        writeln!(f, "{} t={} div={:04x} map={} y={} x={} party={} dex={} badges={} money={} battle={} press={:02x} held={:02x}",
            frame, now_cycles(gb) / 2, gb.div(), w(0xD35E), w(0xD361), w(0xD362),
            w(0xD163), dex, w(0xD356).count_ones(), money, w(0xD057),
            gb.io[0x100 + 0xB3], gb.io[0x100 + 0xB4]).unwrap();
    }
}

fn harness_finish() -> ! {
    unsafe {
        if BLOCK_COUNT != 0 {
            // the tail block, so a short run is not silently one block short
            let f = BLOCK.as_mut().unwrap();
            writeln!(f, "{} {} {:016x} {}", BLOCK_INDEX, BLOCK_COUNT, BLOCK_HASH, BLOCK_CYCLES).unwrap();
        }
        for f in [&mut BLOCK, &mut TRACE, &mut EXEC, &mut APULOG, &mut LCDLOG, &mut PXLOG] {
            if let Some(f) = f { f.flush().unwrap(); }
        }
        if let Some(f) = &mut OUT { f.flush().unwrap(); }
        if let Ok(path) = std::env::var("PG_RGBA") {
            std::fs::write(path, format!("{} frames of rgba, hash {:016x}\n",
                RGBA_FRAMES, RGBA_HASH)).unwrap();
        }
    }
    std::process::exit(0)
}

// A boundary ends the frame HWFRAME names -- log that one, then move to the
// next and give it the movie's input, which is the order BizHawk uses.
fn tas_boundary(gb: &mut Gb, at: u64) {
    unsafe {
        FRAME_START = at;
        tas_trace(gb, HWFRAME);
        HWFRAME += 1;
        tas_apply(gb, HWFRAME);
        if HWFRAME >= HWLIMIT {
            harness_finish();
        }
    }
}

// Take whichever of the pending blit and the frame cap comes first.  Both times
// are exact, so there is no ordering slack to get wrong.
fn tas_clock(gb: &mut Gb) {
    unsafe {
        if TRACE.is_none() && TAS.is_empty() {
            return;
        }
        let now = now_cycles(gb);
        loop {
            let cap = FRAME_START + FRAME_CYCLES;
            if BLIT_TIME <= cap {
                if now < BLIT_TIME {
                    return;
                }
                let lcden = gb.io[LCDC] & 128 != 0;
                let fire = lcden || BLANKLCD;
                let at = BLIT_TIME;
                BLANKLCD = !lcden;
                BLIT_TIME += FRAME_CYCLES;
                if fire {
                    tas_boundary(gb, at);
                }
            } else {
                if now < cap {
                    return;
                }
                tas_boundary(gb, cap);
            }
        }
    }
}

// Called just before LCDC bit 7 changes, with the old register still in place.
fn tas_lcdc(gb: &mut Gb) {
    unsafe {
        if TRACE.is_none() && TAS.is_empty() {
            return;
        }
        tas_clock(gb);
        let cc = now_cycles(gb);
        BLIT_TIME = if gb.io[LCDC] & 128 == 0 {
            // about to be turned on
            cc + MODE1_CYCLE + if BLANKLCD { 0 } else { FRAME_CYCLES }
        } else {
            cc + 4 * 456
        };
    }
}

// One line per pixel the PPU puts on the panel, for one chosen frame and line:
// dot, lcd_x, position_in_line.  The same three numbers SameBoy's SB_PXLOG
// writes, so a scanline can be read back side by side.
static mut PXLOG: Option<std::io::BufWriter<std::fs::File>> = None;
static mut PXLOG_FRAME: i64 = -1;
static mut PXLOG_LINE: i64 = -1;

fn harness_pxlog(gb: &Gb) {
    unsafe {
        if FRAME + 1 != PXLOG_FRAME || gb.line as i64 != PXLOG_LINE {
            return;
        }
        if let Some(f) = &mut PXLOG {
            writeln!(f, "{} {} {}", gb.ppu_dot, gb.lcd_x, gb.pil).unwrap();
        }
    }
}

fn harness_dotlog(gb: &Gb) {
    unsafe {
        if FRAME + 1 != PXLOG_FRAME || gb.line as i64 != PXLOG_LINE {
            return;
        }
        if let Some(f) = &mut PXLOG {
            writeln!(f, "D {} pil={} x={} fs={} sz={} wx={} wy={} lcdc={:02x} wxr={}",
                gb.ppu_dot, gb.pil, gb.lcd_x, gb.fetch_state, gb.bg_size,
                gb.wx_trig as u8, gb.wy_trig as u8, gb.io[LCDC], gb.io[331]).unwrap();
        }
    }
}

fn harness_objlog(gb: &Gb, xm: u8) {
    unsafe {
        if FRAME + 1 != PXLOG_FRAME || gb.line as i64 != PXLOG_LINE {
            return;
        }
        if let Some(f) = &mut PXLOG {
            writeln!(f, "O {} xm={} ox={} pil={}", gb.ppu_dot, xm,
                gb.objs[gb.n_objs as usize - 1][1], gb.pil).unwrap();
        }
    }
}

// mirrors the log inside SameBoy's update_sample: the moment a channel's DAC
// input changes, stamped with the 2 MHz APU tick it changed on
fn harness_sample(ch: usize, value: u8) {
    unsafe {
        if let Some(f) = &mut APULOG {
            if PREV[ch] != value {
                PREV[ch] = value;
                writeln!(f, "S {} {} {}", TICK, ch, value).unwrap();
            }
        }
    }
}

// mirrors the log at the top of SameBoy's GB_apu_write
fn harness_apu_write(reg: usize, value: u8) {
    unsafe {
        if let Some(f) = &mut APULOG {
            writeln!(f, "W {} {:02x} {:02x}", TICK, reg - 256, value).unwrap();
        }
    }
}

// channel 1's frequency after a sweep step, to catch a sweep that drifts
fn harness_sweep(freq: u16) {
    unsafe {
        if let Some(f) = &mut APULOG {
            writeln!(f, "Q {} 0 {}", TICK, freq).unwrap();
        }
    }
}

// the inputs to NR43's LFSR glitch, which is where the noise channel is easiest
// to get subtly wrong
fn harness_nr43(gb: &Gb, old: u8, new: u8, counter: u16, ob: bool, gl: bool, nb: bool) {
    unsafe {
        if let Some(f) = &mut APULOG {
            writeln!(f, "N {} {:02x}{:02x} {:04x}{}{}{} {:04x} {}{}", TICK, old, new, counter,
                ob as u8, gl as u8, nb as u8, gb.apu.noise.lfsr, gb.apu.active[3] as u8,
                gb.apu.noise.volume).unwrap();
        }
    }
}

// every change of LCDC bit 7, stamped like the APU events.  Pokemon turns the
// LCD off while it builds a map, and a DMG shows a blank white panel for as
// long as it stays off, so this is the flash you see walking into a building.
fn harness_lcdc(gb: &mut Gb, val: u8) {
    if (gb.io[LCDC] ^ val) & 128 != 0 {
        tas_lcdc(gb);
    }
    unsafe {
        if let Some(f) = &mut LCDLOG {
            if (gb.io[LCDC] ^ val) & 128 != 0 {
                let tick = TICK + (gb.cycles.wrapping_sub(gb.apu.prev_cycles) as u64) / 2;
                writeln!(f, "{} {}", tick, (val >> 7) & 1).unwrap();
            }
        }
    }
}

const FNV0: u64 = 1469598103934665603;

fn fnv_into(mut h: u64, bytes: impl Iterator<Item = u8>) -> u64 {
    for b in bytes {
        h = (h ^ b as u64).wrapping_mul(1099511628211);
    }
    h
}

fn fnv(bytes: impl Iterator<Item = u8>) -> u64 {
    fnv_into(FNV0, bytes)
}


// The IO registers rs-pokegb actually models, as indices into gb.io (FF00 is
// 256).  LY and STAT are deliberately not here: both emulators evaluate the PPU
// lazily, so those two get their own column (L) where a phase difference names
// itself instead of poisoning everything else.  DIV is not here either -- the
// full 16-bit counter goes in C, which is strictly stronger than FF04.
const IO_SET: [usize; 16] = [
    256, 257, 261, 262, 263, 271,
    320, 322, 323, 325, 326, 327, 328, 329, 330, 331,
];

// Everything the narrow six-hash sample used to miss.  Emitted as separate
// columns so a failure names the region rather than just saying "something".
fn harness_wide(gb: &Gb, kind: &str, index: i64, with_sram: bool) {
    unsafe {
        let out = OUT.as_mut().unwrap();
        let hh = fnv(gb.io[384..511].iter().copied());
        let ih = fnv(IO_SET.iter().map(|&i| match i {
            // only the two select bits of the joypad register are written; the
            // rest is the key matrix, which the tape drives separately
            256 => gb.io[i] & 0x30,
            271 => gb.io[i] & 0x1F,
            _ => gb.io[i],
        }));
        // the same value the CPU's STAT read gives, minus the enable bits
        // rs-pokegb does not model
        let mode = gb.stat_mode();
        let lh = fnv([gb.io[LY], mode].into_iter());
        let eh = fnv([gb.io[IE]].into_iter());
        // reg8 is laid out C B E D L H F A; SameBoy's order is AF BC DE HL SP
        let ch = fnv([gb.reg8[6], gb.reg8[7], gb.reg8[0], gb.reg8[1],
                      gb.reg8[2], gb.reg8[3], gb.reg8[4], gb.reg8[5],
                      gb.sp as u8, (gb.sp >> 8) as u8, gb.ime as u8, 0,
                      gb.div() as u8, (gb.div() >> 8) as u8].into_iter());
        let bank = (gb.rom1 >> 14) & 0x7F;
        let mh = fnv([bank as u8, (bank >> 8) as u8, (gb.extrambank >> 13) as u8].into_iter());
        write!(out, "{} {} H {:016x} I {:016x} L {:016x} E {:016x} C {:016x} M {:016x}",
            kind, index, hh, ih, lh, eh, ch, mh).unwrap();
        // The small columns go out in the clear as well: they are what a failure
        // has to be read in, and hashing them only to dump them again later is a
        // round trip through a second run of a seven-minute emulator.
        write!(out, " pc {:04x} raw ", gb.pc).unwrap();
        for &i in IO_SET.iter() {
            let v = match i { 256 => gb.io[i] & 0x30, 271 => gb.io[i] & 0x1F, _ => gb.io[i] };
            write!(out, "{:02x}", v).unwrap();
        }
        write!(out, " ").unwrap();
        for b in [gb.reg8[6], gb.reg8[7], gb.reg8[0], gb.reg8[1], gb.reg8[2], gb.reg8[3],
                  gb.reg8[4], gb.reg8[5], gb.sp as u8, (gb.sp >> 8) as u8, gb.ime as u8, 0] {
            write!(out, "{:02x}", b).unwrap();
        }
        write!(out, "{:04x} {:02x}{:02x} {:02x} {:02x}",
            gb.div(), gb.io[LY], mode, gb.io[IE], bank).unwrap();
        if with_sram {
            write!(out, " S {:016x}", fnv(gb.extram.iter().copied())).unwrap();
        } else {
            write!(out, " W {:016x} T {:016x} O {:016x}",
                fnv(gb.work_ram[0..8192].iter().copied()),
                fnv(gb.video_ram.into_iter()),
                fnv(gb.io[0..160].iter().copied())).unwrap();
        }
        writeln!(out).unwrap();
    }
}

// One sample per frame is one sample per ~70000 cycles, which cannot see a
// divergence that heals before the next v-blank.  This second stream fires
// every PG_SAMPLE instructions from the first $2024, so its phase inside the
// frame walks and eventually covers the whole of it.
static mut SAMPLE_EVERY: i64 = 0;
static mut SAMPLE_COUNT: i64 = -1;
static mut SAMPLE_INDEX: i64 = 0;

// Hashes are taken at PC 0x2024 -- the top of Pokemon's v-blank handler, which
// is a point both emulators reach in the same instruction, unlike "a frame".
// Everything the SGB colours Blue with, once a frame, in the format
// Tester/main.c's sb_sgb_state writes -- one hash per region, so a failure
// names the region instead of just saying the screen is wrong.
//
// `rgb` is the only column in this repository that can see a colour at all.
// Every other column of every other tape reduces the panel to four shades, so
// a palette could be wrong in all of them and nothing would fail.
fn harness_sgb(gb: &Gb) -> String {
    let mut ph = FNV0;
    for v in gb.sgb.pal.iter() {
        ph = fnv_into(ph, [*v as u8, (*v >> 8) as u8].into_iter());
    }
    let mut nh = FNV0;
    for v in gb.sgb.ram_pal.iter() {
        nh = fnv_into(nh, [*v as u8, (*v >> 8) as u8].into_iter());
    }
    let ah = fnv(gb.sgb.attr.iter().copied());
    // Three channels, not the packed word: SameBoy's tester packs
    // r<<24|g<<16|b<<8 and this packs 0xFF<<24|r<<16|g<<8|b, so hashing the
    // words compares the two packings and never the colour.
    // Red first, to match the tester.  gb.screen is 0xAABBGGRR -- red in the
    // *low* byte -- and SameBoy's bitmap is r<<24|g<<16|b<<8, so the obvious
    // shift order gets the two ends of the pixel the wrong way round.  Read
    // BGR against RGB and only the greys, where r == b, ever agree.
    let ch = fnv(gb.screen.iter().flat_map(|p| [*p as u8, (*p >> 8) as u8, (*p >> 16) as u8]));
    let eh = fnv(gb.sgb.frozen.iter().map(|s| s & 3));
    // The receiver itself.  `disable_commands` is SameBoy's GBS-player flag and
    // is never set for a cartridge, so it goes in as a constant zero to keep
    // the two hashes over the same fields in the same order.
    let mut mh = fnv(([
        gb.sgb.mask, gb.sgb.xfer, gb.sgb.dest, gb.sgb.players, gb.sgb.player,
        gb.sgb.ready_pulse as u8, gb.sgb.ready_write as u8, gb.sgb.ready_stop as u8, 0,
        gb.sgb.bits as u8, (gb.sgb.bits >> 8) as u8,
    ]).into_iter());
    mh = fnv_into(mh, gb.sgb.cmd.iter().copied());
    format!("pal {ph:016x} attr {ah:016x} ram {nh:016x} rgb {ch:016x} eff {eh:016x} recv {mh:016x}")
}

fn harness_step(gb: &mut Gb) {
    tas_clock(gb);
    unsafe {
        let want_exec = EXEC.is_some() && if EXEC_BLOCK >= 0 {
            BLOCK_INDEX as i64 >= EXEC_BLOCK - 1 && BLOCK_INDEX as i64 <= EXEC_BLOCK + 1
        } else {
            FRAME >= EXEC_FROM && (EXEC_TO < 0 || FRAME <= EXEC_TO)
        };
        if want_exec || BLOCK.is_some() {
            let dispatching = gb.ime && gb.io[IF] & gb.io[IE] & 1 != 0;
            if BLOCK.is_some() && !BLOCK_ARMED && !gb.halt && !dispatching && gb.pc == BLOCK_ANCHOR {
                BLOCK_ARMED = true;
                LAST_CYCLE = now_cycles(gb);
            }
            if !gb.halt && !dispatching && (want_exec || BLOCK_ARMED) {
                // One record per executed instruction.  The cycle goes out as a
                // delta, not an absolute: rs-pokegb has no boot ROM, so the two
                // machines agree on how long everything takes but not on when
                // the clock started.
                let now = now_cycles(gb);
                let d = (now - LAST_CYCLE) as u32;
                LAST_CYCLE = now;
                let op = gb.peek(gb.pc);
                let ime = (gb.ime || gb.ei_delay) as u8;
                let (af, bc, de, hl) = (
                    u16::from_le_bytes([gb.reg8[6], gb.reg8[7]]),
                    u16::from_le_bytes([gb.reg8[0], gb.reg8[1]]),
                    u16::from_le_bytes([gb.reg8[2], gb.reg8[3]]),
                    u16::from_le_bytes([gb.reg8[4], gb.reg8[5]]));
                if want_exec {
                    let f = EXEC.as_mut().unwrap();
                    writeln!(f, "{} {:04x} {:02x} {:04x} {:04x} {:04x} {:04x} {:04x} {} {:04x} {:02x} {}",
                        d, gb.pc, op, af, bc, de, hl, gb.sp, ime, gb.div(),
                        gb.io[LY], gb.stat_mode()).unwrap();
                }
                if BLOCK_ARMED {
                    let mut rec = [0u8; 22];
                    rec[0..4].copy_from_slice(&d.to_le_bytes());
                    rec[4..6].copy_from_slice(&gb.pc.to_le_bytes());
                    rec[6] = op;
                    for (i, v) in [af, bc, de, hl, gb.sp].iter().enumerate() {
                        rec[7 + i * 2..9 + i * 2].copy_from_slice(&v.to_le_bytes());
                    }
                    rec[17] = ime;
                    rec[18..20].copy_from_slice(&gb.div().to_le_bytes());
                    // LY and the STAT mode bits, on every instruction.  The
                    // frame and periodic samples check these too, but only
                    // 16422 times in a run of 34.8 million instructions; the
                    // PPU can be a dot out for a whole scanline and slip
                    // between two samples.  Hashing them here checks them at
                    // exactly the resolution the CPU can observe them.
                    rec[20] = gb.io[LY];
                    // Modes 1 and 2 only.  SameBoy renders a line in one batch
                    // and holds STAT at mode 3 for the whole batch -- an exact
                    // length when the line has no objects or window, a
                    // deliberate 300-dot over-estimate when it does -- so
                    // within a rendered line there is no dot for rs-pokegb to
                    // agree on, and mode 0 against mode 3 is noise.  Modes 1
                    // and 2 are outside every batch and are exact.  The frame
                    // and periodic samples already exclude the same class via
                    // the b flag.
                    let m = gb.stat_mode();
                    rec[21] = if m == 1 || m == 2 { m } else { 0xFF };
                    BLOCK_HASH = fnv_into(BLOCK_HASH, rec.into_iter());
                    BLOCK_CYCLES += d as u64;
                    BLOCK_COUNT += 1;
                    if BLOCK_COUNT == BLOCK_SIZE {
                        let f = BLOCK.as_mut().unwrap();
                        writeln!(f, "{} {} {:016x} {}", BLOCK_INDEX, BLOCK_COUNT,
                            BLOCK_HASH, BLOCK_CYCLES).unwrap();
                        BLOCK_INDEX += 1;
                        BLOCK_HASH = FNV0; BLOCK_COUNT = 0; BLOCK_CYCLES = 0;
                    }
                }
            }
        }
    }
    unsafe {
        let dispatching = gb.ime && gb.io[IF] & gb.io[IE] & 1 != 0;
        if SAMPLE_COUNT >= 0 && !gb.halt && !dispatching {
            SAMPLE_COUNT += 1;
            if SAMPLE_COUNT >= SAMPLE_EVERY {
                SAMPLE_COUNT = 0;
                SAMPLE_INDEX += 1;
                harness_wide(gb, "Y", SAMPLE_INDEX, false);
            }
        }
    }
    if gb.pc != unsafe { VBL_PC } {
        return;
    }
    unsafe {
        FRAME += 1;
        let out = OUT.as_mut().unwrap();
        // SameBoy renders ARGB; compare the four shades, not the palette entries
        let shade = |p: u32| {
            let b = p.to_le_bytes();
            let (r, g, bl) = (b[2] as u32, b[1] as u32, b[0] as u32);
            if r > 200 && g > 200 && bl > 200 { 0u8 }
            else if r < 60 && g < 60 && bl < 60 { 3 }
            else if r + g + bl > 330 { 1 } else { 2 }
        };
        // On an SGB the panel carries the game's own palettes, so classifying
        // it by brightness says nothing.  The shade the PPU produced is kept
        // separately, and that is what SameBoy's screen_buffer holds.  Every
        // instrument that reduces the frame to four values reads it through
        // here -- getting this right in the hash and wrong in the dump costs an
        // afternoon of chasing a difference that is not in the emulator.
        let shade_at = |i: usize| -> u8 {
            if gb.sgb.on { gb.sgb.shade[i] & 3 } else { shade(gb.screen[i]) }
        };
        let sh = fnv((0..23040).map(shade_at));
        if RGBA_ON {
            let mut h = RGBA_HASH;
            for p in gb.screen.iter() {
                h = (h ^ *p as u64).wrapping_mul(1099511628211);
            }
            RGBA_HASH = h;
            RGBA_FRAMES += 1;
        }
        // PG_SDUMP reduces to four shades and so is blind to every palette.
        // PG_CDUMP writes the RGBA the window would actually show.
        if let Ok(w) = std::env::var("PG_CDUMP") {
            let lo: i64 = w.parse().unwrap();
            let hi: i64 = std::env::var("PG_CDUMP_TO").ok()
                .and_then(|v| v.parse().ok()).unwrap_or(lo);
            if FRAME >= lo && FRAME <= hi {
                let mut v = Vec::with_capacity(23040 * 3);
                for p in gb.screen.iter() {
                    v.extend_from_slice(&[*p as u8, (*p >> 8) as u8, (*p >> 16) as u8]);
                }
                let mut f = std::fs::File::create(format!("cdump_{}.ppm", FRAME)).unwrap();
                f.write_all(b"P6\n160 144\n255\n").unwrap();
                f.write_all(&v).unwrap();
            }
        }
        if let Ok(w) = std::env::var("PG_SDUMP") {
            let lo: i64 = w.parse().unwrap();
            let hi: i64 = std::env::var("PG_SDUMP_TO").ok()
                .and_then(|v| v.parse().ok()).unwrap_or(lo);
            if FRAME >= lo && FRAME <= hi {
                let v: Vec<u8> = (0..23040).map(shade_at).collect();
                std::fs::write(format!("sdump_{}.bin", FRAME), &v).unwrap();
            }
        }
        let th = fnv(gb.video_ram.into_iter());
        let oh = fnv(gb.io[0..160].iter().copied().chain([gb.io[322], gb.io[323]]));
        let rh = fnv([320usize, 322, 323, 327, 328, 329, 330, 331].into_iter().map(|i| gb.io[i]));
        let wh = fnv(gb.work_ram[0..8192].iter().copied());
        if let Ok(w) = std::env::var("PG_WDUMP") {
            if FRAME == w.parse::<i64>().unwrap() {
                std::fs::write("wdump.bin", &gb.work_ram[0..8192]).unwrap();
            }
        }
        if std::env::var("PG_VLOG").is_ok() {
            static mut PREVV: [u8; 8192] = [0; 8192];
            static mut ARMED: bool = false;
            if !ARMED { PREVV = gb.video_ram; ARMED = true; }
            for i in 0..8192 {
                if PREVV[i] != gb.video_ram[i] {
                    eprintln!("V {} {:04x} {:02x}->{:02x}", FRAME, 0x8000 + i, PREVV[i], gb.video_ram[i]);
                    PREVV[i] = gb.video_ram[i];
                }
            }
        }
        if let Ok(w) = std::env::var("PG_VDUMP") {
            if FRAME == w.parse::<i64>().unwrap() {
                std::fs::write("vdump.bin", &gb.video_ram).unwrap();
            }
        }
        let ah = fnv(gb.io[272..320].iter().copied());
        writeln!(out, "P {} {:016x}", FRAME, ah).unwrap();
        writeln!(out, "T {} {:016x} O {:016x} R {:016x} W {:016x}", FRAME, th, oh, rh, wh).unwrap();
        writeln!(out, "F {} {:016x} div {:02x} divc {:04x} rng {:02x} {:02x}",
            FRAME, sh, gb.io[260], gb.div(), gb.io[467], gb.io[468]).unwrap();
        if gb.sgb.on {
            writeln!(out, "G {} {}", FRAME, harness_sgb(gb)).unwrap();
        }
        harness_wide(gb, "X", FRAME, true);
        if SAMPLE_EVERY != 0 && SAMPLE_COUNT < 0 { SAMPLE_COUNT = 0; SAMPLE_INDEX = 0; }

        // The APU stages its samples in gb.apu.out and expects whoever asked
        // for them to take them away each frame; in the emulator proper that is
        // the window layer feeding the sound card, and here it is this.
        if let Some(f) = &mut WAV {
            let mut buf = Vec::new();
            for s in gb.apu.out.drain(..) {
                buf.extend_from_slice(&((s * 32767.0) as i16).to_le_bytes());
            }
            f.write_all(&buf).unwrap();
        }

        if DUMP.contains(&FRAME) {
            for y in 0..144 {
                let row: String = (0..160)
                    .map(|x| (b'0' + shade_at(y * 160 + x)) as char)
                    .collect();
                writeln!(out, "| {row}").unwrap();
            }
            writeln!(out, "+ frame {FRAME} map {:02x} y {} x {}", gb.work_ram[0x135e],
                gb.work_ram[0x1361], gb.work_ram[0x1362]).unwrap();
        }

        while IDX < SCRIPT.len() && FRAME >= NEXT {
            let cmd = SCRIPT[IDX].1.clone();
            let mut k = [false; 8];
            for (i, c) in "DULRSTBA".chars().enumerate() {
                k[i] = cmd.contains(c);
            }
            assert!(cmd == "." || cmd.chars().all(|c| "DULRSTBA".contains(c)), "unsupported {cmd}");
            gb.set_keys(k);
            IDX += 1;
            if IDX < SCRIPT.len() {
                NEXT = SCRIPT[IDX].0.parse().unwrap();
            }
        }
        if FRAME >= LIMIT {
            harness_finish();
        }
    }
}

fn main() {
    unsafe {
        OUT = Some(std::io::BufWriter::new(std::io::stdout()));
        if let Ok(p) = std::env::var("PG_SCRIPT") {
            let t = std::fs::read_to_string(p).unwrap();
            let w: Vec<&str> = t.split_whitespace().collect();
            SCRIPT = w.chunks(2).map(|c| (c[0].to_string(), c[1].to_string())).collect();
            if !SCRIPT.is_empty() { NEXT = SCRIPT[0].0.parse().unwrap(); }
        }
        if let Ok(f) = std::env::var("PG_FRAMES") { LIMIT = f.parse().unwrap(); }
        if let Ok(v) = std::env::var("PG_VBL") { VBL_PC = u16::from_str_radix(&v, 16).unwrap(); }
        RGBA_ON = std::env::var("PG_RGBA").is_ok();
        if let Ok(f) = std::env::var("PG_SAMPLE") { SAMPLE_EVERY = f.parse().unwrap(); }
        if let Ok(d) = std::env::var("PG_DUMP") {
            DUMP = d.split(',').map(|v| v.parse().unwrap()).collect();
        }
        if let Ok(p) = std::env::var("PG_APU") {
            APULOG = Some(std::io::BufWriter::new(std::fs::File::create(p).unwrap()));
        }
        if let Ok(p) = std::env::var("PG_LCD") {
            LCDLOG = Some(std::io::BufWriter::new(std::fs::File::create(p).unwrap()));
        }
        if let Ok(p) = std::env::var("PG_TAS") {
            let t = std::fs::read_to_string(p).unwrap();
            let w: Vec<&str> = t.split_whitespace().collect();
            TAS = w.chunks(2).map(|c| (c[0].parse().unwrap(), c[1].to_string())).collect();
        }
        if let Ok(f) = std::env::var("PG_HWFRAMES") { HWLIMIT = f.parse().unwrap(); }
        if let Ok(p) = std::env::var("PG_EXEC") {
            EXEC = Some(std::io::BufWriter::new(std::fs::File::create(p).unwrap()));
            if let Ok(v) = std::env::var("PG_EXEC_FROM") { EXEC_FROM = v.parse().unwrap(); }
            if let Ok(v) = std::env::var("PG_EXEC_TO") { EXEC_TO = v.parse().unwrap(); }
            if let Ok(v) = std::env::var("PG_EXEC_BLOCK") { EXEC_BLOCK = v.parse().unwrap(); }
        }
        if let Ok(p) = std::env::var("PG_BLOCK") {
            BLOCK = Some(std::io::BufWriter::new(std::fs::File::create(p).unwrap()));
            if let Ok(v) = std::env::var("PG_BLOCK_AT") {
                BLOCK_ANCHOR = u16::from_str_radix(v.trim_start_matches("0x"), 16).unwrap();
            }
        }
        if let Ok(p) = std::env::var("PG_TRACE") {
            TRACE = Some(std::io::BufWriter::new(std::fs::File::create(p).unwrap()));
        }
    }
    let rom = std::fs::read("rom.gb").unwrap();
    let extram = match std::env::var("PG_SAV") {
        Ok(p) => std::fs::read(p).unwrap(),
        Err(_) => vec![0xFF; 32768],
    };
    let mut gb = Gb::new(rom, extram);
    // rs-pokegb has no boot ROM, so start it where the AGB firmware left off:
    // the movie was recorded on a machine that had already spent ~186 frames in
    // the boot ROM, and DIV -- which Pokemon's RNG reads live -- has been free
    // running the whole time.
    // The halted dispatch cycle is CGB/AGB behaviour; the movie needs it, a DMG
    // comparison must not have it.
    gb.agb = std::env::var("PG_AGB").is_ok();
    // PG_SGB makes the machine an SGB: the game then finds it with CheckSGB and
    // sends its own palettes.  Off by default, so every tape here runs the
    // machine it has always run.
    gb.sgb.on = std::env::var("PG_SGB").is_ok();
    // The machine stays an SGB either way; this is the display toggle the
    // window binds to C.
    gb.sgb.show = std::env::var("PG_SGB_GBC").is_err();
    if let Ok(p) = std::env::var("PG_HANDOFF") {
        let text = std::fs::read_to_string(p).unwrap();
        let num = |k: &str| -> u64 {
            let l = text.lines().find(|l| l.starts_with(&format!("{k} "))).unwrap();
            l[k.len() + 1..].trim().parse().unwrap()
        };
        unsafe {
            TICK = num("tick");
            FRAME_START = num("frame_start");
            BLIT_TIME = num("blit_time");
            BLANKLCD = num("blanklcd") != 0;
            HWFRAME = num("hwframe") as i64;
        }
        gb.set_div(num("div") as u16);
        let regs: Vec<u16> = text.lines().find(|l| l.starts_with("regs "))
            .unwrap()[5..].split_whitespace().map(|v| v.parse().unwrap()).collect();
        // reg8 is laid out C B E D L H F A
        gb.reg8 = [regs[1] as u8, (regs[1] >> 8) as u8, regs[2] as u8, (regs[2] >> 8) as u8,
                   regs[3] as u8, (regs[3] >> 8) as u8, regs[0] as u8, (regs[0] >> 8) as u8];
        gb.sp = regs[4];
        gb.ime = regs[5] != 0;
        gb.pc = regs[6];
        let bytes = |k: &str| -> Vec<u8> {
            let l = text.lines().find(|l| l.starts_with(&format!("{k} "))).unwrap();
            let h = &l[k.len() + 1..];
            (0..h.len() / 2).map(|i| u8::from_str_radix(&h[i * 2..i * 2 + 2], 16).unwrap()).collect()
        };
        // io covers FE00-FFFF: OAM, then FF00 at 256
        gb.io[256..256 + 0x80].copy_from_slice(&bytes("io"));
        gb.io[256 + 0x80..256 + 0xFF].copy_from_slice(&bytes("hram"));
        gb.io[IE] = bytes("ie")[0];
        gb.io[0..160].copy_from_slice(&bytes("oam"));
        gb.video_ram.copy_from_slice(&bytes("vram"));
        gb.work_ram[0..0x2000].copy_from_slice(&bytes("wram"));
        // SameBoy stamps the snapshot with cycles since its v-blank callback, so
        // the dot it names is measured from the point rs-pokegb calls present().
        //
        // Except on an SGB, where that callback is not the same point.  A DMG
        // calls it at the v-blank itself -- dot VBLANK_DOT of line 144 -- and
        // an SGB at the line boundary, because GB_sgb_render drives it from
        // elsewhere in the frame.  So the rotation is a whole VBLANK_DOT - 1
        // shorter, and loading the DMG one leaves the PPU four dots out of
        // phase: the run then desyncs the way plan.md 10 describes, with a
        // perfect CPU trace and VRAM quietly wrong wherever mode 3 lands on a
        // write.  Swept against the block hash, which is the only way a dot has
        // ever been established here.
        //
        // Measured at the $100 snapshot, and true of that snapshot.  It is not
        // a model constant: at a mid-frame snapshot the counter is stale by a
        // different amount again, because SameBoy runs its display lazily.
        assert!(!gb.sgb.on || gb.pc == 0x100,
            "the SGB dot rotation was measured at the $100 handoff and holds only there");
        let rot = if gb.sgb.on { 0 } else { VBLANK_DOT - 1 };
        gb.ppu_dot = (num("dot") as u16 + rot) % 456 + 1;
        gb.line = gb.io[LY];
        // The cartridge: which banks are selected, what the battery holds, and
        // the frame already on the panel.
        if let Some(l) = text.lines().find(|l| l.starts_with("mbc ")) {
            let v: Vec<usize> = l[4..].split_whitespace().map(|x| x.parse().unwrap()).collect();
            gb.rom1 = v[0] << 14;
            gb.extrambank = (v[1] & 3) << 13;
        }
        if text.lines().any(|l| l.starts_with("sram ")) {
            let sram = bytes("sram");
            let n = sram.len().min(gb.extram.len());
            gb.extram[..n].copy_from_slice(&sram[..n]);
        }
        // The APU's own state, in the order Tester/main.c writes it.  None of it
        // is in the register file, and without it channel 1's countdown alone is
        // enough to put every note after the snapshot on the wrong tick.
        if let Some(l) = text.lines().find(|l| l.starts_with("apu ")) {
            let v: Vec<u32> = l[4..].split_whitespace().map(|x| x.parse().unwrap()).collect();
            let mut k = 0;
            let mut n = || { k += 1; v[k - 1] };
            let a = &mut gb.apu;
            a.enabled = n() != 0;
            let _pending = n();
            a.divider = n() as u8;
            a.lf_div = n() != 0;
            a.skip_div = n() as u8;
            for i in 0..4 {
                a.samples[i] = n() as u8;
                a.active[i] = n() != 0;
            }
            a.sweep_countdown = n() as u8;
            a.sweep_calc_countdown = n() as u8;
            a.sweep_calc_reload = n() as u8;
            a.sweep_addend = n() as u16;
            a.sweep_shadow = n() as u16;
            a.unshifted_sweep = n() != 0;
            a.sweep_instant_done = n() != 0;
            a.restart_hold = n() as u8;
            a.sweep_completed_addend = n() as u16;
            for i in 0..2 {
                let c = &mut a.square[i];
                c.pulse_length = n() as u16;
                c.volume = n() as u8;
                c.volume_countdown = n() as u8;
                c.sample_index = n() as u8;
                c.surpressed = n() != 0;
                c.countdown = n() as u16;
                c.frequency = n() as u16;
                c.length_enabled = n() != 0;
                c.env.locked = n() != 0;
                c.env.clock = n() != 0;
                c.env.should_lock = n() != 0;
                c.just_reloaded = n() != 0;
            }
            let w = &mut a.wave;
            w.enable = n() != 0;
            w.pulse_length = n() as u16;
            w.shift = n() as u8;
            w.frequency = n() as u16;
            w.length_enabled = n() != 0;
            w.countdown = n() as u16;
            w.index = n() as u8;
            w.byte = n() as u8;
            w.just_read = n() != 0;
            let z = &mut a.noise;
            z.pulse_length = n() as u16;
            z.volume = n() as u8;
            z.volume_countdown = n() as u8;
            z.lfsr = n() as u16;
            z.narrow = n() != 0;
            z.counter_countdown = n() as u8;
            z.counter = n() as u16;
            z.length_enabled = n() != 0;
            z.alignment = n() as u8;
            z.lfsr_sample = n() != 0;
            z.did_step_counter = n() != 0;
            z.countdown_reloaded = n() != 0;
            z.delayed_start = n() as u8;
            z.env.locked = n() != 0;
            z.env.clock = n() != 0;
            z.env.should_lock = n() != 0;
            a.noise_counting = n() != 0;
            a.noise_background_counting = n() != 0;
            a.noise_started_dac_off = n() != 0;
            assert!(k == v.len(), "handoff apu: read {} of {} fields", k, v.len());
        }
        if let Some(l) = text.lines().find(|l| l.starts_with("screen ")) {
            for (i, c) in l[7..].bytes().enumerate() {
                gb.frame_buffer[i] = PALETTE[(c - b'0') as usize & 3];
            }
            // The snapshot lands partway down a frame, so that frame was drawn
            // by a machine rs-pokegb never ran.  SameBoy blits it white rather
            // than show half a picture, and so does rs-pokegb: the panel stays
            // white until the first frame drawn from the top.
            gb.blank_frame = true;
            gb.screen = [0xffffffff; 23040];
        }
        // The SGB half of the machine.  Without this, rs-pokegb has to assume
        // where a real SGB's boot program left the receiver -- ready_pulse
        // starts true for exactly that reason -- and the palettes it starts on
        // are a hand-written grey ramp rather than the ones the SNES set.  The
        // handoff replaces both guesses with the measured values.
        if let Some(l) = text.lines().find(|l| l.starts_with("sgb ")) {
            let v: Vec<i64> = l[4..].split_whitespace().map(|x| x.parse().unwrap()).collect();
            let g = &mut gb.sgb;
            g.ready_pulse = v[0] != 0;
            g.ready_write = v[1] != 0;
            g.ready_stop = v[2] != 0;
            // v[3] is SameBoy's disable_commands, set only by its GBS player.
            assert!(v[3] == 0, "handoff sgb: disable_commands set");
            g.bits = v[4] as u16;
            g.players = v[5] as u8;
            g.player = v[6] as u8;
            g.mask = v[7] as u8;
            g.xfer = v[8] as u8;
            g.dest = v[9] as u8;
            g.cmd.copy_from_slice(&bytes("sgbcmd"));
            g.attr.copy_from_slice(&bytes("sgbattr"));
            let words = |k: &str| -> Vec<u16> {
                let l = text.lines().find(|l| l.starts_with(&format!("{k} "))).unwrap();
                let h = &l[k.len() + 1..];
                (0..h.len() / 4).map(|i| u16::from_str_radix(&h[i * 4..i * 4 + 4], 16).unwrap()).collect()
            };
            g.pal.copy_from_slice(&words("sgbpal"));
            g.ram_pal.copy_from_slice(&words("sgbram"));
            let digits = |k: &str| -> Vec<u8> {
                let l = text.lines().find(|l| l.starts_with(&format!("{k} "))).unwrap();
                l[k.len() + 1..].bytes().map(|c| c - b'0').collect()
            };
            g.shade.copy_from_slice(&digits("sgbscreen"));
            g.frozen.copy_from_slice(&digits("sgbeff"));
        }
        // the movie's held set for the frame the snapshot was taken in
        unsafe { tas_apply(&mut gb, HWFRAME) };
        // FF03/FF04 hold rs-pokegb's 16-bit DIV, which the io blob just clobbered
        gb.set_div(num("div") as u16);
    }
    // rs-pokegb has no boot ROM, so seed the state SameBoy's leaves behind
    let knob = |k: &str| std::env::var(k).ok().map(|v| {
        u32::from_str_radix(v.trim_start_matches("0x"), if v.starts_with("0x") { 16 } else { 10 }).unwrap()
    });
    if let Some(v) = knob("PG_DIV") { gb.set_div(v as u16); }
    if let Some(v) = knob("PG_LCDC") { gb.io[LCDC] = v as u8; }
    if let Some(v) = knob("PG_LY") { gb.io[LY] = v as u8; }
    if let Some(v) = knob("PG_DOT") { gb.ppu_dot = v as u16; }
    if let Ok(w) = std::env::var("PG_PXLOG") {
        let p: Vec<&str> = w.splitn(3, ':').collect();
        unsafe {
            PXLOG_FRAME = p[0].parse().unwrap();
            PXLOG_LINE = p[1].parse().unwrap();
            PXLOG = Some(std::io::BufWriter::new(std::fs::File::create(p[2]).unwrap()));
        }
    }
    if let Ok(w) = std::env::var("PG_WAV") {
        apu_tune(&mut gb.apu, 48000);
        unsafe { WAV = Some(std::fs::File::create(w).unwrap()); }
    }
    // PG_STATETEST: is a clone of the machine a complete one?
    //
    // Save states and rewind in the emulator proper are `Gb::clone`, and nothing
    // else checks that -- the window layer this lives beside is cut out of the
    // harness, and no tape can reach it.  So: run in, clone, run on and record
    // what happens, put the clone back, and run on again.  A field left out of
    // the machine would make the second run diverge from the first.
    if std::env::var("PG_STATETEST").is_ok() {
        let hash = |g: &Gb| {
            let mut h: u64 = 0xcbf29ce484222325;
            let mut f = |b: u8| { h ^= b as u64; h = h.wrapping_mul(0x100000001b3); };
            for b in g.reg8 { f(b) }
            for v in [g.pc, g.sp, g.line as u16, g.ppu_dot] { f(v as u8); f((v >> 8) as u8) }
            for b in &g.io { f(*b) }
            for b in &g.work_ram { f(*b) }
            for b in &g.video_ram { f(*b) }
            for b in &g.extram { f(*b) }
            for p in &g.screen { for b in p.to_le_bytes() { f(b) } }
            for b in &g.sgb.shade { f(*b) }
            for b in &g.sgb.frozen { f(*b) }
            for b in &g.sgb.attr { f(*b) }
            for p in &g.sgb.pal { f(*p as u8); f((*p >> 8) as u8) }
            h
        };
        // The sound the frame made goes into the hash as well as the picture.
        // Nothing else here can see the APU's internals -- its registers are in
        // `io` and are hashed, but the envelope countdowns, the LFSR, the wave
        // index and the sweep shadow are not, and none of them feeds back into
        // anything the CPU or the panel does.  A field of `Noise` dropped from
        // its pack list would come back zero, sound wrong for the rest of the
        // run and pass this test in silence.  So the APU is given a sample rate
        // and made to render, and the samples are folded in before they are
        // dropped.
        apu_tune(&mut gb.apu, 48000);
        let run = |g: &mut Gb, n: usize| {
            let mut out = Vec::with_capacity(n);
            for _ in 0..n {
                g.run_until_present();
                let mut h = hash(g);
                for s in &g.apu.out {
                    for b in s.to_le_bytes() {
                        h ^= b as u64;
                        h = h.wrapping_mul(0x100000001b3);
                    }
                }
                g.apu.out.clear();
                out.push(h);
            }
            out
        };
        run(&mut gb, 600);
        let saved = gb.clone();
        let bytes = gb.to_state();
        let first = run(&mut gb, 240);

        // A clone of the machine, which is what a rewind snapshot is.
        gb.clone_from(&saved);
        let by_clone = run(&mut gb, 240);

        // And the same state after a trip through the bytes a save state file
        // holds, restored into a machine that has since run on -- so a field
        // left off a pack list shows up as a divergence rather than as a value
        // that happened to be right.
        if let Err((_, why)) = gb.load_state(&bytes) {
            eprintln!("state test: the state file was rejected: it {why}");
            std::process::exit(1);
        }
        let by_file = run(&mut gb, 240);

        let mut bad = false;
        for (what, got) in [("a clone", &by_clone), ("a state file", &by_file)] {
            match first.iter().zip(got).position(|(a, b)| a != b) {
                None => eprintln!("state test: 240 frames after {what} are identical"),
                Some(i) => {
                    eprintln!("state test: {what} DIVERGED {i} frames in");
                    bad = true;
                }
            }
        }
        eprintln!("state test: a state is {} bytes", bytes.len());
        if bad {
            std::process::exit(1);
        }
        return;
    }

    loop {
        gb.step();
    }
}
