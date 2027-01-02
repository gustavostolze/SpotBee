use super::*;

const GALLERY: [(&str, &[u8]); 8] = [
    (
        "Fim de tarde",
        include_bytes!("../../assets/gallery/4120.png"),
    ),
    ("Foco", include_bytes!("../../assets/gallery/4132.png")),
    (
        "Na estrada",
        include_bytes!("../../assets/gallery/4142.png"),
    ),
    (
        "Jazz à noite",
        include_bytes!("../../assets/gallery/4153.png"),
    ),
    (
        "Indie Brasil",
        include_bytes!("../../assets/gallery/4172.png"),
    ),
    (
        "Manhã leve",
        include_bytes!("../../assets/gallery/4181.png"),
    ),
    ("Acústico", include_bytes!("../../assets/gallery/4189.png")),
    ("Na pista", include_bytes!("../../assets/gallery/4203.png")),
];

pub(crate) const BEE: &[u8] = include_bytes!("../../assets/bee.png");

fn texture(ctx: &Context, name: &'static str, bytes: &'static [u8]) -> Option<TextureHandle> {
    let id = Id::unique(("spotbee_asset", name));
    if let Some(texture) = ctx.data(|d| d.get_temp::<TextureHandle>(id)) {
        return Some(texture);
    }
    let image = image::load_from_memory(bytes).ok()?.to_rgba8();
    let texture = ctx.load_texture(
        name,
        ColorImage::from_rgba_unmultiplied(
            [image.width() as usize, image.height() as usize],
            image.as_raw(),
        ),
        TextureOptions::LINEAR,
    );
    ctx.data_mut(|d| d.insert_temp(id, texture.clone()));
    Some(texture)
}

pub(super) fn logo(ui: &Ui, expanded: bool, short: bool) {
    let (name, bytes, area) = if expanded {
        (
            "SpotBee",
            include_bytes!("../../assets/spotbee.png").as_slice(),
            rect(20., 18., 167., 94.),
        )
    } else {
        (
            "Abelha",
            BEE,
            if short {
                rect(17., 11., 38., 40.)
            } else {
                rect(14.5, 15., 43., 45.)
            },
        )
    };
    if let Some(t) = texture(ui.ctx(), name, bytes) {
        ui.painter().image(
            t.id(),
            area,
            Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
            Color32::WHITE,
        );
    }
}

pub(super) fn gallery_toggle(ui: &Ui, area: Rect, open: bool) -> Response {
    let name = "Ilustrações do SpotBee";
    let r = ui
        .interact(
            area,
            ui.make_persistent_id("gallery_toggle"),
            Sense::click(),
        )
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(name);
    r.widget_info(|| WidgetInfo::selected(Role::Button, ui.is_enabled(), open, name));
    let p = area.center();
    let ink = if open || r.hovered() { GOLD } else { SUB };
    let stroke = Stroke::new(1.5, ink);
    ui.painter().rect_stroke(
        Rect::from_center_size(p, vec2(20., 17.)),
        3.,
        stroke,
        StrokeKind::Inside,
    );
    ui.painter().circle_filled(p + vec2(-4., -3.), 1.8, ink);
    ui.painter().add(Shape::line(
        vec![
            p + vec2(-9., 6.),
            p + vec2(-4., 1.),
            p + vec2(-1., 4.),
            p + vec2(4., -2.),
            p + vec2(9., 3.),
        ],
        stroke,
    ));
    focus_outline(ui, &r, area);
    r
}

pub(super) fn gallery(ui: &mut Ui, lists: &mut crate::playlists::Lists) {
    ui.horizontal_wrapped(|ui| {
        for (name, bytes) in GALLERY {
            if let Some(t) = texture(ui.ctx(), name, bytes) {
                let r = ui
                    .add(Button::image(Image::new((t.id(), vec2(34., 34.)))).frame(false))
                    .on_hover_text(name);
                r.widget_info(|| WidgetInfo::labeled(Role::Button, true, name));
                if r.clicked() {
                    lists.texture = Some(t);
                    lists.cover = spotibee_core::CoverEdit::Replace(bytes.to_vec()).into();
                }
            }
        }
    });
}
