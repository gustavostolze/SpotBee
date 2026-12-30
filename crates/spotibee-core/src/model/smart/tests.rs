use super::*;

fn parse(rule: &str) -> Result<SmartRule> {
    SmartRule::parse(&format!(r#"{{"version":1,"rule":{rule}}}"#))
}

#[test]
fn limites_da_regra() -> Result<()> {
    let group = |n| format!(r#"{{"all":[{}]}}"#, vec![r#""available""#; n].join(","));
    parse(&group(64))?;
    assert!(parse(&group(65)).is_err());
    assert!(parse(&group(0)).is_err());
    let mut deep = group(1);
    for _ in 1..5 {
        deep = format!(r#"{{"any":[{deep}]}}"#);
    }
    parse(&deep)?;
    assert!(parse(&format!(r#"{{"not":{deep}}}"#)).is_err());
    let value = |n| {
        format!(
            r#"{{"text":["artist",{{"contains":"{}"}}]}}"#,
            "á".repeat(n)
        )
    };
    parse(&value(256))?;
    assert!(parse(&value(257)).is_err());
    let mut s = String::from(r#"{"version":1,"rule":"available"}"#);
    s.push_str(&" ".repeat(65536 - s.len()));
    SmartRule::parse(&s)?;
    s.push(' ');
    assert!(SmartRule::parse(&s).is_err());
    Ok(())
}

#[test]
fn regras_futuras_ou_incoerentes_sao_recusadas() {
    for doc in [
        r#"{"version":2,"rule":"available"}"#,
        r#"{"version":1,"rule":"available","limit":0}"#,
        r#"{"version":1,"rule":"available","sql":"1=1"}"#,
        r#"{"version":1,"rule":"available","never_first":true}"#,
    ] {
        assert!(SmartRule::parse(doc).is_err());
    }
    for condition in [
        r#"{"text":["path",{"contains":"abc"}]}"#,
        r#"{"number":["bpm",{"between":[165,130]}]}"#,
        r#"{"number":["rating",{"eq":5.1}]}"#,
        r#"{"time":["added",{"last_days":0}]}"#,
        r#"{"playlist":5}"#,
    ] {
        assert!(parse(condition).is_err());
    }
}

#[test]
fn regras_expressam_grupos_e_campos_literais() -> Result<()> {
    let doc = r#"{"version":1,"rule":{"all":[{"favorite":true},{"text":["genre",{"eq":"Rock"}]},{"any":["never_played",{"time":["last_played",{"older_days":90}]}]}]},"order":"last_played","never_first":true,"limit":50}"#;
    let rule = SmartRule::parse(doc)?;
    assert_eq!(SmartRule::parse(&rule.document()?)?, rule);
    parse(r#"{"not":{"text":["title",{"contains":"Ás%_'"}]}}"#)?;
    parse(r#"{"any":["unrated",{"number":["rating",{"eq":0}]}]}"#)?;
    parse(r#"{"number":["rating",{"ge":4.5}]}"#)?;
    parse(r#"{"text":["initial_key","absent"]}"#)?;
    assert_eq!(parse_bpm(" 142.5 "), Some(142.5));
    for text in [
        "", "140 bpm", "1e4", "-1", "0", "1,5", "3.", "NaN", "inf", "-0.0", "1.0.1",
    ] {
        assert_eq!(parse_bpm(text), None);
    }
    Ok(())
}
