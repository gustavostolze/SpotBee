use spotibee_core::{
    LibraryService, Result, SmartEvaluation, SmartKey, SmartPlaylist, SmartRule, SpotibeeError,
    model::smart::{Definition, Order, Rule},
};
use std::time::{SystemTime, UNIX_EPOCH};

pub enum Task {
    Open(i64),
    Preview(SmartRule),
    Page(Box<Preview>, usize),
    Save(Option<SmartKey>, String, SmartRule),
    Freeze(SmartKey, String),
    Duplicate(SmartKey, String),
    Rename(SmartKey, String),
    Delete(SmartKey),
}

pub enum Update {
    Loaded(SmartPlaylist),
    Preview(Box<Preview>),
    Saved(Option<i64>),
}

impl Task {
    pub fn run(self, lib: &LibraryService) -> Result<Update> {
        Ok(match self {
            Self::Open(id) => Update::Loaded(lib.smart_playlist(id)?),
            Self::Preview(rule) => {
                let view = lib.evaluate_smart(&rule, now())?;
                let mut preview = Box::new(Preview {
                    rule,
                    view,
                    start: 0,
                    names: Vec::new(),
                });
                preview.load(lib, 0)?;
                Update::Preview(preview)
            }
            Self::Page(mut preview, offset) => {
                preview.load(lib, offset)?;
                Update::Preview(preview)
            }
            Self::Save(key, name, rule) => {
                let list = if let Some(key) = key {
                    lib.edit_smart(key, &rule)?
                } else {
                    lib.create_smart(&name, None, &rule)?
                };
                Update::Saved(Some(list.key.id))
            }
            Self::Freeze(key, name) => Update::Saved(Some(lib.freeze_smart(key, &name)?)),
            Self::Duplicate(key, name) => {
                Update::Saved(Some(lib.duplicate_smart(key, &name)?.key.id))
            }
            Self::Rename(key, name) => Update::Saved(Some(lib.rename_smart(key, &name)?.key.id)),
            Self::Delete(key) => {
                lib.delete_smart(key)?;
                Update::Saved(None)
            }
        })
    }
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

pub const PAGE_SIZE: usize = 16;

pub struct Preview {
    pub rule: SmartRule,
    pub view: SmartEvaluation,
    pub start: usize,
    pub names: Vec<String>,
}

impl Preview {
    fn load(&mut self, lib: &LibraryService, offset: usize) -> Result<()> {
        if self.view.expired(now()) {
            return Err(SpotibeeError::InvalidInput(
                "Prévia expirada. Selecione Ver prévia novamente.".into(),
            ));
        }
        let (_, rows) = lib.smart_page(&self.view, "", None, PAGE_SIZE, offset)?;
        self.names = rows.into_iter().map(|r| r.track.title).collect();
        self.start = offset;
        Ok(())
    }
}

pub struct Editor {
    pub key: Option<SmartKey>,
    pub name: String,
    pub draft: Definition,
    pub preview: Option<Box<Preview>>,
    pub error: Option<String>,
    pub confirm: bool,
}

impl Default for Editor {
    fn default() -> Self {
        Self {
            key: None,
            name: String::new(),
            draft: Definition {
                version: 1,
                rule: Rule::NeverPlayed,
                order: Order::Title,
                descending: false,
                never_first: false,
                limit: None,
            },
            preview: None,
            error: None,
            confirm: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn previa_nao_troca_captura_ao_mudar_pagina() -> Result<()> {
        let lib = LibraryService::open_in_memory(Default::default())?;
        let rule = SmartRule::from_definition(&Editor::default().draft)?;
        let Update::Preview(preview) = Task::Preview(rule.clone()).run(&lib)? else {
            panic!("prévia esperada");
        };
        lib.evaluate_smart(&rule, now())?;
        assert!(Task::Page(preview, PAGE_SIZE).run(&lib).is_err());
        Ok(())
    }
}
