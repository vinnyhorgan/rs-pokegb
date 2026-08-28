/* Replay a converted .bk2 script under libgambatte (the gambatte-speedrun core
   BizHawk uses), and log the same per-frame state the SameBoy tester logs.

   The MrWint and GEG movies say ConsoleMode 3 (GBA) with EnableBIOS, so the
   flags are CGB_MODE|GBA_FLAG and a real boot ROM is loaded.  One video frame
   from runFor() is one BizHawk frame -- that is exactly what
   EqualLengthFrames=false means.

   --cgb drops GBA_FLAG, for a movie whose header names GBC_Firmware_World
   rather than GBC_Firmware_AGB.  The boot ROM has to match: gambatte patches
   the CGB BIOS into the AGB one when GBA_FLAG is set, so passing the wrong
   pair silently runs a different machine than the movie was recorded on. */
#include <gambatte.h>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <string>

static unsigned cur_keys = 0;
static unsigned get_input(void *) { return cur_keys; }

/* wr.txt uses the bk2 column order U D L R S(tart) T(=select) B A. */
static unsigned parse_keys(const char *s)
{
    unsigned k = 0;
    for (; *s; s++) switch (*s) {
        case 'U': k |= 0x40; break;
        case 'D': k |= 0x80; break;
        case 'L': k |= 0x20; break;
        case 'R': k |= 0x10; break;
        case 'S': k |= 0x08; break;
        case 'T': k |= 0x04; break;
        case 'B': k |= 0x02; break;
        case 'A': k |= 0x01; break;
    }
    return k;
}

#define W_IN_BATTLE   0xD057
#define W_PARTY_COUNT 0xD163
#define W_DEX_OWNED   0xD2F7
#define W_MONEY       0xD347
#define W_BADGES      0xD356
#define W_CUR_MAP     0xD35E
#define W_Y           0xD361
#define W_X           0xD362

static char pkchar(unsigned char t)
{
    if (t == 0x7F) return ' ';
    if (t >= 0x80 && t <= 0x99) return 'A' + (t - 0x80);
    if (t >= 0xA0 && t <= 0xB9) return 'a' + (t - 0xA0);
    if (t >= 0xF6) return '0' + (t - 0xF6);
    switch (t) {
        case 0x9A: return '(';  case 0x9B: return ')';  case 0x9C: return ':';
        case 0x9D: return ';';  case 0x9E: return '[';  case 0x9F: return ']';
        case 0xE1: return 'P';  case 0xE2: return 'M';  case 0xE3: return '-';
        case 0xE6: return '?';  case 0xE7: return '!';  case 0xE8: return '.';
        case 0xF3: return '/';  case 0xF4: return ',';  case 0x75: return '.';
        case 0xE0: return '\'';
    }
    return t ? '.' : ' ';
}

int main(int argc, char **argv)
{
    bool agb = true;
    const char *rom = 0, *bios = 0, *script = 0, *tracepath = 0, *textpath = 0, *savedir = 0;
    long length = 4000, trace_every = 1, text_every = 0, offset = 0;
    for (int i = 1; i < argc; i++) {
        if (!strcmp(argv[i], "--rom")) rom = argv[++i];
        else if (!strcmp(argv[i], "--bios")) bios = argv[++i];
        else if (!strcmp(argv[i], "--tas")) script = argv[++i];
        else if (!strcmp(argv[i], "--length")) length = atol(argv[++i]);
        else if (!strcmp(argv[i], "--trace")) tracepath = argv[++i];
        else if (!strcmp(argv[i], "--trace-every")) trace_every = atol(argv[++i]);
        else if (!strcmp(argv[i], "--text")) textpath = argv[++i];
        else if (!strcmp(argv[i], "--text-every")) text_every = atol(argv[++i]);
        else if (!strcmp(argv[i], "--savedir")) savedir = argv[++i];
        else if (!strcmp(argv[i], "--offset")) offset = atol(argv[++i]);
        else if (!strcmp(argv[i], "--cgb")) agb = false;
    }
    if (!rom) { fprintf(stderr, "usage: gbdrv --rom r.gb --bios b.bin --tas wr.txt\n"); return 1; }

    gambatte::GB gb;
    /* The movie carries no SaveRam file, so it was recorded from a blank
       cartridge.  load() otherwise picks up whatever .sav sits next to the
       ROM, and the main menu gains a CONTINUE entry the movie never expects. */
    if (savedir) gb.setSaveDir(savedir);
    if (bios && gb.loadBios(bios) != 0) { fprintf(stderr, "bios load failed\n"); return 1; }
    unsigned flags = gambatte::GB::CGB_MODE;
    if (agb) flags |= gambatte::GB::GBA_FLAG;
    if (!bios) flags |= gambatte::GB::NO_BIOS;
    flags |= gambatte::GB::READONLY_SAV;
    if (gb.load(rom, flags) != 0) { fprintf(stderr, "rom load failed\n"); return 1; }
    gb.setInputGetter(get_input, 0);
    gb.setTimeMode(true);          /* RealTimeRTC false */
    gb.setRtcDivisorOffset(0);

    FILE *tas = 0; long tas_frame = 1L << 40; char tas_keys[64] = "";
    if (script) {
        tas = fopen(script, "r");
        if (!tas) { perror(script); return 1; }
        if (fscanf(tas, "%ld %63s", &tas_frame, tas_keys) != 2) tas_frame = 1L << 40; else tas_frame += offset;
    }
    FILE *trace = tracepath ? (strcmp(tracepath, "-") ? fopen(tracepath, "w") : stdout) : 0;
    FILE *textlog = textpath ? (strcmp(textpath, "-") ? fopen(textpath, "w") : stdout) : 0;

    static gambatte::uint_least32_t video[160 * 144];
    static gambatte::uint_least32_t audio[35112 + 2064];
    unsigned long long cycles = 0;

    /* A reset re-runs the boot ROM, and load() stalls the CPU for exactly as
       long as that takes: 485808 samples for a GBA switching to CGB mode, and
       nothing at all otherwise.  Mirror it, or the machine comes back up on the
       wrong cycle and everything after the reset is a different run. */
    std::size_t const reset_stall = (agb && bios) ? 485808 : 0;

    for (long frame = 0; frame < length; frame++) {
        bool reset_now = false;
        while (tas && frame >= tas_frame) {
            cur_keys = parse_keys(tas_keys);
            /* "P" is Power: a hard reset on this frame.  parse_keys ignores it. */
            if (strchr(tas_keys, 'P')) reset_now = true;
            if (fscanf(tas, "%ld %63s", &tas_frame, tas_keys) != 2) tas_frame = 1L << 40; else tas_frame += offset;
        }
        if (reset_now) gb.reset(reset_stall);
        /* One runFor per frame, capped at a frame's worth of samples -- this is
           what BizHawk does with EqualLengthFrames=false.  runFor returns early
           when a video frame completes, and `samples` comes back as the number
           actually emitted; a call that completes no video frame still counts as
           a BizHawk frame.  Looping until a video frame appears instead merges
           those into one and loses frames against the movie. */
        std::size_t samples = 35112;
        gb.runFor(video, 160, audio, samples);
        cycles += samples;

        if (trace && frame % trace_every == 0) {
            unsigned dex = 0;
            for (int i = 0; i < 19; i++) {
                unsigned char b = gb.externalRead(W_DEX_OWNED + i);
                for (int j = 0; j < 8; j++) dex += (b >> j) & 1;
            }
            unsigned badges = gb.externalRead(W_BADGES);
            unsigned nb = 0; for (int j = 0; j < 8; j++) nb += (badges >> j) & 1;
            unsigned money = 0;
            for (int i = 0; i < 3; i++) {
                unsigned char b = gb.externalRead(W_MONEY + i);
                money = money * 100 + (b >> 4) * 10 + (b & 15);
            }
            fprintf(trace, "%ld t=%llu div=%04x map=%d y=%d x=%d party=%d dex=%u badges=%u money=%u battle=%d press=%02x held=%02x\n",
                    frame, (unsigned long long)gb.timeNow(), gb.getDivState(),
                    gb.externalRead(W_CUR_MAP), gb.externalRead(W_Y), gb.externalRead(W_X),
                    gb.externalRead(W_PARTY_COUNT), dex, nb, money,
                    gb.externalRead(W_IN_BATTLE),
                    gb.externalRead(0xFFB3), gb.externalRead(0xFFB4));
        }
        if (textlog && text_every && frame % text_every == 0) {
            fprintf(textlog, "--- frame %ld\n", frame);
            for (unsigned r = 0; r < 18; r++) {
                char line[21];
                for (unsigned c = 0; c < 20; c++) line[c] = pkchar(gb.externalRead(0xC3A0 + r * 20 + c));
                line[20] = 0;
                fprintf(textlog, "|%s|\n", line);
            }
        }
    }
    fprintf(stderr, "done: %ld frames, cycles=%llu timeNow=%llu\n", length, cycles, (unsigned long long)gb.timeNow());
    if (trace && trace != stdout) fclose(trace);
    if (textlog && textlog != stdout) fclose(textlog);
    return 0;
}
