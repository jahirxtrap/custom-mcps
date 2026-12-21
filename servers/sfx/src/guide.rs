const ANATOMY: &[&str] = &[
    "Most SFX = transient + body + tail. The TRANSIENT is the short attack that gives \
    the click/punch; the BODY is the tone/character; the TAIL closes it. Pick the ones you need.",
    "Layer them: a sharp transient over a tonal body reads as one punchy sound.",
];

const TECHNIQUES: &[&str] = &[
    "coin / pickup / confirm: ascending tone(s), bright harmonics, short.",
    "laser / shoot: descending sweep + a little noise; fast.",
    "explosion / impact: noise + long envelope + a low-pass that closes; strong transient.",
    "jump / dash: ascending sweep. land: short thump (low sine + noise).",
    "power-up / level-up: ascending sweep or arpeggio, longer and brighter.",
    "magic / sci-fi / bell: ring-mod two oscillators (inharmonic) + a long decay.",
    "string / pluck / twang: Karplus-Strong (pluck) at the target pitch.",
    "whoosh / wind: low-pass-filtered noise with a 'hump' envelope.",
    "UI click / cancel: very short, dry transient. retro / 8-bit: square/saw + bitcrush.",
    "ambience bed (cave, dungeon, wind): 15-30 s with loop: true, a soft low-passed noise layer with no fixed \
    pitch, and the details as scatter layers (drops, embers, chimes) with pitch and gain spread. No steady \
    oscillator under it: a fixed tone reads as a drone, and inspect names one.",
];

const RECIPES: &[&str] = &[
    "impact / hit: noise + a steep decay envelope (power ~20) for the click; optional low sine thump.",
    "thump / slam: descending sine sweep (e.g. 160->40 Hz) + decay envelope (power ~2.5) + noise crunch.",
    "whoosh / wind: low-pass-filtered noise (filter ~0.87) + 'hump' envelope (sin(pi*t), power ~1.4).",
    "pluck / string: a single 'pluck' layer at the pitch; raise pluck_decay for more sustain.",
    "bell / metallic: 'ring' layer (two close-but-inharmonic freqs) + long decay envelope.",
    "coin: ascending sine/square sweep + a short bright sine on top.",
];

const NORMALIZATION: &[&str] = &[
    "Short SFX (<~0.5s): PEAK-normalize. Do NOT use loudness/LUFS normalization (e.g. ffmpeg \
    loudnorm): it targets integrated loudness over the whole clip, so a short clip gets AMPLIFIED \
    near clipping and ends up too loud.",
    "LUFS/loudnorm is only for matching levels ACROSS several longer clips, not for a single short one.",
    "An ambience bed is long and constant: normalize it by loudness, {\"lufs\": -30} or lower, so it sits under \
    the effects. Peak-normalized, a bed is as loud as an impact and the player hears it as too loud.",
    "Every file comes back with its LUFS. For reference, a full-scale sine reads -3 LUFS; effects usually land \
    between -20 and -12, steps and UI quieter, beds well below the effects. synth_bank shows a set side by side.",
    "Keep headroom: target peak ~0.9, never 1.0.",
];

const TOOLS: &[&str] = &[
    "ffmpeg is optional. This server prefers it for encoding (wider format support) and falls back \
    to soundfile, so it works without it; install ffmpeg only to widen format/codec coverage.",
    "Install: winget install Gyan.FFmpeg  |  brew install ffmpeg  |  apt install ffmpeg. \
    Or run the sfx setup: uv run python servers/sfx/setup.py.",
];

const RULES: &[&str] = &[
    "Keep it short and punchy; trim dead tails.",
    "Mono for SFX; reserve stereo for ambience.",
    "Generate 2+ variants (pitch jitter ~+-10%) so a repeated sound does not fatigue.",
    "Avoid clipping.",
    "Volume per family (impacts loud, footsteps quiet) belongs to the project that consumes \
    the sound, not to the synth.",
];

pub fn guide() -> String {
    let sections: [(&str, &[&str]); 6] = [
        ("Anatomy", ANATOMY),
        ("Techniques by intent", TECHNIQUES),
        ("Recipes (reference parameters)", RECIPES),
        ("Normalization", NORMALIZATION),
        ("Rules", RULES),
        ("Tools (optional)", TOOLS),
    ];
    let mut lines = vec!["# Sound-effect design guide".to_string()];
    for (title, items) in sections {
        lines.push(String::new());
        lines.push(format!("## {title}"));
        lines.extend(items.iter().map(|item| format!("- {item}")));
    }
    lines.join("\n")
}
