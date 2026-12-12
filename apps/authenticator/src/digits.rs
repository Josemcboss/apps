//! Scale the stock WP3 timer glyphs into two alternating RGB565 rows.
use core::{ptr, slice};

const WIDTH: usize = 29;
const HEIGHT: usize = 39;
const PITCH: usize = 32;
const GROUP_GAP: usize = 14;
const MAX_WIDTH: usize = 7 * PITCH + GROUP_GAP + WIDTH;
const CAPACITY: usize = MAX_WIDTH * HEIGHT;
// Each scanline has four eight-pixel blocks. Repeated blocks share four packed alpha bytes.
const BLOCKS_PER_ROW: usize = WIDTH.div_ceil(8);
const HEADER_SIZE: usize = 2 + (10 * HEIGHT * BLOCKS_PER_ROW).div_ceil(32) * 6;
const ATLAS: &[u8] = include_bytes!("timer-digits.tiles");

pub const FULL_SCALE: u16 = 256;
pub const SMALL_SCALE: u16 = 192;
pub const PREVIEW_BANK: usize = 2;
const DEPTH_HEIGHT_DIVISOR: u16 = 11;
const PREVIEW_CAPACITY: usize = scale(MAX_WIDTH, SMALL_SCALE)
    * scale(scale(HEIGHT, SMALL_SCALE), 256 - 256 / DEPTH_HEIGHT_DIVISOR);
// The loader reads the launcher icon directly from NAND into its own buffer.
// Once this image is running, the icon pixels in the app block are unused.
// Place the digit banks there so the icon and the renderer share image space.
const ICON: &[u8; 27_664] = include_bytes!(env!("WP2_ICON"));
const ICON_HEADER: usize = 16;
const WORK_BYTES: usize = ICON_HEADER + (2 * CAPACITY + PREVIEW_CAPACITY) * 2;
#[repr(align(4))]
struct Graphics([u8; WORK_BYTES]);

const fn graphics() -> Graphics {
    let mut bytes = [0; WORK_BYTES];
    let mut i = 0;
    while i < ICON.len() {
        bytes[i] = ICON[i];
        i += 1;
    }
    Graphics(bytes)
}

#[used]
#[unsafe(link_section = ".wp2info")]
static mut GRAPHICS: Graphics = graphics();

const fn scale(value: usize, factor: u16) -> usize {
    (value * factor as usize + 128) / 256
}

type Scanline = [u32; BLOCKS_PER_ROW];

fn scanline(row: usize) -> Scanline {
    let header = 2 + row / 8 * 6;
    let shift = row % 8 * 4;
    let mask = u32::from_le_bytes(ATLAS[header..header + 4].try_into().unwrap());
    let offset = usize::from(u16::from_le_bytes([ATLAS[header + 4], ATLAS[header + 5]]));
    let dictionary = HEADER_SIZE + usize::from(u16::from_le_bytes([ATLAS[0], ATLAS[1]]));
    let mut cursor = HEADER_SIZE + offset + (mask & ((1 << shift) - 1)).count_ones() as usize;
    core::array::from_fn(|column| {
        if (mask >> (shift + column)) & 1 == 0 {
            return 0;
        }
        let start = dictionary + usize::from(ATLAS[cursor]) * 4;
        cursor += 1;
        u32::from_le_bytes(ATLAS[start..start + 4].try_into().unwrap())
    })
}

fn alpha(row: &Scanline, x: usize) -> u32 {
    let shift = ((x % 8) ^ 1) * 4;
    (row[x / 8] >> shift & 15) * 17
}

fn sample(position: usize, size: usize, source: usize) -> usize {
    ((2 * position + 1) * source * 128 / size).saturating_sub(128)
}

fn pixel(rows: &[Scanline; 3], sx: usize, fy: u32, soften: u32, gain: u32) -> u16 {
    let x = sx / 256;
    let right = (x + 1).min(WIDTH - 1);
    let fx = (sx % 256) as u32;
    let [top, bottom, above] = rows;
    let center = alpha(top, x);
    let beside = alpha(top, right);
    let below = alpha(bottom, x);
    let top_sample = center * (256 - fx) + beside * fx;
    let bottom_sample = below * (256 - fx) + alpha(bottom, right) * fx;
    let mut gray = (top_sample * (256 - fy) + bottom_sample * fy + 32_768) >> 16;
    if soften != 0 {
        let adjacent = alpha(top, x.saturating_sub(1)) + beside + alpha(above, x) + below;
        let blurred = (center * 4 + adjacent + 4) / 8;
        gray = (gray * (256 - soften) + blurred * soften + 128) / 256;
    }
    let gray = ((gray * gain + 128) / 256).min(255) as u16;
    let r = (gray * 31 + 127) / 255;
    let g = (gray * 63 + 127) / 255;
    (r << 11) | (g << 5) | r
}

/// The caller keeps a row bank offscreen until the replacement frame is submitted.
/// The guest UI keeps the resulting pixel pointer, so only the inactive bank may be redrawn.
/// Use bank 0 or 1, six or eight ASCII digits, a factor between SMALL_SCALE and FULL_SCALE,
/// and depth from 0 (in focus) to 256 (the preview row). Preview banks require the
/// smaller size and full preview depth.
pub unsafe fn render(
    bank: usize,
    code: &[u8],
    factor: u16,
    depth: u16,
    center_y: i16,
) -> (&'static [u16], u16, u16) {
    let height = scale(scale(HEIGHT, factor), 256 - depth / DEPTH_HEIGHT_DIVISOR);
    let width = scale((code.len() - 1) * PITCH + GROUP_GAP + WIDTH, factor);
    let bank = bank.min(PREVIEW_BANK);
    // SAFETY: the aligned workspace has two full banks and a smaller preview bank.
    let row = unsafe {
        (&raw mut GRAPHICS.0)
            .cast::<u8>()
            .add(ICON_HEADER)
            .cast::<u16>()
            .add(bank * CAPACITY)
    };
    // Both dimensions are bounded by the full-size eight-digit row.
    unsafe { ptr::write_bytes(row, 0, width * height) };
    for y in 0..height {
        let depth = usize::from(depth);
        let progress = 256 * y / (height - 1);
        // Curve the scanlines gently, with the falloff increasing toward the far edge.
        let falloff = depth * progress * progress / 65_536;
        let inset = width * falloff / 19_660;
        let span = width - inset * 2;
        let soften = (depth / 5 + falloff / 6) as u32;
        // The 0/33/67/100% mask stays fixed around the active row.
        // Only the code pixels are shaded, so the ring and labels stay independent.
        let row_y = i32::from(center_y) + y as i32 - height as i32 / 2;
        let off_center = (-31 - row_y).max(row_y - 40).clamp(0, 84) as usize;
        let visible = (84 - off_center) * 256 / 84;
        let gain =
            ((256 + (256 - depth) / 4 - depth / 8 - falloff * 24 / 256) * visible / 256) as u32;
        let curve = 7 * depth * progress * (256 - progress) / 65_536;
        let sy = (sample(y, height, HEIGHT) + curve).min((HEIGHT - 1) * 256);

        let source_y = sy / 256;
        let fy = (sy % 256) as u32;
        for (index, &digit) in code.iter().enumerate() {
            // Expand each atlas scanline once per glyph, not once per interpolation sample.
            let start_row = usize::from(digit - b'0') * HEIGHT;
            let rows = [
                scanline(start_row + source_y),
                scanline(start_row + (source_y + 1).min(HEIGHT - 1)),
                if soften == 0 {
                    [0; BLOCKS_PER_ROW]
                } else {
                    scanline(start_row + source_y.saturating_sub(1))
                },
            ];
            let group_offset = if index >= code.len() / 2 {
                GROUP_GAP
            } else {
                0
            };
            let start = index * PITCH + group_offset;
            let left = scale(start, factor) * span / width;
            let right = scale(start + WIDTH, factor) * span / width;
            let glyph_width = right - left;

            for x in 0..glyph_width {
                let sx = sample(x, glyph_width, WIDTH);
                let color = pixel(&rows, sx, fy, soften, gain);
                unsafe { row.add(y * width + inset + left + x).write(color) };
            }
        }
    }
    (
        unsafe { slice::from_raw_parts(row, width * height) },
        width as u16,
        height as u16,
    )
}
