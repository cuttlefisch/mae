use super::*;
use crate::Failure;

/// A profile written as an operator would, in TOML.
pub(crate) const CONFIG: &str = r#"
default_profile = "handout"

[sandbox]
read_only = ["/usr", "/srv/export"]

[profiles.handout]
template = { path = "/srv/export/template.latex", sha256 = "aa" }
style = { path = "/srv/export/house-style.sty", sha256 = "bb" }
fonts = { dir = "/srv/export/fonts", manifest_sha256 = "cc" }
size = "11pt"
geometry = "a4paper,margin=2cm"

[profiles.handout.furniture]
header_left = "{code} · rev. {revision}"
header_right = "{classification}"
footer_left = { uncontrolled = "Uncontrolled copy. In force: {in_force_at}" }
draft_mark = { en = "DRAFT", es = "BORRADOR" }

[profiles.sheet]
template = { path = "/srv/export/template.latex", sha256 = "aa" }
style = { path = "/srv/export/house-style.sty", sha256 = "bb" }
fonts = { dir = "/srv/export/fonts", manifest_sha256 = "cc" }
size = "10pt"
geometry = "a4paper,margin=1.5cm"
max_overfull_pt = 1.5
"#;

pub(crate) fn config() -> ExportConfig {
    toml::from_str(CONFIG).expect("the example config parses")
}

pub(crate) fn doc() -> Document {
    Document {
        title: "Backup procedure".into(),
        fields: [
            ("code", "PR-7"),
            ("revision", "3"),
            ("classification", "Internal"),
            ("in_force_at", "https://x/d/PR-7"),
        ]
        .into_iter()
        .map(|(k, v)| (k.into(), v.into()))
        .collect(),
        copy: CopyKind::Uncontrolled,
        language: "en".into(),
        epoch: 1_765_670_400,
        profile: None,
    }
}

fn config_message(r: Result<&Profile, Failure>) -> String {
    match r {
        Err(Failure::Config { message }) => message,
        other => panic!("expected a config failure, got {other:?}"),
    }
}

#[test]
fn the_requested_profile_or_the_default_and_an_unknown_one_is_refused() {
    let c = config();
    assert_eq!(c.profile_for(&doc()).unwrap().size, "11pt");
    let sheet = Document {
        profile: Some("sheet".into()),
        ..doc()
    };
    assert_eq!(c.profile_for(&sheet).unwrap().max_overfull_pt, 1.5);
    assert_eq!(c.profile_for(&doc()).unwrap().max_overfull_pt, 3.0);
    let unknown = Document {
        profile: Some("toString".into()),
        ..doc()
    };
    assert!(config_message(c.profile_for(&unknown)).contains("toString"));
}

#[test]
fn an_unknown_key_in_the_config_is_refused_not_ignored() {
    let typo = CONFIG.replace("size = \"10pt\"", "size = \"10pt\"\nmax_overful_pt = 9");
    assert!(toml::from_str::<ExportConfig>(&typo).is_err());
}

#[test]
fn a_size_or_geometry_that_would_be_latex_is_refused() {
    for (size, geometry) in [
        ("11pt}\\input{x", "a4paper"),
        ("11pt", "a4paper]{geometry}\\input{x}%"),
        ("111pt", "a4paper"),
        ("pt", "a4paper"),
        ("11pt", ""),
        ("11pt", "a4paper,,margin=2cm"),
        ("11pt", "margin=2"),
        ("11pt", "margin=cm"),
        ("11pt", "Margin=2cm"),
    ] {
        let mut c = config();
        let p = c.profiles.get_mut("handout").unwrap();
        p.size = size.into();
        p.geometry = geometry.into();
        let m = config_message(c.profile_for(&doc()));
        assert!(m.contains("handout"), "{size} {geometry}: {m}");
    }
    for geometry in [
        "a4paper",
        "a4paper,margin=2cm",
        "top=1.5cm,bottom=20mm,landscape",
    ] {
        assert!(is_geometry(geometry), "{geometry}");
    }
}

#[test]
fn a_fonts_dir_or_style_that_latex_would_read_otherwise_is_refused() {
    for dir in ["/a}{b", "fonts", "/a b", "/"] {
        let mut c = config();
        c.profiles.get_mut("handout").unwrap().fonts.dir = dir.into();
        assert!(
            config_message(c.profile_for(&doc())).contains("fonts"),
            "{dir}"
        );
    }
    assert_eq!(
        style_package(std::path::Path::new("/x/house-style.sty")).unwrap(),
        "house-style"
    );
    for p in [
        "/x/a b.sty",
        "/x/a.tex",
        "x/a.sty",
        "/x/{a}.sty",
        "/x/.sty",
        "/x/a_b.sty",
    ] {
        assert!(style_package(std::path::Path::new(p)).is_err(), "{p}");
    }
}

#[test]
fn a_negative_or_non_finite_overfull_limit_is_refused() {
    for v in [-1.0, f64::NAN, f64::INFINITY] {
        let mut c = config();
        c.profiles.get_mut("handout").unwrap().max_overfull_pt = v;
        assert!(c.profile_for(&doc()).is_err(), "{v}");
    }
}

#[test]
fn furniture_fills_fields_and_a_missing_one_is_empty_never_invented() {
    let d = doc();
    assert_eq!(fill("{code} · rev. {revision}", &d), "PR-7 · rev. 3");
    let no_fields = Document {
        fields: Default::default(),
        ..doc()
    };
    assert_eq!(
        fill("{code}/{none}/{title}", &no_fields),
        "//Backup procedure"
    );
    assert_eq!(fill("{constructor}", &d), "");
    assert_eq!(fill("{not a field} {", &d), "{not a field} {");
    assert_eq!(fill("{{code}}", &d), "{PR-7}");
}

#[test]
fn only_languages_with_configured_hyphenation_are_accepted() {
    assert_eq!(babel_language("es"), Some("spanish"));
    assert_eq!(babel_language("en"), Some("english"));
    assert_eq!(babel_language("xx"), None);
    assert_eq!(babel_language("ES"), None);
}

#[test]
fn the_default_limits_are_the_daemons_largest_body() {
    // A revision the daemon serves (its body cap is 10 MiB) can be printed.
    assert_eq!(Limits::default().max_html_bytes, 10 * 1024 * 1024);
}

#[test]
fn the_engine_is_tex_by_default_and_any_other_is_refused_not_substituted() {
    assert_eq!(config().profiles["handout"].engine, Engine::Tex);
    let named = CONFIG.replace("size = \"10pt\"", "size = \"10pt\"\nengine = \"tex\"");
    let named: ExportConfig = toml::from_str(&named).unwrap();
    assert_eq!(named.profiles["sheet"].engine, Engine::Tex);
    for other in ["typst", "TeX", ""] {
        let c = CONFIG.replace(
            "size = \"10pt\"",
            &format!("size = \"10pt\"\nengine = {other:?}"),
        );
        assert!(toml::from_str::<ExportConfig>(&c).is_err(), "{other:?}");
    }
}
