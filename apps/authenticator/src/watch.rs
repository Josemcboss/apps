use crate::digits;
use crate::keyboard::{Act, Key};
use crate::manual::{Draft, ENCODED_KEY_MAX, Field};
use crate::model::{Account, Accounts, Code, LEGACY_ACCOUNTS, MAX_ACCOUNTS};
use crate::offline::SCRATCH_BYTES;
use crate::offline::{EMPTY, Entry, LEGACY_SCRATCH_BYTES, Transfer, Vault, VaultKey, VaultProblem};
use crate::pair::Pair;
use crate::security::{Link, PIN};
use cmf_wp2_app::lv::{
    Align, Batch, CONTENT, Class, Ev, Flag, FlexAlign, Flow, LongMode, Lv, LvError, Obj, Prop,
    ROOT, StockFont,
};
use cmf_wp2_app::memory::Memory;
use cmf_wp2_app::{
    Api, BUTTON, CROWN, LV, MESSAGE, MSG_MAX, PAUSE, RESUME, TOUCH_DOWN, TOUCH_UP, stock,
};
use core::cell::Cell;
use zeroize::Zeroize;

cmf_wp2_app::entry!(main);

const CLICKED: i16 = 7;
const HELD: i16 = 5;
const PAGE_Y: i16 = 158;
const ROLL_MS: u32 = 280;
const CROWN_PAGE_STEPS: i16 = 3;
const HAPTIC_HZ: u16 = 31;
const PERIODS: [u8; 4] = [15, 30, 60, 120];
const ACTIVE_Y: i16 = 4;
const PREVIEW_Y: i16 = 60;
const WAIT_Y: i16 = 54;
const WAIT_LIMIT_Y: i16 = 34;
const WAIT_GLIDE_MS: u32 = 750;

struct RowPose {
    scale: u16,
    depth: u16,
    y: i16,
    mask_y: i16,
}

const ACTIVE: RowPose = RowPose {
    scale: digits::FULL_SCALE,
    depth: 0,
    y: ACTIVE_Y,
    mask_y: ACTIVE_Y,
};
const PREVIEW: RowPose = RowPose {
    scale: digits::SMALL_SCALE,
    depth: 256,
    y: PREVIEW_Y,
    mask_y: PREVIEW_Y,
};
const SECONDARY: i32 = 0xAD75;
const TILE: i32 = 0x2104;
const TRACK: i32 = stock::ROW_BG;
const MONOGRAMS: [i32; 6] = [0xFD29, 0x6CF6, 0x7755, 0xD4FF, 0xF56D, 0x57B8];
const MONOGRAM_INK: i32 = 0x1082;

#[derive(Clone, Copy)]
struct Row {
    button: Obj,
    badge_bg: Obj,
    badge: Obj,
    name: Obj,
    subtitle: Obj,
}

#[derive(Clone, Copy, PartialEq)]
enum Scene {
    None,
    Empty,
    List,
    Code,
    Manager,
    Editor,
    Unlock,
}

#[derive(Clone, Copy, PartialEq, PartialOrd)]
enum Feedback {
    Tick,
    Action,
    Success,
    Error,
}

#[derive(Clone, Copy, PartialEq)]
enum IconSet {
    None,
    List,
    Pager,
    Edit,
    Fields,
    Choices,
    Keyboard,
}

struct Ui {
    icon_set: Cell<IconSet>,
    icons: Cell<[Obj; LEGACY_ACCOUNTS]>,
    backspace_key: Obj,
    scene: Cell<Scene>,
    haptic: Cell<Option<(u32, Feedback, u8)>>,
    queued_feedback: Cell<Option<Feedback>>,
    list_bar_visible: Cell<bool>,
    locked_screen: Obj,
    lock_title: Obj,
    lock_hint: Obj,
    pin_dots: [Obj; PIN],
    editor: Obj,
    field_name: Obj,
    field_value: Obj,
    field_keys: [(Obj, Obj); 31],
    add: Obj,
    keypad: [Obj; 12],
    manager: Obj,
    manager_title: Obj,
    manager_hint: Obj,
    manager_buttons: [(Obj, Obj); 4],
    field_labels: [Obj; 3],
    choice_arrows: [[Obj; 2]; 2],
    list: Obj,
    list_nav: Obj,
    list_back: Obj,
    list_next: Obj,
    list_page_label: Obj,
    list_bar: Obj,
    rows: [Row; LEGACY_ACCOUNTS],
    empty: Obj,
    empty_title: Obj,
    empty_hint: Obj,
    retry: Obj,
    detail: Obj,
    account: Obj,
    account_subtitle: Obj,
    page: Obj,
    previous: Obj,
    forward: Obj,
    readout: Obj,
    current: Obj,
    bank: Cell<usize>,
    expiry: Obj,
    next: Obj,
    next_caption: Obj,
    preview_y: Cell<i16>,
    progress_start: Cell<Option<u16>>,
    progress: Obj,
    detail_hint: Obj,
    action: Obj,
    action_label: Obj,
}

fn surface(b: &mut Batch, p: Obj, w: i32, h: i32, color: i32, radius: i32) -> Result<Obj, LvError> {
    let obj = b.create(Class::Obj, p)?;
    b.size(obj, w, h)?;
    b.flags(obj, &[], &[Flag::Clickable, Flag::Scrollable])?;
    for (prop, value) in [
        (Prop::BgColor, color),
        (Prop::BgOpa, 255),
        (Prop::Radius, radius),
        (Prop::BorderWidth, 0),
        (Prop::PadLeft, 0),
        (Prop::PadRight, 0),
        (Prop::PadTop, 0),
        (Prop::PadBottom, 0),
    ] {
        b.style(obj, prop, 0, value)?;
    }
    Ok(obj)
}

fn label(
    b: &mut Batch,
    p: Obj,
    width: i32,
    height: i32,
    font: i32,
    color: i32,
    centered: bool,
) -> Result<Obj, LvError> {
    let obj = b.create(Class::Label, p)?;
    b.style(obj, Prop::TextFont, 0, font)?;
    b.style(obj, Prop::TextColor, 0, color)?;
    b.style(obj, Prop::TextAlign, 0, if centered { 2 } else { 0 })?;
    b.long_mode(obj, LongMode::Dot)?;
    b.size(obj, width, height)?;
    Ok(obj)
}

fn center_label(
    b: &mut Batch,
    p: Obj,
    width: i32,
    y: i16,
    font: i32,
    color: i32,
) -> Result<Obj, LvError> {
    let obj = label(b, p, width, 46, font, color, true)?;
    b.align(obj, Align::Center, 0, y)?;
    Ok(obj)
}

fn page_text(b: &mut Batch, label: Obj, index: usize, total: usize) -> Result<(), LvError> {
    let mut text = [
        b'0' + (index / 10) as u8,
        b'0' + (index % 10) as u8,
        b' ',
        b'/',
        b' ',
        b'0' + (total / 10) as u8,
        b'0' + (total % 10) as u8,
    ];
    let mut end = text.len();
    if total < 10 {
        text[5] = text[6];
        end -= 1;
    }
    b.text(
        label,
        core::str::from_utf8(&text[usize::from(index < 10)..end]).unwrap_or(""),
    )
}

fn show(b: &mut Batch, obj: Obj, visible: bool) -> Result<(), LvError> {
    if visible {
        b.flags(obj, &[], &[Flag::Hidden])
    } else {
        b.flags(obj, &[Flag::Hidden], &[])
    }
}

fn click(b: &mut Batch, obj: Obj, color: i32) -> Result<(), LvError> {
    b.flags(obj, &[Flag::Clickable], &[])?;
    b.style(obj, Prop::BgColor, stock::PRESSED, color)?;
    b.events(obj, &[Ev::Clicked])
}

fn pill(
    b: &mut Batch,
    parent: Obj,
    width: i32,
    y: i16,
    accent: bool,
) -> Result<(Obj, Obj), LvError> {
    let button = surface(
        b,
        parent,
        width,
        70,
        if accent { stock::ACCENT } else { TRACK },
        35,
    )?;
    b.align(button, Align::Center, 0, y)?;
    click(b, button, if accent { 0xD262 } else { stock::ROW_PRESSED })?;
    let text = center_label(b, button, width - 20, 11, 1, stock::WHITE)?;
    Ok((button, text))
}

const BACKSPACE_WIDTH: u16 = 18;
const BACKSPACE_HEIGHT: u16 = 12;

const fn icon<const N: usize, const H: usize>(
    mask: [u32; H],
    width: usize,
    foreground: i32,
    background: i32,
) -> [u16; N] {
    let mut pixels = [background as u16; N];
    let mut i = 0;
    while i < N {
        if mask[i / width] & (1 << (width - 1 - i % width)) != 0 {
            pixels[i] = foreground as u16;
        }
        i += 1;
    }
    pixels
}

static BACKSPACE: [u16; 216] = icon(
    [
        0x03ffe, 0x06003, 0x0c003, 0x186c3, 0x30383, 0x20103, 0x20103, 0x30383, 0x186c3, 0x0c003,
        0x06003, 0x03ffe,
    ],
    18,
    stock::WHITE,
    TRACK,
);

// Restore the exact five 4x4 dot masks from the original account-list render.
const ARROW_MASK: [u32; 20] = [
    0x600, 0xf00, 0xf00, 0x600, 0x060, 0x0f0, 0x0f0, 0x060, 0x006, 0x00f, 0x00f, 0x006, 0x060,
    0x0f0, 0x0f0, 0x060, 0x600, 0xf00, 0xf00, 0x600,
];
static RIGHT_ARROW: [u16; 240] = icon(ARROW_MASK, 12, SECONDARY, TRACK);

const fn mirror_arrow() -> [u16; 240] {
    let mut pixels = [0; 240];
    let mut i = 0;
    while i < pixels.len() {
        pixels[i] = RIGHT_ARROW[i / 12 * 12 + 11 - i % 12];
        i += 1;
    }
    pixels
}

static LEFT_ARROW: [u16; 240] = mirror_arrow();

const fn vertical_arrows() -> [[u16; 240]; 2] {
    let mut arrows = [[0; 240]; 2];
    let mut pixel = 0;
    while pixel < 240 {
        let y = pixel / 20;
        let x = pixel % 20;
        arrows[0][pixel] = RIGHT_ARROW[x * 12 + 11 - y];
        arrows[1][pixel] = RIGHT_ARROW[x * 12 + y];
        pixel += 1;
    }
    arrows
}

static VERTICAL_ARROWS: [[u16; 240]; 2] = vertical_arrows();

fn chevron(b: &mut Batch, parent: Obj, edge: bool, right: bool) -> Result<Obj, LvError> {
    let arrow = b.image(parent)?;
    b.set_image(
        arrow,
        if right { &RIGHT_ARROW } else { &LEFT_ARROW },
        12,
        20,
    )?;
    b.align(
        arrow,
        if edge { Align::RightMid } else { Align::Center },
        if edge { -29 } else { 0 },
        0,
    )?;
    Ok(arrow)
}

fn screen(b: &mut Batch) -> Result<Obj, LvError> {
    let obj = surface(b, ROOT, 466, 466, stock::BLACK, 0)?;
    b.align(obj, Align::Center, 0, 0)?;
    show(b, obj, false)?;
    Ok(obj)
}

impl Ui {
    #[inline(never)]
    fn new(b: &mut Batch, lv: &Lv) -> Result<Self, LvError> {
        stock::font(b)?;
        b.font(1, StockFont::F24M)?;
        b.font(2, StockFont::F18M)?;
        b.font(3, StockFont::F28M)?;

        b.submit(lv)?;
        stock::theme(b)?;
        let (list, list_bar) = stock::page(b)?;
        show(b, list, false)?;
        show(b, list_bar, false)?;
        b.size(list, 466, 434)?;
        b.align(list, Align::BottomMid, 0, 0)?;
        b.style(list, Prop::PadTop, 0, 32)?;
        b.style(list, Prop::PadLeft, 0, 36)?;
        b.style(list, Prop::PadRight, 0, 36)?;
        b.style(list, Prop::PadBottom, 0, 104)?;
        b.style(list, Prop::PadRow, 0, 10)?;
        let list_title = label(b, list, 394, 40, 0, stock::ACCENT, true)?;
        b.text(list_title, "Authenticator")?;
        b.submit(lv)?;

        let list_nav = surface(b, list, 394, 64, stock::BLACK, 0)?;
        let (list_back, prev_label) = pill(b, list_nav, 117, 0, false)?;
        let (list_next, next_label) = pill(b, list_nav, 117, 0, false)?;
        for (button, label, x, text) in [
            (list_back, prev_label, -127, "Prev"),
            (list_next, next_label, 127, "Next"),
        ] {
            b.size(button, 117, 58)?;
            b.align(button, Align::Center, x, 0)?;
            b.text(label, text)?;
        }
        let list_page_label = center_label(b, list_nav, 138, 10, 1, SECONDARY)?;
        show(b, list_nav, false)?;
        b.submit(lv)?;

        let add = surface(b, list, 394, 90, stock::ROW_BG, 45)?;
        click(b, add, stock::ROW_PRESSED)?;
        Self::add_icon(b, add, -143)?;
        let add_label = center_label(b, add, 220, 6, 0, stock::WHITE)?;
        b.text(add_label, "Add account")?;
        let mut rows = [Row {
            button: Obj(0),
            badge_bg: Obj(0),
            badge: Obj(0),
            name: Obj(0),
            subtitle: Obj(0),
        }; LEGACY_ACCOUNTS];
        for row in &mut rows {
            if b.bytes().len() > 1250 {
                b.submit(lv)?;
            }
            let button = surface(b, list, 394, 90, stock::ROW_BG, 45)?;
            click(b, button, TRACK)?;
            b.style(button, Prop::Opa, stock::PRESSED, 204)?;
            b.events(button, &[Ev::Clicked, Ev::LongPressed])?;
            let badge_bg = surface(b, button, 59, 59, MONOGRAMS[0], stock::CIRCLE)?;
            b.align(badge_bg, Align::LeftMid, 16, 0)?;
            let badge = label(b, badge_bg, 58, 34, 1, MONOGRAM_INK, true)?;
            b.align(badge, Align::Center, 0, 5)?;
            let name = label(b, button, 252, 43, 0, stock::WHITE, false)?;
            b.align(name, Align::LeftMid, 92, 4)?;
            let subtitle = label(b, button, 244, 27, 2, SECONDARY, false)?;
            b.align(subtitle, Align::LeftMid, 92, 23)?;
            show(b, button, false)?;
            *row = Row {
                button,
                badge_bg,
                badge,
                name,
                subtitle,
            };
        }
        b.submit(lv)?;

        let empty = screen(b)?;
        let empty_title = center_label(b, empty, 330, -23, 0, stock::WHITE)?;
        let empty_hint = center_label(b, empty, 376, 32, 1, SECONDARY)?;
        let (retry, retry_label) = pill(b, empty, 200, 120, true)?;
        b.text(retry_label, "Add account")?;
        let badge = surface(b, empty, 74, 74, TILE, stock::CIRCLE)?;
        b.align(badge, Align::Center, 0, -98)?;
        for x in [-16, 0, 16] {
            let dot = surface(b, badge, 9, 9, stock::ACCENT, stock::CIRCLE)?;
            b.align(dot, Align::Center, x, 0)?;
        }
        b.submit(lv)?;

        let detail = screen(b)?;
        // Leave the background touchable by the loader root, which reports coordinates.

        b.submit(lv)?;

        let readout = surface(b, detail, 466, 466, stock::BLACK, 0)?;
        b.style(readout, Prop::BgOpa, 0, 0)?;
        b.align(readout, Align::Center, 0, 0)?;
        let track = b.create(Class::Arc, readout)?;
        let progress = b.create(Class::Arc, readout)?;
        for arc in [track, progress] {
            b.size(arc, 448, 448)?;
            b.align(arc, Align::Center, 0, 0)?;
            stock::arc(b, arc, 7)?;
            b.angles(arc, 0, 320, 290)?;
            b.flags(arc, &[], &[Flag::Clickable, Flag::Scrollable])?;
            b.style(arc, Prop::ArcOpa, stock::INDICATOR, 0)?;
        }
        b.style(progress, Prop::ArcColor, 0, stock::ACCENT)?;
        b.submit(lv)?;

        let current = b.image(readout)?;
        let next = b.image(readout)?;
        for row in [current, next] {
            b.flags(row, &[], &[Flag::Clickable, Flag::Scrollable])?;
            show(b, row, false)?;
        }
        let next_caption = center_label(b, readout, 110, 110, 2, SECONDARY)?;
        b.text(next_caption, "Next")?;

        b.submit(lv)?;
        let expiry = center_label(b, readout, 240, -153, 1, SECONDARY)?;

        let header = surface(b, detail, 378, 96, stock::BLACK, 0)?;
        b.style(header, Prop::BgOpa, 0, 0)?;
        b.align(header, Align::Center, 0, -76)?;
        b.flex(
            header,
            Flow::Column,
            FlexAlign::Center,
            FlexAlign::Center,
            FlexAlign::Center,
        )?;
        b.style(header, Prop::PadRow, 0, 7)?;
        let account = label(b, header, 364, CONTENT, 3, stock::ACCENT, true)?;
        b.long_mode(account, LongMode::Wrap)?;
        b.style(account, Prop::MaxHeight, 0, 72)?;
        let account_subtitle = label(b, header, 360, 22, 2, SECONDARY, true)?;
        let page = label(b, detail, 96, 32, 1, 0xD69A, true)?;
        // Align the numeral bodies with the chevrons, accounting for font ascent.
        b.align(page, Align::Center, 0, PAGE_Y + 5)?;
        b.submit(lv)?;
        let previous = Self::page_button(b, detail, -1)?;
        b.submit(lv)?;
        let forward = Self::page_button(b, detail, 1)?;
        b.submit(lv)?;
        let detail_hint = center_label(b, detail, 300, 12, 0, SECONDARY)?;
        let (action, action_label) = pill(b, detail, 218, 82, true)?;
        b.submit(lv)?;

        let manager = screen(b)?;
        let manager_title = center_label(b, manager, 310, -145, 1, stock::WHITE)?;
        let manager_hint = center_label(b, manager, 320, -107, 2, SECONDARY)?;
        let mut manager_buttons = [(Obj(0), Obj(0)); 4];
        let mut field_labels = [Obj(0); 3];
        let mut choice_arrows = [[Obj(0); 2]; 2];
        for (i, button) in manager_buttons.iter_mut().enumerate() {
            let width = if i == 3 { 248 } else { 324 };
            *button = pill(b, manager, width, -56 + i as i16 * 74, false)?;
            b.style(button.0, Prop::Opa, stock::PRESSED, 204)?;
            if let Some(arrows) = choice_arrows.get_mut(i) {
                for (side, target) in arrows.iter_mut().enumerate() {
                    let hit = surface(b, button.0, 62, 62, TRACK, 28)?;
                    b.align(
                        hit,
                        if side == 0 {
                            Align::LeftMid
                        } else {
                            Align::RightMid
                        },
                        if side == 0 { 5 } else { -5 },
                        4,
                    )?;
                    click(b, hit, TRACK)?;
                    b.style(hit, Prop::Opa, stock::PRESSED, 204)?;
                    show(b, hit, false)?;
                    *target = hit;
                }
            }
            if let Some(field) = field_labels.get_mut(i) {
                *field = label(b, button.0, 250, 26, 2, SECONDARY, false)?;
                b.align(*field, Align::LeftMid, 27, -13)?;
                show(b, *field, false)?;
            }
            b.submit(lv)?;
        }
        b.submit(lv)?;

        let editor = screen(b)?;
        let field_name = center_label(b, editor, 300, -153, 1, stock::WHITE)?;
        let input = surface(b, editor, 322, 64, TRACK, 32)?;
        b.align(input, Align::Center, 0, -99)?;
        b.flex(
            input,
            Flow::Column,
            FlexAlign::Center,
            FlexAlign::Center,
            FlexAlign::Center,
        )?;
        let field_value = label(b, input, 282, CONTENT, 1, stock::WHITE, true)?;
        b.long_mode(field_value, LongMode::Wrap)?;
        let mut field_keys = [(Obj(0), Obj(0)); 31];
        let mut backspace_key = Obj(0);
        let mut index = 0;
        let mut result = Ok(());
        let mut keyboard = Draft::new();
        keyboard.open(Field::Service);
        keyboard.keys(&mut |kind, mut x, y, mut width| {
            result = result.and_then(|_| {
                match kind {
                    Key::Space => width -= 22,
                    Key::Action => {
                        x -= 22;
                        width += 22;
                    }
                    _ => {}
                }
                if b.bytes().len() > 1500 {
                    b.submit(lv)?;
                }
                let key = surface(b, editor, width - 3, 52, TRACK, 14)?;
                b.align(key, Align::TopLeft, x as i16 + 1, y as i16)?;
                let caption = if kind == Key::Del {
                    click(b, key, TRACK)?;
                    b.style(key, Prop::Opa, stock::PRESSED, 204)?;
                    backspace_key = key;
                    Obj(0)
                } else {
                    click(
                        b,
                        key,
                        if kind == Key::Action {
                            0xD262
                        } else {
                            stock::ROW_PRESSED
                        },
                    )?;
                    if kind == Key::Action {
                        b.style(key, Prop::BgColor, 0, stock::ACCENT)?;
                    }
                    let label = label(b, key, width - 5, 24, 2, stock::WHITE, true)?;
                    b.align(label, Align::Center, 0, 3)?;
                    if kind == Key::Space || kind == Key::Action {
                        b.text(label, if kind == Key::Space { "Space" } else { "Done" })?;
                    }
                    label
                };
                field_keys[index] = (key, caption);
                index += 1;
                Ok(())
            });
        });
        result?;
        b.submit(lv)?;
        let locked_screen = screen(b)?;
        let lock_title = center_label(b, locked_screen, 292, -150, 1, stock::WHITE)?;
        b.text(lock_title, "Unlock Authenticator")?;
        let lock_hint = center_label(b, locked_screen, 316, -109, 2, SECONDARY)?;
        let mut pin_dots = [Obj(0); PIN];
        for (i, dot) in pin_dots.iter_mut().enumerate() {
            *dot = surface(b, locked_screen, 14, 14, TRACK, 7)?;
            b.align(*dot, Align::Center, (i as i16 * 2 - 3) * 15, -121)?;
        }
        let mut keypad = [Obj(0); 12];
        for (i, button) in keypad.iter_mut().enumerate() {
            if b.bytes().len() > 1500 {
                b.submit(lv)?;
            }
            let key = surface(b, locked_screen, 100, 62, TRACK, 31)?;
            b.align(
                key,
                Align::Center,
                (i as i16 % 3 - 1) * 109,
                -59 + (i as i16 / 3) * 65,
            )?;
            click(b, key, stock::ROW_PRESSED)?;
            let action = i == 9 || i == 11;
            let (font, offset) = if action { (1, 11) } else { (3, 10) };
            let text = center_label(b, key, 96, offset, font, stock::WHITE)?;
            b.text(
                text,
                [
                    "1", "2", "3", "4", "5", "6", "7", "8", "9", "Back", "0", "OK",
                ][i],
            )?;
            *button = key;
        }
        b.submit(lv)?;

        Ok(Self {
            scene: Cell::new(Scene::None),
            icon_set: Cell::new(IconSet::None),
            icons: Cell::new([Obj(0); LEGACY_ACCOUNTS]),
            backspace_key,
            haptic: Cell::new(None),
            queued_feedback: Cell::new(None),
            list_bar_visible: Cell::new(false),
            locked_screen,
            lock_title,
            lock_hint,
            pin_dots,
            editor,
            field_name,
            field_value,
            field_keys,
            add,
            keypad,
            manager,
            manager_title,
            manager_hint,
            manager_buttons,
            field_labels,
            choice_arrows,
            list,
            list_nav,
            list_back,
            list_next,
            list_page_label,
            list_bar,
            rows,
            empty,
            empty_title,
            empty_hint,
            retry,
            detail,
            account,
            account_subtitle,
            page,
            previous,
            forward,
            readout,
            current,
            bank: Cell::new(0),
            expiry,
            next,
            next_caption,
            preview_y: Cell::new(PREVIEW_Y),
            progress_start: Cell::new(None),
            progress,
            detail_hint,
            action,
            action_label,
        })
    }

    #[inline(never)]
    fn feedback(&self, cue: Feedback) {
        if self.queued_feedback.get() < Some(cue) {
            self.queued_feedback.set(Some(cue));
        }
    }

    #[inline(never)]
    fn play_feedback(&self, api: &Api) {
        let Some(cue) = self.queued_feedback.take() else {
            return;
        };

        // Coalesce fast crown/keyboard activity, and let a stronger cue interrupt a tap.
        if self
            .haptic
            .get()
            .is_some_and(|(_, playing, _)| playing >= cue)
        {
            return;
        }
        let (duty, duration) = match cue {
            Feedback::Tick => (520, 22),
            Feedback::Action => (580, 32),
            Feedback::Success => (690, 42),
            Feedback::Error => (650, 30),
        };
        if api.vibrate(duty, HAPTIC_HZ) == 0 {
            self.haptic
                .set(Some((api.now().wrapping_add(duration), cue, 0)));
        }
    }

    fn quiet(&self, api: &Api) {
        if self.haptic.take().is_some() {
            api.vibrate(0, HAPTIC_HZ);
        }
    }

    #[inline(never)]
    fn haptic_wait(&self, api: &Api) -> u32 {
        let Some((end, cue, phase)) = self.haptic.get() else {
            return u32::MAX;
        };
        let left = end.wrapping_sub(api.now()) as i32;
        if left > 0 {
            return left as u32;
        }
        // An error is two short pulses separated by a quiet beat.
        if cue == Feedback::Error && phase < 2 {
            let duty = if phase == 0 { 0 } else { 650 };
            let duration = if phase == 0 { 55 } else { 30 };
            if api.vibrate(duty, HAPTIC_HZ) == 0 {
                self.haptic
                    .set(Some((api.now().wrapping_add(duration), cue, phase + 1)));
                return duration;
            }
        }
        self.quiet(api);
        u32::MAX
    }

    fn add_icon(b: &mut Batch, parent: Obj, x: i16) -> Result<(), LvError> {
        for (width, height) in [(22, 4), (4, 22)] {
            let stroke = surface(b, parent, width, height, stock::WHITE, 2)?;
            b.align(stroke, Align::Center, x, 0)?;
        }
        Ok(())
    }

    fn page_button(b: &mut Batch, parent: Obj, direction: i16) -> Result<Obj, LvError> {
        let button = surface(b, parent, 60, 48, TRACK, 24)?;
        b.align(button, Align::Center, direction * 76, PAGE_Y)?;
        click(b, button, TRACK)?;
        b.style(button, Prop::Opa, stock::PRESSED, 204)?;
        Ok(button)
    }

    fn set_page(&self, b: &mut Batch, index: usize, total: usize) -> Result<(), LvError> {
        show(b, self.page, total > 1)?;
        show(b, self.previous, index > 0)?;
        show(b, self.forward, index + 1 < total)?;
        if total > 1 {
            page_text(b, self.page, index + 1, total)?;
        }
        Ok(())
    }

    #[inline(never)]
    fn show_icons(&self, b: &mut Batch, set: IconSet) -> Result<(), LvError> {
        if self.icon_set.get() == set {
            return Ok(());
        }
        // The loader supports eight live bitmaps, including the two code rows.
        let mut icons = self.icons.get();
        for image in &mut icons {
            if image.0 != 0 {
                b.del(*image)?;
                *image = Obj(0);
            }
        }
        match set {
            IconSet::None => {}
            IconSet::List => {
                for (image, row) in icons.iter_mut().zip(self.rows) {
                    *image = chevron(b, row.button, true, true)?;
                }
            }
            IconSet::Pager => {
                icons[0] = chevron(b, self.previous, false, false)?;
                icons[1] = chevron(b, self.forward, false, true)?;
            }
            IconSet::Edit => {
                for (direction, &(button, _)) in self.manager_buttons[1..3].iter().enumerate() {
                    let arrow = b.image(button)?;
                    b.set_image(arrow, &VERTICAL_ARROWS[direction], 20, 12)?;
                    b.align(arrow, Align::Center, 0, -17)?;
                    icons[direction] = arrow;
                }
            }
            IconSet::Fields => {
                for (image, &(button, _)) in icons[..3].iter_mut().zip(self.manager_buttons.iter())
                {
                    *image = chevron(b, button, true, true)?;
                }
            }
            IconSet::Choices => {
                for (i, (image, parent)) in icons
                    .iter_mut()
                    .zip(self.choice_arrows.into_iter().flatten())
                    .enumerate()
                {
                    *image = chevron(b, parent, false, i % 2 != 0)?;
                }
            }
            IconSet::Keyboard => {
                let image = b.image(self.backspace_key)?;
                b.set_image(image, &BACKSPACE, BACKSPACE_WIDTH, BACKSPACE_HEIGHT)?;
                b.align(image, Align::Center, 0, 0)?;
                icons[0] = image;
            }
        }
        self.icons.set(icons);
        self.icon_set.set(set);
        Ok(())
    }

    fn set_scene(&self, b: &mut Batch, scene: Scene) -> Result<(), LvError> {
        let previous = self.scene.get();
        if previous == scene {
            return Ok(());
        }
        let root = |scene| match scene {
            Scene::None => None,
            Scene::Empty => Some(self.empty),
            Scene::List => Some(self.list),
            Scene::Code => Some(self.detail),
            Scene::Manager => Some(self.manager),
            Scene::Editor => Some(self.editor),
            Scene::Unlock => Some(self.locked_screen),
        };
        if let Some(previous) = root(previous) {
            show(b, previous, false)?;
        }
        if previous == Scene::List {
            self.list_scrollbar(b, false)?;
        }
        if let Some(next) = root(scene) {
            show(b, next, true)?;
        }
        if scene == Scene::List {
            b.knob(self.list)?;
        } else if scene == Scene::Manager {
            b.knob(self.manager)?;
        }
        self.scene.set(scene);
        self.show_icons(
            b,
            match scene {
                Scene::List => IconSet::List,
                Scene::Code => IconSet::Pager,
                Scene::Editor => IconSet::Keyboard,
                _ => IconSet::None,
            },
        )
    }

    fn list_scrollbar(&self, b: &mut Batch, visible: bool) -> Result<(), LvError> {
        if self.list_bar_visible.get() != visible {
            show(b, self.list_bar, visible)?;
            self.list_bar_visible.set(visible);
        }
        Ok(())
    }

    fn list(
        &self,
        b: &mut Batch,
        count: usize,
        capacity: usize,
        title: &str,
        hint: &str,
        retry: bool,
    ) -> Result<(), LvError> {
        if self.scene.get() == Scene::Code {
            self.hide_code(b)?;
        }
        if count == 0 {
            b.text(self.empty_title, title)?;
            b.text(self.empty_hint, hint)?;
            show(b, self.retry, retry)?;
            self.set_scene(b, Scene::Empty)?;
        } else {
            show(b, self.add, count < capacity)?;
            self.set_scene(b, Scene::List)?;
            self.list_scrollbar(b, count >= 3)?;
        }
        Ok(())
    }

    fn manage(
        &self,
        b: &mut Batch,
        title: &str,
        hint: &str,
        actions: [&str; 4],
        icons: IconSet,
    ) -> Result<(), LvError> {
        b.text(self.manager_title, title)?;
        b.text(self.manager_hint, hint)?;
        let grid = icons == IconSet::Edit;
        for (i, ((button, label), action)) in self.manager_buttons.iter().zip(actions).enumerate() {
            let disabled = grid && action.is_empty();
            let text = if grid {
                ["Edit", "Move up", "Move down", "Delete"][i]
            } else {
                action
            };
            let edit = text == "Edit account";
            let (x, y, width, height, label_y) = if grid {
                if i == 0 || i == 3 {
                    (if i == 0 { -87 } else { 87 }, -42, 162, 86, 10)
                } else {
                    (if i == 1 { -87 } else { 87 }, 54, 162, 86, 23)
                }
            } else {
                (
                    0,
                    if edit { -61 } else { -56 + i as i16 * 74 },
                    if i == 3 { 248 } else { 324 },
                    if edit { 78 } else { 70 },
                    10,
                )
            };
            b.align(*button, Align::Center, x, y)?;
            b.size(*button, width, height)?;
            b.style(*button, Prop::Radius, 0, height / 2)?;
            b.size(*label, width - 16, 46)?;
            b.align(*label, Align::Center, 0, label_y)?;
            b.style(*label, Prop::TextAlign, 0, 2)?;
            b.style(
                *label,
                Prop::TextColor,
                0,
                if disabled { SECONDARY } else { stock::WHITE },
            )?;
            b.style(*label, Prop::TextOpa, 0, if disabled { 144 } else { 255 })?;
            if disabled {
                b.flags(*button, &[], &[Flag::Clickable])?;
            } else {
                b.flags(*button, &[Flag::Clickable], &[])?;
            }
            if let Some(arrows) = self.choice_arrows.get(i) {
                for arrow in *arrows {
                    show(b, arrow, false)?;
                }
            }
            if let Some(caption) = self.field_labels.get(i) {
                show(b, *caption, false)?;
            }
            let accented = matches!(text, "Delete" | "Save account" | "Code settings");
            b.style(
                *button,
                Prop::BgColor,
                0,
                if accented { stock::ACCENT } else { TRACK },
            )?;
            b.style(
                *button,
                Prop::BgColor,
                stock::PRESSED,
                if accented { stock::ACCENT } else { TRACK },
            )?;
            b.text(*label, text)?;
            show(b, *button, !text.is_empty())?;
        }
        self.set_scene(b, Scene::Manager)?;
        self.show_icons(b, icons)?;
        if grid {
            for (arrow, label) in self.icons.get().into_iter().zip(&actions[1..3]) {
                b.style(
                    arrow,
                    Prop::ImgOpa,
                    0,
                    if label.is_empty() { 102 } else { 255 },
                )?;
            }
        }
        Ok(())
    }

    fn locked(
        &self,
        b: &mut Batch,
        problem: Option<VaultProblem>,
        entered: usize,
        error: bool,
    ) -> Result<(), LvError> {
        if let Some(problem) = problem {
            let (title, hint) = match problem {
                VaultProblem::Unsupported => ("Old vault format", "Use the previous app build"),
                VaultProblem::Unreadable => ("Can't read vault", "Saved data was kept"),
                VaultProblem::Capacity => ("More memory needed", "Use the current app loader"),
            };
            return self.list(b, 0, 0, title, hint, false);
        }
        self.pin_screen(
            b,
            "Enter PIN",
            entered,
            if error { "Incorrect PIN" } else { "" },
        )
    }

    fn pin_screen(
        &self,
        b: &mut Batch,
        title: &str,
        entered: usize,
        error: &str,
    ) -> Result<(), LvError> {
        b.text(self.lock_title, title)?;
        b.text(self.lock_hint, error)?;
        for (i, dot) in self.pin_dots.into_iter().enumerate() {
            show(b, dot, error.is_empty())?;
            b.style(
                dot,
                Prop::BgColor,
                0,
                if i < entered { stock::WHITE } else { TILE },
            )?;
        }
        self.set_scene(b, Scene::Unlock)
    }

    fn field(
        &self,
        b: &mut Batch,
        draft: &Draft,
        error: Option<&str>,
        redraw: bool,
    ) -> Result<(), LvError> {
        let hint = if draft.field == Field::Secret {
            "A-Z and 2-7"
        } else {
            "Enter text"
        };
        let mut lines = [0; 66];
        let (left, right) = draft.preview();
        let mut len = left.len() + 1 + right.len();
        lines[..left.len()].copy_from_slice(left.as_bytes());
        lines[left.len()] = b'|';
        lines[left.len() + 1..len].copy_from_slice(right.as_bytes());
        if draft.field == Field::Secret && len > 17 {
            let split = 16 + usize::from(left.len() <= 16);
            lines.copy_within(split..len, split + 1);
            lines[split] = b'\n';
            len += 1;
        }
        let preview = if left.is_empty() && right.is_empty() {
            hint
        } else {
            core::str::from_utf8(&lines[..len]).unwrap_or("")
        };
        let result = b.text(self.field_value, error.unwrap_or(preview));
        lines.zeroize();
        result?;
        b.style(
            self.field_value,
            Prop::TextColor,
            0,
            if error.is_some() {
                stock::ACCENT
            } else {
                stock::WHITE
            },
        )?;
        if redraw {
            b.style(
                self.field_value,
                Prop::TextFont,
                0,
                if draft.field == Field::Secret { 2 } else { 1 },
            )?;
        }
        if redraw {
            b.text(self.field_name, draft.field.title())?;
            let mut count = 0;
            let mut result = Ok(());
            draft.keys(&mut |kind, _, _, _| {
                if let Some(&(_, label)) = self.field_keys.get(count) {
                    result = result.and_then(|_| {
                        let text = match kind {
                            Key::Ch(c) if draft.shifted() => [c.to_ascii_uppercase()],
                            Key::Ch(c) => [c],
                            _ => [b' '],
                        };
                        let caption = match kind {
                            Key::Shift => {
                                if draft.shifted() {
                                    "ABC"
                                } else {
                                    "abc"
                                }
                            }
                            Key::Sym => {
                                if draft.symbols() {
                                    "ABC"
                                } else {
                                    "?12"
                                }
                            }
                            Key::Space => "Space",
                            Key::Action => "Done",
                            _ => core::str::from_utf8(&text).unwrap_or(""),
                        };
                        if kind != Key::Del && kind != Key::Space && kind != Key::Action {
                            b.text(label, caption)?;
                        }
                        Ok(())
                    });
                }
                count += 1;
            });
            result?;
        }
        self.set_scene(b, Scene::Editor)
    }

    fn set_accounts(&self, b: &mut Batch, accounts: &Accounts, page: usize) -> Result<(), LvError> {
        let pages = accounts.len.div_ceil(LEGACY_ACCOUNTS);
        show(b, self.list_nav, pages > 1)?;
        if pages > 1 {
            show(b, self.list_back, page > 0)?;
            show(b, self.list_next, page + 1 < pages)?;
            page_text(b, self.list_page_label, page + 1, pages)?;
        }
        for (i, row) in self.rows.iter().enumerate() {
            let account = accounts.get(page * LEGACY_ACCOUNTS + i);
            show(b, row.button, account.is_some())?;
            if let Some(account) = account {
                let name = account.label();
                b.style(row.badge_bg, Prop::BgColor, 0, MONOGRAMS[i])?;
                let mut initial = [0; 5];
                let mut words = name.split_whitespace();
                let first = words
                    .next()
                    .and_then(|word| word.chars().next())
                    .unwrap_or('?');
                let length = first.to_ascii_uppercase().encode_utf8(&mut initial).len();
                let second = words
                    .next()
                    .and_then(|word| word.as_bytes().first().copied());
                let length = if let Some(second) = second.filter(u8::is_ascii_alphanumeric) {
                    initial[length] = second.to_ascii_uppercase();
                    length + 1
                } else {
                    length
                };
                b.text(
                    row.badge,
                    core::str::from_utf8(&initial[..length]).unwrap_or("?"),
                )?;
                b.text(row.name, name)?;
                let subtitle = account.subtitle();
                b.align(
                    row.name,
                    Align::LeftMid,
                    92,
                    if subtitle.is_empty() { 4 } else { -10 },
                )?;
                b.text(row.subtitle, subtitle)?;
                show(b, row.subtitle, !subtitle.is_empty())?;
            }
        }
        Ok(())
    }

    fn hide_code(&self, b: &mut Batch) -> Result<(), LvError> {
        self.progress_start.set(None);
        show(b, self.readout, false)?;
        show(b, self.current, false)?;
        show(b, self.next, false)?;
        show(b, self.next_caption, false)?;
        Ok(())
    }

    fn detail(
        &self,
        b: &mut Batch,
        account: Option<&Account>,
        status: &str,
        action: &str,
    ) -> Result<(), LvError> {
        let name = account.map_or("", Account::label);
        let subtitle = account.map_or("", Account::subtitle);
        b.text(self.account, name)?;
        b.text(self.account_subtitle, subtitle)?;
        show(b, self.account_subtitle, !subtitle.is_empty())?;
        if !status.is_empty() {
            self.hide_code(b)?;
            show(b, self.detail_hint, true)?;
            b.text(self.detail_hint, status)?;
            b.text(self.action_label, action)?;
            show(b, self.action, !action.is_empty())?;
        }
        self.set_scene(b, Scene::Code)
    }

    fn draw_row(
        b: &mut Batch,
        row: Obj,
        bank: usize,
        code: &[u8],
        pose: RowPose,
    ) -> Result<(), LvError> {
        // The caller chooses the bank not currently drawn by the other row.
        let (pixels, width, height) =
            unsafe { digits::render(bank, code, pose.scale, pose.depth, pose.mask_y) };
        b.set_image(row, pixels, width, height)?;
        b.align(row, Align::Center, 0, pose.y)?;
        show(b, row, true)
    }

    fn reveal(&self, api: &Api, b: &mut Batch, code: &Code, rolling: bool) -> Result<(), LvError> {
        if rolling {
            // The old row is already hidden. Replace the held preview in the same pose.
            show(b, self.next, false)?;
            show(b, self.next_caption, false)?;
        } else {
            let bank = 1 - self.bank.get();
            Self::draw_row(b, self.current, bank, code.digits(), ACTIVE)?;
            self.bank.set(bank);
            self.set_preview(api, b, code.next())?;
        }
        b.style(self.current, Prop::Opa, 0, 255)?;
        show(b, self.action, false)?;
        show(b, self.detail_hint, false)?;
        show(b, self.readout, true)
    }

    fn set_preview(&self, api: &Api, b: &mut Batch, next: Option<&[u8]>) -> Result<(), LvError> {
        self.preview_y.set(PREVIEW_Y);
        if let Some(next) = next {
            // Drop the old image before writing the single preview buffer.
            show(b, self.next, false)?;
            b.submit(&api.lv().ok_or(LvError::Code(-22))?)?;
            Self::draw_row(b, self.next, digits::PREVIEW_BANK, next, PREVIEW)?;
            b.style(self.next_caption, Prop::TextOpa, 0, 255)?;
        }
        show(b, self.next, next.is_some())?;
        show(b, self.next_caption, next.is_some())
    }

    fn move_preview(&self, b: &mut Batch, y: i16) -> Result<(), LvError> {
        if self.preview_y.get() != y {
            b.align(self.next, Align::Center, 0, y)?;
            self.preview_y.set(y);
        }
        Ok(())
    }

    fn roll_in(&self, b: &mut Batch, code: &Code, elapsed: u32) -> Result<(), LvError> {
        let remaining = ROLL_MS.saturating_sub(elapsed);
        let fraction = remaining * remaining;
        let total = ROLL_MS * ROLL_MS;
        let scale = digits::FULL_SCALE
            - ((u32::from(digits::FULL_SCALE - digits::SMALL_SCALE) * fraction + total / 2) / total)
                as u16;
        let y = ACTIVE_Y
            + ((u32::from((self.preview_y.get() - ACTIVE_Y) as u16) * fraction + total / 2) / total)
                as i16;
        // Match the existing preview at takeover, then bring its fixed gradient into focus.
        let mask_y = ACTIVE_Y
            + ((u32::from((PREVIEW_Y - ACTIVE_Y) as u16) * fraction + total / 2) / total) as i16;
        let bank = 1 - self.bank.get();
        let depth = (256 * fraction / total) as u16;
        let pose = RowPose {
            scale,
            depth,
            y,
            mask_y,
        };
        Self::draw_row(b, self.current, bank, code.digits(), pose)?;
        self.bank.set(bank);
        Ok(())
    }

    fn waiting_for_roll(&self, b: &mut Batch) -> Result<(), LvError> {
        show(b, self.current, false)?;
        self.move_preview(b, WAIT_Y)?;
        b.style(self.next_caption, Prop::TextOpa, 0, 0)?;
        show(b, self.progress, false)?;
        self.progress_start.set(None);
        b.text(self.expiry, "0s remaining")
    }

    fn tick(
        &self,
        b: &mut Batch,
        life: u32,
        duration: u32,
        update_label: bool,
    ) -> Result<(), LvError> {
        let remaining = (life * 320).div_ceil(duration) as u16;
        let start = 320 - remaining;
        let previous = self.progress_start.get();
        if previous != Some(start) {
            b.angles(self.progress, start, 320, 290)?;
            if previous.is_none() {
                show(b, self.progress, true)?;
            }
            self.progress_start.set(Some(start));
        }
        if update_label {
            let seconds = life.div_ceil(1000) as u8;
            let mut text = [b' '; 14];
            let digits = [seconds / 100, (seconds / 10) % 10, seconds % 10];
            let start = if seconds >= 100 {
                0
            } else if seconds >= 10 {
                1
            } else {
                2
            };
            let count = 3 - start;
            for (slot, digit) in text.iter_mut().zip(&digits[start..]) {
                *slot = b'0' + digit;
            }
            text[count..count + 11].copy_from_slice(b"s remaining");
            let text = core::str::from_utf8(&text[..count + 11]).unwrap_or("");
            b.text(self.expiry, text)?;
        }
        Ok(())
    }
}

#[derive(Clone, Copy, PartialEq)]
enum View {
    List,
    Locked,
    Actions,
    Form,
    Field,
    Review,
    TimeZone,
    PinSetup,
    PairApprove,
    ConfirmDelete,
    Detail,
}

struct App<'a> {
    accounts: Accounts<'a>,
    vault: Vault<'a>,
    list_page: usize,
    vault_key: Option<VaultKey>,
    saved: bool,
    pin_attempt: Option<u32>,
    vault_problem: Option<VaultProblem>,
    pin: [u8; PIN],
    pin_len: usize,
    link: Link,
    pair: Pair,
    selected: usize,
    crown_steps: i16,
    draft: Draft,
    utc_offset: Option<i16>,
    first_pin: [u8; PIN],
    waiting_roll: Option<u32>,
    roll_started: Option<u32>,
    code: Option<Code>,
    seconds: u32,
    view: View,
}

#[repr(C)]
struct Storage<const N: usize, const S: usize> {
    accounts: [Account; N],
    entries: [Entry; N],
    scratch: [u8; S],
}

type ExpandedStorage = Storage<MAX_ACCOUNTS, SCRATCH_BYTES>;
static mut LEGACY_STORAGE: Storage<LEGACY_ACCOUNTS, LEGACY_SCRATCH_BYTES> = Storage {
    accounts: [Account::EMPTY; LEGACY_ACCOUNTS],
    entries: [EMPTY; LEGACY_ACCOUNTS],
    scratch: [0; LEGACY_SCRATCH_BYTES],
};

impl<'a> App<'a> {
    fn new(accounts: &'a mut [Account], entries: &'a mut [Entry]) -> Self {
        Self {
            accounts: Accounts::new(accounts),
            vault: Vault::new(entries),
            list_page: 0,
            vault_key: None,
            saved: false,
            pin_attempt: None,
            vault_problem: None,
            pin: [0; PIN],
            pin_len: 0,
            link: Link::new(),
            pair: Pair::new(),
            selected: 0,
            crown_steps: 0,
            draft: Draft::new(),
            utc_offset: None,
            first_pin: [0; PIN],
            waiting_roll: None,
            roll_started: None,
            code: None,
            seconds: u32::MAX,
            view: View::List,
        }
    }

    #[inline(never)]
    fn start(&mut self, api: &Api, transfer: &mut Transfer) {
        self.utc_offset = None;
        (self.saved, self.vault_problem) = transfer.saved_format(api);
        self.vault.clear();
        self.vault_key = None;
        self.accounts.truncate(0);
        self.pin.zeroize();
        self.pin_len = 0;
        self.link = Link::new();
        self.pair.clear();
        self.selected = 0;
        self.list_page = 0;
        self.waiting_roll = None;
        self.roll_started = None;
        self.code = None;
        self.seconds = u32::MAX;
        self.view = if self.saved { View::Locked } else { View::List };
    }

    fn persist(&mut self, api: &Api, transfer: &mut Transfer) -> bool {
        let Some(key) = &self.vault_key else {
            return false;
        };
        if transfer.save(api, key, &self.vault, &self.accounts, self.link.last()) {
            self.saved = true;
            return true;
        }
        (self.saved, self.vault_problem) = transfer.saved_format(api);
        self.vault.clear();
        self.vault_key = None;
        self.accounts.truncate(0);
        false
    }

    #[inline(never)]
    fn unlock_key(
        &mut self,
        api: &Api,
        b: &mut Batch,
        ui: &Ui,
        transfer: &mut Transfer,
        button: usize,
    ) -> Result<(), LvError> {
        if self.vault_problem.is_some() {
            return Ok(());
        }
        if button == 9 {
            if self.pin_len > 0 {
                ui.feedback(Feedback::Tick);
            }
            self.pin_len = self.pin_len.saturating_sub(1);
            self.pin[self.pin_len] = 0;
        } else if button == 11 {
            if self.pin_len == PIN {
                let opened = transfer.unlock(
                    api,
                    &self.pin,
                    &mut self.vault_key,
                    &mut self.vault,
                    &mut self.accounts,
                    &mut self.vault_problem,
                );
                self.pin.zeroize();
                self.pin_len = 0;
                if let Some(stamp) = opened {
                    ui.feedback(Feedback::Tick);
                    self.link.remember(stamp);
                    self.activate_browser();
                    return self.show_list(b, ui);
                }
                ui.feedback(Feedback::Error);
                return ui.locked(b, self.vault_problem, 0, true);
            }
        } else if self.pin_len < PIN {
            ui.feedback(Feedback::Tick);
            self.pin[self.pin_len] = if button == 10 {
                b'0'
            } else {
                b'1' + button as u8
            };
            self.pin_len += 1;
        }
        ui.locked(b, self.vault_problem, self.pin_len, false)
    }

    fn show_list(&mut self, b: &mut Batch, ui: &Ui) -> Result<(), LvError> {
        self.view = View::List;
        let last = self.accounts.len.saturating_sub(1) / LEGACY_ACCOUNTS;
        self.list_page = self.list_page.min(last);
        ui.set_accounts(b, &self.accounts, self.list_page)?;
        ui.list(
            b,
            self.accounts.len,
            self.accounts.capacity(),
            "No accounts",
            "cmf.arnv.dev/authenticator",
            true,
        )
    }

    #[inline(never)]
    fn provision(
        &mut self,
        api: &Api,
        b: &mut Batch,
        ui: &Ui,
        transfer: &mut Transfer,
        chunk: &[u8],
        stamp: u64,
    ) -> Result<(), LvError> {
        let reply: &[u8] = if self.view != View::List || self.vault_key.is_none() {
            b"P\x01"
        } else {
            match transfer.receive(chunk) {
                Ok(None) => return Ok(()),
                Ok(Some(bytes)) => {
                    if let Some(imported) = self.vault.append(&mut self.accounts, bytes)
                        && imported > 0
                        && self.persist(api, transfer)
                    {
                        self.show_list(b, ui)?;
                        self.link.reply(api, stamp, &[b'P', 0, imported as u8]);
                        return Ok(());
                    }
                    b"P\x01"
                }
                Err(()) => b"P\x01",
            }
        };
        self.link.reply(api, stamp, reply);
        Ok(())
    }

    #[inline(never)]
    fn metadata(&self, api: &Api, index: usize, field: u8, stamp: u64) {
        let mut packet = [0; 5 + 64];
        packet[..5].copy_from_slice(&[
            b'Q',
            self.accounts.len as u8,
            index as u8,
            field,
            if self.view == View::Locked {
                2
            } else {
                u8::from(self.saved)
            },
        ]);
        let mut len = 5;
        if index == 255 && field == 2 {
            packet[5] = self.accounts.capacity() as u8;
            self.link.reply(api, stamp, &packet[..6]);
            return;
        }
        if let Some(account) = self.accounts.get(index) {
            if field == 2 {
                let (digits, period, _) = self.vault.settings(index);
                packet[5] = digits;
                packet[6] = period;
                self.link.reply(api, stamp, &packet[..7]);
                return;
            }
            let text = if field == 0 {
                account.label()
            } else {
                account.subtitle()
            };
            packet[5..5 + text.len()].copy_from_slice(text.as_bytes());
            len += text.len();
        }
        self.link.reply(api, stamp, &packet[..len]);
    }

    #[inline(never)]
    fn manage(
        &mut self,
        api: &Api,
        b: &mut Batch,
        ui: &Ui,
        transfer: &mut Transfer,
        command: &[u8],
    ) -> Result<bool, LvError> {
        if self.vault_key.is_none() {
            return Ok(false);
        }
        let vault = &mut self.vault;
        match command {
            [b'D', index] if usize::from(*index) < self.accounts.len => {
                let index = usize::from(*index);
                vault.remove(index, self.accounts.len);
                self.accounts.remove(index);
            }
            [b'M', from, to]
                if usize::from(*from) < self.accounts.len
                    && usize::from(*to) < self.accounts.len =>
            {
                let (from, to) = (usize::from(*from), usize::from(*to));
                vault.move_to(from, to);
                self.accounts.move_to(from, to);
            }
            [b'E', index, n, text @ ..] if usize::from(*index) < self.accounts.len => {
                let (text, settings) = if n & 128 == 0 {
                    (text, None)
                } else {
                    let Some(([digits, period, key_len], rest)) = text.split_first_chunk::<3>()
                    else {
                        return Ok(false);
                    };
                    let Some((key, labels)) = rest.split_at_checked(usize::from(*key_len)) else {
                        return Ok(false);
                    };
                    if !matches!(digits, 6 | 8)
                        || !(15..=120).contains(period)
                        || !(key.is_empty() || (10..=64).contains(&key.len()))
                    {
                        return Ok(false);
                    }
                    (labels, Some((key, *digits, *period)))
                };
                let Some((title, subtitle)) = text.split_at_checked(usize::from(*n & 127)) else {
                    return Ok(false);
                };
                let Some(account) = Account::decode(title, subtitle) else {
                    return Ok(false);
                };
                if let Some((key, digits, period)) = settings {
                    vault.set_entry(usize::from(*index), key, digits, period);
                }
                self.accounts.replace(usize::from(*index), account);
            }
            _ => return Ok(false),
        }
        if !self.persist(api, transfer) {
            if self.saved {
                self.view = View::Locked;
                ui.locked(b, self.vault_problem, 0, false)?;
            }
            return Ok(false);
        }
        self.show_list(b, ui)?;
        Ok(true)
    }

    #[inline(never)]
    fn place_input(b: &mut Batch, button: Obj, y: i16) -> Result<(), LvError> {
        b.size(button, 324, 80)?;
        b.style(button, Prop::Radius, 0, 40)?;
        b.align(button, Align::Center, 0, y)
    }

    fn form(&mut self, b: &mut Batch, ui: &Ui) -> Result<(), LvError> {
        self.view = View::Form;
        let title = if self.draft.index.is_some() {
            "Edit account"
        } else {
            "Add account"
        };
        let mut encoded = [0; ENCODED_KEY_MAX];
        let key = self.draft.encode_key(&mut encoded);
        let result = ui.manage(
            b,
            title,
            "",
            [
                if self.draft.label(0).is_empty() {
                    "Enter a service"
                } else {
                    self.draft.label(0)
                },
                if self.draft.label(1).is_empty() {
                    "Optional"
                } else {
                    self.draft.label(1)
                },
                if key.is_empty() {
                    "Enter setup key"
                } else {
                    key
                },
                "Code settings",
            ],
            IconSet::Fields,
        );
        encoded.zeroize();
        result?;
        b.align(ui.manager_buttons[3].0, Align::Center, 0, 176)?;
        b.align(ui.manager_buttons[3].1, Align::Center, 0, 12)?;
        for (i, caption) in ["Service", "Account", "Setup key"].into_iter().enumerate() {
            let (button, label) = ui.manager_buttons[i];
            Self::place_input(b, button, -83 + i as i16 * 86)?;
            show(b, ui.field_labels[i], true)?;
            b.text(ui.field_labels[i], caption)?;
            b.align(ui.field_labels[i], Align::LeftMid, 27, -13)?;
            b.style(ui.field_labels[i], Prop::TextAlign, 0, 0)?;
            b.style(label, Prop::TextAlign, 0, 0)?;
            b.style(label, Prop::TextColor, 0, stock::WHITE)?;
            b.size(label, 244, 32)?;
            b.align(label, Align::LeftMid, 27, 13)?;
        }
        Ok(())
    }

    #[inline(never)]
    fn required(&mut self, b: &mut Batch, ui: &Ui) -> Result<(), LvError> {
        ui.feedback(Feedback::Error);
        self.form(b, ui)?;
        for (i, missing, message) in [
            (0, self.draft.label(0).is_empty(), "Service is required"),
            (2, !self.draft.has_key(), "Setup key is required"),
        ] {
            if missing {
                let label = ui.manager_buttons[i].1;
                b.text(label, message)?;
                b.style(label, Prop::TextColor, 0, stock::ACCENT)?;
            }
        }
        Ok(())
    }

    fn review(&mut self, b: &mut Batch, ui: &Ui, status: &str) -> Result<(), LvError> {
        self.view = View::Review;
        ui.manage(
            b,
            "Code settings",
            status,
            [" ", " ", "Save account", "Back to details"],
            IconSet::Choices,
        )?;
        for (i, caption) in ["Code length", "Refresh interval"].into_iter().enumerate() {
            let field = ui.field_labels[i];
            Self::place_input(b, ui.manager_buttons[i].0, -84 + i as i16 * 87)?;
            b.align(field, Align::Center, 0, -12)?;
            b.style(field, Prop::TextAlign, 0, 2)?;
            b.text(field, caption)?;
            show(b, field, true)?;
            b.align(ui.manager_buttons[i].1, Align::Center, 0, 21)?;
        }
        for pair in ui.choice_arrows {
            for arrow in pair {
                show(b, arrow, true)?;
            }
        }
        self.review_choices(b, ui)
    }

    #[inline(never)]
    fn review_choices(&self, b: &mut Batch, ui: &Ui) -> Result<(), LvError> {
        let period = self.draft.period;
        let mut seconds = *b"000 seconds";
        seconds[0] += period / 100;
        seconds[1] += period / 10 % 10;
        seconds[2] += period % 10;
        b.text(
            ui.manager_buttons[0].1,
            if self.draft.digits == 6 {
                "6 digits"
            } else {
                "8 digits"
            },
        )?;
        let value = core::str::from_utf8(&seconds[usize::from(period < 100)..]).unwrap_or("");
        b.text(ui.manager_buttons[1].1, value)?;
        for (image, enabled) in ui.icons.get().into_iter().zip([
            self.draft.digits == 8,
            self.draft.digits == 6,
            period > PERIODS[0],
            period < PERIODS[3],
        ]) {
            show(b, image, enabled)?;
        }
        Ok(())
    }

    fn step_choice(
        &mut self,
        b: &mut Batch,
        ui: &Ui,
        row: usize,
        next: bool,
    ) -> Result<(), LvError> {
        if row == 0 {
            self.draft.digits = if next { 8 } else { 6 };
        } else {
            let period = self.draft.period;
            let index = if next {
                PERIODS.partition_point(|&value| value <= period).min(3)
            } else {
                PERIODS
                    .partition_point(|&value| value < period)
                    .saturating_sub(1)
            };
            self.draft.period = PERIODS[index];
        }
        self.review_choices(b, ui)
    }

    #[inline(never)]
    fn save_draft(
        &mut self,
        api: &Api,
        b: &mut Batch,
        ui: &Ui,
        transfer: &mut Transfer,
    ) -> Result<(), LvError> {
        let Some((account, key)) = self.draft.record() else {
            return self.required(b, ui);
        };
        if self.vault_key.is_none() {
            let watch_offset = api
                .time()
                .map(|clock| clock.utc_offset_min)
                .filter(|offset| (-840..=840).contains(offset));
            if self.utc_offset.is_none() {
                self.utc_offset = watch_offset;
            }
            if self.utc_offset.is_none() {
                self.utc_offset = Some(0);
                return self.time_zone(b, ui, 0);
            }
            self.view = View::PinSetup;
            self.first_pin.zeroize();
            self.pin.zeroize();
            self.pin_len = 0;
            return ui.pin_screen(b, "Set 4-digit PIN", 0, "");
        }
        let index = self.draft.index.unwrap_or(self.accounts.len);
        if self.draft.index.is_none() {
            if self.accounts.push(account).is_none() {
                return self.show_list(b, ui);
            }
        } else {
            self.accounts.replace(index, account);
        }
        self.vault
            .set_entry(index, key, self.draft.digits, self.draft.period);
        if !self.persist(api, transfer) {
            ui.feedback(Feedback::Error);
            if self.saved {
                self.draft.reset();
                self.view = View::Locked;
                return ui.locked(b, self.vault_problem, 0, true);
            }
            return self.review(b, ui, "Couldn't save");
        }
        self.draft.reset();
        ui.feedback(if self.view == View::PinSetup {
            Feedback::Tick
        } else {
            Feedback::Success
        });
        self.show_list(b, ui)
    }

    fn time_zone(&mut self, b: &mut Batch, ui: &Ui, delta: i16) -> Result<(), LvError> {
        self.view = View::TimeZone;
        let offset = (self.utc_offset.unwrap_or(0) + delta).clamp(-840, 840);
        self.utc_offset = Some(offset);
        let hour = offset.unsigned_abs() / 60;
        let minute = offset.unsigned_abs() % 60;
        let label = [
            b'U',
            b'T',
            b'C',
            if offset < 0 { b'-' } else { b'+' },
            b'0' + (hour / 10) as u8,
            b'0' + (hour % 10) as u8,
            b':',
            b'0' + (minute / 10) as u8,
            b'0' + (minute % 10) as u8,
        ];
        ui.manage(
            b,
            "Set time zone",
            core::str::from_utf8(&label).unwrap_or(""),
            ["Back 15 min", "Ahead 15 min", "Use time zone", "Cancel"],
            IconSet::None,
        )?;
        for (i, &(button, _)) in ui.manager_buttons[..2].iter().enumerate() {
            Self::place_input(b, button, -68 + i as i16 * 86)?;
        }
        Ok(())
    }

    fn set_pin(
        &mut self,
        api: &Api,
        b: &mut Batch,
        ui: &Ui,
        transfer: &mut Transfer,
        button: usize,
    ) -> Result<(), LvError> {
        let confirming = self.first_pin[0] != 0;
        if button == 9 {
            if self.pin_len > 0 {
                ui.feedback(Feedback::Tick);
            }
            self.pin_len = self.pin_len.saturating_sub(1);
            self.pin[self.pin_len] = 0;
        } else if button == 11 && self.pin_len == PIN {
            if !confirming {
                ui.feedback(Feedback::Tick);
                self.first_pin.copy_from_slice(&self.pin[..PIN]);
                self.pin.zeroize();
                self.pin_len = 0;
                return ui.pin_screen(b, "Confirm PIN", 0, "");
            }
            if self.pin[..PIN] != self.first_pin {
                ui.feedback(Feedback::Error);
                self.pin.zeroize();
                self.pin_len = 0;
                return ui.pin_screen(b, "Confirm PIN", 0, "PINs differ. Try again.");
            }
            let Some(clock) = api.time() else {
                return ui.pin_screen(b, "Check watch clock", 0, "Set time and try again");
            };
            let offset = self.utc_offset.unwrap_or(0);
            let mut salt = [0; 16];
            salt[..4].copy_from_slice(&api.now().to_le_bytes());
            salt[4..8].copy_from_slice(&(u32::from(clock.year)).to_le_bytes());
            salt[8..14].copy_from_slice(&[
                clock.month,
                clock.day,
                clock.hour,
                clock.minute,
                clock.second,
                clock.weekday,
            ]);
            salt[14..].copy_from_slice(&clock.millis.to_le_bytes());
            self.vault_key = VaultKey::new(&self.pin[..PIN], salt);
            self.vault.set_offset(offset);
            self.first_pin.zeroize();
            self.pin.zeroize();
            self.pin_len = 0;
            if self.pair.state == 2 {
                if self.approve_browser(api, transfer) {
                    self.pair.state = 3;
                } else {
                    self.pair.clear();
                }
                return self.show_list(b, ui);
            }
            return self.save_draft(api, b, ui, transfer);
        } else if button != 11 && self.pin_len < PIN {
            ui.feedback(Feedback::Tick);
            self.pin[self.pin_len] = if button == 10 {
                b'0'
            } else {
                b'1' + button as u8
            };
            self.pin_len += 1;
        }
        let title = if confirming {
            "Confirm PIN"
        } else {
            "Set 4-digit PIN"
        };
        ui.pin_screen(b, title, self.pin_len, "")
    }

    #[inline(never)]
    fn management_action(
        &mut self,
        api: &Api,
        b: &mut Batch,
        ui: &Ui,
        transfer: &mut Transfer,
        action: usize,
    ) -> Result<(), LvError> {
        let index = self.selected as u8;
        let parts: &[u8] = match (self.view, action) {
            (View::Actions, 0) => {
                let account = self.accounts.get(self.selected).unwrap();
                let (digits, period, key) = self.vault.settings(self.selected);
                self.draft.load(self.selected, account, digits, period, key);
                return self.form(b, ui);
            }
            (View::Actions, 1) if index > 0 => &[b'M', index, index - 1],
            (View::Actions, 2) if self.selected + 1 < self.accounts.len => {
                &[b'M', index, index + 1]
            }
            (View::Actions, 3) => {
                self.view = View::ConfirmDelete;
                return ui.manage(
                    b,
                    "Delete account?",
                    self.account().unwrap().label(),
                    ["", "Delete", "Cancel", ""],
                    IconSet::None,
                );
            }
            (View::ConfirmDelete, 1) => &[b'D', index],
            (View::ConfirmDelete, 2) => return self.back(b, ui),
            (View::Form, 0..=2) => {
                self.draft
                    .open([Field::Service, Field::Account, Field::Secret][action]);
                self.view = View::Field;
                return ui.field(b, &self.draft, None, true);
            }
            (View::Form, 3) => {
                return if self.draft.label(0).is_empty() || !self.draft.has_key() {
                    self.required(b, ui)
                } else {
                    self.review(b, ui, "")
                };
            }
            (View::Review, 2) => return self.save_draft(api, b, ui, transfer),
            (View::Review, 3) => return self.form(b, ui),
            (View::TimeZone, 0) => return self.time_zone(b, ui, -15),
            (View::TimeZone, 1) => return self.time_zone(b, ui, 15),
            (View::TimeZone, 2) => return self.save_draft(api, b, ui, transfer),
            (View::TimeZone, 3) => {
                self.utc_offset = None;
                return self.review(b, ui, "");
            }
            _ => return Ok(()),
        };
        if !self.manage(api, b, ui, transfer, parts)? {
            ui.feedback(Feedback::Error);
            return ui.manage(b, "Couldn't save", "", ["", "", "", ""], IconSet::None);
        }
        ui.feedback(Feedback::Success);
        Ok(())
    }

    #[inline(never)]
    fn activate_browser(&mut self) {
        if self.vault_key.is_some() && self.vault.browser.iter().any(|&byte| byte != 0) {
            self.link.set_browser(&self.vault.browser);
        }
    }

    fn approve_browser(&mut self, api: &Api, transfer: &mut Transfer) -> bool {
        let Some(key) = self.pair.key() else {
            return false;
        };
        let mut previous = self.vault.browser;
        self.vault.browser.copy_from_slice(key);
        let saved = self.persist(api, transfer);
        if saved {
            self.activate_browser();
        } else {
            self.vault.browser.copy_from_slice(&previous);
        }
        previous.zeroize();
        saved
    }

    fn pair_screen(&self, b: &mut Batch, ui: &Ui, error: bool) -> Result<(), LvError> {
        let mut title = *b"Link 000000";
        title[5..].copy_from_slice(self.pair.code().as_bytes());
        ui.pin_screen(
            b,
            core::str::from_utf8(&title).unwrap_or("Link browser"),
            self.pin_len,
            if error { "Incorrect PIN" } else { "" },
        )
    }

    #[inline(never)]
    fn pair_input(
        &mut self,
        api: &Api,
        b: &mut Batch,
        ui: &Ui,
        transfer: &mut Transfer,
        button: usize,
    ) -> Result<(), LvError> {
        if self.pair.expired(api.now()) {
            self.pair.clear();
            return self.leave_pair(b, ui);
        }
        if button == 11 && self.pin_len == PIN {
            let opened = if let Some(key) = &self.vault_key {
                Self::pin_matches(key, &self.pin)
            } else {
                let opened = transfer.unlock(
                    api,
                    &self.pin,
                    &mut self.vault_key,
                    &mut self.vault,
                    &mut self.accounts,
                    &mut self.vault_problem,
                );
                if let Some(stamp) = opened {
                    self.link.remember(stamp);
                }
                opened.is_some()
            };
            self.pin.zeroize();
            self.pin_len = 0;
            if opened {
                if !self.approve_browser(api, transfer) {
                    return ui.pin_screen(b, "Link browser", 0, "Couldn't save. Try again.");
                }
                self.pair.state = 3;
                ui.feedback(Feedback::Tick);
                return self.show_list(b, ui);
            }
            ui.feedback(Feedback::Error);
            return self.pair_screen(b, ui, true);
        }
        if button == 9 {
            self.pin_len = self.pin_len.saturating_sub(1);
            self.pin[self.pin_len] = 0;
        } else if button != 11 && self.pin_len < PIN {
            self.pin[self.pin_len] = if button == 10 {
                b'0'
            } else {
                b'1' + button as u8
            };
            self.pin_len += 1;
        }
        self.pair_screen(b, ui, false)
    }

    fn leave_pair(&mut self, b: &mut Batch, ui: &Ui) -> Result<(), LvError> {
        self.pair.clear();
        self.pin.zeroize();
        self.first_pin.zeroize();
        self.pin_len = 0;
        if self.saved && self.vault_key.is_none() {
            self.view = View::Locked;
            return ui.locked(b, self.vault_problem, 0, false);
        }
        self.show_list(b, ui)
    }

    #[inline(never)]
    fn secure(
        &mut self,
        api: &Api,
        b: &mut Batch,
        ui: &Ui,
        transfer: &mut Transfer,
        packet: &[u8],
    ) -> Result<(), LvError> {
        match packet {
            b"H" => {
                api.send(&[b'H', u8::from(self.saved && self.vault_key.is_none())]);
                return Ok(());
            }
            [b'J', value @ ..] if value.len() == 64 => {
                if matches!(self.view, View::List | View::Locked) && self.vault_problem.is_none() {
                    if self.pair.begin(api, value.try_into().unwrap()) {
                        self.pin.zeroize();
                        self.first_pin.zeroize();
                        self.pin_len = 0;
                        self.view = if self.saved {
                            View::PairApprove
                        } else {
                            View::PinSetup
                        };
                        self.pair_screen(b, ui, false)?;
                    }
                } else {
                    api.send(b"J\x02");
                }
                return Ok(());
            }
            [b'O', value @ ..] if value.len() == 32 => {
                if self.pair.expired(api.now())
                    && matches!(self.view, View::PairApprove | View::PinSetup)
                {
                    self.leave_pair(b, ui)?;
                }
                self.pair
                    .poll(api, value.try_into().unwrap(), self.link.browser());
                return Ok(());
            }
            _ => {}
        }
        let mut clear = [0; ENCODED_KEY_MAX];
        let Some((stamp, len)) = self.link.accept(packet, &mut clear) else {
            return Ok(());
        };
        if self.link.paired_request() && self.pair.state == 3 {
            self.pair.clear();
        }
        let result = self.dispatch_secure(api, b, ui, transfer, stamp, &clear[..len]);
        clear.zeroize();
        result
    }

    #[inline(never)]
    fn dispatch_secure(
        &mut self,
        api: &Api,
        b: &mut Batch,
        ui: &Ui,
        transfer: &mut Transfer,
        stamp: u64,
        frame: &[u8],
    ) -> Result<(), LvError> {
        match frame {
            [b'Q', index, field @ (0 | 1 | 2)] => {
                self.metadata(api, usize::from(*index), *field, stamp)
            }
            #[cfg(feature = "maintenance-reset")]
            b"Xauthenticator-vault" => {
                // The loader resolves this storage call from the currently running slot.
                let cleared = self.view == View::Locked
                    && self.vault_problem.is_some()
                    && api.save(&[]) == 0
                    && transfer.saved_format(api) == (false, None);
                if cleared {
                    self.start(api, transfer);
                    self.link.remember(stamp);
                    self.show_list(b, ui)?;
                }
                self.link.reply(api, stamp, &[b'X', u8::from(!cleared)]);
            }
            [b'U', bytes @ ..] if bytes.len() == 16 + PIN => {
                if !self.saved && self.view == View::List {
                    self.vault_key = VaultKey::new(&bytes[16..], bytes[..16].try_into().unwrap());
                }
                self.link.reply(
                    api,
                    stamp,
                    &[b'U', u8::from(self.saved || self.vault_key.is_none())],
                );
            }
            [b'C', bytes @ ..] if bytes.len() == 24 => {
                let status = self.change_pin(api, transfer, bytes.try_into().unwrap());
                self.link.reply(api, stamp, &[b'C', status]);
                if status == 0 {
                    self.pair.clear();
                }
            }
            [b'K', index, pin @ ..] if pin.len() == PIN => {
                let index = usize::from(*index);
                let status = self.authorize_pin(api, pin);
                let mut reply = [0; 66];
                reply[..2].copy_from_slice(&[b'K', status]);
                let mut end = 2;
                if status == 0 {
                    if index < self.accounts.len {
                        let (_, _, key) = self.vault.settings(index);
                        end += key.len();
                        reply[2..end].copy_from_slice(key);
                    } else {
                        reply[1] = 3;
                    }
                }
                self.link.reply(api, stamp, &reply[..end]);
                reply.zeroize();
            }
            [b'R', pin @ ..] if pin.len() == PIN => {
                let mut status = self.authorize_pin(api, pin);
                if status == 0 {
                    if api.save(&[]) == 0 && transfer.saved_format(api) == (false, None) {
                        self.link.reply(api, stamp, &[b'R', 0]);
                        self.start(api, transfer);
                        self.link.remember(stamp);
                        self.show_list(b, ui)?;
                        return Ok(());
                    } else {
                        status = 2;
                    }
                }
                self.link.reply(api, stamp, &[b'R', status]);
            }
            [b'P', chunk @ ..] => self.provision(api, b, ui, transfer, chunk, stamp)?,
            [b'W', chunk @ ..] if self.view == View::List => {
                let mut command = [0; 180];
                let len = match transfer.receive(chunk) {
                    Ok(None) => return Ok(()),
                    Ok(Some(data)) if data.len() <= command.len() => {
                        command[..data.len()].copy_from_slice(data);
                        data.len()
                    }
                    _ => 0,
                };
                let ok = self.manage(api, b, ui, transfer, &command[..len])?;
                command.zeroize();
                self.link.reply(api, stamp, &[b'E', u8::from(!ok)]);
            }
            [kind @ (b'M' | b'D'), ..] => {
                let ok = self.view == View::List && self.manage(api, b, ui, transfer, frame)?;
                self.link.reply(api, stamp, &[*kind, u8::from(!ok)]);
            }
            _ => {}
        }
        Ok(())
    }

    #[inline(never)]
    fn pin_matches(key: &VaultKey, pin: &[u8]) -> bool {
        use subtle::ConstantTimeEq;
        VaultKey::new(pin, key.salt)
            .is_some_and(|candidate| bool::from(candidate.bytes.ct_eq(&key.bytes)))
    }

    fn authorize_pin(&mut self, api: &Api, pin: &[u8]) -> u8 {
        let Some(key) = &self.vault_key else {
            return 3;
        };
        if !self.saved || !matches!(self.view, View::List | View::PairApprove) {
            return 3;
        }
        let now = api.now();
        if self
            .pin_attempt
            .is_some_and(|at| now.wrapping_sub(at) < 5_000)
        {
            return 4;
        }
        self.pin_attempt = Some(now);
        if !Self::pin_matches(key, pin) {
            return 1;
        }
        self.pin_attempt = None;
        0
    }

    #[inline(never)]
    fn change_pin(&mut self, api: &Api, transfer: &mut Transfer, bytes: &[u8; 24]) -> u8 {
        let status = self.authorize_pin(api, &bytes[16..20]);
        if status != 0 {
            return status;
        }
        let Some(replacement) = VaultKey::new(&bytes[20..], bytes[..16].try_into().unwrap()) else {
            return 3;
        };
        if !transfer.save(
            api,
            &replacement,
            &self.vault,
            &self.accounts,
            self.link.last(),
        ) {
            return 2;
        }
        self.vault_key = Some(replacement);
        0
    }

    fn open_code(&mut self, api: &Api, b: &mut Batch, ui: &Ui, now: u32) -> Result<(), LvError> {
        if self.view != View::Detail {
            b.knob(ui.detail)?;
        }
        self.view = View::Detail;
        self.crown_steps = 0;
        self.code = None;
        self.waiting_roll = None;
        self.roll_started = None;
        ui.set_page(b, self.selected, self.accounts.len)?;
        if let Some(code) = self.vault.code(api, self.selected, now) {
            ui.detail(b, self.account(), "", "")?;
            self.show_code(api, b, ui, code, now)
        } else {
            ui.detail(b, self.account(), "Check watch time", "Try again")
        }
    }

    fn show_code(
        &mut self,
        api: &Api,
        b: &mut Batch,
        ui: &Ui,
        code: Code,
        now: u32,
    ) -> Result<(), LvError> {
        let rolling = self.waiting_roll.is_some();
        ui.reveal(api, b, &code, rolling)?;
        show(b, ui.action, false)?;
        if rolling {
            ui.roll_in(b, &code, 0)?;
        }
        self.roll_started = rolling.then_some(now);
        self.waiting_roll = None;
        self.seconds = u32::MAX;
        self.code = Some(code);
        Ok(())
    }

    fn page_by(
        &mut self,
        api: &Api,
        b: &mut Batch,
        ui: &Ui,
        now: u32,
        step: isize,
    ) -> Result<(), LvError> {
        if let Some(index) = self.selected.checked_add_signed(step) {
            if index != self.selected && index < self.accounts.len {
                self.selected = index;
                self.open_code(api, b, ui, now)?;
                ui.feedback(Feedback::Tick);
            }
        }
        Ok(())
    }

    fn open_actions(&mut self, b: &mut Batch, ui: &Ui, index: usize) -> Result<(), LvError> {
        self.selected = index;
        self.code = None;
        self.waiting_roll = None;
        self.roll_started = None;
        self.view = View::Actions;
        ui.feedback(Feedback::Action);
        ui.manage(
            b,
            self.account().unwrap().label(),
            "",
            [
                "Edit",
                if index > 0 { "Move up" } else { "" },
                if index + 1 < self.accounts.len {
                    "Move down"
                } else {
                    ""
                },
                "Delete",
            ],
            IconSet::Edit,
        )
    }

    fn back(&mut self, b: &mut Batch, ui: &Ui) -> Result<(), LvError> {
        self.view = View::List;
        self.code = None;
        self.waiting_roll = None;
        self.roll_started = None;
        self.draft.reset();
        self.show_list(b, ui)
    }

    fn account(&self) -> Option<&Account> {
        self.accounts.get(self.selected)
    }
}

#[inline(never)]
fn run(
    api: &Api,
    lv: &Lv,
    ui: &Ui,
    b: &mut Batch,
    app: &mut App,
    scratch: &mut [u8],
) -> Result<(), LvError> {
    let transfer = &mut Transfer::new(scratch);
    app.start(api, transfer);
    let mut inbox = [0u8; MSG_MAX];
    api.own_back(true);
    if app.view == View::Locked {
        ui.locked(b, app.vault_problem, 0, false)?;
    } else {
        app.show_list(b, ui)?;
    }
    b.submit(lv)?;
    let mut touch_start = None;
    let mut paused = false;
    let mut clock_checked = api.now();
    loop {
        let wait = if paused {
            u32::MAX
        } else if app.waiting_roll.is_some()
            || app.roll_started.is_some()
            || app
                .code
                .as_ref()
                .is_some_and(|code| code.next().is_some() && code.remaining(api.now()) <= ROLL_MS)
        {
            24
        } else if app.view == View::Detail {
            75
        } else {
            u32::MAX
        };
        let wait = if app.pair.state != 0 {
            wait.min(1000)
        } else {
            wait
        };
        let event = api.event(wait.min(ui.haptic_wait(api)));
        let now = api.now();
        if app.pair.expired(now) {
            if app.pair.state == 2 {
                app.leave_pair(b, ui)?;
            } else {
                app.pair.clear();
            }
        }
        if let Some(e) = event {
            match e.kind {
                BUTTON
                    if matches!(
                        app.view,
                        View::Detail | View::Actions | View::Form | View::ConfirmDelete
                    ) =>
                {
                    app.back(b, ui)?
                }
                BUTTON if app.view == View::Field => {
                    app.draft.clear_input();
                    app.form(b, ui)?;
                }
                BUTTON if app.view == View::TimeZone => {
                    app.utc_offset = None;
                    app.review(b, ui, "")?;
                }
                CROWN if app.view == View::Field => {
                    if app.draft.move_caret(e.delta) {
                        ui.feedback(Feedback::Tick);
                        ui.field(b, &app.draft, None, false)?;
                    }
                }
                CROWN if app.view == View::TimeZone => {
                    app.time_zone(b, ui, e.delta.signum() * 15)?
                }
                BUTTON if app.view == View::Review => app.form(b, ui)?,
                BUTTON
                    if app.view == View::PairApprove
                        || app.view == View::PinSetup && app.pair.state == 2 =>
                {
                    app.leave_pair(b, ui)?;
                }
                BUTTON if app.view == View::PinSetup => {
                    app.first_pin.zeroize();
                    app.pin.zeroize();
                    app.pin_len = 0;
                    app.review(b, ui, "")?;
                }
                BUTTON => return Ok(()),
                CROWN if app.view == View::Detail => {
                    let direction = e.delta.signum();
                    if app.crown_steps.signum() != direction {
                        app.crown_steps = 0;
                    }
                    app.crown_steps += direction;
                    if app.crown_steps.abs() >= CROWN_PAGE_STEPS {
                        app.crown_steps = 0;
                        app.page_by(api, b, ui, now, direction as isize)?;
                    }
                }
                TOUCH_DOWN => touch_start = (app.view == View::Detail).then_some((e.x, e.y, now)),
                TOUCH_UP => {
                    if let Some((x, y, start)) = touch_start.take()
                        && app.view == View::Detail
                    {
                        let dx = x.abs_diff(e.x);
                        let dy = y.abs_diff(e.y);
                        if dy >= 48 && dy > dx.saturating_add(12) {
                            let step = if e.y < y { 1 } else { -1 };
                            app.page_by(api, b, ui, now, step)?;
                        } else if dx < 20
                            && dy < 20
                            && now.wrapping_sub(start) >= 550
                            && app.account().is_some()
                            && app.vault_key.is_some()
                        {
                            app.open_actions(b, ui, app.selected)?;
                        }
                    }
                }
                PAUSE => {
                    ui.quiet(api);
                    paused = true;
                    touch_start = None;
                    app.code = None;
                    app.waiting_roll = None;
                    app.roll_started = None;
                    ui.hide_code(b)?;
                    if matches!(
                        ui.scene.get(),
                        Scene::Code | Scene::Manager | Scene::Editor | Scene::Unlock
                    ) {
                        ui.set_scene(b, Scene::None)?;
                    }
                }
                RESUME => {
                    paused = false;
                    clock_checked = now;
                    match app.view {
                        View::Detail if app.account().is_some() && app.vault_key.is_some() => {
                            app.open_code(api, b, ui, now)?;
                        }
                        View::Actions | View::ConfirmDelete => ui.set_scene(b, Scene::Manager)?,
                        View::Field => ui.field(b, &app.draft, None, true)?,
                        View::PinSetup => ui.set_scene(b, Scene::Unlock)?,
                        View::PairApprove => app.pair_screen(b, ui, false)?,
                        View::Form => app.form(b, ui)?,
                        View::Review => app.review(b, ui, "")?,
                        View::TimeZone => app.time_zone(b, ui, 0)?,
                        _ if app.saved && app.vault_key.is_none() => {
                            app.view = View::Locked;
                            ui.locked(b, app.vault_problem, app.pin_len, false)?;
                        }
                        _ => app.show_list(b, ui)?,
                    }
                }
                LV if e.y == CLICKED && app.view == View::Locked => {
                    if let Some(button) = ui.keypad.iter().position(|button| button.0 == e.x as u16)
                    {
                        app.unlock_key(api, b, ui, transfer, button)?;
                    }
                }
                LV if e.y == CLICKED && app.view == View::PairApprove => {
                    if let Some(button) = ui.keypad.iter().position(|button| button.0 == e.x as u16)
                    {
                        app.pair_input(api, b, ui, transfer, button)?;
                    }
                }
                LV if e.y == CLICKED && app.view == View::PinSetup => {
                    if let Some(key) = ui.keypad.iter().position(|item| item.0 == e.x as u16) {
                        app.set_pin(api, b, ui, transfer, key)?;
                    }
                }
                LV if e.y == CLICKED && app.view == View::Field => {
                    if let Some(key) = ui.field_keys.iter().position(|item| item.0.0 == e.x as u16)
                    {
                        let action = app.draft.tap(key);
                        match action {
                            Act::Submit => match app.draft.finish() {
                                Ok(()) => {
                                    ui.feedback(Feedback::Action);
                                    app.form(b, ui)?;
                                }
                                Err(error) => {
                                    ui.feedback(Feedback::Error);
                                    ui.field(b, &app.draft, Some(error), false)?;
                                }
                            },
                            Act::Redraw | Act::Typed => {
                                ui.feedback(Feedback::Tick);
                                ui.field(b, &app.draft, None, matches!(action, Act::Redraw))?;
                            }
                            _ => {}
                        }
                    }
                }
                LV if e.y == HELD && app.view == View::List && app.vault_key.is_some() => {
                    if let Some(index) = ui
                        .rows
                        .iter()
                        .position(|row| row.button.0 == e.x as u16)
                        .map(|i| app.list_page * LEGACY_ACCOUNTS + i)
                        && app.accounts.get(index).is_some()
                    {
                        app.open_actions(b, ui, index)?;
                    }
                }
                LV if e.y == CLICKED
                    && matches!(
                        app.view,
                        View::Actions
                            | View::Form
                            | View::Review
                            | View::TimeZone
                            | View::ConfirmDelete
                    ) =>
                {
                    let handle = e.x as u16;
                    if app.view == View::Review
                        && let Some(index) = ui
                            .choice_arrows
                            .iter()
                            .flatten()
                            .position(|obj| obj.0 == handle)
                    {
                        let old = (app.draft.digits, app.draft.period);
                        app.step_choice(b, ui, index / 2, index % 2 == 1)?;
                        if old != (app.draft.digits, app.draft.period) {
                            ui.feedback(Feedback::Tick);
                        }
                    } else if let Some(index) = ui
                        .manager_buttons
                        .iter()
                        .position(|(button, _)| button.0 == e.x as u16)
                    {
                        if app.view != View::Review || index >= 2 {
                            app.management_action(api, b, ui, transfer, index)?;
                        }
                    }
                }
                LV if e.y == CLICKED && app.view == View::List => {
                    let handle = e.x as u16;
                    if handle == ui.list_back.0 || handle == ui.list_next.0 {
                        if handle == ui.list_back.0 {
                            app.list_page = app.list_page.saturating_sub(1);
                        } else {
                            app.list_page += 1;
                        }
                        app.show_list(b, ui)?;
                    } else if let Some(i) = ui.rows.iter().position(|row| row.button.0 == handle) {
                        let i = app.list_page * LEGACY_ACCOUNTS + i;
                        if app.accounts.get(i).is_some() {
                            app.selected = i;
                            app.open_code(api, b, ui, now)?;
                        }
                    } else if handle == ui.retry.0 || handle == ui.add.0 {
                        ui.feedback(Feedback::Action);
                        app.draft.reset();
                        app.form(b, ui)?;
                    }
                }
                LV if e.y == CLICKED && app.view == View::Detail => {
                    let handle = e.x as u16;
                    if handle == ui.previous.0 {
                        app.page_by(api, b, ui, now, -1)?;
                    } else if handle == ui.forward.0 {
                        app.page_by(api, b, ui, now, 1)?;
                    } else if handle == ui.action.0 && app.code.is_none() {
                        app.open_code(api, b, ui, now)?;
                    }
                }
                MESSAGE => {
                    while let Some(frame) = api.recv(&mut inbox) {
                        app.secure(api, b, ui, transfer, frame)?;
                    }
                }
                _ => {}
            }
        }
        if paused {
            if !b.bytes().is_empty() {
                b.submit(lv)?;
            }
            continue;
        }
        if app.view == View::Detail && now.wrapping_sub(clock_checked) >= 1_000 {
            clock_checked = now;
            if let Some(actual) = app.vault.code(api, app.selected, now) {
                let changed = app.code.as_ref().is_none_or(|cached| {
                    cached.remaining(now) > ROLL_MS
                        && (cached.digits() != actual.digits()
                            || cached.remaining(now).abs_diff(actual.remaining(now)) > 1_000)
                });
                if changed {
                    app.waiting_roll = None;
                    app.roll_started = None;
                    app.show_code(api, b, ui, actual, now)?;
                }
            }
        }
        if let Some(code) = &app.code {
            let life = code.remaining(now);
            if life == 0 {
                let can_roll = code.next().is_some();
                app.code = None;
                app.roll_started = None;
                if can_roll {
                    app.waiting_roll = Some(now);
                    ui.waiting_for_roll(b)?;
                } else {
                    ui.detail(b, app.account(), "Refreshing code", "")?;
                }
            } else {
                let seconds = life.div_ceil(1000);
                ui.tick(b, life, code.duration, app.seconds != seconds)?;
                app.seconds = seconds;
                if let Some(started) = app.roll_started {
                    let elapsed = now.wrapping_sub(started);
                    if elapsed != 0 {
                        ui.roll_in(b, code, elapsed)?;
                    }
                    if elapsed >= ROLL_MS {
                        app.roll_started = None;
                        ui.set_preview(api, b, code.next())?;
                    }
                } else if code.next().is_some() && life <= ROLL_MS {
                    let phase = (ROLL_MS - life) as i32;
                    let preview_y =
                        PREVIEW_Y - (i32::from(PREVIEW_Y - WAIT_Y) * phase / ROLL_MS as i32) as i16;
                    ui.move_preview(b, preview_y)?;
                    b.style(
                        ui.next_caption,
                        Prop::TextOpa,
                        0,
                        255 * life as i32 / ROLL_MS as i32,
                    )?;
                    b.style(ui.current, Prop::Opa, 0, (255 * life / ROLL_MS) as i32)?;
                }
            }
        }
        if let Some(expired_at) = app.waiting_roll {
            if let Some(code) = app.vault.code(api, app.selected, now) {
                if code.remaining(now) > ROLL_MS {
                    app.show_code(api, b, ui, code, now)?;
                }
            } else if now.wrapping_sub(expired_at) > 1_000 {
                app.waiting_roll = None;
                ui.detail(b, app.account(), "Check watch time", "Try again")?;
            }
        }
        if let Some(expired_at) = app.waiting_roll {
            let elapsed = now.wrapping_sub(expired_at).min(WAIT_GLIDE_MS);
            let distance = u32::from((WAIT_Y - WAIT_LIMIT_Y) as u16);
            let preview_y = WAIT_Y - (distance * elapsed / WAIT_GLIDE_MS) as i16;
            ui.move_preview(b, preview_y)?;
        }
        if !b.bytes().is_empty() {
            b.submit(lv)?;
        }
        // Publish the frame first so an LVGL wait cannot stretch a short pulse.
        ui.play_feedback(api);
    }
}

#[inline(never)]
fn run_with<const N: usize, const S: usize>(
    api: &Api,
    lv: &Lv,
    ui: &Ui,
    batch: &mut Batch,
    storage: &mut Storage<N, S>,
) -> Result<(), LvError> {
    let mut app = App::new(&mut storage.accounts, &mut storage.entries);
    let result = run(api, lv, ui, batch, &mut app, &mut storage.scratch);
    app.vault.clear();
    app.accounts.truncate(0);
    app.pin.zeroize();
    app.first_pin.zeroize();
    app.draft.reset();
    storage.scratch.zeroize();
    result
}

fn main(api: &'static Api) -> i32 {
    let Some(lv) = api.lv() else {
        return 1;
    };
    let Some(mut batch) = Batch::new() else {
        return 1;
    };
    let result = Ui::new(&mut batch, &lv).and_then(|ui| {
        let size = core::mem::size_of::<ExpandedStorage>();
        match Memory::open(api).and_then(|memory| memory.take(size..=size)) {
            Ok(mut arena) => {
                // The loader grants zeroed, 64-byte aligned bytes. All Storage fields are
                // integers or integer arrays, so the zeroed allocation is a valid value.
                let storage =
                    unsafe { &mut *arena.as_mut_slice().as_mut_ptr().cast::<ExpandedStorage>() };
                run_with(api, &lv, &ui, &mut batch, storage)
            }
            Err(_) => {
                // A single guest app thread owns the fallback image buffer.
                let storage = unsafe { &mut *(&raw mut LEGACY_STORAGE) };
                run_with(api, &lv, &ui, &mut batch, storage)
            }
        }
    });
    api.vibrate(0, HAPTIC_HZ);
    api.own_back(false);
    match result {
        Ok(()) => 0,
        Err(LvError::Full) => 90,
        Err(LvError::Budget) => 91,
        Err(LvError::Code(n)) => n.abs(),
    }
}
