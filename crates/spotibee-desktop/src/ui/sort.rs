use super::*;
use spotibee_core::{Collection, SortKey, TrackOrder};

fn name(key: SortKey, dated: bool) -> &'static str {
    match key {
        SortKey::Title => "Título",
        SortKey::Artist => "Artista",
        SortKey::Album => "Álbum",
        SortKey::Duration => "Duração",
        SortKey::Rating => "Avaliação",
        SortKey::Year => "Ano",
        SortKey::Plays => "Reproduções",
        SortKey::LastPlayed => "Última reprodução",
        SortKey::Disc => "Disco e faixa",
        SortKey::Added if dated => "Inclusão na playlist",
        SortKey::Added => "Data de inclusão",
        SortKey::Relevance => "Relevância",
    }
}

fn change(current: Option<TrackOrder>, key: SortKey) -> TrackOrder {
    let descending = match current {
        Some(order) if order.key == key => !order.descending,
        _ => matches!(
            key,
            SortKey::Added | SortKey::LastPlayed | SortKey::Plays | SortKey::Rating
        ),
    };
    TrackOrder { key, descending }
}

fn column(ui: &Ui, x: f32, title: &str, key: SortKey, current: Option<TrackOrder>) -> bool {
    let width = if title.is_empty() {
        20.
    } else {
        title.chars().count() as f32 * 7.5
    };
    let area = rect(x - 3., 135., width + 15., 28.);
    let response = hit(ui, area, if title.is_empty() { "duration" } else { title })
        .on_hover_text(format!("Ordenar por {}", name(key, true)));
    focus_outline(ui, &response, area);
    let active = current.filter(|o| o.key == key);
    let color = if active.is_some() || response.hovered() {
        GOLD
    } else {
        MUTED
    };
    if key == SortKey::Duration {
        icon(ui, Icon::Time, rect(x, 140., 18., 18.));
    } else {
        label(ui, x, 149., title, 10.5, color);
    }
    if let Some(order) = active {
        let y = if order.descending { 3. } else { -3. };
        let p = pos2(x + width + 5., 149.);
        ui.painter().add(Shape::convex_polygon(
            vec![p + vec2(-4., -y), p + vec2(4., -y), p + vec2(0., y)],
            GOLD,
            Stroke::NONE,
        ));
    }
    response.clicked()
}

#[derive(Clone, Copy, Default, PartialEq)]
enum Page {
    #[default]
    Main,
    Genres,
    Formats,
    Year,
    Rating,
    Columns,
}

impl Page {
    fn title(self) -> &'static str {
        match self {
            Self::Main => "Filtros e visualização",
            Self::Genres => "Gênero",
            Self::Formats => "Formato",
            Self::Year => "Ano",
            Self::Rating => "Avaliação",
            Self::Columns => "Personalizar colunas",
        }
    }
}

fn facet_editor(
    ui: &mut Ui,
    catalog: &mut crate::Catalog,
    facets: &mut spotibee_core::Facets,
    page: Page,
) {
    use spotibee_core::RatingFilter;
    match page {
        Page::Genres | Page::Formats => {
            let formats = page == Page::Formats;
            let selected = if formats {
                &mut facets.formats
            } else {
                &mut facets.genres
            };
            if ui.button("Todos").clicked() {
                selected.clear();
            }
            let Some((offset, values)) = &catalog.options[usize::from(formats)] else {
                ui.label("Consultando…");
                return;
            };
            let mut page = None;
            for value in values {
                let mut checked = selected.contains(value);
                if ui.checkbox(&mut checked, value).changed() {
                    if checked {
                        selected.push(value.clone());
                    } else {
                        selected.retain(|v| v != value);
                    }
                }
            }
            ui.horizontal(|ui| {
                if *offset > 0 && ui.button("Anterior").clicked() {
                    page = Some(offset.saturating_sub(64));
                }
                if values.len() == 64 && ui.button("Próxima").clicked() {
                    page = Some(offset + 64);
                }
            });
            if let Some(offset) = page {
                catalog.load_options(formats, offset);
            }
        }
        Page::Year => {
            if ui.button("Todos").clicked() {
                facets.from_year = None;
                facets.to_year = None;
            }
            let mut enabled = facets.from_year.is_some();
            if ui.checkbox(&mut enabled, "Restringir ano").changed() {
                facets.from_year = enabled.then_some(2000);
                facets.to_year = facets.from_year;
            }
            if let (Some(start), Some(end)) = (&mut facets.from_year, &mut facets.to_year) {
                ui.horizontal(|ui| {
                    ui.label("De");
                    if ui.add(DragValue::new(start).range(1..=9999)).changed() {
                        *end = (*end).max(*start);
                    }
                    ui.label("até");
                    ui.add(DragValue::new(end).range(*start..=9999));
                    if ui.button("Ano único").clicked() {
                        *end = *start;
                    }
                });
            }
        }
        Page::Rating => {
            ui.selectable_value(&mut facets.rating, RatingFilter::Any, "Todas");
            ui.selectable_value(&mut facets.rating, RatingFilter::Unrated, "Sem avaliação");
            for step in 0..=10 {
                let value = step * 10;
                let label = (f32::from(value) / 20.).to_string().replace('.', ",");
                ui.horizontal(|ui| {
                    ui.selectable_value(
                        &mut facets.rating,
                        RatingFilter::Exact(value),
                        format!("Exata {label}"),
                    );
                    ui.selectable_value(
                        &mut facets.rating,
                        RatingFilter::AtLeast(value),
                        format!("{label} ou mais"),
                    );
                });
            }
        }
        _ => {}
    }
}

fn restore_focus(response: &Response) {
    response.request_focus();
    response.scroll_to_me(None);
}

fn menu_bounds(size: Vec2, x: f32) -> Rect {
    let bottom = size.y - transport::height(size.x) - 8.;
    let (width, height) = if bottom >= 640. {
        (304., 518.)
    } else if size.x >= 680. && bottom >= 366. {
        (532., 358.)
    } else {
        (392., 308.)
    };
    let left = if width == 392. { x - 16. } else { x - 6. };
    rect(
        left.min(size.x - width - 8.).max(8.),
        174_f32.min(bottom - height).max(8.),
        width,
        height,
    )
}

fn option(ui: &mut Ui, label: &str, active: bool, height: f32) -> Response {
    let (area, r) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click());
    r.widget_info(|| WidgetInfo::selected(Role::Button, true, active, label));
    if active || r.hovered() {
        ui.painter()
            .rect_filled(area, 6., if active { CHECKED } else { LINE });
    }
    let p = area.left_center();
    if active {
        ui.painter().add(Shape::line(
            vec![p + vec2(9., 0.), p + vec2(13., 4.), p + vec2(22., -5.)],
            Stroke::new(1.8, GOLD),
        ));
    }
    cell(
        ui,
        p.x + if area.width() < 195. { 27. } else { 35. },
        area.right() - 2.,
        p.y,
        label,
        if area.width() < 195. { 12. } else { 13. },
        if active { GOLD } else { SUB },
    );
    focus_outline(ui, &r, area);
    r.on_hover_cursor(CursorIcon::PointingHand)
}

fn filters(
    ui: &mut Ui,
    facets: &mut spotibee_core::Facets,
    page: &mut Page,
    returning: Option<Page>,
    height: f32,
) {
    let split = height > 26.;
    let narrow = ui.available_width() < 195.;
    let title_h = if narrow {
        30.
    } else if split {
        35.
    } else {
        20.
    };
    let (_, title) = ui.allocate_space(vec2(ui.available_width(), title_h));
    ui.painter().text(
        title.left_top() + vec2(7., if narrow { 11. } else { 9. }),
        Align2::LEFT_CENTER,
        "FILTRAR POR",
        semibold(11.),
        HINT,
    );
    for (target, active) in [
        (Page::Genres, !facets.genres.is_empty()),
        (
            Page::Year,
            facets.from_year.is_some() || facets.to_year.is_some(),
        ),
        (Page::Rating, facets.rating != Default::default()),
        (Page::Formats, !facets.formats.is_empty()),
    ] {
        let name = target.title();
        let state = if active {
            "Aplicado"
        } else if target == Page::Rating {
            "Todas"
        } else {
            "Todos"
        };
        let (area, entry) =
            ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click());
        entry.widget_info(|| {
            WidgetInfo::labeled(Role::Button, true, format!("{name} · {state}  ›"))
        });
        let entry = entry.on_hover_cursor(CursorIcon::PointingHand);
        if entry.hovered() {
            ui.painter().rect_filled(area, 5., LINE);
        }
        let y = area.center().y;
        label(
            ui,
            area.left() + 7.,
            y,
            name,
            if narrow { 12. } else { 13. },
            WHITE,
        );
        label(
            ui,
            area.right()
                - if narrow {
                    73.
                } else if split {
                    94.
                } else {
                    107.
                },
            y,
            state,
            12.,
            if active { GOLD } else { HINT },
        );
        chevron(ui, area.right_center() - vec2(11., 0.));
        focus_outline(ui, &entry, area);
        if returning == Some(target) {
            restore_focus(&entry);
        }
        if entry.clicked() {
            *page = target;
        }
    }
    let (area, mut favorite) =
        ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click());
    if favorite.clicked() {
        facets.favorites = !facets.favorites;
        favorite.mark_changed();
    }
    favorite.widget_info(|| {
        WidgetInfo::selected(Role::CheckBox, true, facets.favorites, "Somente favoritas")
    });
    label(
        ui,
        area.left() + 7.,
        area.center().y,
        "Somente favoritas",
        if narrow { 12. } else { 13. },
        WHITE,
    );
    let switch = Rect::from_center_size(
        area.right_center() - vec2(if narrow { 22. } else { 28. }, 0.),
        vec2(36., 20.),
    );
    ui.painter()
        .rect_filled(switch, 10., if facets.favorites { GOLD } else { SELECTED });
    ui.painter().circle_filled(
        switch.center() + vec2(if facets.favorites { 8. } else { -8. }, 0.),
        7.,
        if facets.favorites { INK } else { SUB },
    );
    focus_outline(ui, &favorite, area);
    if *facets != Default::default() && ui.button("Limpar filtros").clicked() {
        *facets = Default::default();
    }
}

fn chevron(ui: &Ui, p: Pos2) {
    ui.painter().add(Shape::line(
        vec![p - vec2(2., 4.), p + vec2(2., 0.), p + vec2(-2., 4.)],
        Stroke::new(1.6, HINT),
    ));
}

fn customize(ui: &mut Ui, page: &mut Page, previous: Option<Page>) {
    let (area, columns) = ui.allocate_exact_size(vec2(ui.available_width(), 30.), Sense::click());
    let columns = columns.on_hover_cursor(CursorIcon::PointingHand);
    let name = "Personalizar colunas";
    columns.widget_info(|| WidgetInfo::labeled(Role::Button, true, name));
    if columns.hovered() {
        ui.painter().rect_filled(area, 5., LINE);
    }
    focus_outline(ui, &columns, area);
    let narrow = area.width() < 195.;
    let left = area.left_center() + vec2(if narrow { 12. } else { 16. }, 0.);
    ui.painter().text(
        left + vec2(if narrow { 15. } else { 18. }, 0.),
        Align2::LEFT_CENTER,
        name,
        semibold(if narrow { 11.5 } else { 13. }),
        WHITE,
    );
    for dx in [-6., 0., 6.] {
        ui.painter().rect_stroke(
            Rect::from_center_size(left + vec2(dx, 0.), vec2(6., 14.)),
            1.,
            Stroke::new(1.2, SUB),
            StrokeKind::Inside,
        );
    }
    chevron(ui, area.right_center() - vec2(11., 0.));
    if previous == Some(Page::Columns) {
        restore_focus(&columns);
    }
    if columns.clicked() {
        *page = Page::Columns;
    }
}

impl App {
    pub(super) fn sort_header(
        &mut self,
        ui: &mut Ui,
        x: f32,
        screen: &str,
        layout: &columns::Layout,
    ) -> bool {
        let view = &self.catalog.view;
        let current = view.effective_order();
        let playlist = matches!(view.source, Collection::Playlist(_));
        let dated = playlist || matches!(view.source, Collection::Favorites);
        let search =
            view.source == Collection::Tracks && view.query.chars().any(char::is_alphanumeric);
        let mut selected = None;
        let area = rect(x, 135., 33., 28.);
        let button = hit(ui, area, "sort_selector").on_hover_text("Filtros e visualização");
        focus_outline(ui, &button, area);
        let p = area.center();
        for i in 0..3 {
            let start = p + vec2(-10., (i - 1) as f32 * 5.);
            ui.painter().line_segment(
                [start, start + vec2(19. - i as f32 * 5., 0.)],
                Stroke::new(
                    1.7,
                    if button.hovered() || view.order.is_some() {
                        GOLD
                    } else {
                        SUB
                    },
                ),
            );
        }
        let mut changed = None;
        let mut mode_changed = false;
        let page_id = button.id.with("page");
        let return_id = button.id.with("restore");
        if ui.data(|d| d.get_temp::<bool>(return_id)).unwrap_or(false) {
            // O egui mantém a camada modal até o fim do quadro seguinte.
            if ui.input(|i| i.pointer.any_click()) || Popup::is_any_open(ui.ctx()) {
                ui.data_mut(|d| d.remove::<bool>(return_id));
            } else if ui.memory(|m| m.top_modal_layer().is_none()) {
                ui.data_mut(|d| d.remove::<bool>(return_id));
                button.request_focus();
            } else {
                ui.ctx().request_repaint();
            }
        }
        let mut page = ui
            .data(|d| d.get_temp::<Page>(page_id))
            .unwrap_or(Page::Main);
        if button.clicked() {
            page = Page::Main;
        }
        let transition = page_id.with("transition");
        let previous = ui.data_mut(|d| d.remove_temp::<Page>(transition));
        let size = ui.ctx().content_rect().size();
        let bounds = menu_bounds(size, x);
        let split = bounds.width() > 304.;
        let narrow = bounds.width() == 392.;
        let width = bounds.width() - 20.;
        let max_height = bounds.height() - 20.;
        let shown = Popup::menu(&button)
            .at_position(bounds.min)
            .align(RectAlign::BOTTOM_START)
            .align_alternatives(&[])
            .frame(
                Frame::popup(ui.style())
                    .inner_margin(9.)
                    .stroke(Stroke::new(1., LINE)),
            )
            .width(width)
            .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| {
                ui.memory_mut(|m| m.set_modal_layer(ui.layer_id()));
                let mut facets = self.catalog.view.facets.clone();
                ui.set_width(width);
                ui.spacing_mut().item_spacing.y = 2.;
                let old = page;
                ui.horizontal(|ui| {
                    ui.set_height(27.);
                    if old == Page::Main {
                        let (_, r) = ui.allocate_space(vec2(24., 24.));
                        let p = r.center() + vec2(4., 0.);
                        ui.add_space(3.);
                        for d in [-1., 1.] {
                            let c = p + vec2(0., 4.5 * d);
                            ui.painter().line_segment(
                                [c - vec2(8., 0.), c + vec2(8., 0.)],
                                Stroke::new(1.6, GOLD),
                            );
                            ui.painter().circle(
                                c + vec2(3. * d, 0.),
                                2.5,
                                PANEL,
                                Stroke::new(1.6, GOLD),
                            );
                        }
                    }
                    if old != Page::Main {
                        let back = ui.button("Voltar");
                        if previous == Some(Page::Main) {
                            restore_focus(&back);
                        }
                        if back.clicked()
                            || ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape))
                        {
                            page = Page::Main;
                        }
                    }
                    ui.label(RichText::new(old.title()).font(semibold(16.)).color(WHITE));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let (_, r) = ui.allocate_space(Vec2::splat(26.));
                        let close = close_button(ui, r, "Fechar filtros");
                        if button.clicked() && !ui.input(|i| i.pointer.any_click()) {
                            close.request_focus();
                        }
                        if close.clicked() {
                            ui.close();
                        }
                    });
                });
                ui.separator();
                if old == Page::Main {
                    let bottom = ui.min_rect().top() + max_height;
                    let footer_y = bottom
                        - if narrow {
                            32.
                        } else if split {
                            36.
                        } else {
                            66.
                        };
                    let body = Rect::from_min_max(
                        ui.cursor().min + vec2(0., if narrow { 2. } else { 5. }),
                        pos2(ui.max_rect().right(), footer_y - 13.),
                    );
                    let footer =
                        Rect::from_min_max(pos2(body.left(), footer_y), pos2(body.right(), bottom));
                    ui.painter()
                        .hline(body.x_range(), footer_y - 7., Stroke::new(1., LINE));
                    ui.set_min_height(bottom - ui.cursor().top());
                    let mut ordering = |ui: &mut Ui| {
                        ui.spacing_mut().item_spacing.y = 0.;
                        ui.horizontal(|ui| {
                            ui.set_height(if narrow {
                                29.
                            } else if split {
                                39.
                            } else {
                                32.
                            });
                            ui.add_space(6.);
                            ui.spacing_mut().item_spacing.x = 4.;
                            ui.label(
                                RichText::new(if narrow { "ORDEM" } else { "ORDENAR POR" })
                                    .font(semibold(11.))
                                    .color(HINT),
                            );
                            if let Some(order) = current {
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    let caption = if order.descending {
                                        "Decrescente"
                                    } else {
                                        "Crescente"
                                    };
                                    let toggle = ui.add_sized(
                                        [ui.available_width().min(124.), 27.],
                                        Button::new(RichText::new(caption).size(12.))
                                            .fill(SEARCH)
                                            .corner_radius(6.),
                                    );
                                    let direction = if order.descending { 1. } else { -1. };
                                    let p = toggle.rect.left_center() + vec2(10., 0.);
                                    let stroke = Stroke::new(1.5, GOLD);
                                    ui.painter()
                                        .line_segment([p - vec2(0., 6.), p + vec2(0., 6.)], stroke);
                                    ui.painter().add(Shape::line(
                                        vec![
                                            p - vec2(5., direction),
                                            p + vec2(0., direction * 6.),
                                            p + vec2(5., -direction),
                                        ],
                                        stroke,
                                    ));
                                    if toggle.clicked() {
                                        selected = Some(Some(change(current, order.key)));
                                    }
                                });
                            }
                        });
                        let row = if narrow {
                            24.
                        } else if split {
                            28.
                        } else {
                            25.
                        };
                        let mut choices = |ui: &mut Ui| {
                            // Sete critérios da prancha, seguidos das opções adicionais da biblioteca.
                            if playlist
                                && option(ui, "Ordem personalizada", current.is_none(), row)
                                    .clicked()
                            {
                                selected = Some(None);
                            }
                            for key in [
                                SortKey::Title,
                                SortKey::Artist,
                                SortKey::Album,
                                SortKey::Added,
                                SortKey::Plays,
                                SortKey::Rating,
                                SortKey::Duration,
                                SortKey::Year,
                                SortKey::LastPlayed,
                                SortKey::Disc,
                            ]
                            .into_iter()
                            .chain(search.then_some(SortKey::Relevance))
                            {
                                let active = current.is_some_and(|o| o.key == key);
                                let ascending = active && current.is_some_and(|o| !o.descending);
                                let title = match key {
                                    SortKey::Added if !dated && !ascending && !narrow => {
                                        "Adicionadas recentemente"
                                    }
                                    SortKey::Plays if !ascending => "Mais reproduzidas",
                                    _ => name(key, dated),
                                };
                                if option(ui, title, active, row).clicked() {
                                    selected = Some(Some(change(current, key)));
                                }
                            }
                        };
                        ScrollArea::vertical()
                            .id_salt("order")
                            .max_height(row * 7.)
                            .auto_shrink([false, false])
                            .show(ui, &mut choices);
                    };
                    let mut content = ui.new_child(UiBuilder::new().max_rect(body));
                    content.shrink_clip_rect(body);
                    content.spacing_mut().item_spacing.y = 0.;
                    if split {
                        content.spacing_mut().item_spacing.x = 16.;
                        content.columns(2, |cols| {
                            ordering(&mut cols[0]);
                            ScrollArea::vertical()
                                .id_salt("facets")
                                .max_height(body.height() - 31.)
                                .show(&mut cols[1], |ui| {
                                    filters(
                                        ui,
                                        &mut facets,
                                        &mut page,
                                        previous,
                                        if narrow { 27. } else { 32. },
                                    );
                                });
                            cols[1].add_space(4.);
                            customize(&mut cols[1], &mut page, previous);
                        });
                        ui.painter()
                            .vline(body.center().x, body.y_range(), Stroke::new(1., LINE));
                    } else {
                        ordering(&mut content);
                        content.add_space(6.);
                        content.separator();
                        content.add_space(8.);
                        ScrollArea::vertical()
                            .id_salt("facets")
                            .max_height(content.available_height())
                            .show(&mut content, |ui| {
                                filters(ui, &mut facets, &mut page, previous, 26.);
                            });
                    }
                    let mut footer = ui.new_child(UiBuilder::new().max_rect(footer));
                    footer.spacing_mut().item_spacing.y = 6.;
                    mode_changed = self.panels.table(screen).modes(&mut footer);
                    if !split {
                        customize(&mut footer, &mut page, previous);
                    }
                } else {
                    ScrollArea::vertical()
                        .id_salt(old as u8)
                        .max_height(max_height - 85.)
                        .show(ui, |ui| {
                            if old == Page::Columns {
                                self.panels.table(screen).edit(ui, dated);
                            } else {
                                facet_editor(ui, &mut self.catalog, &mut facets, old);
                            }
                        });
                    if ui.button("Concluir").clicked() {
                        page = Page::Main;
                    }
                }
                if page != old {
                    ui.data_mut(|d| d.insert_temp(transition, old));
                }
                if page != old && matches!(page, Page::Formats | Page::Genres) {
                    self.catalog.load_options(page == Page::Formats, 0);
                }
                if facets != self.catalog.view.facets {
                    changed = Some(facets);
                }
                if selected.is_some() || mode_changed {
                    ui.close();
                }
            });
        if ui
            .data(|d| d.get_temp::<Page>(page_id))
            .unwrap_or(Page::Main)
            != page
        {
            ui.data_mut(|d| d.insert_temp(page_id, page));
            ui.ctx().request_repaint();
        }
        if shown.is_some_and(|popup| popup.response.should_close())
            && !ui.input(|i| i.pointer.any_click())
        {
            ui.data_mut(|d| d.insert_temp(return_id, true));
            ui.ctx().request_repaint();
        }
        let facets_changed = changed.is_some();
        if let Some(facets) = changed {
            self.catalog.view.facets = facets;
            self.catalog.refresh(Duration::from_millis(100));
        }
        if mode_changed {
            let next = self.panels.table(screen).layout(
                x,
                layout.title_end - x + layout.cells.iter().map(|c| c.2).sum::<f32>(),
                dated,
            );
            let first = (self.catalog.view.scroll / layout.height).floor() as usize * layout.across;
            self.catalog.view.scroll = (first / next.across) as f32 * next.height;
            self.catalog.reset_scroll = true;
        }
        if facets_changed || mode_changed {
            return true;
        }

        if let Some(order) = current
            && order.key != SortKey::Title
            && !layout
                .cells
                .iter()
                .any(|(f, ..)| f.sort() == Some(order.key))
        {
            let dy = if order.descending { 3. } else { -3. };
            let center = pos2(x + 115., 149.);
            ui.painter().add(Shape::convex_polygon(
                vec![
                    center + vec2(-4., -dy),
                    center + vec2(4., -dy),
                    center + vec2(0., dy),
                ],
                GOLD,
                Stroke::NONE,
            ));
            cell(
                ui,
                x + 125.,
                layout.title_end - 4.,
                149.,
                name(order.key, dated),
                11.,
                GOLD,
            );
        }
        let mut header = |start, title, key| {
            if column(ui, start, title, key, current) {
                selected = Some(Some(change(current, key)));
            }
        };
        header(x + 44., "TÍTULO", SortKey::Title);
        for &(field, start, width) in layout.cells.iter().filter(|_| !layout.grid) {
            let mut clip = ui.new_child(UiBuilder::new().max_rect(rect(start, 135., width, 28.)));
            clip.set_clip_rect(clip.max_rect().intersect(ui.clip_rect()));
            if let Some(key) = field.sort() {
                let title = if key == SortKey::Duration {
                    String::new()
                } else {
                    field.label().to_uppercase()
                };
                if column(&clip, start + 3., &title, key, current) {
                    selected = Some(Some(change(current, key)));
                }
            } else {
                label(
                    &clip,
                    start + 3.,
                    149.,
                    &field.label().to_uppercase(),
                    11.,
                    MUTED,
                );
            }
        }
        if let Some(order) = selected {
            self.catalog.sort(order);
            return true;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filtros_preservam_a_area_do_transporte() {
        for (width, height, expected) in [
            (480., 480., rect(80., 8., 392., 308.)),
            (900., 640., rect(90., 174., 532., 358.)),
            (1280., 800., rect(222., 174., 304., 518.)),
        ] {
            let anchor = if width == 1280. { 228. } else { 96. };
            assert_eq!(menu_bounds(vec2(width, height), anchor), expected);
        }
        for w in [480., 599., 680., 768., 899., 900., 1279., 1280.] {
            for h in [480., 520., 640., 800., 1336.] {
                let b = menu_bounds(vec2(w, h), 220.);
                assert!(b.left() >= 8. && b.right() <= w - 8.);
                assert!(b.top() >= 8. && b.bottom() <= h - transport::height(w) - 8.);
            }
        }
    }

    #[test]
    fn cabecalho_inverte_o_criterio_ativo_sem_trocar_a_coluna() {
        let ctx = Context::default();
        let mut current = None;
        let mut frame = |events| {
            ctx.run_ui(
                RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    if column(ui, 44., "TÍTULO", SortKey::Title, current) {
                        current = Some(change(current, SortKey::Title));
                    }
                },
            )
            .drop_without_applying_deltas();
            current
        };
        frame(vec![]);
        for descending in [false, true, false] {
            let pos = pos2(60., 149.);
            let event = |pressed| Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            };
            frame(vec![Event::PointerMoved(pos), event(true)]);
            assert_eq!(
                frame(vec![event(false)]),
                Some(TrackOrder {
                    key: SortKey::Title,
                    descending
                })
            );
        }
    }
}
