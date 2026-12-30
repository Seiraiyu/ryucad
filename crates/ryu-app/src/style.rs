//! The window's look: the `ui.style` preference (a predefined palette,
//! corners and spacing for light and dark), high contrast, and the
//! colours a window paints its selection, hover, participants and
//! highlights in. Participants' and highlights' colours are
//! `ryu_session::colours`', so a highlight looks the same in every
//! window and every render. Moved from ryucad-app by ryueda 3.C.

use egui::{Color32, CornerRadius, Margin, Shadow, Stroke};
use ryu_session::live::Style;

pub type Rgb = [f32; 3];

/// This window's selection. It, the hover and the chosen feature's
/// faces stay apart from each other, from every colour below and from the
/// model and the viewport, for colour-blind eyes too (the
/// colour-blindness test).
pub const SELECTED: Rgb = [0.50, 0.67, 1.0];
/// What the mouse is over.
pub const HOVER: Rgb = [0.52, 0.86, 1.0];
/// Colours for other participants, in turn, and a participant's colour
/// from their ID: `ryu_session::colours`', so marks and pins are one
/// colour in every window and every render.
pub use ryu_session::colours::{PARTICIPANTS as PALETTE, participant};

/// A highlight's colour by style.
pub fn highlight(style: Style) -> Rgb {
    ryu_session::colours::highlight(style)
}

pub fn color32(c: Rgb) -> Color32 {
    let b = |x: f32| (x.clamp(0.0, 1.0) * 255.0).round() as u8;
    Color32::from_rgb(b(c[0]), b(c[1]), b(c[2]))
}

/// The `ui.style` preference: which predefined look the window takes.
/// Every style has the same layout; only colours, corners and spacing
/// differ.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Look {
    /// Warm paper neutrals, orange and blue, square corners, dense.
    #[default]
    Drafting,
    /// Cool greys, sky blue and slate.
    Graphite,
    /// White and roomier, teal and indigo, round corners.
    Studio,
}

/// The `ui.contrast` preference: the look's own colours, or one
/// high-contrast palette per theme over the look's metrics.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Contrast {
    #[default]
    Normal,
    High,
}

impl Contrast {
    pub fn parse(s: &str) -> Contrast {
        match s {
            "high" => Contrast::High,
            _ => Contrast::Normal,
        }
    }
}

/// High contrast in a light theme: black on white, a dark blue accent
/// (`design/app/app.css`).
const HIGH_LIGHT: Palette = Palette {
    app: 0xffffff,
    viewport: 0xf2f2f2,
    raised: 0xffffff,
    frame: 0xffffff,
    frame_hover: 0xe6e6e6,
    frame_active: 0xd0d0d0,
    border: 0x000000,
    border_strong: 0x000000,
    text: 0x000000,
    text_weak: 0x333333,
    accent: 0x0037a6,
    on_accent: 0xffffff,
    band: 0x000000,
    band_text: 0xffffff,
    band_mark: 0xffffff,
    strip: 0xffffff,
    strip_text: 0x000000,
    strip_border: 0x000000,
    tool: 0x000000,
    hover: 0xe6e6e6,
    field_border: 0x000000,
    select_bg: 0x0037a6,
    select_fg: 0xffffff,
    warning: 0x7a4d00,
    danger: 0xb00000,
    ok: 0x006b21,
    focus: 0x0037a6,
    annotate: 0x005a62,
    direct: 0x9c0000,
    icon: None,
};

/// High contrast in a dark theme: white on black, a yellow accent.
const HIGH_DARK: Palette = Palette {
    app: 0x000000,
    viewport: 0x2b2b2b,
    raised: 0x000000,
    frame: 0x000000,
    frame_hover: 0x262626,
    frame_active: 0x404040,
    border: 0xffffff,
    border_strong: 0xffffff,
    text: 0xffffff,
    text_weak: 0xd6d6d6,
    accent: 0xffd400,
    on_accent: 0x000000,
    band: 0x000000,
    band_text: 0xffffff,
    band_mark: 0xffd400,
    strip: 0x000000,
    strip_text: 0xffffff,
    strip_border: 0xffffff,
    tool: 0xffffff,
    hover: 0x262626,
    field_border: 0xffffff,
    select_bg: 0xffd400,
    select_fg: 0x000000,
    warning: 0xffb000,
    danger: 0xff6b6b,
    ok: 0x4cff7a,
    focus: 0xffd400,
    annotate: 0x5ce6ee,
    direct: 0xff8a80,
    icon: None,
};

/// A style's colours in one mode, as `0xRRGGBB`: the mockups' palettes
/// (`design/app/app.css`, plan 11.A), which pass WCAG AA.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Palette {
    pub app: u32,
    /// The 3D view's; only light ones are used (see `viewport_background`).
    pub viewport: u32,
    pub raised: u32,
    pub frame: u32,
    pub frame_hover: u32,
    pub frame_active: u32,
    pub border: u32,
    pub border_strong: u32,
    pub text: u32,
    pub text_weak: u32,
    /// The look's first colour: parts, the main button, what is chosen
    /// or changed, the open tab's line.
    pub accent: u32,
    /// The text on the main button.
    pub on_accent: u32,
    /// The strip across the window's top, which holds the menus.
    pub band: u32,
    pub band_text: u32,
    /// The app's name on the band.
    pub band_mark: u32,
    /// A panel's section heading.
    pub strip: u32,
    pub strip_text: u32,
    pub strip_border: u32,
    /// The look's second colour: button outlines, links, tools, sketches
    /// and planes.
    pub tool: u32,
    /// A row or a button under the pointer.
    pub hover: u32,
    /// Round a typed field and a list that drops down.
    pub field_border: u32,
    pub select_bg: u32,
    pub select_fg: u32,
    /// Stale, redundant, modified: amber.
    pub warning: u32,
    /// Failed, conflicting: red.
    pub danger: u32,
    /// Released, added: green.
    pub ok: u32,
    /// The keyboard focus ring.
    pub focus: u32,
    /// Annotate's bar and the viewport's frame while annotating: teal.
    /// Studio's `accent` is close to it (7.8 apart, fewer for colour-blind
    /// eyes), so the bar never rests on its colour: its icon, its
    /// `Annotating:` and the frame say what it is.
    pub annotate: u32,
    /// Direct edit's bar and frame: red, apart from `annotate` for every
    /// simulated vision.
    pub direct: u32,
    /// The icons'; none in high contrast, which draws them as outlines in
    /// the text's colour.
    pub icon: Option<IconColours>,
}

/// What an icon's fills and lines are drawn in ([`crate::icon`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IconColours {
    /// The look's first colour, light, middle, dark and for lines.
    pub first: [u32; 4],
    /// Its second, the same.
    pub second: [u32; 4],
    /// Pale shades of the second: light, middle and dark.
    pub pale: [u32; 3],
    /// What shows through a hole, and a page.
    pub paper: u32,
}

/// A look's own surfaces, text and status colours: what stays when its
/// two colours change.
struct Greys {
    app: u32,
    viewport: u32,
    raised: u32,
    frame: u32,
    frame_hover: u32,
    frame_active: u32,
    border: u32,
    border_strong: u32,
    text: u32,
    text_weak: u32,
    warning: u32,
    danger: u32,
    ok: u32,
    annotate: u32,
    direct: u32,
    field_border: u32,
}

/// The two colours a look is made from, and its band: the first marks
/// parts, what is chosen and the main button; the second is headings,
/// buttons, sketches and tools.
struct Pair {
    first: u32,
    second: u32,
    band: u32,
}

const GRAPHITE: Pair = Pair {
    first: 0x0b75ac,
    second: 0x4a5a70,
    band: 0x26303d,
};
const STUDIO: Pair = Pair {
    first: 0x0b7a75,
    second: 0x3557f0,
    band: 0x232c78,
};

/// `a` with `t` of the way to `b`, a channel at a time.
fn mix(a: u32, b: u32, t: f64) -> u32 {
    [16, 8, 0].iter().fold(0, |x, s| {
        let c = |v: u32| f64::from((v >> s) & 0xff);
        (x << 8) | (c(a) * (1.0 - t) + c(b) * t).round() as u32
    })
}

impl Pair {
    /// The whole palette, from the pair and the look's greys: lighter and
    /// darker shades toward white, black or the window's background
    /// (design 1835, Graphite and Studio).
    fn palette(&self, g: Greys, dark: bool) -> Palette {
        const WHITE: u32 = 0xffffff;
        const BLACK: u32 = 0;
        let (one, two, app) = (self.first, self.second, g.app);
        let accent = if dark { mix(one, WHITE, 0.38) } else { one };
        // In a light theme, then in a dark one.
        let by = |light: (u32, u32, f64), deep: (u32, u32, f64)| {
            let (a, b, t) = if dark { deep } else { light };
            mix(a, b, t)
        };
        Palette {
            app,
            viewport: g.viewport,
            raised: g.raised,
            frame: g.frame,
            frame_hover: g.frame_hover,
            frame_active: g.frame_active,
            border: g.border,
            border_strong: g.border_strong,
            text: g.text,
            text_weak: g.text_weak,
            accent,
            on_accent: by((WHITE, WHITE, 0.0), (one, BLACK, 0.85)),
            band: by((self.band, WHITE, 0.0), (self.band, WHITE, 0.06)),
            band_text: WHITE,
            band_mark: mix(one, WHITE, 0.62),
            strip: by((two, WHITE, 0.88), (two, app, 0.74)),
            strip_text: by((two, BLACK, 0.5), (two, WHITE, 0.78)),
            strip_border: by((two, WHITE, 0.74), (two, app, 0.55)),
            tool: by((two, WHITE, 0.0), (two, WHITE, 0.55)),
            hover: by((two, WHITE, 0.82), (two, app, 0.6)),
            field_border: g.field_border,
            select_bg: by((one, WHITE, 0.84), (one, app, 0.68)),
            select_fg: by((one, BLACK, 0.38), (one, WHITE, 0.72)),
            warning: g.warning,
            danger: g.danger,
            ok: g.ok,
            focus: accent,
            annotate: g.annotate,
            direct: g.direct,
            icon: Some(if dark {
                IconColours {
                    first: [
                        mix(one, WHITE, 0.6),
                        mix(one, WHITE, 0.18),
                        mix(one, BLACK, 0.25),
                        mix(one, WHITE, 0.78),
                    ],
                    second: [
                        mix(two, WHITE, 0.55),
                        mix(two, WHITE, 0.12),
                        mix(two, BLACK, 0.25),
                        mix(two, WHITE, 0.76),
                    ],
                    pale: [0.35, 0.52, 0.64].map(|t| mix(two, app, t)),
                    paper: g.raised,
                }
            } else {
                IconColours {
                    first: [
                        mix(one, WHITE, 0.6),
                        mix(one, WHITE, 0.2),
                        mix(one, BLACK, 0.12),
                        mix(one, BLACK, 0.55),
                    ],
                    second: [
                        mix(two, WHITE, 0.62),
                        mix(two, WHITE, 0.18),
                        mix(two, BLACK, 0.12),
                        mix(two, BLACK, 0.42),
                    ],
                    pale: [0.88, 0.72, 0.5].map(|t| mix(two, WHITE, t)),
                    paper: WHITE,
                }
            }),
        }
    }
}

/// A palette colour as egui's.
pub fn rgb(x: u32) -> Color32 {
    Color32::from_rgb((x >> 16) as u8, (x >> 8) as u8, x as u8)
}

/// A style's sizes, in points.
struct Metrics {
    window_rounding: u8,
    frame_rounding: u8,
    frame_padding: [f32; 2],
    item_spacing: [f32; 2],
    row_height: f32,
}

impl Look {
    /// Its name as the status line says it: `Drafting`.
    pub fn title(self) -> &'static str {
        match self {
            Look::Drafting => "Drafting",
            Look::Graphite => "Graphite",
            Look::Studio => "Studio",
        }
    }

    pub fn parse(s: &str) -> Look {
        match s {
            "graphite" => Look::Graphite,
            "studio" => Look::Studio,
            _ => Look::Drafting,
        }
    }

    /// Its colours in one mode and contrast: high contrast is one palette
    /// per theme, whatever the look.
    pub fn colours(self, dark: bool, contrast: Contrast) -> Palette {
        match (contrast, dark) {
            (Contrast::Normal, _) => self.palette(dark),
            (Contrast::High, false) => HIGH_LIGHT,
            (Contrast::High, true) => HIGH_DARK,
        }
    }

    /// Its own colours in one mode (normal contrast).
    pub fn palette(self, dark: bool) -> Palette {
        match (self, dark) {
            (Look::Drafting, false) => Palette {
                app: 0xf7f6f2,
                viewport: 0xefede8,
                raised: 0xfdfcfa,
                frame: 0xebe9e3,
                frame_hover: 0xe2dfd8,
                frame_active: 0xd8d4cb,
                border: 0xe2dfd7,
                border_strong: 0xcdc9bf,
                text: 0x1c1b18,
                text_weak: 0x6a675f,
                accent: 0xc94c08,
                on_accent: 0xffffff,
                band: 0x16305f,
                band_text: 0xffffff,
                band_mark: 0xffa26b,
                strip: 0xe6eefb,
                strip_text: 0x16305f,
                strip_border: 0xc9d8f0,
                tool: 0x2160bf,
                hover: 0xd9e6fb,
                field_border: 0x8e8a80,
                select_bg: 0xfae2d2,
                select_fg: 0x8c3504,
                warning: 0x97650a,
                danger: 0xc93a3a,
                ok: 0x1f7a3d,
                focus: 0xc94c08,
                annotate: 0x0d6b73,
                direct: 0xb3261e,
                icon: Some(IconColours {
                    first: [0xffc49c, 0xef7a35, 0xc94c08, 0x6b2a05],
                    second: [0xb3d2ff, 0x3d86f0, 0x2160bf, 0x123a78],
                    pale: [0xe6f0ff, 0xc3dbff, 0x93bbf5],
                    paper: 0xffffff,
                }),
            },
            (Look::Drafting, true) => Palette {
                app: 0x141412,
                viewport: 0x2c2b28,
                raised: 0x1d1c1a,
                frame: 0x262522,
                frame_hover: 0x2f2e2a,
                frame_active: 0x393833,
                border: 0x292825,
                border_strong: 0x3b3a35,
                text: 0xebe8e1,
                text_weak: 0x908d83,
                accent: 0xff7a2f,
                on_accent: 0x1c0f05,
                band: 0x1b3566,
                band_text: 0xffffff,
                band_mark: 0xffa26b,
                strip: 0x1a2740,
                strip_text: 0xc4d8ff,
                strip_border: 0x2a3d61,
                tool: 0x8db8ff,
                hover: 0x22355a,
                field_border: 0x7a776d,
                select_bg: 0x3d2414,
                select_fg: 0xffc7a3,
                warning: 0xe3a63a,
                danger: 0xf0706b,
                ok: 0x5cc77f,
                focus: 0xff7a2f,
                annotate: 0x4fc8d1,
                direct: 0xff7a6e,
                icon: Some(IconColours {
                    first: [0xffb98c, 0xe8702a, 0xa84410, 0xffd2b3],
                    second: [0x8fbcff, 0x3a78d6, 0x234f96, 0xb9d4ff],
                    pale: [0x41618f, 0x2f4c78, 0x223a5e],
                    paper: 0x1d1c1a,
                }),
            },
            (Look::Graphite, false) => GRAPHITE.palette(
                Greys {
                    app: 0xfafbfc,
                    viewport: 0xf1f2f5,
                    raised: 0xffffff,
                    frame: 0xeceef1,
                    frame_hover: 0xe2e5e9,
                    frame_active: 0xd6dae0,
                    border: 0xe3e6ea,
                    border_strong: 0xc8cdd4,
                    text: 0x1b1d21,
                    text_weak: 0x656b73,
                    warning: 0x9b680a,
                    danger: 0xcf3f3f,
                    ok: 0x1f7a3d,
                    annotate: 0x0d6b73,
                    direct: 0xb3261e,
                    field_border: 0x858b94,
                },
                false,
            ),
            (Look::Graphite, true) => GRAPHITE.palette(
                Greys {
                    app: 0x18191c,
                    viewport: 0x2f3238,
                    raised: 0x212327,
                    frame: 0x2a2c31,
                    frame_hover: 0x33363c,
                    frame_active: 0x3d4047,
                    border: 0x2b2d32,
                    border_strong: 0x3b3e45,
                    text: 0xe4e6e9,
                    text_weak: 0x91959c,
                    warning: 0xe3a63a,
                    danger: 0xf0706b,
                    ok: 0x5cc77f,
                    annotate: 0x4fc8d1,
                    direct: 0xff7a6e,
                    field_border: 0x7b8089,
                },
                true,
            ),
            (Look::Studio, false) => STUDIO.palette(
                Greys {
                    app: 0xffffff,
                    viewport: 0xf3f4f6,
                    raised: 0xffffff,
                    frame: 0xf0f1f4,
                    frame_hover: 0xe7e9ed,
                    frame_active: 0xdde0e5,
                    border: 0xe6e8ec,
                    border_strong: 0xd3d7dd,
                    text: 0x15171a,
                    text_weak: 0x686d74,
                    warning: 0x9f6a09,
                    danger: 0xcf3f3f,
                    ok: 0x1f7a3d,
                    annotate: 0x0d6b73,
                    direct: 0xb3261e,
                    field_border: 0x868b94,
                },
                false,
            ),
            (Look::Studio, true) => STUDIO.palette(
                Greys {
                    app: 0x18191c,
                    viewport: 0x25272b,
                    raised: 0x1f2024,
                    frame: 0x26282c,
                    frame_hover: 0x2e3035,
                    frame_active: 0x373a40,
                    border: 0x26282c,
                    border_strong: 0x34373d,
                    text: 0xecedef,
                    text_weak: 0x8c9096,
                    warning: 0xe3a63a,
                    danger: 0xf0706b,
                    ok: 0x5cc77f,
                    annotate: 0x4fc8d1,
                    direct: 0xff7a6e,
                    field_border: 0x7b8089,
                },
                true,
            ),
        }
    }

    fn metrics(self) -> Metrics {
        match self {
            Look::Drafting => Metrics {
                window_rounding: 2,
                frame_rounding: 2,
                frame_padding: [8.0, 2.0],
                item_spacing: [8.0, 2.0],
                row_height: 22.0,
            },
            Look::Graphite => Metrics {
                window_rounding: 6,
                frame_rounding: 4,
                frame_padding: [8.0, 3.0],
                item_spacing: [8.0, 4.0],
                row_height: 24.0,
            },
            Look::Studio => Metrics {
                window_rounding: 10,
                frame_rounding: 6,
                frame_padding: [10.0, 5.0],
                item_spacing: [8.0, 4.0],
                row_height: 26.0,
            },
        }
    }

    /// The egui style for one mode: egui's own, with this look's colours
    /// and sizes. Depth comes from a surface step and a border, never a
    /// shadow.
    pub fn style(self, dark: bool) -> egui::Style {
        self.style_with(dark, Contrast::Normal)
    }

    /// [`Look::style`] in a contrast: high contrast keeps the look's
    /// sizes, and outlines every control, since its frames are the
    /// background's colour.
    pub fn style_with(self, dark: bool, contrast: Contrast) -> egui::Style {
        let p = self.colours(dark, contrast);
        let m = self.metrics();
        let c = rgb;
        let mut style = egui::Style {
            visuals: if dark {
                egui::Visuals::dark()
            } else {
                egui::Visuals::light()
            },
            ..egui::Style::default()
        };
        let v = &mut style.visuals;
        v.panel_fill = c(p.app);
        v.window_fill = c(p.raised);
        v.window_stroke = Stroke::new(1.0, c(p.border_strong));
        v.window_shadow = Shadow::NONE;
        v.popup_shadow = Shadow::NONE;
        v.window_corner_radius = CornerRadius::same(m.window_rounding);
        v.menu_corner_radius = CornerRadius::same(m.window_rounding);
        v.faint_bg_color = c(p.frame);
        v.extreme_bg_color = c(p.frame);
        v.text_edit_bg_color = Some(c(p.raised));
        v.code_bg_color = c(p.frame);
        v.weak_text_color = Some(c(p.text_weak));
        v.hyperlink_color = c(p.tool);
        v.warn_fg_color = c(p.warning);
        v.error_fg_color = c(p.danger);
        v.selection.bg_fill = c(p.select_bg);
        v.selection.stroke = Stroke::new(1.0, c(p.select_fg));
        v.text_cursor.stroke.color = c(p.accent);
        let w = &mut v.widgets;
        w.noninteractive.bg_fill = c(p.app);
        w.noninteractive.weak_bg_fill = c(p.app);
        w.noninteractive.bg_stroke = Stroke::new(1.0, c(p.border));
        w.noninteractive.fg_stroke.color = c(p.text);
        for (state, fill) in [
            (&mut w.inactive, p.frame),
            (&mut w.hovered, p.hover),
            (&mut w.active, p.frame_active),
            (&mut w.open, p.frame_active),
        ] {
            state.bg_fill = c(fill);
            state.weak_bg_fill = c(fill);
            state.bg_stroke = Stroke::NONE;
            state.fg_stroke.color = c(p.text);
            state.corner_radius = CornerRadius::same(m.frame_rounding);
            state.expansion = 0.0;
        }
        // A field and a list that drops down look like something to type in
        // or open (plain buttons are `buttons::Style`'s).
        w.inactive.weak_bg_fill = c(p.raised);
        w.inactive.bg_stroke = Stroke::new(1.0, c(p.field_border));
        // Keyboard focus and hover still show: an accent hairline.
        w.hovered.bg_stroke = Stroke::new(1.0, c(p.border_strong));
        w.active.bg_stroke = Stroke::new(1.0, c(p.accent));
        if contrast == Contrast::High {
            w.hovered.bg_stroke = Stroke::new(1.0, c(p.focus));
            w.open.bg_stroke = Stroke::new(1.0, c(p.focus));
        }
        w.noninteractive.corner_radius = CornerRadius::same(m.frame_rounding);
        let s = &mut style.spacing;
        s.item_spacing = m.item_spacing.into();
        s.button_padding = m.frame_padding.into();
        s.interact_size.y = m.row_height;
        s.window_margin = Margin::same(10);
        s.menu_margin = Margin::same(6);
        s.indent = 20.0;
        s.scroll.bar_width = 10.0;
        style
    }

    /// The 3D view's background, sRGB: the style's in a light theme; in a
    /// dark one a grey shared by every style, since the styles' own dark
    /// viewports sit too close to edges for silhouettes to show.
    /// High contrast's light viewport is its palette's; its dark one is
    /// the shared grey, which the mockup's darker one would leave a well
    /// defined sketch's near-black lines too close to (see the
    /// colour-blindness test).
    pub fn viewport_background(self, dark: bool, contrast: Contrast) -> Rgb {
        if dark {
            return DARK_VIEWPORT;
        }
        let x = self.colours(false, contrast).viewport;
        [x >> 16, x >> 8, x].map(|b| (b & 0xff) as f32 / 255.0)
    }
}

/// The 3D view's background in every dark theme.
pub const DARK_VIEWPORT: Rgb = [0.22, 0.23, 0.26];

/// Gives `ctx` a look in a contrast, in both modes: `ui.theme` picks
/// between them.
pub fn apply(ctx: &egui::Context, look: Look, contrast: Contrast) {
    ctx.set_style_of(egui::Theme::Light, look.style_with(false, contrast));
    ctx.set_style_of(egui::Theme::Dark, look.style_with(true, contrast));
    crate::buttons::apply(ctx, look, contrast);
    ctx.data_mut(|d| d.insert_temp(egui::Id::NULL, (look, contrast)));
}

/// The colours `ui` is drawn in: the look [`apply`] gave its context, in
/// its theme.
pub fn palette(ui: &egui::Ui) -> Palette {
    let (look, contrast) = ui
        .data(|d| d.get_temp::<(Look, Contrast)>(egui::Id::NULL))
        .unwrap_or_default();
    look.colours(ui.visuals().dark_mode, contrast)
}

/// Simulated colour vision and CIEDE2000, for apps' colour tests.
pub mod vision;

/// WCAG's relative luminance of an sRGB colour.
pub fn luminance(c: Color32) -> f64 {
    let lin = |u: u8| {
        let x = f64::from(u) / 255.0;
        if x <= 0.04045 {
            x / 12.92
        } else {
            ryu_math::pow((x + 0.055) / 1.055, 2.4)
        }
    };
    0.2126 * lin(c.r()) + 0.7152 * lin(c.g()) + 0.0722 * lin(c.b())
}

/// WCAG's contrast ratio of two colours, 1 to 21.
pub fn contrast(a: Color32, b: Color32) -> f64 {
    let (x, y) = (luminance(a), luminance(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

/// The least a mark needs against what it is drawn on (WCAG 2.1's
/// non-text contrast).
pub const ON_BACKGROUND: f64 = 3.0;

/// `c`, or the nearest shade of it at least `ratio` against
/// `background`: mixed toward black on a light background, toward white
/// on a dark one, in 5 % steps (#879). The shell's constants never
/// change, so no picture of a colour that already passes moves.
pub fn held(c: Color32, background: Color32, ratio: f64) -> Color32 {
    if contrast(c, background) >= ratio {
        return c;
    }
    let toward: u8 = if luminance(background) > 0.18 { 0 } else { 255 };
    let mix = |u: u8, t: f32| (f32::from(u) * (1.0 - t) + f32::from(toward) * t).round() as u8;
    for k in 1..=20 {
        let t = k as f32 * 0.05;
        let x = Color32::from_rgba_unmultiplied(mix(c.r(), t), mix(c.g(), t), mix(c.b(), t), c.a());
        if contrast(x, background) >= ratio {
            return x;
        }
    }
    Color32::from_gray(toward)
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOOKS: [Look; 3] = [Look::Drafting, Look::Graphite, Look::Studio];
    const CONTRASTS: [Contrast; 2] = [Contrast::Normal, Contrast::High];

    /// The bars and frames of Annotate and Direct edit apart for every
    /// vision the style tests simulate (design 374, Modes).
    #[test]
    fn annotate_and_direct_stay_apart() {
        let rgb = |x: u32| -> Rgb {
            [(x >> 16) & 0xff, (x >> 8) & 0xff, x & 0xff].map(|c| c as f32 / 255.0)
        };
        let mut fails = Vec::new();
        for (look, level) in LOOKS.iter().flat_map(|l| CONTRASTS.map(|c| (*l, c))) {
            for dark in [false, true] {
                let p = look.colours(dark, level);
                for (vision, m) in vision::VISIONS {
                    let d = vision::apart(rgb(p.annotate), rgb(p.direct), &m);
                    if d < 10.0 {
                        fails.push(format!("{look:?} {level:?} dark={dark} {vision}: {d:.1}"));
                    }
                }
            }
        }
        assert!(fails.is_empty(), "{}", fails.join("\n"));
    }

    /// A look's first colour and its second apart for every simulated
    /// vision. High contrast has one accent and rests on no colour.
    #[test]
    fn the_two_colours_stay_apart() {
        let rgb = |x: u32| -> Rgb {
            [(x >> 16) & 0xff, (x >> 8) & 0xff, x & 0xff].map(|c| c as f32 / 255.0)
        };
        let mut fails = Vec::new();
        for (look, dark) in LOOKS.iter().flat_map(|l| [(l, false), (l, true)]) {
            let p = look.palette(dark);
            for (vision, m) in vision::VISIONS {
                let d = vision::apart(rgb(p.accent), rgb(p.tool), &m);
                if d < 10.0 {
                    fails.push(format!("{look:?} dark={dark} {vision}: {d:.1}"));
                }
            }
        }
        assert!(fails.is_empty(), "{}", fails.join("\n"));
    }

    #[test]
    fn every_style_the_preference_allows_is_a_look() {
        assert_eq!(Look::parse("graphite"), Look::Graphite);
        assert_eq!(Look::parse("studio"), Look::Studio);
        assert_eq!(Look::parse("drafting"), Look::Drafting);
        // Until settings arrive, or from a newer daemon: the default.
        assert_eq!(Look::parse(""), Look::default());
    }

    /// Each look's palette, and high contrast's, as the approved mockups'
    /// stylesheet has them.
    #[test]
    fn palettes_are_the_mockups() {
        let css = include_str!("../../../design/app/app.css");
        let blocks = LOOKS
            .iter()
            .flat_map(|l| [(*l, false, Contrast::Normal), (*l, true, Contrast::Normal)])
            .chain([
                (Look::Drafting, false, Contrast::High),
                (Look::Drafting, true, Contrast::High),
            ]);
        for (look, dark, contrast) in blocks {
            {
                let name = format!("{look:?}").to_lowercase();
                let theme = if dark { "dark" } else { "light" };
                let head = match contrast {
                    Contrast::Normal => format!(
                        "[data-look=\"{name}\"][data-theme=\"{theme}\"][data-contrast=\"normal\"] {{"
                    ),
                    // One block per theme, whatever the look.
                    Contrast::High => {
                        format!("[data-look][data-theme=\"{theme}\"][data-contrast=\"high\"] {{")
                    }
                };
                let at = css.find(&head).expect("a block per look and theme");
                let block = &css[at..at + css[at..].find('}').unwrap()];
                let token = |t: &str| {
                    let i = block.find(&format!("--{t}: #")).expect(t) + t.len() + 5;
                    u32::from_str_radix(&block[i..i + 6], 16).unwrap()
                };
                let p = look.colours(dark, contrast);
                for (t, v) in [
                    ("app", p.app),
                    ("raised", p.raised),
                    ("frame", p.frame),
                    ("frame-hover", p.frame_hover),
                    ("border", p.border),
                    ("border-strong", p.border_strong),
                    ("text", p.text),
                    ("text-weak", p.text_weak),
                    ("accent", p.accent),
                    ("on-accent", p.on_accent),
                    ("band", p.band),
                    ("band-text", p.band_text),
                    ("band-mark", p.band_mark),
                    ("strip", p.strip),
                    ("strip-text", p.strip_text),
                    ("strip-border", p.strip_border),
                    ("tool", p.tool),
                    ("hover", p.hover),
                    ("field-border", p.field_border),
                    ("select-bg", p.select_bg),
                    ("select-fg", p.select_fg),
                    ("focus", p.focus),
                    ("annotate", p.annotate),
                    ("direct", p.direct),
                    ("ok", p.ok),
                    ("warn", p.warning),
                    ("danger", p.danger),
                ] {
                    assert_eq!(v, token(t), "{name} {theme} {contrast:?} --{t}");
                }
                // Only light viewports are used (see `viewport_background`).
                if !dark {
                    assert_eq!(
                        p.viewport,
                        token("viewport"),
                        "{name} {contrast:?} --viewport"
                    );
                }
                // High contrast draws outlines: its block has none.
                let Some(i) = p.icon else {
                    assert_eq!(contrast, Contrast::High);
                    assert!(!block.contains("--icon-ol"));
                    continue;
                };
                let names = "ol om od o-line bl bm bd b-line pl pm pd paper";
                let values = i.first.iter().chain(&i.second).chain(&i.pale);
                for (t, v) in names.split(' ').zip(values.chain([&i.paper])) {
                    assert_eq!(*v, token(&format!("icon-{t}")), "{name} {theme} {t}");
                }
            }
        }
    }

    /// WCAG 2.1's contrast ratio of two colours.
    fn contrast(a: u32, b: u32) -> f32 {
        let lum = |x: u32| {
            let ch = |c: u32| {
                let c = (c & 0xff) as f32 / 255.0;
                if c <= 0.04045 {
                    c / 12.92
                } else {
                    ((c + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * ch(x >> 16) + 0.7152 * ch(x >> 8) + 0.0722 * ch(x)
        };
        let (la, lb) = (lum(a), lum(b));
        (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
    }

    /// `design/app/contrast.py`'s rules, on the palettes the window uses,
    /// high contrast's too; and the keyboard's ring at least 3:1 against
    /// what it borders: a tile's surfaces and the viewport.
    #[test]
    fn palettes_pass_wcag_aa() {
        for (look, level) in LOOKS.iter().flat_map(|l| CONTRASTS.map(|c| (*l, c))) {
            for dark in [false, true] {
                let p = look.colours(dark, level);
                let v = look.viewport_background(dark, level);
                let viewport = v
                    .iter()
                    .fold(0, |x, c| (x << 8) | (c * 255.0).round() as u32);
                let rules: [(&[u32], &[u32], f32); 11] = [
                    (&[p.text, p.text_weak], &[p.app, p.raised, p.frame], 4.5),
                    (
                        &[p.danger, p.ok, p.warning, p.annotate, p.direct],
                        &[p.app, p.raised],
                        4.5,
                    ),
                    (&[p.accent, p.focus], &[p.app, p.raised], 3.0),
                    (&[p.select_fg], &[p.select_bg], 4.5),
                    (&[p.focus], &[p.app, p.raised, viewport], 3.0),
                    (&[p.on_accent], &[p.accent], 4.5),
                    (&[p.band_text, p.band_mark], &[p.band], 4.5),
                    (&[p.strip_text], &[p.strip, p.hover], 4.5),
                    (&[p.tool], &[p.app, p.raised, p.frame], 4.5),
                    (&[p.text], &[p.hover], 4.5),
                    (&[p.field_border], &[p.app, p.raised], 3.0),
                ];
                // An icon's lines, wherever a row or a button puts them.
                let lines = p.icon.map(|i| [i.first[3], i.second[3]]);
                let under = [p.app, p.raised, p.frame, p.select_bg, p.hover];
                let icons = lines.iter().map(|l| (&l[..], &under[..], 3.0));
                for (fgs, bgs, need) in rules.into_iter().chain(icons) {
                    for &fg in fgs {
                        for &bg in bgs {
                            let r = contrast(fg, bg);
                            assert!(
                                r >= need,
                                "{look:?} {level:?} dark={dark}: {fg:06x} on {bg:06x} is {r:.2}:1"
                            );
                        }
                    }
                }
            }
        }
    }
    #[test]
    fn high_contrast_keeps_the_look_s_sizes_and_outlines_controls() {
        for look in LOOKS {
            for dark in [false, true] {
                let (n, h) = (
                    look.style_with(dark, Contrast::Normal),
                    look.style_with(dark, Contrast::High),
                );
                assert_eq!(n.spacing.item_spacing, h.spacing.item_spacing);
                assert_eq!(n.spacing.interact_size, h.spacing.interact_size);
                assert_eq!(
                    n.visuals.widgets.inactive.corner_radius,
                    h.visuals.widgets.inactive.corner_radius
                );
                // Controls are outlined: their fill is the background's.
                let stroke = h.visuals.widgets.inactive.bg_stroke;
                assert!(stroke.width >= 1.0);
                let border = if dark { 0xffffff } else { 0x000000 };
                assert_eq!(stroke.color, rgb(border));
                // The same palette whatever the look.
                assert_eq!(
                    look.colours(dark, Contrast::High),
                    Look::Drafting.colours(dark, Contrast::High)
                );
            }
        }
        assert_eq!(Contrast::parse("high"), Contrast::High);
        assert_eq!(Contrast::parse(""), Contrast::Normal);
        // High contrast's light viewport is its own; every dark one shares
        // the grey a well defined sketch shows against.
        assert_eq!(
            Look::Studio.viewport_background(false, Contrast::High),
            [0xf2 as f32 / 255.0; 3]
        );
        assert_eq!(
            Look::Studio.viewport_background(true, Contrast::High),
            DARK_VIEWPORT
        );
    }

    #[test]
    fn modes_match_their_theme() {
        for look in LOOKS {
            assert!(look.style(true).visuals.dark_mode);
            assert!(!look.style(false).visuals.dark_mode);
            assert_eq!(look.style(false).visuals.window_shadow, Shadow::NONE);
        }
    }

    #[test]
    fn a_mark_is_held_to_its_background() {
        use egui::Color32;
        let (black, white) = (Color32::BLACK, Color32::WHITE);
        assert!((super::contrast(black, white) - 21.0).abs() < 1e-9);
        assert!((super::contrast(white, white) - 1.0).abs() < 1e-9);
        let yellow = Color32::from_rgb(250, 230, 80);
        assert!(super::contrast(yellow, white) < ON_BACKGROUND);
        let held_light = held(yellow, white, ON_BACKGROUND);
        assert!(
            super::contrast(held_light, white) >= ON_BACKGROUND,
            "{held_light:?}"
        );
        let navy = Color32::from_rgb(20, 30, 90);
        let dark = Color32::from_gray(27);
        assert!(super::contrast(held(navy, dark, ON_BACKGROUND), dark) >= ON_BACKGROUND);
        // A colour that passes is left alone.
        assert_eq!(held(black, white, ON_BACKGROUND), black);
    }
}
