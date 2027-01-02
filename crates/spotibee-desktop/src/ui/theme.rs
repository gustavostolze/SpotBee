use eframe::egui::*;

pub(super) const BG: Color32 = Color32::from_rgb(36, 31, 38);
pub(super) const PANEL: Color32 = Color32::from_rgb(42, 36, 44);
pub(super) const LINE: Color32 = Color32::from_rgb(69, 62, 73);
pub(super) const SEARCH: Color32 = Color32::from_rgb(52, 47, 56);
pub(super) const HINT: Color32 = Color32::from_rgb(170, 167, 180);
pub(super) const GOLD: Color32 = Color32::from_rgb(255, 191, 65);
pub(super) const INK: Color32 = Color32::from_rgb(27, 24, 28);
pub(super) const PROGRESS: Color32 = Color32::from_rgb(255, 182, 0);
pub(super) const WHITE: Color32 = Color32::from_rgb(244, 244, 247);
pub(super) const MUTED: Color32 = Color32::from_rgb(158, 161, 174);
pub(super) const SUB: Color32 = Color32::from_rgb(202, 204, 214);
pub(super) const CARD: Color32 = Color32::from_rgb(57, 51, 61);
pub(super) const TILE: Color32 = Color32::from_rgb(59, 53, 64);
pub(super) const EMPTY: Color32 = Color32::from_rgb(55, 49, 59);
pub(super) const SELECTED: Color32 = Color32::from_rgb(72, 64, 78);
pub(super) const CURRENT: Color32 = Color32::from_rgb(64, 50, 37);
pub(super) const CHECKED: Color32 = Color32::from_rgb(68, 53, 39);

pub(super) fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("Inter SemiBold".into()))
}

pub(super) fn title_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("Inter Bold".into()))
}

pub(crate) fn configure(ctx: &Context) {
    let mut fonts = FontDefinitions::default();
    let fallback = fonts.families[&FontFamily::Proportional].clone();
    for (name, data) in [
        (
            "Inter",
            include_bytes!("../../assets/inter/Inter-Regular.ttf").as_slice(),
        ),
        (
            "Inter SemiBold",
            include_bytes!("../../assets/inter/Inter-SemiBold.ttf").as_slice(),
        ),
        (
            "Inter Bold",
            include_bytes!("../../assets/inter/Inter-Bold.ttf").as_slice(),
        ),
    ] {
        fonts
            .font_data
            .insert(name.into(), FontData::from_static(data).into());
        let family = if name == "Inter" {
            FontFamily::Proportional
        } else {
            FontFamily::Name(name.into())
        };
        let mut names = fallback.clone();
        names.insert(0, name.into());
        fonts.families.insert(family, names);
    }
    ctx.set_fonts(fonts);
    ctx.set_theme(Theme::Dark);
    ctx.global_style_mut(|style| {
        style
            .text_styles
            .insert(TextStyle::Heading, title_font(19.));
        style.text_styles.insert(TextStyle::Button, semibold(13.));
        let v = &mut style.visuals;
        // Preserve as métricas fracionárias da Inter sem engrossar traços claros no fundo escuro.
        v.text_options.font_hinting = false;
        v.text_options.color_transfer_function = epaint::FontColorTransferFunction::Gamma(0.84);
        v.window_fill = PANEL;
        v.panel_fill = PANEL;
        v.extreme_bg_color = TILE;
        v.faint_bg_color = CARD;
        v.selection.bg_fill = SELECTED;
        v.selection.stroke = Stroke::new(1.5, GOLD);
        v.widgets.noninteractive.fg_stroke.color = SUB;
        v.widgets.inactive.weak_bg_fill = CARD;
        v.widgets.hovered.weak_bg_fill = SELECTED;
        v.widgets.active.weak_bg_fill = CHECKED;
        v.widgets.active.bg_stroke = Stroke::new(2., GOLD);
        v.hyperlink_color = GOLD;
        v.window_corner_radius = CornerRadius::same(12);
        v.menu_corner_radius = CornerRadius::same(12);
    });
}

pub(super) fn close_button(ui: &Ui, area: Rect, name: &str) -> Response {
    let response = super::hit(ui, area, name).on_hover_text(name);
    super::focus_outline(ui, &response, area);
    for sign in [-1., 1.] {
        let delta = vec2(1., sign) * area.width() * 0.21;
        ui.painter().line_segment(
            [area.center() - delta, area.center() + delta],
            Stroke::new(1.8, if response.hovered() { WHITE } else { SUB }),
        );
    }
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    fn luminance(color: Color32) -> f32 {
        let [r, g, b, _] = Rgba::from(color).to_array();
        0.2126 * r + 0.7152 * g + 0.0722 * b
    }

    #[test]
    fn contraste_da_busca_e_dos_controles() {
        let ratio = |a, b| (luminance(a) + 0.05) / (luminance(b) + 0.05);
        assert!((ratio(HINT, SEARCH) - 5.53).abs() < 0.01);
        assert!(ratio(PROGRESS, INK) >= 4.5);
        for bg in [BG, PANEL, CURRENT, SELECTED, TILE] {
            assert!(ratio(WHITE, bg) >= 4.5);
            assert!(ratio(GOLD, bg) >= 3.);
        }
    }
}
