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
fn interactive_art(mode: ArtMode, inference: bool) -> bool {
    mode != ArtMode::Off
        && inference
        && io::stdin().is_terminal()
        && io::stdout().is_terminal()
        && io::stderr().is_terminal()
}
fn choose_layout(interactive: bool, ansi: bool, columns: Option<usize>) -> Layout {
    if !interactive {
        Layout::None
    } else if ansi && !columns.is_some_and(|n| n < 45) {
        Layout::InPlace
    } else {
        Layout::Plain
    }
}
const ROWS: usize = 5;
const FUCHSIA: &str = "\x1b[38;2;255;0;255m";
const BRIGHT_MAGENTA: &str = "\x1b[95m";
const RESET_FOREGROUND: &str = "\x1b[39m";

fn color_enabled() -> bool {
    !std::env::var_os("NO_COLOR").is_some_and(|value| !value.is_empty())
}
fn waiting_color(ansi: bool, truecolor: bool, enabled: bool) -> &'static str {
    if !ansi || !enabled {
        ""
    } else if truecolor {
        FUCHSIA
    } else {
        BRIGHT_MAGENTA
    }
}
fn truecolor_hint(term: &str) -> bool {
    let colorterm = std::env::var("COLORTERM").unwrap_or_default();
    let program = std::env::var("TERM_PROGRAM").unwrap_or_default();
    std::env::var_os("WT_SESSION").is_some()
        || matches!(colorterm.as_str(), "truecolor" | "24bit")
        || term.contains("direct")
        || matches!(program.as_str(), "vscode" | "iTerm.app")
}
#[cfg(windows)]
mod windows_console {
    use windows_sys::Win32::{
        Foundation::{HANDLE, INVALID_HANDLE_VALUE},
        System::Console::{
            CONSOLE_SCREEN_BUFFER_INFO, ENABLE_PROCESSED_OUTPUT,
            ENABLE_VIRTUAL_TERMINAL_PROCESSING, FOREGROUND_BLUE, FOREGROUND_GREEN,
            FOREGROUND_INTENSITY, FOREGROUND_RED, GetConsoleMode, GetConsoleScreenBufferInfo,
            GetStdHandle, STD_ERROR_HANDLE, SetConsoleMode, SetConsoleTextAttribute,
        },
    };

    // The original console mode is restored before the model reply is printed.
    // These are borrowed OS standard handles, not owned resources.
    pub(super) struct Console {
        handle: HANDLE,
        original_mode: Option<u32>,
        pub(super) vt: bool,
    }

    impl Console {
        pub(super) fn probe() -> Option<Self> {
            // SAFETY: GetStdHandle requires no pointer parameters. The returned
            // handle is borrowed and never closed by this module.
            let handle = unsafe { GetStdHandle(STD_ERROR_HANDLE) };
            if handle.is_null() || handle == INVALID_HANDLE_VALUE {
                return None;
            }
            let mut mode = 0;
            // SAFETY: mode is a valid, writable DWORD and handle was checked.
            if unsafe { GetConsoleMode(handle, &mut mode) } == 0 {
                return None;
            }
            let desired = mode | ENABLE_PROCESSED_OUTPUT | ENABLE_VIRTUAL_TERMINAL_PROCESSING;
            // SAFETY: Valid console handle and documented output mode flags.
            let vt = desired == mode || unsafe { SetConsoleMode(handle, desired) } != 0;
            Some(Self {
                handle,
                original_mode: (vt && desired != mode).then_some(mode),
                vt,
            })
        }

        fn info(&self) -> Option<CONSOLE_SCREEN_BUFFER_INFO> {
            let mut info = CONSOLE_SCREEN_BUFFER_INFO::default();
            // SAFETY: info is writable and self.handle is a verified console handle.
            (unsafe { GetConsoleScreenBufferInfo(self.handle, &mut info) } != 0).then_some(info)
        }

        pub(super) fn columns(&self) -> Option<usize> {
            let info = self.info()?;
            usize::try_from(i32::from(info.srWindow.Right) - i32::from(info.srWindow.Left) + 1).ok()
        }

        // Older/legacy console hosts can reject ANSI; use their native 16-color
        // API for the static frame instead. The user's background and other
        // attribute bits are preserved, and all attributes are restored on drop.
        pub(super) fn native_magenta(&self) -> Option<ColorGuard> {
            if self.vt {
                return None;
            }
            let original = self.info()?.wAttributes;
            let foreground_mask =
                FOREGROUND_RED | FOREGROUND_GREEN | FOREGROUND_BLUE | FOREGROUND_INTENSITY;
            let magenta = (original & !foreground_mask)
                | FOREGROUND_RED
                | FOREGROUND_BLUE
                | FOREGROUND_INTENSITY;
            // SAFETY: valid console handle and documented WORD character attributes.
            if unsafe { SetConsoleTextAttribute(self.handle, magenta) } == 0 {
                return None;
            }
            Some(ColorGuard {
                handle: self.handle,
                original,
            })
        }
    }

    impl Drop for Console {
        fn drop(&mut self) {
            if let Some(mode) = self.original_mode {
                // SAFETY: restore the mode obtained from the same borrowed console.
                unsafe { SetConsoleMode(self.handle, mode) };
            }
        }
    }
    pub(super) struct ColorGuard {
        handle: HANDLE,
        original: u16,
    }
    impl Drop for ColorGuard {
        fn drop(&mut self) {
            // SAFETY: restore the attributes obtained from the same console.
            unsafe { SetConsoleTextAttribute(self.handle, self.original) };
        }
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
    let interactive = interactive_art(mode, inference);
    let term = std::env::var("TERM").unwrap_or_default();
    let terminal_allowed = interactive && term != "dumb";
    #[cfg(windows)]
    let console = terminal_allowed
        .then(windows_console::Console::probe)
        .flatten();
    // Prefer actual console API detection on Windows (including classic
    // PowerShell). Environment hints are only a fallback for other ANSI hosts.
    #[cfg(windows)]
    let ansi = terminal_allowed
        && console.as_ref().map_or_else(
            || {
                std::env::var_os("WT_SESSION").is_some()
                    || std::env::var_os("ANSICON").is_some()
                    || std::env::var("TERM_PROGRAM").is_ok_and(|v| v == "vscode")
                    || std::env::var("ConEmuANSI").is_ok_and(|v| v == "ON")
            },
            |c| c.vt,
        );
    #[cfg(not(windows))]
    let ansi = terminal_allowed && !term.is_empty();
    let columns = std::env::var("COLUMNS")
        .ok()
        .and_then(|v| v.parse::<usize>().ok());
    #[cfg(windows)]
    let columns = console.as_ref().and_then(|c| c.columns()).or(columns);
    let layout = choose_layout(interactive, ansi, columns);
    let enabled = color_enabled();
    let color = waiting_color(ansi, truecolor_hint(&term), enabled);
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
        // The native legacy color guard is scoped to this frame/status line
        // and restores attributes before the wait or normal output resumes.
        #[cfg(windows)]
        let _native_color = if enabled && layout != Layout::None && !ansi {
            console.as_ref().and_then(|c| c.native_magenta())
        } else {
            None
        };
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
            let reset = if color.is_empty() {
                ""
            } else {
                RESET_FOREGROUND
            };
            eprintln!("{color}[provider] waiting: {seconds}s{reset}");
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
        assert_eq!(waiting_color(false, true, true), "");
        assert_eq!(waiting_color(true, true, false), "");
        assert_eq!(waiting_color(true, true, true), FUCHSIA);
        assert_eq!(waiting_color(true, false, true), BRIGHT_MAGENTA);
    }
    #[test]
    fn detected_console_allows_color_and_rotation_without_environment_hints() {
        assert!(choose_layout(true, true, Some(120)) == Layout::InPlace);
        assert!(choose_layout(true, true, Some(30)) == Layout::Plain);
        assert!(choose_layout(true, false, Some(120)) == Layout::Plain);
        assert!(choose_layout(false, true, Some(120)) == Layout::None);
        // Color on narrow ANSI consoles does not depend on cursor redraw.
        assert_eq!(waiting_color(true, false, true), BRIGHT_MAGENTA);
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
