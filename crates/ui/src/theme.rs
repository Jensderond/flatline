//! Colours, type and sizes. The colours are the table in SPEC.md, plus shades derived from it.

use rune::{Color, HelpLook, TextStyle};

pub const FONTS: &[&[u8]] = &[
    include_bytes!("../fonts/SofiaSans.ttf"),
    include_bytes!("../fonts/GeistMono.ttf"),
];
/// For text and controls, and for code.
pub const FAMILIES: (&str, &str) = ("Sofia Sans", "Geist Mono");

pub const GROUND: u32 = 0x0f0506;
/// Also the area under the line.
pub const PANEL: u32 = 0x1d090c;
pub const INK: u32 = 0xf0d9d4;
/// Secondary text.
pub const SOFT: u32 = 0xad7f7c;
pub const GRID: u32 = 0x47171b;
/// The line, big figures and keys.
pub const ACCENT: u32 = 0xff3b47;
/// Needs attention. For filled tiles, and for nothing else.
pub const DANGER: u32 = 0xc30f23;
/// The selected row.
pub const SELECTED: u32 = 0x4d0e17;
pub const SECOND: u32 = 0xd9b3a8;

pub const WHITE: u32 = 0xffffff;
pub const SIDE: u32 = 0x150709;
pub const HAIR: u32 = 0x2b0f13;
pub const CONTROL: u32 = 0x270d11;
pub const CONTROL_HOVER: u32 = 0x35131a;
pub const ROW_HOVER: u32 = 0x1a080b;
pub const SIDE_ROW_HOVER: u32 = 0x200b0f;
/// The selected row of the pane that doesn't have the keyboard.
pub const QUIET: u32 = 0x2e0c12;
/// Secondary text on a selected row.
pub const SOFT_ON: u32 = 0xd6a5a2;
pub const EDGE: u32 = 0x5c2128;
pub const DISABLED: u32 = 0x7b5553;
pub const TIP: u32 = 0x3a141b;
/// Small icons before a name.
pub const ICON: u32 = 0x8f5f5d;
/// The line and bars that aren't in focus.
pub const DIM: u32 = 0x8c2430;
/// The track of a share on a selected row.
pub const TRACK_ON: u32 = 0x7a2630;
/// Behind the selected part of the line, and under it.
pub const WASH: u32 = 0x240a0f;
pub const UNDER: u32 = 0x40101a;
/// The line of a request that is still coming in, where it isn't in focus.
pub const SECOND_DIM: u32 = 0x83645e;
/// Around a control that is on.
pub const EDGE_ON: u32 = 0x7a1f2b;

/// Of the face in the app icon, which are used for nothing else.
pub const MARK_TILE: u32 = 0x5c121e;
pub const MARK_LID: u32 = 0xc4283b;
pub const MARK_EYE: u32 = 0xfbe6e1;
pub const MARK_PUPIL: u32 = 0x1a070a;

/// What isn't there yet, after the end of a request that is still coming in, and the line of the pinned request.
pub const PAST: u32 = 0xa07a72;
/// The button that matters most.
pub const BONE_HOVER: u32 = 0xffece7;

/// The reds that stand for figures. Those of old data are darker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reds {
    /// The line, big figures and bars.
    pub ink: u32,
    /// The line and bars that aren't in focus.
    pub dim: u32,
    /// Drips, and the bars of shares.
    pub bar: u32,
    /// Filled: needs attention.
    pub tile: u32,
}

impl Reds {
    pub const LIVE: Self = Self {
        ink: ACCENT,
        dim: DIM,
        bar: ACCENT,
        tile: DANGER,
    };
    pub const OLD: Self = Self {
        ink: 0xa5353f,
        dim: 0x5f1c25,
        bar: DIM,
        tile: 0x6b1a26,
    };
}

pub fn color(rgb: u32) -> Color {
    Color::srgb(rgb)
}

/// Over everything behind a drawer.
pub fn shade() -> Color {
    Color::srgb(0x080203).alpha(0.62)
}

// ---------------------------------------------------------------- type

/// Text of the interface, on lines of `line` high.
pub const fn ui(size: f32, line: f32, weight: f32) -> TextStyle {
    TextStyle {
        line_height: line,
        ..TextStyle::new(size, weight)
    }
}

/// The same, with figures that line up.
pub const fn figures(size: f32, line: f32, weight: f32) -> TextStyle {
    ui(size, line, weight).features("'tnum' 1")
}

/// SQL, paths and code.
pub const fn mono(size: f32, line: f32, weight: f32) -> TextStyle {
    ui(size, line, weight).mono()
}

pub const BODY: TextStyle = ui(14.0, 18.0, 400.0);
pub const MEDIUM: TextStyle = ui(14.0, 18.0, 500.0);
pub const BOLD: TextStyle = ui(14.0, 18.0, 700.0);
pub const HEADING: TextStyle = ui(21.0, 24.0, 700.0).tracking(-0.105);

pub fn tooltips() -> HelpLook {
    HelpLook::system(true)
        .fill(color(TIP))
        .ink(color(INK))
        .ring(1.0, color(EDGE))
        .radius(7.0)
        .padding(10.0, 7.0)
        .font(ui(13.5, 17.0, 400.0))
        .max_width(Some(380.0))
        .gap(7.0)
        .margin(6.0)
        .delay(0.45)
        .keycaps(Color::TRANSPARENT, color(SECOND), ui(11.0, 11.0, 400.0), false)
        .keycap_shape(18.0, 5.0, 4.0, 4.0, 8.0)
}

// ---------------------------------------------------------------- sizes

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Size {
    Small,
    Medium,
    Large,
    Huge,
}

/// One left column (figure, layers, list) and one right column (heartbeat, detail).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Layout {
    pub width: f32,
    pub height: f32,
    pub size: Size,
    /// The width of the requests beside the main part, or 0 when they aren't.
    pub side: f32,
    pub left: f32,
    pub right: f32,
    /// The height of the figure and the heartbeat.
    pub band: f32,
    /// Where they start: under the toolbar, and under the banner if there is one.
    pub top: f32,
}

/// The height of the toolbar, with the window's own buttons in it.
pub const BAR: f32 = 48.0;
/// The height of what stands under the toolbar when something is in the way.
pub const BANNER: f32 = 40.0;
pub const DRAWER: f32 = 300.0;
/// Where the window's own buttons start. They are 14 high, so this is the middle of the toolbar.
pub const LIGHTS: (f32, f32) = (16.0, 17.0);

impl Layout {
    pub fn new((width, height): (f32, f32), show_side: bool) -> Self {
        let size = match width {
            w if w < 1100.0 => Size::Small,
            w if w < 1400.0 => Size::Medium,
            w if w < 1700.0 => Size::Large,
            _ => Size::Huge,
        };
        let side = match size {
            _ if !show_side => 0.0,
            Size::Small => 0.0,
            Size::Medium => 268.0,
            Size::Large => 288.0,
            Size::Huge => 312.0,
        };
        let main = width - side;
        let left = match size {
            Size::Small => 352.0,
            _ => (main * 0.36).round().clamp(376.0, 520.0),
        };
        let band = match size {
            Size::Small => 178.0,
            Size::Huge => 272.0,
            _ => 240.0,
        };
        Self {
            width,
            height,
            size,
            side,
            left,
            right: main - left,
            band,
            top: BAR,
        }
    }

    pub fn with_banner(self) -> Self {
        Self {
            top: BAR + BANNER,
            ..self
        }
    }

    pub fn small(&self) -> bool {
        self.size == Size::Small
    }

    pub fn docked(&self) -> bool {
        self.side > 0.0
    }

    /// `small` in a small window, otherwise `other`.
    pub fn pick<T>(&self, small: T, other: T) -> T {
        if self.small() { small } else { other }
    }
}
