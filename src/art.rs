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
        theme: ArtMode::Christmas,
        name: "Santa",
        rows: [r"       /\*", r"      /__\", "     (o  o)", "   o-[~~~]-o"],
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

// Original animation poses. Keep the four-line canvas and a conservative
// ASCII width so rendering never depends on Unicode character width.
const TICK: Duration = Duration::from_millis(300);
const SCENE_TICKS: usize = 28;
fn animated_rows(frame: &Frame, tick: usize) -> [String; 4] {
    let n = tick % 8;
    let swaying = [0, 1, 2, 3, 3, 2, 1, 0][n];
    let mut rows = frame.rows.map(str::to_owned);
    match frame.name {
        "Tree" => {
            rows[0] = ["       *", "       +", "       *", "       #"][n % 4].into();
            rows[1] = [r"      /@\", r"      /o\", r"      /*\", r"      /o\"][n % 4].into();
            rows[2] = [r"     /o*o\", r"     /*o*\", r"     /@o@\", r"     /o@o\"][n % 4].into();
        }
        "Present" => {
            rows[0] = [r"      \ /", r"     _\/_", r"     /  \", r"      \ /"][n % 4].into();
        }
        "Ornament" => {
            for row in &mut rows {
                *row = format!("{}{}", " ".repeat(swaying), row);
            }
            rows[2] = format!(
                "{}{}",
                " ".repeat(swaying),
                ["     ( * )", "     ( + )", "     ( o )"][n % 3]
            );
        }
        "Reindeer" => {
            if n == 4 || n == 5 {
                rows[2] = "    ( - - )".into();
            }
            rows[3] = [r"     \_v_/", r"     \_o_/", r"     \_v_/"][n % 3].into();
        }
        "Stocking" => {
            rows[1] = ["      |***|", "      |+*+|", "      |o*o|"][n % 3].into();
        }
        "Santa" => {
            rows[2] = if n == 4 { "     (-  -)" } else { "     (o  o)" }.into();
            rows[3] = [
                r"   o-[~~~]-o",
                r"   o\[~~~]-o",
                r"   o^[~~~]-o",
                r"   o/[~~~]-o",
            ][n % 4]
                .into();
        }
        "Fireworks" => {
            let poses = [
                ["", "", "       ^", "       |"],
                ["", "       ^", "       |", "       ."],
                ["       *", "       |", "       .", ""],
                [r"     \ | /", "      -+-", r"     / | \", ""],
                [r"   . \ | / .", "   --  *  --", r"   . / | \ .", "       ."],
                [
                    r"  *  .   .  *",
                    "    .  +  .",
                    r"  .  /  \  .",
                    "    *     *",
                ],
                ["  .         .", "     *   *", "   .       .", "      . ."],
                ["", "    .     .", "       .", "       ."],
            ];
            rows = poses[n].map(str::to_owned);
        }
        "Midnight" => {
            rows[1] = [r"    .-|-. ", r"    .-/-.", r"    .-\-.", r"    .-|-."][n % 4].into();
            rows[2] = [
                " 9 (  +  ) 3",
                " 9 (  +/ ) 3",
                " 9 (  +- ) 3",
                " 9 (  +  ) 3",
            ][n % 4]
                .into();
        }
        "Celebration" => {
            rows[0] = [
                "    .   *  .",
                "    *   .  *",
                "   .   +    .",
                "    +  .   +",
            ][n % 4]
                .into();
        }
        "Snowman" => {
            rows[1] = if n == 4 { "      (-.-)" } else { "      (o.o)" }.into();
            rows[2] = [r"     /( : )\", r"     \( : )/", r"     /( : )\"][n % 3].into();
        }
        "Snowflakes" => {
            rows[0] = [r"   \ | /", "      +", r"     \|/"][n % 3].into();
            rows[1] = ["   --*--", "    -* -", "    --*--"][n % 3].into();
        }
        "Snow cabin" => {
            rows[3] = ["    | [] |___", "    | ## |___", "    | [] |___"][n % 3].into();
        }
        "Flowers" => {
            rows[0] = ["    @     @", "     @   @", "    *     *", "     @   @"][n % 4].into();
            rows[1] = [
                r"   \|/   \|/",
                r"    /|   |\",
                r"   \|/   \|/",
                r"    /|   |\",
            ][n % 4]
                .into();
        }
        "Butterfly" => {
            rows = [
                [
                    r"    .-. .-.",
                    r"    \  Y  /",
                    r"    /  |  \",
                    r"    `-' `-'",
                ],
                [r"     . .", r"      \Y/", r"      /|\", r"     ' '"],
                [r"       |", r"       Y", r"      /|\", r"       |"],
                [r"     . .", r"      \Y/", r"      /|\", r"     ' '"],
            ][n % 4]
                .map(str::to_owned);
            for row in &mut rows {
                *row = format!("{}{}", " ".repeat(swaying), row);
            }
        }
        "Seedling" => {
            rows[0] = ["       .-.", "      .-.", "       .-.", "        .-."][n % 4].into();
            rows[1] = ["   .--'  /", "    .-'  /", "   .--'  /", "    .--'  /"][n % 4].into();
        }
        "Sunrise" => {
            rows[0] = [r"      \ | /", r"      \ * /", r"        *", r"      \ | /"][n % 4].into();
            rows[3] = ["    ~ ~ ~ ~", "     ~ ~ ~ ~", "   ~ ~ ~ ~ ", "    ~ ~ ~ ~"][n % 4].into();
        }
        "Snail" => {
            for row in &mut rows {
                *row = format!("{}{}", " ".repeat(n), row);
            }
            if n % 2 == 1 {
                rows[2] = format!("{}{}", " ".repeat(n), r"  (o') `-'");
            }
        }
        "Sailboat" | "Penguin" | "Satellite" => {
            for row in &mut rows {
                *row = format!("{}{}", " ".repeat(swaying), row);
            }
        }
        "Falling leaves" => {
            rows[1] = [r"    /o o\  .", r"    /o o\", r"    /o o\  o"][n % 3].into();
        }
        "Mushroom" => {
            rows[1] = ["     .'o o`.", "     .'* *`.", "     .'o o`."][n % 3].into();
        }
        "Cat" => {
            if n == 4 || n == 5 {
                rows[1] = "     (-.-)".into();
            }
            rows[3] = [
                r"     (___)~~",
                r"     (___)~^",
                r"     (___)~\",
                r"     (___)~~",
            ][n % 4]
                .into();
        }
        "Fox" => {
            rows[2] = if n == 4 {
                r"    \ -   - /"
            } else {
                r"    \ o   o /"
            }
            .into();
            rows[3] = [r"     \__v__/", r"     \__o__/", r"     \__v__/"][n % 3].into();
        }
        "Rabbit" => {
            rows[0] = [
                r"      (\ /)",
                r"      (| /)",
                r"      (\ |)",
                r"      (\ /)",
            ][n % 4]
                .into();
            rows[1] = if n == 4 {
                "      ( - -)"
            } else {
                "      ( . .)"
            }
            .into();
        }
        "Owl" => {
            rows[1] = if n == 4 || n == 5 {
                "     (-,-)"
            } else {
                "     (O,O)"
            }
            .into();
            rows[2] = ["     ( v )", "     ( ^ )", "     ( v )"][n % 3].into();
        }
        "Whale" => {
            rows[0] = ["", "          .", "        . | .", r"       \ .|. /"][n % 4].into();
            rows[3] = ["   ~~~`----'~~", "  ~~~~`----'~", "    ~~`----'~~~"][n % 3].into();
        }
        "Monkey" => {
            rows[1] = if n == 4 { "    (o - o)" } else { "    (o o o)" }.into();
            rows[3] = [
                r"     /| |\~~",
                r"     /| |\~^",
                r"     /| |\~\",
                r"     /| |\~~",
            ][n % 4]
                .into();
        }
        "Coffee break" => {
            rows[0] = ["      ) )", "     ( (", "       ) )", "      ( ("][n % 4].into();
            rows[1] = ["     ( (", "      ) )", "     ( (", "      ) )"][n % 4].into();
        }
        "Heart" => {
            if n % 4 <= 1 {
                rows =
                    ["      *   *", "     *** ***", "      *****", "        *"].map(str::to_owned);
            }
        }
        "Little robot" => {
            rows[1] = if n == 4 {
                "     | - - |"
            } else {
                "     | o o |"
            }
            .into();
            rows[2] = [
                "    -|  _  |-",
                r"    \|  _  |/",
                r"    /|  _  |\",
                "    -|  _  |-",
            ][n % 4]
                .into();
        }
        "Book" => {
            rows[1] = [
                r"   /  \  /  \",
                r"   / |--/   \",
                r"   /  |/    \",
                r"   /  \  /  \",
            ][n % 4]
                .into();
        }
        "Music" => {
            rows[3] = ["    ~  ~  ~", "     ~  ~  ~", "   ~  ~  ~", "    ~  ~  ~"][n % 4].into();
        }
        "Earth" => {
            rows[1] = [
                r"     /~~  ~\",
                r"     / ~~~ \",
                r"     /  ~~~\",
                r"     /~   ~\",
            ][n % 4]
                .into();
            rows[2] = [
                "    |  ~~   |",
                "    |   ~~  |",
                "    |    ~~ |",
                "    |~~     |",
            ][n % 4]
                .into();
        }
        "Mountain" => {
            rows[0] = [r"   .    /\", r"    .   /\", r"     .  /\", r"      . /\"][n % 4].into();
        }
        "Forest" => {
            rows[0] = [
                r"    /\   /\",
                r"   /\    /\",
                r"    /\    /\",
                r"    /\   /\",
            ][n % 4]
                .into();
        }
        "Waterfall" => {
            rows[1] = [r"      \|||", r"      \:||", r"      \|:|", r"      \||:"][n % 4].into();
            rows[2] = ["       |||", "       ||:", "       :||", "       |:|"][n % 4].into();
            rows[3] = ["   ~~~~|||~~~", "    ~~~|||~~~~", "   ~~~~|||~~~"][n % 3].into();
        }
        "Rocket" => {
            for row in &mut rows {
                *row = format!("{}{}", " ".repeat(swaying / 2), row);
            }
            rows[3] = format!(
                "{}{}",
                " ".repeat(swaying / 2),
                ["       vvv", "       VVV", "      v V v", "       .V."][n % 4]
            );
        }
        "Saturn" => {
            rows[3] = [
                "   *",
                "     *",
                "       *",
                "         *",
                "           *",
                "         *",
                "       *",
                "     *",
            ][n]
                .into();
        }
        "Moon" => {
            rows[0] = [
                " *      .--.",
                "   +    .--.",
                "     *  .--.",
                "   .    .--.",
            ][n % 4]
                .into();
        }
        "Comet" => {
            let trail = [r"\\\*", r"---*", r"~~~*", r"...*"][n % 4];
            rows = std::array::from_fn(|r| {
                if r == n % 4 {
                    format!("{}{}", " ".repeat(2 + 3 * n), trail)
                } else {
                    String::new()
                }
            });
        }
        "Galaxy" => {
            rows[0] = [
                "    *   .  *",
                "    .   *  .",
                "    +   .  +",
                "    .   +  .",
            ][n % 4]
                .into();
            rows[2] = [
                "   ( . * . )",
                "   ( * . * )",
                "   ( + * + )",
                "   ( . + . )",
            ][n % 4]
                .into();
        }
        _ => {}
    }
    // A small independently moving particle: snow, confetti, pollen, a
    // drifting leaf, bubble or star. It never overwrites the drawing.
    if frame.name != "Fireworks" && frame.name != "Comet" {
        let row = n % 4;
        let column = 20 + (n / 2) % 4;
        let particle = match frame.theme {
            ArtMode::Christmas | ArtMode::Winter => '*',
            ArtMode::NewYear | ArtMode::Space => '+',
            ArtMode::Autumn => 'o',
            ArtMode::Summer | ArtMode::Earth => '~',
            _ => '.',
        };
        if rows[row].len() <= column {
            rows[row].push_str(&" ".repeat(column - rows[row].len()));
            rows[row].push(particle);
        }
    }
    rows
}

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
        ArtMode::Auto if !entropy.is_multiple_of(3) => Some(seasonal(month, day)),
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
            GetStdHandle, STD_ERROR_HANDLE, STD_OUTPUT_HANDLE, SetConsoleMode,
            SetConsoleTextAttribute,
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
            Self::probe_stream(true)
        }

        pub(super) fn probe_stream(stderr: bool) -> Option<Self> {
            // SAFETY: GetStdHandle requires no pointer parameters. The returned
            // handle is borrowed and never closed by this module.
            let handle = unsafe {
                GetStdHandle(if stderr {
                    STD_ERROR_HANDLE
                } else {
                    STD_OUTPUT_HANDLE
                })
            };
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
            self.native_color(FOREGROUND_RED | FOREGROUND_BLUE)
        }

        pub(super) fn native_cyan(&self) -> Option<ColorGuard> {
            self.native_color(FOREGROUND_GREEN | FOREGROUND_BLUE)
        }

        fn native_color(&self, foreground: u16) -> Option<ColorGuard> {
            if self.vt {
                return None;
            }
            let original = self.info()?.wAttributes;
            let foreground_mask =
                FOREGROUND_RED | FOREGROUND_GREEN | FOREGROUND_BLUE | FOREGROUND_INTENSITY;
            let color = (original & !foreground_mask) | foreground | FOREGROUND_INTENSITY;
            // SAFETY: valid console handle and documented WORD character attributes.
            if unsafe { SetConsoleTextAttribute(self.handle, color) } == 0 {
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
const BRIGHT_CYAN: &str = "\x1b[96m";

/// Color only visible assistant content; never alter checkpoint or piped output.
pub fn assistant_answer(answer: &str, stderr: bool) {
    let terminal = if stderr {
        io::stderr().is_terminal()
    } else {
        io::stdout().is_terminal()
    };
    let enabled = terminal && color_enabled() && !std::env::var("TERM").is_ok_and(|t| t == "dumb");
    #[cfg(windows)]
    let console = enabled
        .then(|| windows_console::Console::probe_stream(stderr))
        .flatten();
    #[cfg(windows)]
    let ansi = console.as_ref().is_some_and(|c| c.vt);
    #[cfg(windows)]
    let _native = console.as_ref().and_then(|c| c.native_cyan());
    #[cfg(not(windows))]
    let ansi = enabled && std::env::var("TERM").is_ok_and(|t| !t.is_empty());
    let (color, reset) = if ansi {
        (BRIGHT_CYAN, RESET_FOREGROUND)
    } else {
        ("", "")
    };
    if stderr {
        eprintln!("{color}[assistant] {answer}{reset}");
    } else {
        println!("{color}{answer}{reset}");
    }
}

fn draw(
    out: &mut impl Write,
    frame: &Frame,
    elapsed: u64,
    redraw: bool,
    color: &str,
    tick: usize,
) -> io::Result<()> {
    let mut buffer = Vec::with_capacity(256);
    if redraw {
        write!(buffer, "\x1b[{ROWS}A\r")?;
    }
    let reset = if color.is_empty() {
        ""
    } else {
        RESET_FOREGROUND
    };
    for row in animated_rows(frame, tick) {
        if redraw {
            write!(buffer, "\r\x1b[2K")?;
        }
        writeln!(buffer, "{color}{row}{reset}")?;
    }
    if redraw {
        write!(buffer, "\r\x1b[2K")?;
    }
    let spinner = ['|', '/', '-', '\\'][tick % 4];
    writeln!(
        buffer,
        "{color}Waiting for model: {elapsed}s | {} {spinner}{reset}",
        frame.name
    )?;
    out.write_all(&buffer)?;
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
    let mut tick = 0usize;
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
            // Select a new scene only after a complete animation interval.
            // Advance pose on every tick; no scrollback spam on ANSI terminals.
            if tick.is_multiple_of(SCENE_TICKS) || last.is_none() {
                let now = Local::now();
                last = Some(choose(mode, now.month(), now.day(), last, random()));
            }
            let idx = last.expect("at least one scene selected");
            if draw(
                &mut io::stderr().lock(),
                &FRAMES[idx],
                seconds,
                painted && layout == Layout::InPlace,
                color,
                tick % SCENE_TICKS,
            )
            .is_err()
            {
                break;
            }
            tick = tick.wrapping_add(1);
            painted = true;
        } else {
            let reset = if color.is_empty() {
                ""
            } else {
                RESET_FOREGROUND
            };
            eprintln!("{color}[provider] waiting: {seconds}s{reset}");
        }
        delay = if layout == Layout::InPlace {
            TICK
        } else {
            Duration::from_secs(15)
        };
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
    fn every_scene_moves_and_stays_within_the_ascii_canvas() {
        for frame in FRAMES {
            let poses: std::collections::HashSet<_> = (0..SCENE_TICKS)
                .map(|tick| animated_rows(frame, tick))
                .collect();
            assert!(poses.len() >= 3, "static scene: {}", frame.name);
            for pose in poses {
                assert!(
                    pose.iter()
                        .all(|row| row.len() <= 28 && row.bytes().all(|b| (32..=126).contains(&b))),
                    "unsafe or oversize drawing: {}",
                    frame.name
                );
            }
        }
    }
    #[test]
    fn spinner_and_scene_pose_change_without_extra_rows() {
        let mut a = Vec::new();
        let mut b = Vec::new();
        draw(&mut a, &FRAMES[0], 3, false, FUCHSIA, 0).unwrap();
        draw(&mut b, &FRAMES[0], 3, true, FUCHSIA, 1).unwrap();
        assert_ne!(a, b);
        assert!(String::from_utf8_lossy(&a).contains("Tree |"));
        assert!(String::from_utf8_lossy(&b).contains("Tree /"));
        assert_eq!(a.iter().filter(|&&c| c == b'\n').count(), ROWS);
        assert_eq!(b.iter().filter(|&&c| c == b'\n').count(), ROWS);
        assert!(b.starts_with(b"\x1b[5A\r"));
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
                draw(&mut out, &FRAMES[0], 3, redraw, color, 0).unwrap();
                let text = String::from_utf8(out).unwrap();
                assert_eq!(text.matches(color).count(), ROWS);
                assert_eq!(text.matches(RESET_FOREGROUND).count(), ROWS);
                assert!(text.contains(&format!(
                    "{color}Waiting for model: 3s | Tree |{RESET_FOREGROUND}"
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
        draw(&mut b, &FRAMES[0], 3, false, "", 0).unwrap();
        assert_eq!(b.iter().filter(|&&c| c == b'\n').count(), ROWS);
        assert!(!b.contains(&27));
        b.clear();
        draw(&mut b, &FRAMES[1], 10, true, FUCHSIA, 1).unwrap();
        assert!(b.starts_with(b"\x1b[5A\r"));
        b.clear();
        clear(&mut b).unwrap();
        assert!(b.ends_with(b"\x1b[5A\r"));
    }
}
