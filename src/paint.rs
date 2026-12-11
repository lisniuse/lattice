use crate::{
    FILTERS, Hit, Panel, SORTS,
    catalog::wide,
    font::{self, Role},
    layout::{Axis, Rect, px},
    native::rect,
};
use std::{ffi::c_void, ptr::null_mut};
use windows_sys::Win32::{
    Foundation::{POINT, RECT, SIZE},
    Graphics::Gdi::*,
    UI::WindowsAndMessaging::{DI_NORMAL, DrawIconEx, HICON, ULW_ALPHA, UpdateLayeredWindow},
};

pub(crate) const fn rgb(r: u32, g: u32, b: u32) -> u32 {
    r | (g << 8) | (b << 16)
}
pub(crate) const INK: u32 = rgb(250, 244, 239);
const MUTED: u32 = rgb(192, 181, 178);
const ACCENT: u32 = rgb(255, 192, 153);
const LINE: u32 = rgb(49, 44, 48);
const TILE: u32 = rgb(34, 32, 39);
pub(crate) const SEARCH_FILL: u32 = TILE;
const HOVER: u32 = rgb(65, 48, 50);
const ICON_CORNER_DIAMETER: i32 = 22;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::Icon;
    use windows_sys::Win32::UI::WindowsAndMessaging::CreateIcon;

    #[test]
    fn rounded_icon_clips_corners_and_preserves_the_next_icon() {
        let color = [0xffff_0000_u32; 16 * 16];
        let mask = [0_u8; 2 * 16];
        let icon = Icon::new(unsafe {
            CreateIcon(
                null_mut(),
                16,
                16,
                1,
                32,
                mask.as_ptr(),
                color.as_ptr().cast(),
            )
        })
        .unwrap();
        let mut surface = Surface::new(null_mut(), 104, 54, 96).unwrap();
        surface.render(None, |canvas| {
            canvas.shell_icon(icon.handle(), Rect::new(4, 4, 46, 46), true);
            canvas.shell_icon(icon.handle(), Rect::new(54, 4, 46, 46), false);
        });
        let pixels = surface.native.pixels();
        let red = |x: usize, y: usize| (pixels[y * 104 + x] >> 16) & 255;
        assert_eq!(red(4, 4), 0);
        assert_eq!(red(49, 49), 0);
        assert_eq!(red(27, 27), 255);
        assert_eq!(red(54, 4), 255);
    }
}

pub struct Surface {
    native: Dib,
    supersampled: Option<Dib>,
    fonts: [HFONT; 4],
    glyphs: [Option<Dib>; SVG_ICONS.len()],
    size: (i32, i32, u32),
}

#[derive(Clone, Copy)]
pub(crate) enum Glyph {
    Left,
    Right,
    Down,
    Close,
    Ascending,
    Descending,
    Check,
    Plus,
    Minus,
    Search,
}

const SVG_ICONS: [&[u8]; 10] = [
    include_bytes!("../assets/chevron-left.svg"),
    include_bytes!("../assets/chevron-right.svg"),
    include_bytes!("../assets/chevron-down.svg"),
    include_bytes!("../assets/close.svg"),
    include_bytes!("../assets/arrow-up.svg"),
    include_bytes!("../assets/arrow-down.svg"),
    include_bytes!("../assets/check.svg"),
    include_bytes!("../assets/plus.svg"),
    include_bytes!("../assets/minus.svg"),
    include_bytes!("../assets/search.svg"),
];

struct Dib {
    dc: HDC,
    bitmap: HBITMAP,
    old_bitmap: HGDIOBJ,
    pixels: *mut u32,
    width: usize,
    height: usize,
}

impl Dib {
    fn new(target: HDC, width: i32, height: i32) -> Option<Self> {
        if width <= 0 || height <= 0 {
            return None;
        }
        let dc = unsafe { CreateCompatibleDC(target) };
        if dc.is_null() {
            return None;
        }
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut pixels: *mut c_void = null_mut();
        let bitmap =
            unsafe { CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut pixels, null_mut(), 0) };
        if bitmap.is_null() {
            unsafe { DeleteDC(dc) };
            return None;
        }
        let old_bitmap = unsafe { SelectObject(dc, bitmap) };
        unsafe { SetBkMode(dc, TRANSPARENT as i32) };
        Some(Self {
            dc,
            bitmap,
            old_bitmap,
            pixels: pixels.cast(),
            width: width as usize,
            height: height as usize,
        })
    }

    fn pixels(&mut self) -> &mut [u32] {
        unsafe { std::slice::from_raw_parts_mut(self.pixels, self.width * self.height) }
    }

    fn glyph(target: HDC, svg: &[u8], side: i32) -> Option<Self> {
        let tree = resvg::usvg::Tree::from_data(svg, &resvg::usvg::Options::default()).ok()?;
        let mut image = resvg::tiny_skia::Pixmap::new(side as u32, side as u32)?;
        let scale = side as f32 / tree.size().width();
        resvg::render(
            &tree,
            resvg::tiny_skia::Transform::from_scale(scale, scale),
            &mut image.as_mut(),
        );
        let mut dib = Self::new(target, side, side)?;
        for (pixel, &[red, green, blue, alpha]) in
            dib.pixels().iter_mut().zip(image.data().as_chunks::<4>().0)
        {
            *pixel = u32::from_le_bytes([blue, green, red, alpha]);
        }
        Some(dib)
    }
}

impl Drop for Dib {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old_bitmap);
            DeleteObject(self.bitmap);
            DeleteDC(self.dc);
        }
    }
}

impl Surface {
    pub(crate) fn new(target: HDC, width: i32, height: i32, dpi: u32) -> Option<Self> {
        let native = Dib::new(target, width, height)?;
        let supersampled = Dib::new(target, width * 2, height * 2).filter(|dib| unsafe {
            SetMapMode(dib.dc, MM_ANISOTROPIC) != 0
                && SetWindowExtEx(dib.dc, 1, 1, null_mut()) != 0
                && SetViewportExtEx(dib.dc, 2, 2, null_mut()) != 0
        });
        let fonts = [Role::Heading, Role::Regular, Role::Small, Role::Symbol]
            .map(|role| font::create(px(role.size(), dpi), role.weight(), ANTIALIASED_QUALITY));
        let glyphs = SVG_ICONS.map(|svg| Dib::glyph(target, svg, px(16, dpi) * 2));
        Some(Self {
            native,
            supersampled,
            fonts,
            glyphs,
            size: (width, height, dpi),
        })
    }

    pub(crate) fn render(&mut self, tint: Option<u32>, draw: impl FnOnce(&Canvas<'_>)) {
        let buffer = self.supersampled.as_mut().unwrap_or(&mut self.native);
        buffer.pixels().fill(0);
        let canvas = Canvas {
            dc: buffer.dc,
            fonts: self.fonts,
            glyphs: &self.glyphs,
            dpi: self.size.2,
        };
        draw(&canvas);
        unsafe { GdiFlush() };
        if let Some(source) = &mut self.supersampled {
            let width = self.native.width;
            downsample(source.pixels(), self.native.pixels(), width);
        }
        let Some(tint) = tint else {
            return;
        };
        // GDI paints RGB into the DIB. Retain partial coverage for the DWM backdrop.
        for pixel in self.native.pixels() {
            *pixel = backdrop_pixel(*pixel, tint);
        }
    }

    fn match_search_background(&mut self, area: Rect, tint: u32) {
        // Match the native edit's GDI fill, including its coverage under Acrylic.
        let [r, g, b, _] = SEARCH_FILL.to_le_bytes();
        let edit_fill = u32::from_le_bytes([b, g, r, 0]);
        let panel_fill = backdrop_pixel(edit_fill, tint);
        let width = self.native.width;
        let height = self.native.height as i32;
        let left = area.x.clamp(0, width as i32) as usize;
        let right = area.right().clamp(0, width as i32) as usize;
        let top = area.y.clamp(0, height) as usize;
        let bottom = area.bottom().clamp(0, height) as usize;
        for row in self
            .native
            .pixels()
            .chunks_exact_mut(width)
            .take(bottom)
            .skip(top)
        {
            for pixel in &mut row[left..right] {
                if *pixel == panel_fill {
                    *pixel = edit_fill;
                }
            }
        }
    }

    pub(crate) fn present(&self, target: HDC, area: RECT) {
        unsafe {
            BitBlt(
                target,
                area.left,
                area.top,
                area.right - area.left,
                area.bottom - area.top,
                self.native.dc,
                area.left,
                area.top,
                SRCCOPY,
            )
        };
    }
}
impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            for font in self.fonts {
                DeleteObject(font);
            }
        }
    }
}

fn backdrop_pixel(pixel: u32, tint: u32) -> u32 {
    let [b, g, r, _] = pixel.to_le_bytes();
    let alpha = r.max(g).max(b);
    let base = tint * (255 - u32::from(alpha)) / 255;
    u32::from_le_bytes([
        b + (34 * base / 255) as u8,
        g + (29 * base / 255) as u8,
        r + (37 * base / 255) as u8,
        alpha + base as u8,
    ])
}

fn downsample(source: &[u32], target: &mut [u32], width: usize) {
    for (rows, target_row) in source
        .chunks_exact(width * 4)
        .zip(target.chunks_exact_mut(width))
    {
        let (top, bottom) = rows.split_at(width * 2);
        for (x, pixel) in target_row.iter_mut().enumerate() {
            let i = x * 2;
            let samples = [top[i], top[i + 1], bottom[i], bottom[i + 1]];
            let average =
                |shift| (samples.iter().map(|p| (p >> shift) & 255_u32).sum::<u32>() + 2) / 4;
            *pixel = average(16) << 16 | average(8) << 8 | average(0);
        }
    }
}

pub fn paint(panel: &mut Panel) {
    let mut paint = PAINTSTRUCT::default();
    let target = unsafe { BeginPaint(panel.hwnd, &mut paint) };
    if !target.is_null() && !panel.fading() {
        let cached = panel
            .surface
            .take()
            .filter(|surface| surface.size == (panel.width, panel.height, panel.dpi));
        let dirty = panel.surface_dirty.get() || cached.is_none();
        let mut backing =
            cached.or_else(|| Surface::new(target, panel.width, panel.height, panel.dpi));
        if let Some(surface) = backing.as_mut() {
            if dirty {
                surface.render(Some(panel.tint), |canvas| canvas.draw(panel));
                if let Some(area) = panel.search_area() {
                    surface.match_search_background(area, panel.tint);
                }
                panel.surface_dirty.set(false);
            }
            surface.present(target, paint.rcPaint);
        }
        panel.surface = backing;
    }
    unsafe { EndPaint(panel.hwnd, &paint) };
}

pub fn prepare_fade(panel: &mut Panel) -> bool {
    let mut surface = panel
        .surface
        .take()
        .filter(|surface| surface.size == (panel.width, panel.height, panel.dpi))
        .or_else(|| Surface::new(null_mut(), panel.width, panel.height, panel.dpi));
    if let Some(surface) = &mut surface {
        // Use a premultiplied tint while the layered bitmap takes the place of live Acrylic.
        surface.render(Some(panel.tint.max(192)), |canvas| canvas.draw(panel));
    }
    let ready = surface.is_some();
    panel.surface = surface;
    ready
}

pub fn fade(panel: &Panel, opacity: u8) -> bool {
    let Some(surface) = &panel.surface else {
        return false;
    };
    let size = SIZE {
        cx: panel.width,
        cy: panel.height,
    };
    let blend = BLENDFUNCTION {
        BlendOp: AC_SRC_OVER as u8,
        BlendFlags: 0,
        SourceConstantAlpha: opacity,
        AlphaFormat: AC_SRC_ALPHA as u8,
    };
    unsafe {
        UpdateLayeredWindow(
            panel.hwnd,
            null_mut(),
            std::ptr::null(),
            &size,
            surface.native.dc,
            &POINT::default(),
            0,
            &blend,
            ULW_ALPHA,
        ) != 0
    }
}

pub(crate) struct Canvas<'a> {
    dc: HDC,
    fonts: [HFONT; 4],
    glyphs: &'a [Option<Dib>; SVG_ICONS.len()],
    dpi: u32,
}
impl Canvas<'_> {
    fn px(&self, value: i32) -> i32 {
        px(value, self.dpi)
    }

    pub(crate) fn rounded(
        &self,
        area: Rect,
        fill: Option<u32>,
        stroke: Option<u32>,
        diameter: i32,
    ) {
        if area.w <= 0 || area.h <= 0 {
            return;
        }
        unsafe {
            let brush = GetStockObject(if fill.is_some() { DC_BRUSH } else { NULL_BRUSH });
            let pen = GetStockObject(if stroke.is_some() { DC_PEN } else { NULL_PEN });
            let saved_brush = SelectObject(self.dc, brush);
            let saved_pen = SelectObject(self.dc, pen);
            if let Some(color) = fill {
                SetDCBrushColor(self.dc, color);
            }
            if let Some(color) = stroke {
                SetDCPenColor(self.dc, color);
            }
            let corner = self.px(diameter);
            RoundRect(
                self.dc,
                area.x,
                area.y,
                area.right(),
                area.bottom(),
                corner,
                corner,
            );
            SelectObject(self.dc, saved_pen);
            SelectObject(self.dc, saved_brush);
        }
    }

    pub(crate) fn text(&self, text: &str, area: Rect, font: Role, color: u32, align: u32) {
        self.text_wide(&wide(text), area, font, color, align);
    }

    fn shell_icon(&self, icon: HICON, area: Rect, rounded: bool) {
        unsafe {
            let saved = if rounded { SaveDC(self.dc) } else { 0 };
            if saved != 0 && BeginPath(self.dc) != 0 {
                let diameter = self.px(ICON_CORNER_DIAMETER);
                RoundRect(
                    self.dc,
                    area.x,
                    area.y,
                    area.right(),
                    area.bottom(),
                    diameter,
                    diameter,
                );
                if EndPath(self.dc) == 0 || SelectClipPath(self.dc, RGN_AND) == 0 {
                    AbortPath(self.dc);
                }
            }
            DrawIconEx(
                self.dc,
                area.x,
                area.y,
                icon,
                area.w,
                area.h,
                0,
                null_mut(),
                DI_NORMAL,
            );
            if saved != 0 {
                RestoreDC(self.dc, saved);
            }
        }
    }

    pub(crate) fn icon(&self, glyph: Glyph, area: Rect, size: i32, opacity: u8) {
        let Some(bitmap) = &self.glyphs[glyph as usize] else {
            return;
        };
        let x = area.x + (area.w - size) / 2;
        let y = area.y + (area.h - size) / 2;
        unsafe {
            AlphaBlend(
                self.dc,
                x,
                y,
                size,
                size,
                bitmap.dc,
                0,
                0,
                bitmap.width as i32,
                bitmap.height as i32,
                BLENDFUNCTION {
                    BlendOp: AC_SRC_OVER as u8,
                    BlendFlags: 0,
                    SourceConstantAlpha: opacity,
                    AlphaFormat: AC_SRC_ALPHA as u8,
                },
            );
        }
    }

    fn dropdown(&self, label: &str, area: Rect, sort: Option<Glyph>) {
        let text = wide(label);
        let icon = self.px(13);
        let gap = self.px(4);
        let icons = if sort.is_some() { 2 } else { 1 };
        let available = (area.w - (icon + gap) * icons - self.px(10)).max(0);
        let mut measured = SIZE::default();
        unsafe {
            let old = SelectObject(self.dc, self.fonts[Role::Regular as usize]);
            GetTextExtentPoint32W(self.dc, text.as_ptr(), text.len() as i32 - 1, &mut measured);
            SelectObject(self.dc, old);
        }
        let label_width = measured.cx.min(available);
        let start = area.x + (area.w - label_width - (gap + icon) * icons) / 2;
        self.text_wide(
            &text,
            Rect::new(start, area.y, label_width, area.h),
            Role::Regular,
            INK,
            DT_LEFT,
        );
        let mut left = start + label_width + gap;
        if let Some(sort) = sort {
            self.icon(sort, Rect::new(left, area.y, icon, area.h), icon, 205);
            left += icon + gap;
        }
        self.icon(
            Glyph::Down,
            Rect::new(left, area.y, icon, area.h),
            icon,
            220,
        );
    }

    fn text_wide(&self, text: &[u16], area: Rect, font: Role, color: u32, align: u32) {
        if area.w <= 0 || area.h <= 0 || text.is_empty() {
            return;
        }
        let mut bounds = rect(area);
        unsafe {
            let old = SelectObject(self.dc, self.fonts[font as usize]);
            SetTextColor(self.dc, color);
            let len = text.len() - usize::from(text.last() == Some(&0));
            DrawTextW(
                self.dc,
                text.as_ptr(),
                len as i32,
                &mut bounds,
                align | DT_NOPREFIX | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
            );
            SelectObject(self.dc, old);
        }
    }

    fn name(&self, name: &str, area: Rect, color: u32) {
        let units = wide(name);
        let count = units.len().saturating_sub(1);
        let mut fit = 0;
        let mut measured = SIZE::default();
        unsafe {
            let old = SelectObject(self.dc, self.fonts[Role::Regular as usize]);
            GetTextExtentExPointW(
                self.dc,
                units.as_ptr(),
                count as i32,
                area.w,
                &mut fit,
                null_mut(),
                &mut measured,
            );
            SelectObject(self.dc, old);
        }
        if fit as usize >= count {
            self.text_wide(&units, area, Role::Regular, color, DT_CENTER);
            return;
        }
        let mut cut = (fit as usize).max(1).min(count);
        if cut < count && (0xDC00..=0xDFFF).contains(&units[cut]) {
            cut = (cut - 1).max(1);
        }
        if let Some(space) = units[..cut]
            .iter()
            .rposition(|&unit| unit == u16::from(b' '))
            .filter(|&space| space >= cut / 2 && space > 0)
        {
            cut = space + 1;
        }
        let line = area.h / 2;
        self.text_wide(
            &units[..cut],
            Rect::new(area.x, area.y, area.w, line),
            Role::Regular,
            color,
            DT_CENTER,
        );
        self.text_wide(
            &units[cut..],
            Rect::new(area.x, area.y + line, area.w, area.h - line),
            Role::Regular,
            color,
            DT_CENTER,
        );
    }

    fn draw(&self, panel: &Panel) {
        let p = |value| self.px(value);
        let w = panel.width;
        let h = panel.height;
        let layout = panel.layout();
        self.rounded(Rect::new(0, 0, w, h), None, Some(rgb(77, 60, 62)), 22);
        self.rounded(
            Rect::new(p(20), p(21), p(36), p(36)),
            Some(rgb(69, 48, 50)),
            None,
            18,
        );
        for y in [31, 41] {
            for x in [30, 40] {
                self.rounded(Rect::new(p(x), p(y), p(7), p(7)), Some(ACCENT), None, 2);
            }
        }
        self.text(
            "Lattice",
            Rect::new(p(68), p(17), w - p(130), p(29)),
            Role::Heading,
            INK,
            DT_LEFT,
        );
        let count = panel.snapshot.as_ref().map_or_else(
            || "正在读取桌面…".into(),
            |snapshot| format!("桌面共 {} 项", snapshot.items.len()),
        );
        self.text(
            &count,
            Rect::new(p(68), p(43), w - p(130), p(21)),
            Role::Small,
            MUTED,
            DT_LEFT,
        );

        for (hit, area) in panel.controls() {
            let enabled = panel.enabled(hit);
            let selected = panel.hover == Some(hit) || panel.focus == Some(hit);
            if hit != Hit::Close || selected {
                let fill = if selected {
                    HOVER
                } else if enabled {
                    TILE
                } else {
                    rgb(20, 20, 23)
                };
                self.rounded(
                    area,
                    Some(fill),
                    Some(if selected { rgb(130, 92, 78) } else { LINE }),
                    14,
                );
            }
            match hit {
                Hit::Category => self.dropdown(FILTERS[panel.prefs.filter as usize], area, None),
                Hit::Sort => {
                    let direction = if panel.prefs.descending {
                        Glyph::Descending
                    } else {
                        Glyph::Ascending
                    };
                    self.dropdown(SORTS[panel.prefs.sort as usize], area, Some(direction));
                }
                Hit::Size => {
                    let grid = panel.prefs.grid;
                    self.dropdown(&format!("{} × {}", grid.columns, grid.rows), area, None);
                }
                Hit::Close => self.icon(Glyph::Close, area, p(16), 255),
                Hit::Previous => {
                    self.icon(Glyph::Left, area, p(16), if enabled { 255 } else { 80 })
                }
                Hit::Next => self.icon(Glyph::Right, area, p(16), if enabled { 255 } else { 80 }),
                Hit::Search | Hit::Tile(_) => unreachable!(),
            }
        }

        if let Some(area) = panel.search_area() {
            self.rounded(area, Some(SEARCH_FILL), Some(rgb(80, 66, 69)), 14);
            self.icon(
                Glyph::Search,
                Rect::new(area.x + p(6), area.y, p(24), area.h),
                p(18),
                190,
            );
            if panel.fading()
                && let Some(input) = panel.search_input_area()
            {
                let (label, color) = if panel.query.is_empty() {
                    (crate::search::PLACEHOLDER, MUTED)
                } else {
                    (panel.query.as_str(), INK)
                };
                self.text(label, input, Role::Regular, color, DT_LEFT);
            }
        }

        let saved = unsafe { SaveDC(self.dc) };
        let view = layout.view;
        unsafe { IntersectClipRect(self.dc, view.x, view.y, view.right(), view.bottom()) };
        let background = panel.prefs.tile_background;
        let border = panel.prefs.tile_border;
        let rounded_icons = panel.prefs.rounded_icons;
        let (icon_size, icon_top, name_top, name_height) = if rounded_icons {
            (p(46), p(5), p(52), p(26))
        } else {
            (p(30), p(7), p(39), p(38))
        };
        for index in layout.visible_cells() {
            let tile = layout.cell(index).inset(p(4));
            if !tile.intersects(view) {
                continue;
            }
            let Some(item) = panel.item(index) else {
                if border {
                    self.rounded(tile, None, Some(rgb(43, 40, 47)), 14);
                }
                continue;
            };
            let focus = panel.focus == Some(Hit::Tile(index));
            let hover = panel.hover == Some(Hit::Tile(index));
            let highlighted = focus || hover;
            if background || border {
                self.rounded(
                    tile,
                    background.then_some(if highlighted { HOVER } else { TILE }),
                    border.then_some(if focus {
                        ACCENT
                    } else if hover {
                        rgb(126, 88, 75)
                    } else {
                        LINE
                    }),
                    14,
                );
            }
            let icon_area = Rect::new(
                tile.x + (tile.w - icon_size) / 2,
                tile.y + icon_top,
                icon_size,
                icon_size,
            );
            if rounded_icons {
                self.rounded(icon_area, Some(rgb(59, 57, 69)), None, ICON_CORNER_DIAMETER);
            }
            if let Some(icon) = item.icon(rounded_icons, panel.prefs.show_shortcut_arrow) {
                self.shell_icon(icon.handle(), icon_area, rounded_icons);
            } else {
                let glyph = match item.entry.kind {
                    crate::Kind::Folder => "▰",
                    crate::Kind::Shortcut if panel.prefs.show_shortcut_arrow => "↗",
                    crate::Kind::Shortcut | crate::Kind::File => "▪",
                };
                self.text(glyph, icon_area, Role::Symbol, ACCENT, DT_CENTER);
            }
            let name_area = Rect::new(
                tile.x + p(6),
                tile.y + name_top,
                tile.w - p(12),
                name_height,
            );
            let name_color = if highlighted && !background && !border {
                ACCENT
            } else {
                INK
            };
            if rounded_icons {
                self.text(
                    &item.entry.name,
                    name_area,
                    Role::Regular,
                    name_color,
                    DT_CENTER,
                );
            } else {
                self.name(&item.entry.name, name_area, name_color);
            }
            if panel.prefs.show_item_type {
                self.text(
                    item.entry.label(),
                    Rect::new(tile.x + p(6), tile.bottom() - p(22), tile.w - p(12), p(18)),
                    Role::Small,
                    MUTED,
                    DT_CENTER,
                );
            }
        }
        if panel.page_items() == 0 && panel.snapshot.is_some() {
            let label = if panel
                .snapshot
                .as_ref()
                .is_some_and(|snapshot| snapshot.unavailable)
            {
                "无法读取部分桌面目录"
            } else if !panel.query.trim().is_empty() {
                "没有匹配的项目"
            } else if panel.prefs.filter == 0 {
                "桌面上没有项目"
            } else {
                "此类别没有项目"
            };
            let note_w = p(192).min(view.w);
            let note = Rect::new(
                view.x + (view.w - note_w) / 2,
                view.y + (view.h - p(40)) / 2,
                note_w,
                p(40),
            );
            self.rounded(note, Some(rgb(76, 60, 65)), Some(LINE), 14);
            self.text(label, note, Role::Regular, INK, DT_CENTER);
        }
        unsafe { RestoreDC(self.dc, saved) };
        for axis in [Axis::Horizontal, Axis::Vertical] {
            if let Some(bar) = layout.bar(axis) {
                self.rounded(bar.track.inset(p(2)), Some(rgb(31, 27, 31)), None, 8);
                self.rounded(bar.thumb.inset(p(2)), Some(rgb(145, 111, 103)), None, 8);
            }
        }

        let total = panel.ordered.len();
        let first = panel.page * panel.slots();
        let status = panel.notice.clone().unwrap_or_else(|| {
            if panel
                .snapshot
                .as_ref()
                .is_some_and(|snapshot| snapshot.unavailable)
            {
                "部分桌面目录读取失败".into()
            } else if total > 0 {
                format!(
                    "显示 {}–{} 项，共 {total} 项",
                    first + 1,
                    (first + panel.slots()).min(total)
                )
            } else {
                String::new()
            }
        });
        self.text(
            &status,
            Rect::new(p(20), h - p(39), w - p(164), p(26)),
            Role::Small,
            MUTED,
            DT_LEFT,
        );
        self.text(
            &format!("{} / {}", panel.page + 1, panel.page_count()),
            Rect::new(w - p(101), h - p(40), p(53), p(27)),
            Role::Regular,
            MUTED,
            DT_CENTER,
        );
    }
}
