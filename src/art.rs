//! Visual-only terminal waiting frames. No model inputs, tools, checkpoints,
//! or evidence journals depend on this module.
use chrono::{Datelike, Local};
use clap::ValueEnum;
use serde::{Deserialize, Serialize};
use std::{
    io::{self, IsTerminal, Write},
    sync::mpsc::{Receiver, RecvTimeoutError},
    time::{Duration, Instant},
};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "snake_case")]
pub enum ArtMode {
    #[default]
    Auto,
    Random,
    #[value(alias = "xmas")]
    Christmas,
    #[value(alias = "newyear")]
    NewYear,
    Winter,
    Spring,
    Summer,
    Autumn,
    Animals,
    Life,
    Earth,
    Space,
    Off,
}
impl ArtMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Random => "random",
            Self::Christmas => "christmas",
            Self::NewYear => "new-year",
            Self::Winter => "winter",
            Self::Spring => "spring",
            Self::Summer => "summer",
            Self::Autumn => "autumn",
            Self::Animals => "animals",
            Self::Life => "life",
            Self::Earth => "earth",
            Self::Space => "space",
            Self::Off => "off",
        }
    }
}
#[derive(Debug)]
struct Frame {
    theme: ArtMode,
    name: &'static str,
    rows: [&'static str; 4],
}
// Original small fixed-height ASCII designs. Keep rows narrow to avoid wraps.
const FRAMES: &[Frame] = &[
    Frame {
        theme: ArtMode::Christmas,
        name: "Tree",
        rows: ["       *", "      /@\\", "     /o*o\\", "    /_____\\  []"],
    },
    Frame {
        theme: ArtMode::Christmas,
        name: "Present",
        rows: ["      \\ /", "    .--X--.", "    |  |  |", "    '-----'"],
    },
    Frame {
        theme: ArtMode::Christmas,
        name: "Reindeer",
        rows: [r"   \  /\  /", r"    \/  \/", r"    ( o o )", r"     \_v_/"],
    },
    Frame {
        theme: ArtMode::Christmas,
        name: "Ornament",
        rows: ["       |", "      _|_", "     ( * )", "      `-'"],
    },
    Frame {
        theme: ArtMode::Christmas,
        name: "Stocking",
        rows: ["      .---.", "      |***|", "   ___|   |", "  (_______|"],
    },
    Frame {
        theme: ArtMode::NewYear,
        name: "Fireworks",
        rows: [
            r"    \ | /     *",
            r"   -- * --  .",
            r"    / | \  \|/",
            r"           -+-",
        ],
    },
    Frame {
        theme: ArtMode::NewYear,
        name: "Midnight",
        rows: ["      12", "    .-|-. ", " 9 (  +  ) 3", "    `-6-'"],
    },
    Frame {
        theme: ArtMode::NewYear,
        name: "Celebration",
        rows: [
            r"    .   *  .",
            r"      \ | /",
            r"       \*/",
            r"      /___\",
        ],
    },
    Frame {
        theme: ArtMode::Winter,
        name: "Snowman",
        rows: ["      _===_", "      (o.o)", "     /( : )\\", "      (___)"],
    },
    Frame {
        theme: ArtMode::Winter,
        name: "Snowflakes",
        rows: [
            r"   \ | /     .",
            r"   --*--   \|/",
            r"   / | \    *",
            r"          / | \",
        ],
    },
    Frame {
        theme: ArtMode::Winter,
        name: "Snow cabin",
        rows: [
            r"       *    .",
            r"      /\",
            r"     /__\",
            r"    | [] |___",
        ],
    },
    Frame {
        theme: ArtMode::Spring,
        name: "Flowers",
        rows: [
            "    @     @",
            "   \\|/   \\|/",
            "    |  @  |",
            "  __|__|__|__",
        ],
    },
    Frame {
        theme: ArtMode::Spring,
        name: "Butterfly",
        rows: [
            r"    .-. .-.",
            r"    \  Y  /",
            r"    /  |  \",
            r"    `-' `-'",
        ],
    },
    Frame {
        theme: ArtMode::Spring,
        name: "Seedling",
        rows: [r"       .-.", r"   .--'  /", r"     \  /", r"    __\|/__"],
    },
    Frame {
        theme: ArtMode::Summer,
        name: "Sunrise",
        rows: [
            r"      \ | /",
            r"    -- ( ) --",
            r"   ~~~\___/~~~",
            r"    ~ ~ ~ ~",
        ],
    },
    Frame {
        theme: ArtMode::Summer,
        name: "Sailboat",
        rows: [
            r"       |\",
            r"       | \",
            r"    ___|__\__",
            r"    \_______/ ~",
        ],
    },
    Frame {
        theme: ArtMode::Autumn,
        name: "Falling leaves",
        rows: [
            r"     .-.",
            r"    /o o\  .",
            r"     \|/    o",
            r"   ___|____o_",
        ],
    },
    Frame {
        theme: ArtMode::Autumn,
        name: "Mushroom",
        rows: [
            r"       .-.",
            r"     .'o o`.",
            r"    (_______)",
            r"       | |",
        ],
    },
    Frame {
        theme: ArtMode::Animals,
        name: "Cat",
        rows: [
            r"      /\_/\",
            r"     ( o.o )",
            r"      > ^ <",
            r"     (___)~~",
        ],
    },
    Frame {
        theme: ArtMode::Animals,
        name: "Fox",
        rows: [
            r"     /\   /\",
            r"    //\___/\\",
            r"    \ o   o /",
            r"     \__v__/",
        ],
    },
    Frame {
        theme: ArtMode::Animals,
        name: "Rabbit",
        rows: [
            r"      (\ /)",
            r"      ( . .)",
            r"      (  v )",
            r"      o___o",
        ],
    },
    Frame {
        theme: ArtMode::Animals,
        name: "Owl",
        rows: [r"      ,_,", r"     (O,O)", r"     ( v )", r"      \_/|_"],
    },
    Frame {
        theme: ArtMode::Animals,
        name: "Snail",
        rows: [
            r"       .-.",
            r"   _  ( @ )",
            r"  (o)  `-'",
            r"   `--------'",
        ],
    },
    Frame {
        theme: ArtMode::Animals,
        name: "Whale",
        rows: [
            r"          .",
            r"      __/\__",
            r"  >< ( o    )",
            r"   ~~~`----'~~",
        ],
    },
    Frame {
        theme: ArtMode::Animals,
        name: "Penguin",
        rows: [
            r"       .-.",
            r"      (o o)",
            r"      /\_/\",
            r"     (__)__)",
        ],
    },
    Frame {
        theme: ArtMode::Animals,
        name: "Monkey",
        rows: [
            r"     .-.-.",
            r"    (o o o)",
            r"     ( . )",
            r"     /| |\~~",
        ],
    },
    Frame {
        theme: ArtMode::Life,
        name: "Coffee break",
        rows: [r"      ) )", r"     ( (", r"    |~~~|]", r"    `---'"],
    },
    Frame {
        theme: ArtMode::Life,
        name: "Heart",
        rows: [
            "     **   **",
            "    **** ****",
            "     *******",
            "       ***",
        ],
    },
    Frame {
        theme: ArtMode::Life,
        name: "Little robot",
        rows: [
            r"      _[_]_",
            r"     | o o |",
            r"    -|  _  |-",
            r"      /   \",
        ],
    },
    Frame {
        theme: ArtMode::Life,
        name: "Book",
        rows: [
            r"    __    __",
            r"   /  \  /  \",
            r"  |    \/    |",
            r"  `----'`----'",
        ],
    },
    Frame {
        theme: ArtMode::Life,
        name: "Music",
        rows: [
            r"      .|   .|",
            r"      ||   ||",
            r"    o-'  o-'",
            r"    ~  ~  ~",
        ],
    },
    Frame {
        theme: ArtMode::Earth,
        name: "Earth",
        rows: [
            r"      .---.",
            r"     /~~  ~\",
            r"    |  ~~   |",
            r"     \___~~/",
        ],
    },
    Frame {
        theme: ArtMode::Earth,
        name: "Mountain",
        rows: [
            r"        /\",
            r"   /\  /^^\",
            r"  /  \/    \",
            r" /__________\",
        ],
    },
    Frame {
        theme: ArtMode::Earth,
        name: "Forest",
        rows: [
            r"    /\   /\",
            r"   /  \ /  \",
            r"  /____V____\",
            r"    ||   ||",
        ],
    },
    Frame {
        theme: ArtMode::Earth,
        name: "Waterfall",
        rows: [
            r"   ___    .",
            r"      \|||",
            r"       |||",
            r"   ~~~~|||~~~",
        ],
    },
    Frame {
        theme: ArtMode::Space,
        name: "Rocket",
        rows: [
            r"       /^\",
            r"      | o |",
            r"     /|___|\",
            r"       vvv",
        ],
    },
    Frame {
        theme: ArtMode::Space,
        name: "Saturn",
        rows: [
            r"      .---.",
            r"   .-(     )-.",
            r"  (___`---'___)",
            r"       *",
        ],
    },
    Frame {
        theme: ArtMode::Space,
        name: "Moon",
        rows: [
            r"   *    .--.",
            r"       /  _/",
            r"       \  `.",
            r"   .    `--'",
        ],
    },
    Frame {
        theme: ArtMode::Space,
        name: "Satellite",
        rows: [r"   [#]---[#]", r"        |", r"       (o)", r"      / | \"],
    },
    Frame {
        theme: ArtMode::Space,
        name: "Comet",
        rows: [
            r"   .   *",
            r"       \\ \",
            r"     \\ \\ \",
            r"           *",
        ],
    },
    Frame {
        theme: ArtMode::Space,
        name: "Galaxy",
        rows: [
            r"    *   .  *",
            r"     .-o-.",
            r"   ( . * . )",
            r"     `---'",
        ],
    },
];

fn seasonal(month: u32, day: u32) -> &'static [ArtMode] {
    use ArtMode::*;
    match (month, day) {
        (12, 1..=25) => &[Christmas, Winter],
        (12, 26..=31) | (1, 1..=7) => &[Christmas, NewYear, Winter],
        (1 | 2, _) => &[Winter],
        (3..=5, _) => &[Spring],
        (6..=8, _) => &[Summer],
        _ => &[Autumn],
    }
}
fn choose(mode: ArtMode, month: u32, day: u32, last: Option<usize>, entropy: u64) -> usize {
    let theme = match mode {
        ArtMode::Auto if entropy % 3 != 0 => Some(seasonal(month, day)),
        ArtMode::Auto | ArtMode::Random | ArtMode::Off => None,
        _ => Some(std::slice::from_ref(&mode)),
    };
    let mut options: Vec<_> = FRAMES
        .iter()
        .enumerate()
        .filter(|(i, f)| Some(*i) != last && theme.is_none_or(|t| t.contains(&f.theme)))
        .map(|(i, _)| i)
        .collect();
    if options.is_empty() {
        options = (0..FRAMES.len()).filter(|i| Some(*i) != last).collect();
    }
    options[(entropy as usize / 3) % options.len()]
}
fn random() -> u64 {
    let bytes = Uuid::new_v4().into_bytes();
    u64::from_le_bytes(bytes[..8].try_into().expect("UUID has 16 bytes"))
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Layout {
    Plain,
    InPlace,
    None,
}
fn layout(mode: ArtMode, inference: bool) -> Layout {
    if mode == ArtMode::Off
        || !inference
        || !io::stdin().is_terminal()
        || !io::stdout().is_terminal()
        || !io::stderr().is_terminal()
    {
        return Layout::None;
    }
    let term = std::env::var("TERM").unwrap_or_default();
    if term == "dumb" {
        return Layout::Plain;
    }
    // Recognize terminals that normally interpret ANSI cursor motion. On
    // unknown Windows hosts, print a static drawing instead of escape codes.
    let ansi = if cfg!(windows) {
        std::env::var_os("WT_SESSION").is_some()
            || std::env::var_os("ANSICON").is_some()
            || std::env::var("TERM_PROGRAM").is_ok_and(|v| v == "vscode")
            || std::env::var("ConEmuANSI").is_ok_and(|v| v == "ON")
    } else {
        !term.is_empty()
    };
    if ansi
        && !std::env::var("COLUMNS")
            .ok()
            .and_then(|v| v.parse::<usize>().ok())
            .is_some_and(|n| n < 45)
    {
        Layout::InPlace
    } else {
        Layout::Plain
    }
}
const ROWS: usize = 5;
const FUCHSIA: &str = "\x1b[38;2;255;0;255m";
const BRIGHT_MAGENTA: &str = "\x1b[95m";
const RESET_FOREGROUND: &str = "\x1b[39m";

fn waiting_color(layout: Layout) -> &'static str {
    // Keep unfamiliar terminals, redirected output, and NO_COLOR unstyled.
    if layout != Layout::InPlace
        || std::env::var_os("NO_COLOR").is_some_and(|value| !value.is_empty())
    {
        return "";
    }
    let colorterm = std::env::var("COLORTERM").unwrap_or_default();
    let term = std::env::var("TERM").unwrap_or_default();
    let program = std::env::var("TERM_PROGRAM").unwrap_or_default();
    if std::env::var_os("WT_SESSION").is_some()
        || matches!(colorterm.as_str(), "truecolor" | "24bit")
        || term.contains("direct")
        || matches!(program.as_str(), "vscode" | "iTerm.app")
    {
        FUCHSIA
    } else {
        BRIGHT_MAGENTA
    }
}
fn draw(
    out: &mut impl Write,
    frame: &Frame,
    elapsed: u64,
    redraw: bool,
    color: &str,
) -> io::Result<()> {
    if redraw {
        write!(out, "\x1b[{ROWS}A\r")?;
    }
    let reset = if color.is_empty() {
        ""
    } else {
        RESET_FOREGROUND
    };
    for row in &frame.rows {
        if redraw {
            write!(out, "\r\x1b[2K")?;
        }
        writeln!(out, "{color}{row}{reset}")?;
    }
    if redraw {
        write!(out, "\r\x1b[2K")?;
    }
    writeln!(
        out,
        "{color}Waiting for model: {elapsed}s | {}{reset}",
        frame.name
    )?;
    out.flush()
}
fn clear(out: &mut impl Write) -> io::Result<()> {
    write!(out, "\x1b[{ROWS}A\r")?;
    for _ in 0..ROWS {
        writeln!(out, "\r\x1b[2K")?;
    }
    write!(out, "\x1b[{ROWS}A\r")?;
    out.flush()
}
/// Stop is signaled via channel disconnect after the request finishes. Artwork
/// never holds the terminal lock while waiting and never delays a completed call.
pub fn heartbeat(stop: Receiver<()>, mode: ArtMode, inference: bool) {
    let layout = layout(mode, inference);
    let color = waiting_color(layout);
    let begin = Instant::now();
    let mut last = None;
    let mut painted = false;
    let mut delay = if layout == Layout::None {
        Duration::from_secs(15)
    } else {
        Duration::from_secs(3)
    };
    while matches!(stop.recv_timeout(delay), Err(RecvTimeoutError::Timeout)) {
        let seconds = begin.elapsed().as_secs();
        if layout != Layout::None && (!painted || layout == Layout::InPlace) {
            let now = Local::now();
            let idx = choose(mode, now.month(), now.day(), last, random());
            if draw(
                &mut io::stderr().lock(),
                &FRAMES[idx],
                seconds,
                painted && layout == Layout::InPlace,
                color,
            )
            .is_err()
            {
                break;
            }
            last = Some(idx);
            painted = true;
        } else {
            eprintln!("[provider] waiting: {seconds}s");
        }
        delay = Duration::from_secs(if layout == Layout::InPlace { 7 } else { 15 });
    }
    if painted && layout == Layout::InPlace {
        let _ = clear(&mut io::stderr().lock());
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn art_is_narrow_printable_and_all_themes_are_present() {
        for f in FRAMES {
            assert!(
                f.rows
                    .iter()
                    .all(|r| r.len() <= 28 && r.bytes().all(|b| (32..=126).contains(&b)))
            );
            assert!(!f.name.is_empty());
        }
        for mode in [
            ArtMode::Christmas,
            ArtMode::NewYear,
            ArtMode::Winter,
            ArtMode::Spring,
            ArtMode::Summer,
            ArtMode::Autumn,
            ArtMode::Animals,
            ArtMode::Life,
            ArtMode::Earth,
            ArtMode::Space,
        ] {
            assert!(FRAMES.iter().filter(|f| f.theme == mode).count() >= 2);
            let i = choose(mode, 12, 28, None, 17);
            assert_eq!(FRAMES[i].theme, mode);
            assert_ne!(choose(mode, 12, 28, Some(i), 17), i);
        }
    }
    #[test]
    fn calendar_bias_and_nonrepeat() {
        assert_eq!(
            seasonal(12, 28),
            &[ArtMode::Christmas, ArtMode::NewYear, ArtMode::Winter]
        );
        assert_eq!(seasonal(3, 1), &[ArtMode::Spring]);
        for seed in 1..100 {
            let i = choose(ArtMode::Auto, 12, 28, None, seed);
            if seed % 3 != 0 {
                assert!(seasonal(12, 28).contains(&FRAMES[i].theme));
            }
            assert_ne!(choose(ArtMode::Random, 12, 28, Some(i), seed), i);
        }
    }
    #[test]
    fn thinking_art_is_fuchsia_and_resets_every_line() {
        for color in [FUCHSIA, BRIGHT_MAGENTA] {
            for redraw in [false, true] {
                let mut out = Vec::new();
                draw(&mut out, &FRAMES[0], 3, redraw, color).unwrap();
                let text = String::from_utf8(out).unwrap();
                assert_eq!(text.matches(color).count(), ROWS);
                assert_eq!(text.matches(RESET_FOREGROUND).count(), ROWS);
                assert!(text.contains(&format!(
                    "{color}Waiting for model: 3s | Tree{RESET_FOREGROUND}"
                )));
                assert!(text.lines().all(|line| line.ends_with(RESET_FOREGROUND)));
            }
        }
        assert_eq!(waiting_color(Layout::None), "");
        assert_eq!(waiting_color(Layout::Plain), "");
    }
    #[test]
    fn fixed_height_frame_and_cleanup() {
        let mut b = Vec::new();
        draw(&mut b, &FRAMES[0], 3, false, "").unwrap();
        assert_eq!(b.iter().filter(|&&c| c == b'\n').count(), ROWS);
        assert!(!b.contains(&27));
        b.clear();
        draw(&mut b, &FRAMES[1], 10, true, FUCHSIA).unwrap();
        assert!(b.starts_with(b"\x1b[5A\r"));
        b.clear();
        clear(&mut b).unwrap();
        assert!(b.ends_with(b"\x1b[5A\r"));
    }
}
