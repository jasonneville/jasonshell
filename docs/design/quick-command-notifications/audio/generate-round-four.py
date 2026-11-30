"""Generate the round-four Quick Command chime candidates (18-29).

Stdlib only. Run from any directory:

    python docs/design/quick-command-notifications/audio/generate-round-four.py

Writes 16-bit PCM mono 44.1 kHz WAVs next to this script, each peak-normalized
to -3 dBFS with raised-cosine attacks and a short end fade so playback is
click-free. Output is deterministic (fixed noise seeds).

Reference (not regenerated): 17-confirmation-trill.wav, the shipped sound, is a
~313 ms rising three-note sine arpeggio (~587 / 740 / 880 Hz) at 24 kHz with a
peak near -12 dBFS. Round-four files are louder at -3 dBFS; use the page's
volume slider when comparing loudness-sensitive candidates.
"""

import math
import random
import struct
import wave
from pathlib import Path

SR = 44100
PEAK_DBFS = -3.0
OUT_DIR = Path(__file__).resolve().parent
TAU = 2 * math.pi


def note(name):
    """Equal-tempered frequency for names like 'A5', 'C#6'."""
    names = {'C': -9, 'C#': -8, 'D': -7, 'D#': -6, 'E': -5, 'F': -4,
             'F#': -3, 'G': -2, 'G#': -1, 'A': 0, 'A#': 1, 'B': 2}
    pitch, octave = name[:-1], int(name[-1])
    return 440.0 * 2 ** ((names[pitch] + 12 * (octave - 4)) / 12)


def buffer(seconds):
    return [0.0] * int(SR * seconds)


def envelope(t, attack, decay):
    """Raised-cosine attack, then exponential decay (decay = time constant)."""
    if t < 0:
        return 0.0
    if t < attack:
        return 0.5 - 0.5 * math.cos(math.pi * t / attack)
    return math.exp(-(t - attack) / decay)


def add_partials(buf, start, partials, attack, length=None):
    """partials: list of (freq_hz, amplitude, decay_seconds)."""
    first = int(start * SR)
    last = len(buf) if length is None else min(len(buf), first + int(length * SR))
    for i in range(first, last):
        t = (i - first) / SR
        s = 0.0
        for freq, amp, decay in partials:
            s += amp * envelope(t, attack, decay) * math.sin(TAU * freq * t)
        buf[i] += s


def add_fm(buf, start, carrier, ratio, index, index_decay, amp_decay, attack, amp=1.0):
    first = int(start * SR)
    mod = carrier * ratio
    for i in range(first, len(buf)):
        t = (i - first) / SR
        idx = index * math.exp(-t / index_decay)
        buf[i] += amp * envelope(t, attack, amp_decay) * math.sin(
            TAU * carrier * t + idx * math.sin(TAU * mod * t))


def add_glide(buf, start, f0, f1, glide, attack, decay, harmonics=((1, 1.0),), amp=1.0, length=None):
    """Exponential pitch glide from f0 to f1 over `glide` seconds, then hold."""
    first = int(start * SR)
    last = len(buf) if length is None else min(len(buf), first + int(length * SR))
    phase = 0.0
    for i in range(first, last):
        t = (i - first) / SR
        k = min(t / glide, 1.0)
        freq = f0 * (f1 / f0) ** (1 - (1 - k) ** 2)
        phase += TAU * freq / SR
        e = amp * envelope(t, attack, decay)
        buf[i] += e * sum(a * math.sin(h * phase) for h, a in harmonics)


def add_noise(buf, start, length, attack, decay, amp, seed, hp=0.0, lp=1.0):
    """Filtered noise burst. hp/lp are one-pole coefficients in (0, 1]."""
    rng = random.Random(seed)
    first = int(start * SR)
    last = min(len(buf), first + int(length * SR))
    low = 0.0
    prev_in = prev_out = 0.0
    for i in range(first, last):
        t = (i - first) / SR
        x = rng.uniform(-1, 1)
        low += lp * (x - low)
        out = hp * (prev_out + low - prev_in) if hp else low
        prev_in, prev_out = low, out
        buf[i] += amp * envelope(t, attack, decay) * out


def finish(buf, fade=0.012):
    """Remove DC, fade the tail to zero, and normalize to PEAK_DBFS."""
    mean = sum(buf) / len(buf)
    buf = [s - mean for s in buf]
    n = int(fade * SR)
    for j in range(n):
        buf[-1 - j] *= 0.5 - 0.5 * math.cos(math.pi * j / n)
    for j in range(32):  # guard against DC-offset step at sample 0
        buf[j] *= j / 32
    peak = max(abs(s) for s in buf) or 1.0
    gain = 10 ** (PEAK_DBFS / 20) / peak
    return [s * gain for s in buf]


def write(name, buf):
    path = OUT_DIR / name
    data = finish(buf)
    with wave.open(str(path), 'wb') as w:
        w.setnchannels(1)
        w.setsampwidth(2)
        w.setframerate(SR)
        w.writeframes(b''.join(struct.pack('<h', round(max(-1, min(1, s)) * 32767)) for s in data))
    return path


# --- Candidates -------------------------------------------------------------

def velvet_drop():
    """Single soft low sine, slow attack. Gentler than the trill."""
    b = buffer(0.52)
    f = note('E5')
    add_partials(b, 0, [(f, 1.0, 0.16), (f * 2, 0.12, 0.07)], attack=0.018)
    return b


def kalimba_pluck():
    """Two tines: short bright 'clank' partial over a round fundamental."""
    b = buffer(0.6)
    for start, n in ((0.0, 'G5'), (0.11, 'D6')):
        f = note(n)
        add_partials(b, start, [(f, 1.0, 0.18), (f * 5.4, 0.28, 0.012), (f * 2, 0.08, 0.05)], attack=0.002)
    return b


def marimba_fifth():
    """Wooden bars a fifth apart; marimba's tuned ~4x overtone."""
    b = buffer(0.55)
    for start, n in ((0.0, 'C5'), (0.1, 'G5')):
        f = note(n)
        add_partials(b, start, [(f, 1.0, 0.11), (f * 3.93, 0.35, 0.025), (f * 9.2, 0.06, 0.006)], attack=0.0025)
    return b


def warm_fm_bell():
    """Inharmonic FM bell with a decaying modulation index."""
    b = buffer(0.7)
    add_fm(b, 0, note('A5'), ratio=1.4, index=2.2, index_decay=0.09, amp_decay=0.22, attack=0.003)
    add_fm(b, 0, note('A4'), ratio=1.0, index=0.6, index_decay=0.1, amp_decay=0.18, attack=0.004, amp=0.25)
    return b


def glass_harmonic():
    """Airy: detuned high sines that shimmer, with a faint breath of noise."""
    b = buffer(0.6)
    f1, f2 = note('G6'), note('D7')
    add_partials(b, 0, [(f1, 0.7, 0.17), (f1 * 1.004, 0.5, 0.17), (f2, 0.35, 0.11), (f2 * 0.997, 0.25, 0.11)],
                 attack=0.025)
    add_noise(b, 0, 0.2, attack=0.01, decay=0.04, amp=0.06, seed=22, hp=0.92, lp=0.6)
    return b


def bright_beacon():
    """Most noticeable: two quick band-limited square pulses, up a third."""
    b = buffer(0.32)
    for start, n in ((0.0, 'C6'), (0.09, 'E6')):
        f = note(n)
        odd = [(f * k, 1.0 / k, 0.06) for k in (1, 3, 5, 7) if f * k < 16000]
        add_partials(b, start, odd, attack=0.003)
    return b


def quiet_tick():
    """Low-distraction: tiny tock with a short pitched body. Barely there."""
    b = buffer(0.16)
    add_noise(b, 0, 0.03, attack=0.0008, decay=0.004, amp=0.5, seed=24, hp=0.8, lp=0.5)
    add_partials(b, 0, [(1850, 0.6, 0.018), (2900, 0.2, 0.008)], attack=0.0008)
    return b


def upward_glide():
    """Rising success gesture as one continuous swoop, not discrete steps."""
    b = buffer(0.36)
    add_glide(b, 0, note('E5'), note('B5'), glide=0.13, attack=0.01, decay=0.1,
              harmonics=((1, 1.0), (2, 0.15)))
    return b


def soft_chord_bloom():
    """Major triad struck together, electric-piano tone, slow swell."""
    b = buffer(0.7)
    for n, amp in (('C5', 0.9), ('E5', 0.7), ('G5', 0.6)):
        f = note(n)
        add_fm(b, 0, f, ratio=1.0, index=0.8, index_decay=0.05, amp_decay=0.22, attack=0.03, amp=amp)
    return b


def settle():
    """Two-note 'done' that falls a fourth: closure instead of lift."""
    b = buffer(0.5)
    for start, n, amp in ((0.0, 'C6', 1.0), (0.12, 'G5', 0.95)):
        f = note(n)
        add_partials(b, start, [(f, amp, 0.12), (f * 2, amp * 0.18, 0.05), (f * 3, amp * 0.06, 0.03)],
                     attack=0.004)
    return b


def droplet():
    """Water-drop blip: fast upward resonant sweep, very short."""
    b = buffer(0.2)
    add_glide(b, 0, 700, 1700, glide=0.045, attack=0.002, decay=0.035, harmonics=((1, 1.0),))
    add_glide(b, 0.07, 900, 2000, glide=0.04, attack=0.002, decay=0.025, harmonics=((1, 0.4),))
    return b


def music_box():
    """Tiny high comb tines; delicate, sparkly, three quick notes falling."""
    b = buffer(0.55)
    for start, n in ((0.0, 'E7'), (0.07, 'B6'), (0.14, 'G#6')):
        f = note(n)
        add_partials(b, start, [(f, 1.0, 0.12), (f * 2.76, 0.18, 0.02)], attack=0.0015)
    return b


CANDIDATES = [
    ('18-velvet-drop.wav', velvet_drop),
    ('19-kalimba-pluck.wav', kalimba_pluck),
    ('20-marimba-fifth.wav', marimba_fifth),
    ('21-warm-fm-bell.wav', warm_fm_bell),
    ('22-glass-harmonic.wav', glass_harmonic),
    ('23-bright-beacon.wav', bright_beacon),
    ('24-quiet-tick.wav', quiet_tick),
    ('25-upward-glide.wav', upward_glide),
    ('26-soft-chord-bloom.wav', soft_chord_bloom),
    ('27-settle.wav', settle),
    ('28-droplet.wav', droplet),
    ('29-music-box.wav', music_box),
]


if __name__ == '__main__':
    for filename, build in CANDIDATES:
        path = write(filename, build())
        print(f'wrote {path.name}')
