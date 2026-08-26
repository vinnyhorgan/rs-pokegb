
// ---------------------------------------------------------------------------
// Headless harness.  Everything above this line is rs-pokegb's own source,
// sliced out of src/main.rs by mkharness.py with a handful of one-line hooks
// spliced in; everything below replaces the window and the audio device with
// a scripted input tape and two log streams to diff against SameBoy.
// ---------------------------------------------------------------------------

static mut FRAME: i64 = 0;
static mut NEXT: i64 = 1 << 40;
static mut LIMIT: i64 = 1 << 40;
static mut IDX: usize = 0;
static mut SCRIPT: Vec<(String, String)> = Vec::new();
static mut TICK: u64 = 0;
static mut PREV: [u8; 4] = [0; 4];
static mut APULOG: Option<std::io::BufWriter<std::fs::File>> = None;
static mut LCDLOG: Option<std::io::BufWriter<std::fs::File>> = None;
static mut WAV: Option<(rtrb::Consumer<f32>, std::fs::File)> = None;
static mut OUT: Option<std::io::BufWriter<std::io::Stdout>> = None;
static mut DUMP: Vec<i64> = Vec::new();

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
fn harness_lcdc(gb: &Gb, val: u8) {
    unsafe {
        if let Some(f) = &mut LCDLOG {
            if (gb.io[LCDC] ^ val) & 128 != 0 {
                let tick = TICK + (gb.cycles.wrapping_sub(gb.apu.prev_cycles) as u64) / 2;
                writeln!(f, "{} {}", tick, (val >> 7) & 1).unwrap();
            }
        }
    }
}

fn fnv(bytes: impl Iterator<Item = u8>) -> u64 {
    let mut h: u64 = 1469598103934665603;
    for b in bytes {
        h = (h ^ b as u64).wrapping_mul(1099511628211);
    }
    h
}

// Hashes are taken at PC 0x2024 -- the top of Pokemon's v-blank handler, which
// is a point both emulators reach in the same instruction, unlike "a frame".
fn harness_step(gb: &mut Gb) {
    if gb.pc != 0x2024 {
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
        let sh = fnv(gb.screen.iter().map(|p| shade(*p)));
        let th = fnv(gb.video_ram.into_iter());
        let oh = fnv(gb.io[0..160].iter().copied().chain([gb.io[322], gb.io[323]]));
        let rh = fnv([320usize, 322, 323, 327, 328, 329, 330, 331].into_iter().map(|i| gb.io[i]));
        let wh = fnv(gb.work_ram[0..8192].iter().copied());
        let ah = fnv(gb.io[272..320].iter().copied());
        writeln!(out, "P {} {:016x}", FRAME, ah).unwrap();
        writeln!(out, "T {} {:016x} O {:016x} R {:016x} W {:016x}", FRAME, th, oh, rh, wh).unwrap();
        writeln!(out, "F {} {:016x} div {:02x} divc {:04x} rng {:02x} {:02x}",
            FRAME, sh, gb.io[260], gb.div(), gb.io[467], gb.io[468]).unwrap();

        if let Some((c, f)) = &mut WAV {
            let mut buf = Vec::new();
            while let Ok(s) = c.pop() {
                buf.extend_from_slice(&((s * 32767.0) as i16).to_le_bytes());
            }
            f.write_all(&buf).unwrap();
        }

        if DUMP.contains(&FRAME) {
            for y in 0..144 {
                let row: String = (0..160)
                    .map(|x| (b'0' + shade(gb.screen[y * 160 + x])) as char)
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
            gb.keys = k;
            IDX += 1;
            if IDX < SCRIPT.len() {
                NEXT = SCRIPT[IDX].0.parse().unwrap();
            }
        }
        if FRAME >= LIMIT {
            out.flush().unwrap();
            if let Some(f) = &mut APULOG { f.flush().unwrap(); }
            if let Some(f) = &mut LCDLOG { f.flush().unwrap(); }
            std::process::exit(0);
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
        if let Ok(d) = std::env::var("PG_DUMP") {
            DUMP = d.split(',').map(|v| v.parse().unwrap()).collect();
        }
        if let Ok(p) = std::env::var("PG_APU") {
            APULOG = Some(std::io::BufWriter::new(std::fs::File::create(p).unwrap()));
        }
        if let Ok(p) = std::env::var("PG_LCD") {
            LCDLOG = Some(std::io::BufWriter::new(std::fs::File::create(p).unwrap()));
        }
    }
    let rom = std::fs::read("rom.gb").unwrap();
    let extram = match std::env::var("PG_SAV") {
        Ok(p) => std::fs::read(p).unwrap(),
        Err(_) => vec![0; 32768],
    };
    let mut gb = Gb::new(rom, extram);
    // rs-pokegb has no boot ROM, so seed the state SameBoy's leaves behind
    let knob = |k: &str| std::env::var(k).ok().map(|v| {
        u32::from_str_radix(v.trim_start_matches("0x"), if v.starts_with("0x") { 16 } else { 10 }).unwrap()
    });
    if let Some(v) = knob("PG_DIV") { gb.set_div(v as u16); }
    if let Some(v) = knob("PG_LCDC") { gb.io[LCDC] = v as u8; }
    if let Some(v) = knob("PG_LY") { gb.io[LY] = v as u8; }
    if let Some(v) = knob("PG_DOT") { gb.ppu_dot = v as u16; }
    if let Ok(w) = std::env::var("PG_WAV") {
        let (producer, consumer) = rtrb::RingBuffer::<f32>::new(1 << 24);
        gb.apu.sample_rate = 48000;
        gb.apu.highpass_rate = 0.999958f64.powf(CLOCK as f64 / 48000.0) as f32;
        gb.apu.out = Some(producer);
        unsafe { WAV = Some((consumer, std::fs::File::create(w).unwrap())); }
    }
    loop {
        gb.step();
    }
}
