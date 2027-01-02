use super::*;
use crate::smart::{Editor, PAGE_SIZE, Task};
use spotibee_core::{SmartRule, model::smart::*};

fn choose<T: Copy + PartialEq>(ui: &mut Ui, id: &str, value: &mut T, items: &[(T, &str)]) {
    let label = items
        .iter()
        .find(|(v, _)| v == value)
        .map_or("Escolha", |(_, name)| *name);
    ComboBox::from_id_salt(id)
        .selected_text(label)
        .show_ui(ui, |ui| {
            for &(item, name) in items {
                ui.selectable_value(value, item, name);
            }
        });
}

fn condition(ui: &mut Ui, rule: &mut Rule, depth: usize) {
    let title = match rule {
        Rule::All(_) => "Todas · E",
        Rule::Any(_) => "Alguma · OU",
        Rule::Not(_) => "Negar · NÃO",
        Rule::Available => "Disponível",
        Rule::Favorite(true) => "Favorita",
        Rule::Favorite(false) => "Não favorita",
        Rule::Unrated => "Sem avaliação",
        Rule::NeverPlayed => "Nunca tocada",
        Rule::Text(..) => "Texto",
        Rule::Number(..) => "Número",
        Rule::Time(..) => "Data",
    };
    ComboBox::from_id_salt("condicao")
        .selected_text(title)
        .show_ui(ui, |ui| {
            for (label, next) in [
                ("Disponível", Rule::Available),
                ("Favorita", Rule::Favorite(true)),
                ("Não favorita", Rule::Favorite(false)),
                ("Sem avaliação", Rule::Unrated),
                ("Nunca tocada", Rule::NeverPlayed),
                (
                    "Texto",
                    Rule::Text(TextField::Genre, TextOp::Eq(String::new())),
                ),
                (
                    "Número",
                    Rule::Number(NumberField::Rating, NumberOp::Ge(4.)),
                ),
                (
                    "Data",
                    Rule::Time(TimeField::LastPlayed, TimeOp::OlderDays(60)),
                ),
                ("Todas · E", Rule::All(vec![Rule::Available])),
                ("Alguma · OU", Rule::Any(vec![Rule::Available])),
                ("Negar · NÃO", Rule::Not(Box::new(Rule::Available))),
            ] {
                if depth >= 5 && matches!(next, Rule::All(_) | Rule::Any(_) | Rule::Not(_)) {
                    continue;
                }
                if ui.selectable_label(title == label, label).clicked() && title != label {
                    *rule = match (&mut *rule, next) {
                        (Rule::All(children), Rule::Any(_)) => Rule::Any(std::mem::take(children)),
                        (Rule::Any(children), Rule::All(_)) => Rule::All(std::mem::take(children)),
                        (_, next) => next,
                    };
                }
            }
        });
    match rule {
        Rule::All(items) | Rule::Any(items) => {
            let mut remove = None;
            let multiple = items.len() > 1;
            for (index, item) in items.iter_mut().enumerate() {
                ui.indent(index, |ui| {
                    condition(ui, item, depth + 1);
                    if multiple && ui.small_button("Remover condição").clicked() {
                        remove = Some(index);
                    }
                });
            }
            if let Some(i) = remove {
                items.remove(i);
            }
            if items.len() < 64 && ui.button("+ Condição").clicked() {
                items.push(Rule::Available);
            }
        }
        Rule::Not(inner) => {
            ui.indent("não", |ui| condition(ui, inner, depth + 1));
        }
        Rule::Text(field, op) => {
            use TextField::*;
            choose(
                ui,
                "texto",
                field,
                &[
                    (Genre, "Gênero"),
                    (Title, "Título"),
                    (Artist, "Artista"),
                    (AlbumArtist, "Artista do álbum"),
                    (Album, "Álbum"),
                    (Comment, "Comentário"),
                    (Mood, "Humor"),
                    (Label, "Selo"),
                    (Grouping, "Grupo"),
                    (Isrc, "ISRC"),
                    (InitialKey, "Tom"),
                ],
            );
            let mut mode = match op {
                TextOp::Eq(_) => 0,
                TextOp::Contains(_) => 1,
                TextOp::StartsWith(_) => 2,
                TextOp::Present => 3,
                TextOp::Absent => 4,
            };
            let previous = mode;
            choose(
                ui,
                "comparar",
                &mut mode,
                &[
                    (0, "Igual a"),
                    (1, "Contém"),
                    (2, "Começa com"),
                    (3, "Preenchido"),
                    (4, "Ausente"),
                ],
            );
            if mode != previous {
                let value = match op {
                    TextOp::Eq(s) | TextOp::Contains(s) | TextOp::StartsWith(s) => {
                        std::mem::take(s)
                    }
                    _ => String::new(),
                };
                *op = match mode {
                    0 => TextOp::Eq(value),
                    1 => TextOp::Contains(value),
                    2 => TextOp::StartsWith(value),
                    3 => TextOp::Present,
                    _ => TextOp::Absent,
                };
            }
            if let TextOp::Eq(s) | TextOp::Contains(s) | TextOp::StartsWith(s) = op {
                ui.text_edit_singleline(s)
                    .accessible_name("Texto da condição");
            }
        }
        Rule::Number(field, op) => {
            use NumberField::*;
            use NumberOp::*;
            choose(
                ui,
                "numero",
                field,
                &[
                    (Rating, "Avaliação em estrelas"),
                    (Year, "Ano"),
                    (DurationMs, "Duração em ms"),
                    (Plays, "Reproduções"),
                    (Bpm, "BPM"),
                ],
            );
            let (mut mode, mut value, mut end) = match *op {
                Eq(n) => (0, n, n),
                Lt(n) => (1, n, n),
                Le(n) => (2, n, n),
                Gt(n) => (3, n, n),
                Ge(n) => (4, n, n),
                Between(a, b) => (5, a, b),
            };
            choose(
                ui,
                "comparar",
                &mut mode,
                &[
                    (0, "Igual"),
                    (1, "Menor"),
                    (2, "No máximo"),
                    (3, "Maior"),
                    (4, "No mínimo"),
                    (5, "Entre"),
                ],
            );
            ui.add(DragValue::new(&mut value).speed(0.5));
            if mode == 5 {
                ui.add(DragValue::new(&mut end).speed(0.5));
            }
            *op = match mode {
                0 => Eq(value),
                1 => Lt(value),
                2 => Le(value),
                3 => Gt(value),
                4 => Ge(value),
                _ => Between(value, end),
            };
        }
        Rule::Time(field, op) => {
            use TimeOp::*;
            choose(
                ui,
                "data",
                field,
                &[
                    (TimeField::Added, "Inclusão"),
                    (TimeField::LastPlayed, "Última reprodução"),
                ],
            );
            let (mut mode, mut n) = match *op {
                Before(n) => (0, n),
                Since(n) => (1, n),
                LastDays(n) => (2, i64::from(n)),
                OlderDays(n) => (3, i64::from(n)),
            };
            choose(
                ui,
                "tempo",
                &mut mode,
                &[
                    (0, "Antes de (Unix, s)"),
                    (1, "Desde (Unix, s)"),
                    (2, "Últimos dias"),
                    (3, "Há mais de (dias)"),
                ],
            );
            ui.add(DragValue::new(&mut n));
            let days = n.clamp(1, i64::from(u32::MAX)) as u32;
            *op = match mode {
                0 => Before(n),
                1 => Since(n),
                2 => LastDays(days),
                _ => OlderDays(days),
            };
        }
        _ => {}
    }
}

impl App {
    pub(super) fn smart_dialog(&mut self, ctx: &Context) {
        let Some(editor) = &mut self.catalog.smart else {
            return;
        };
        let mut task = None;
        let busy = self.catalog.smart_busy;
        let response = Modal::new(Id::unique("smart_editor")).show(ctx, |ui| {
            ui.set_width(410.);
            ui.heading("Playlist inteligente");
            ui.label("A lista muda com a biblioteca. A fila já capturada permanece.");
            if let Some(msg) = &editor.error {
                ui.colored_label(Color32::LIGHT_RED, msg);
            }
            ui.add_enabled_ui(!busy, |ui| {
                ScrollArea::vertical()
                    .max_height((ctx.content_rect().height() - 182.).min(530.))
                    .show(ui, |ui| {
                        task = edit(ui, editor);
                    });
                if ui.button("Fechar").clicked() {
                    ui.close();
                }
            });
        });
        if !busy && response.should_close() {
            self.catalog.smart = None;
        } else if let Some(task) = task {
            self.catalog.smart_task(task);
        }
    }
}

fn edit(ui: &mut Ui, editor: &mut Editor) -> Option<Task> {
    let mut task = None;
    let mut offset = None;
    ui.add(TextEdit::singleline(&mut editor.name).hint_text("Nome da playlist ou da cópia"))
        .accessible_name("Nome");
    let draft = &mut editor.draft;
    condition(ui, &mut draft.rule, 0);
    ui.separator();
    use spotibee_core::model::smart::Order::*;
    choose(
        ui,
        "ordem",
        &mut draft.order,
        &[
            (Title, "Título"),
            (Artist, "Artista"),
            (Album, "Álbum"),
            (Year, "Ano"),
            (DurationMs, "Duração"),
            (Rating, "Avaliação"),
            (Plays, "Reproduções"),
            (LastPlayed, "Última reprodução"),
            (Added, "Inclusão"),
        ],
    );
    ui.checkbox(&mut draft.descending, "Decrescente");
    if draft.order == LastPlayed {
        ui.checkbox(&mut draft.never_first, "Nunca tocadas primeiro");
    } else {
        draft.never_first = false;
    }
    let mut limited = draft.limit.is_some();
    if ui.checkbox(&mut limited, "Limitar quantidade").changed() {
        draft.limit = limited.then_some(100);
    }
    if let Some(n) = &mut draft.limit {
        ui.add(DragValue::new(n).range(1..=u32::MAX));
    }
    if editor
        .preview
        .as_ref()
        .is_some_and(|p| p.rule.definition() != draft)
    {
        editor.preview = None;
    }
    let refresh = ui.button("Ver prévia").clicked();
    if let Some(preview) = &editor.preview {
        let count = preview.view.total;
        ui.label(format!("{count} faixas"));
        for name in &preview.names {
            ui.label(name);
        }
        if preview.start > 0 && ui.button("Anterior").clicked() {
            offset = Some(preview.start.saturating_sub(PAGE_SIZE));
        }
        if preview.start + PAGE_SIZE < count && ui.button("Próxima").clicked() {
            offset = Some(preview.start + PAGE_SIZE);
        }
    }
    if let Some(offset) = offset
        && let Some(preview) = editor.preview.take()
    {
        task = Some(Task::Page(preview, offset));
    }
    let save = ui
        .button(if editor.key.is_some() {
            "Salvar regra"
        } else {
            "Criar playlist"
        })
        .clicked();
    if save || refresh {
        match SmartRule::from_definition(draft) {
            Ok(rule) => {
                task = Some(if refresh {
                    Task::Preview(rule)
                } else {
                    Task::Save(editor.key, editor.name.clone(), rule)
                })
            }
            Err(e) => editor.error = Some(e.to_string()),
        }
    }
    if let Some(key) = editor.key {
        ui.separator();
        ui.label("As ações abaixo usam a versão salva.");
        if ui.button("Criar cópia comum").clicked() {
            task = Some(Task::Freeze(key, editor.name.clone()));
        }
        if ui.button("Duplicar").clicked() {
            task = Some(Task::Duplicate(key, editor.name.clone()));
        }
        if ui.button("Renomear").clicked() {
            task = Some(Task::Rename(key, editor.name.clone()));
        }
        if ui.button("Excluir…").clicked() {
            editor.confirm = true;
        }
        if editor.confirm {
            if ui.button("Confirmar exclusão").clicked() {
                task = Some(Task::Delete(key));
            }
            if ui.button("Cancelar").clicked() {
                editor.confirm = false;
            }
        }
    }
    task
}
