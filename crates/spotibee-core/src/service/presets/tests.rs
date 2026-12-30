use super::*;
use crate::AudioClient::*;

#[test]
fn presets_isolam_selecoes_e_rejeitam_edicao_obsoleta() -> Result<()> {
    let lib = LibraryService::open_in_memory(PathBuf::new())?;
    let curve = EqCurve::new(-4., [0.; 10])?.band(62, 3.)?.band(16000, 1.)?;
    let a = lib.create_preset("  Fone   de casa ", curve)?;
    for name in [
        "",
        "PlaNO",
        "Fone de Casa",
        "inválido\t",
        "á".repeat(81).as_str(),
    ] {
        assert!(lib.create_preset(name, curve).is_err());
    }
    let b = lib.duplicate_preset(a.key, "Viagem")?;
    assert_ne!(a.key, b.key);
    lib.configure_eq(Cli, EqAction::Select(a.key))?;
    lib.configure_eq(Desktop, EqAction::Select(a.key))?;
    lib.configure_eq(Desktop, EqAction::Enabled(false))?;
    let newer = lib.rename_preset(a.key, "Áudio")?;
    assert_eq!(lib.eq_preference(Cli)?.preset, Some(newer.clone()));
    assert!(lib.delete_preset(a.key).is_err());
    let changed = curve.band(250, -2.)?;
    lib.configure_eq(Cli, EqAction::Adjust(changed))?;
    assert_eq!(lib.preset(newer.key)?.curve, curve);
    let saved = lib.save_preset(Cli, newer.key)?;
    assert!(lib.save_preset(Desktop, newer.key).is_err());
    assert_eq!(lib.eq_preference(Cli)?.preset, Some(saved.clone()));
    let desktop = lib.eq_preference(Desktop)?;
    assert!(desktop.detached && !desktop.settings.enabled);
    assert_eq!(desktop.settings.curve, curve);
    lib.delete_preset(saved.key)?;
    let c = lib.eq_preference(Cli)?;
    assert!(c.preset.is_none() && c.detached);
    assert_eq!(c.settings.curve, changed);
    lib.configure_eq(Cli, EqAction::Flat)?;
    assert_eq!(lib.eq_preference(Cli)?.settings.curve, EqCurve::default());
    assert_eq!(lib.preset(b.key)?.curve, curve);
    assert_eq!(lib.presets(0)?.items.len(), 1);
    Ok(())
}

#[test]
fn presets_rejeitam_formato_futuro_e_preservam_gravacao_anterior() -> Result<()> {
    let lib = LibraryService::open_in_memory(PathBuf::new())?;
    let p = lib.create_preset("Primeiro", EqCurve::default())?;
    lib.create_preset("Segundo", EqCurve::default())?;
    let db = lib.db.conn();
    lib.configure_eq(Cli, EqAction::Select(p.key))?;
    db.execute_batch("CREATE TRIGGER falha BEFORE UPDATE ON eq_preferences BEGIN SELECT RAISE(ABORT,'disco cheio'); END;")?;
    assert!(lib.rename_preset(p.key, "Novo").is_err());
    assert_eq!(lib.preset(p.key)?, p);
    db.execute_batch("DROP TRIGGER falha; UPDATE eq_presets SET format=2 WHERE id=1; UPDATE eq_preferences SET format=2;")?;
    assert!(lib.configure_eq(Cli, EqAction::Flat).is_err());
    assert!(lib.eq_preference(Cli).is_err());
    assert!(lib.delete_preset(p.key).is_err());
    let list = lib.presets(0)?;
    assert_eq!(list.items.len(), 1);
    assert_eq!(list.invalid, 1);
    db.execute_batch("UPDATE eq_presets SET format=1,curve='1 2 3 NaN' WHERE id=1;")?;
    assert!(lib.configure_eq(Desktop, EqAction::Select(p.key)).is_err());
    assert_eq!(lib.eq_preference(Desktop)?.settings, EqSettings::default());
    Ok(())
}
