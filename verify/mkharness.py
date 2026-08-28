#!/usr/bin/env python3
"""Build the headless harness from rs-pokegb's own source.

The point of generating rather than forking: the harness runs the *shipping*
emulator, byte for byte, with six one-line hooks spliced in.  If src/main.rs
changes shape enough that a splice no longer matches, this fails loudly
instead of quietly verifying stale code.
"""
import os, sys

HERE = os.path.dirname(os.path.abspath(__file__))
SRC = os.path.join(HERE, '..', 'src', 'main.rs')
OUT = sys.argv[1] if len(sys.argv) > 1 else os.path.join(HERE, 'harness', 'src', 'main.rs')

s = open(SRC).read()
# keep the emulator, drop the window: from the first constant to the winit App,
# then everything from the audio banner on
s = s[s.index('const F_MASK'):]
s = s.replace('extram: MmapMut,', 'extram: Vec<u8>,').replace('extram: MmapMut)', 'extram: Vec<u8>)')
# The audio banner has to be found by name: a second `// =====` rule anywhere
# above it would splice the window code straight back in, silently.
AUDIO = '// =============================================================================\n// Audio.'
assert s.count(AUDIO) == 1, 'the audio banner moved'
s = s[:s.index('struct App {')] + s[s.index(AUDIO):]


def sub(old, new):
    global s
    assert s.count(old) == 1, 'hook no longer matches:\n' + old
    s = s.replace(old, new, 1)


# hash the machine once per frame, at the top of Pokemon's v-blank handler
sub('    fn step(&mut self) {\n        let ime = self.ime;',
    '    fn step(&mut self) {\n        harness_step(self);\n        let ime = self.ime;')

# count 2 MHz APU ticks so every audio event can be stamped with one
sub('''            self.apu.odd = !self.apu.odd;
            if self.apu.odd {
                self.apu_tick();
            }''',
    '''            self.apu.odd = !self.apu.odd;
            if self.apu.odd {
                unsafe { TICK += 1 };
                self.apu_tick();
            }''')

# the four event streams SameBoy is instrumented to emit
sub('''        if self.apu_dac(ch) {
            self.apu.samples[ch] = value;
        }''',
    '''        if self.apu_dac(ch) {
            self.apu.samples[ch] = value;
            harness_sample(ch, value);
        }''')

sub('''        if old_bit == new_bit && new_bit != glitch_bit {''',
    '''        harness_nr43(self, old, new, counter, old_bit, glitch_bit, new_bit);
        if old_bit == new_bit && new_bit != glitch_bit {''')

sub('''            self.apu.square[0].frequency =
                (self.apu.sweep_addend + self.apu.sweep_shadow + (nr10 & 8 != 0) as u16) & 0x7FF;''',
    '''            self.apu.square[0].frequency =
                (self.apu.sweep_addend + self.apu.sweep_shadow + (nr10 & 8 != 0) as u16) & 0x7FF;
            harness_sweep(self.apu.square[0].frequency);''')

sub('''    fn apu_write(&mut self, addr: u16, value: u8) {
        let mut reg = addr as usize & 511;''',
    '''    fn apu_write(&mut self, addr: u16, value: u8) {
        let mut reg = addr as usize & 511;
        harness_apu_write(reg, value);''')

# one line per dot of mode 3, which is where a scanline's stalls are visible
sub('''                if self.m3 {
                    self.m3_dot();''',
    '''                if self.m3 {
                    self.m3_dot();
                    harness_dotlog(self);''')

# and one line per object fetch, so a scanline's stalls can be accounted for
sub('''            self.in_obj = true;
            self.obj_phase = 1;
            self.obj_dot();''',
    '''            self.in_obj = true;
            harness_objlog(self, xm);
            self.obj_phase = 1;
            self.obj_dot();''')

# one line per pixel actually put on the panel, for reading a scanline back
sub('''        self.pil = self.pil.wrapping_add(1);
        self.lcd_x += 1;''',
    '''        harness_pxlog(self);
        self.pil = self.pil.wrapping_add(1);
        self.lcd_x += 1;''')

# every LCDC bit-7 change, to line the LCD-off white flash up with SameBoy's
sub("""                    if addr == 0xFF40 && val & 128 != 0""",
    """                    if addr == 0xFF40 {
                        harness_lcdc(self, val);
                    }
                    if addr == 0xFF40 && val & 128 != 0""")


s = ('#![allow(static_mut_refs)]\nuse std::io::Write;\n' + s
     + open(os.path.join(HERE, 'harness_tail.rs')).read())
os.makedirs(os.path.dirname(OUT), exist_ok=True)
open(OUT, 'w').write(s)
print('generated', OUT, len(s), 'bytes')
