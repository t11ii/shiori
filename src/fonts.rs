//! egui ships without CJK glyphs, so we borrow a Japanese font from the OS.

use eframe::egui::{self, FontData, FontDefinitions, FontFamily};
use skrifa::instance::{LocationRef, Size};
use skrifa::{FontRef, MetadataProvider};
use std::sync::{Arc, LazyLock};

const CANDIDATES: &[&str] = &[
    // macOS
    "/System/Library/Fonts/ヒラギノ角ゴシック W3.ttc",
    "/System/Library/Fonts/Hiragino Sans GB.ttc",
    "/System/Library/Fonts/Supplemental/Arial Unicode.ttf",
    "/Library/Fonts/Arial Unicode.ttf",
    // Windows
    "C:\\Windows\\Fonts\\YuGothM.ttc",
    "C:\\Windows\\Fonts\\meiryo.ttc",
    "C:\\Windows\\Fonts\\msgothic.ttc",
    // Linux
    "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
    "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
    "/usr/share/fonts/truetype/fonts-japanese-gothic.ttf",
    "/usr/share/fonts/truetype/droid/DroidSansFallbackFull.ttf",
    "/usr/share/fonts/truetype/wqy/wqy-zenhei.ttc",
];

pub fn install(ctx: &egui::Context) {
    ctx.set_fonts(font_definitions(cfg!(windows)));
}

fn font_definitions(windows: bool) -> FontDefinitions {
    let mut fonts = FontDefinitions::default();
    if let Some(bytes) = CANDIDATES.iter().find_map(|p| std::fs::read(p).ok()) {
        add_japanese_font(&mut fonts, FontData::from_owned(bytes));
    }
    if windows {
        // Embed the font file only in builds that use it.
        #[cfg(any(windows, test))]
        {
            const PLEMOLJP: &str = "PlemolJP HS";
            // PlemolJP v3.1.0, distributed under the SIL Open Font License.
            let font =
                FontData::from_static(include_bytes!("../assets/fonts/PlemolJPHS-Regular.ttf"));
            fonts.font_data.insert(PLEMOLJP.to_owned(), Arc::new(font));

            let mut family = fonts.families[&FontFamily::Proportional].clone();
            family.insert(0, PLEMOLJP.to_owned());
            fonts.families.insert(file_name_family(true), family);
        }
    }
    fonts
}

pub(crate) fn file_name_family(windows: bool) -> FontFamily {
    if windows {
        FontFamily::Name("file-names".into())
    } else {
        FontFamily::Proportional
    }
}

pub(crate) fn file_name_style() -> egui::TextStyle {
    static STYLE: LazyLock<egui::TextStyle> =
        LazyLock::new(|| egui::TextStyle::Name("File name".into()));
    STYLE.clone()
}

fn add_japanese_font(fonts: &mut FontDefinitions, mut font: FontData) {
    let latin_baseline = fonts
        .families
        .get(&FontFamily::Proportional)
        .and_then(|family| family.first())
        .and_then(|name| fonts.font_data.get(name))
        .and_then(|primary| baseline_from_line_center(primary));
    if let (Some(latin), Some(japanese)) = (latin_baseline, baseline_from_line_center(&font)) {
        // egui centers each fallback's full line height, including its line gap
        // (half an em in Hiragino), which lifts Japanese above the Latin baseline.
        // Align the drawn baseline in proportion to the requested font size.
        font.tweak.y_offset_factor += (latin - japanese) / font.tweak.scale;
    }

    fonts.font_data.insert("jp".to_owned(), Arc::new(font));
    for fam in [FontFamily::Proportional, FontFamily::Monospace] {
        // after the default Latin font, before the emoji fallbacks
        fonts
            .families
            .entry(fam)
            .or_default()
            .insert(1, "jp".to_owned());
    }
}

fn baseline_from_line_center(font: &FontData) -> Option<f32> {
    let face = FontRef::from_index(font.font.as_ref().as_ref(), font.index).ok()?;
    let metrics = face.metrics(Size::new(font.tweak.scale), LocationRef::default());
    let line_height = metrics.ascent - metrics.descent + metrics.leading;
    Some(metrics.ascent - 0.5 * line_height)
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Color32, FontId, RawInput};

    #[test]
    fn windows_file_names_use_a_two_cell_japanese_grid() {
        let ctx = egui::Context::default();
        ctx.set_fonts(font_definitions(true));
        for scale in [1.0, 1.25, 1.5, 2.0] {
            let mut input = RawInput::default();
            input
                .viewports
                .get_mut(&input.viewport_id)
                .unwrap()
                .native_pixels_per_point = Some(scale);
            ctx.run_ui(input, |ui| {
                let galley = ui.painter().layout_no_wrap(
                    "Ai資料　v02.txt".to_owned(),
                    FontId::new(13.5, file_name_family(true)),
                    Color32::WHITE,
                );
                let glyphs = &galley.rows[0].glyphs;
                let cell = glyphs[0].advance_width;
                let baseline = glyphs[0].pos.y;
                for glyph in glyphs {
                    let expected = if glyph.chr.is_ascii() {
                        cell
                    } else {
                        2.0 * cell
                    };
                    assert!(
                        (glyph.advance_width - expected).abs() < 0.01,
                        "{scale}x: {:?} advances {} points, expected {expected}",
                        glyph.chr,
                        glyph.advance_width
                    );
                    assert_eq!(glyph.pos.y, baseline, "{scale}x: {:?}", glyph.chr);
                }
            })
            .drop_without_applying_deltas();
        }
    }

    /// Checks the font `install` really finds on this machine (Hiragino on macOS).
    #[test]
    fn system_japanese_font_shares_the_latin_baseline() {
        let mut fonts = font_definitions(cfg!(windows));
        let Some(installed) = fonts.font_data.get("jp") else {
            return; // none of CANDIDATES exists here
        };
        // Without the correction, the offset is just the glyph's place in its bitmap.
        let mut plain = installed.as_ref().clone();
        plain.tweak = Default::default();
        let plain_family = FontFamily::Name("plain-jp".into());
        fonts
            .font_data
            .insert("plain-jp".to_owned(), Arc::new(plain));
        fonts
            .families
            .insert(plain_family.clone(), vec!["plain-jp".to_owned()]);

        let ctx = egui::Context::default();
        ctx.set_fonts(fonts);
        for scale in [1.0, 2.0] {
            let mut input = RawInput::default();
            input
                .viewports
                .get_mut(&input.viewport_id)
                .unwrap()
                .native_pixels_per_point = Some(scale);
            ctx.run_ui(input, |ui| {
                // tag chips, thumbnail view, list view, detail panel
                for size in [11.0, 12.5, 13.5, 15.5] {
                    let layout = |text: &str, family: FontFamily| {
                        ui.painter().layout_no_wrap(
                            text.to_owned(),
                            FontId::new(size, family),
                            Color32::WHITE,
                        )
                    };
                    let plain = layout("創", plain_family.clone()).rows[0].glyphs[0];
                    let mixed = layout("l創", FontFamily::Proportional);
                    let (latin, japanese) = (mixed.rows[0].glyphs[0], mixed.rows[0].glyphs[1]);
                    // egui snaps each glyph to whole pixels, which may cost one pixel.
                    let px = |points: f32| (points * scale).round();
                    let drop = px(japanese.pos.y + japanese.uv_rect.offset.y)
                        - px(plain.uv_rect.offset.y)
                        - px(latin.pos.y);
                    assert!(
                        drop.abs() <= 1.0,
                        "{size} pt at {scale}x: Japanese sits {drop} px below the Latin baseline"
                    );
                }
            })
            .drop_without_applying_deltas();
        }
    }

    #[test]
    fn mixed_filename_glyphs_share_a_baseline() {
        let mut fonts = FontDefinitions::default();
        // Use Hack's box-drawing glyph as a fallback. Scaling it creates a
        // font-metric mismatch on every test host.
        let mut fallback = fonts.font_data["Hack"].as_ref().clone();
        fallback.tweak.scale = 0.5;

        let reference_family = FontFamily::Name("unadjusted-fallback".into());
        fonts
            .font_data
            .insert("unadjusted-fallback".to_owned(), Arc::new(fallback.clone()));
        fonts.families.insert(
            reference_family.clone(),
            vec!["unadjusted-fallback".to_owned()],
        );
        add_japanese_font(&mut fonts, fallback);

        let ctx = egui::Context::default();
        ctx.set_fonts(fonts);
        ctx.run_ui(RawInput::default(), |ui| {
            let size = 13.5;
            let reference = ui.painter().layout_no_wrap(
                "│".to_owned(),
                FontId::new(size, reference_family.clone()),
                Color32::WHITE,
            );
            let mixed = ui.painter().layout_no_wrap(
                "R│.txt".to_owned(),
                FontId::proportional(size),
                Color32::WHITE,
            );
            let glyphs = &mixed.rows[0].glyphs;
            let latin_baseline = glyphs[0].pos.y;
            // egui applies FontTweak to the raster offset, leaving pos.y unchanged.
            let fallback_baseline = glyphs[1].pos.y + glyphs[1].uv_rect.offset.y
                - reference.rows[0].glyphs[0].uv_rect.offset.y;
            assert!(
                (fallback_baseline - latin_baseline).abs() <= 1.0,
                "Latin baseline: {latin_baseline}, fallback baseline: {fallback_baseline}"
            );
        })
        .drop_without_applying_deltas();
    }
}
