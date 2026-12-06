//! The snapshot: what verdicts are decided over (ADR-123 D2).
//!
//! A snapshot is a set of typed objects. An attribute that is absent from an
//! object is **unknown**; one set to `null` is **known absent**. Neither is
//! false or empty. A kind's set of objects is **open** (more may exist)
//! unless the snapshot claims it closed, with a basis.
//!
//! Loading validates everything the kernel relies on, so the kernel can
//! index without checking: ids are unique, every kind and attribute is
//! declared, every value has its declared type, and every edge's ends exist
//! and have the declared kinds.

use std::collections::BTreeMap;
use std::fmt;

use serde_json::Value as Json;
use unicode_normalization::UnicodeNormalization;

/// The format tag a snapshot must carry.
pub const SNAPSHOT_FORMAT: &str = "maeverify/1";

/// An attribute's declared type.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Ty {
    Bool,
    Int,
    Sym,
}

impl Ty {
    pub fn parse(s: &str) -> Option<Ty> {
        match s {
            "bool" => Some(Ty::Bool),
            "int" => Some(Ty::Int),
            "sym" => Some(Ty::Sym),
            _ => None,
        }
    }
}

impl fmt::Display for Ty {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Ty::Bool => "bool",
            Ty::Int => "int",
            Ty::Sym => "sym",
        })
    }
}

/// A known, present value.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Val {
    Bool(bool),
    Int(i64),
    Sym(String),
}

impl Val {
    pub fn ty(&self) -> Ty {
        match self {
            Val::Bool(_) => Ty::Bool,
            Val::Int(_) => Ty::Int,
            Val::Sym(_) => Ty::Sym,
        }
    }
}

/// What a snapshot knows about one attribute of one object.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Cell {
    /// Not recorded: any value of the type, or absent, is possible.
    Unknown,
    /// Recorded as absent (`null`).
    Absent,
    /// Recorded with this value.
    Known(Val),
}

/// A declared kind: its attributes, and for a relation kind its ends.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KindDecl {
    pub attrs: BTreeMap<String, Ty>,
    /// `(from-kind, to-kind)` for a relation kind; `None` for an entity kind.
    pub ends: Option<(String, String)>,
}

/// One object: an entity, or an edge of a relation kind.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Object {
    pub id: String,
    pub kind: String,
    /// Recorded attributes: `None` is `null` (known absent). An attribute
    /// not in the map is unknown.
    pub attrs: BTreeMap<String, Option<Val>>,
    /// For an edge: the indices of its `from` and `to` objects.
    pub ends: Option<(usize, usize)>,
}

impl Object {
    /// What the snapshot knows about attribute `key`.
    pub fn cell(&self, key: &str) -> Cell {
        match self.attrs.get(key) {
            None => Cell::Unknown,
            Some(None) => Cell::Absent,
            Some(Some(v)) => Cell::Known(v.clone()),
        }
    }
}

/// A claim that every object of `kind` is in the snapshot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Closure {
    /// The objects that justify the claim (typically reconciliation evidence).
    pub basis: Vec<String>,
    /// When the claim was established (unix seconds).
    pub as_of: i64,
}

/// A loaded, validated snapshot.
#[derive(Clone, Debug)]
pub struct Snapshot {
    /// The evaluation instant (unix seconds). An input, never the clock.
    pub instant: i64,
    pub kinds: BTreeMap<String, KindDecl>,
    pub objects: Vec<Object>,
    /// Object id → index.
    pub index: BTreeMap<String, usize>,
    /// Kind → its objects' indices, in load order.
    pub by_kind: BTreeMap<String, Vec<usize>>,
    /// Closed kinds and their claims.
    pub closed: BTreeMap<String, Closure>,
}

impl Snapshot {
    /// The objects of `kind`, in load order (empty for a kind with none).
    pub fn of_kind(&self, kind: &str) -> &[usize] {
        self.by_kind.get(kind).map(Vec::as_slice).unwrap_or(&[])
    }

    /// An object's index by id.
    pub fn lookup(&self, id: &str) -> Option<usize> {
        self.index.get(id).copied()
    }
}

/// Why a snapshot was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoadError(pub String);

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "snapshot refused: {}", self.0)
    }
}

impl std::error::Error for LoadError {}

fn err<T>(msg: impl Into<String>) -> Result<T, LoadError> {
    Err(LoadError(msg.into()))
}

/// Normalize a symbol for comparison: NFC, so canonically equivalent
/// spellings are one symbol.
pub fn nfc(s: &str) -> String {
    s.nfc().collect()
}

fn obj<'a>(v: &'a Json, what: &str) -> Result<&'a serde_json::Map<String, Json>, LoadError> {
    v.as_object()
        .ok_or_else(|| LoadError(format!("{what} is not an object")))
}

fn only_keys(
    m: &serde_json::Map<String, Json>,
    allowed: &[&str],
    what: &str,
) -> Result<(), LoadError> {
    for k in m.keys() {
        if !allowed.contains(&k.as_str()) {
            return err(format!("{what} has an unknown field {k:?}"));
        }
    }
    Ok(())
}

fn string<'a>(
    m: &'a serde_json::Map<String, Json>,
    key: &str,
    what: &str,
) -> Result<&'a str, LoadError> {
    m.get(key)
        .and_then(Json::as_str)
        .ok_or_else(|| LoadError(format!("{what} needs a string {key:?}")))
}

fn int(m: &serde_json::Map<String, Json>, key: &str, what: &str) -> Result<i64, LoadError> {
    m.get(key)
        .and_then(Json::as_i64)
        .ok_or_else(|| LoadError(format!("{what} needs an integer {key:?}")))
}

/// Read a value of type `ty`; `null` is known absent.
fn value(v: &Json, ty: Ty, what: &str) -> Result<Option<Val>, LoadError> {
    match (v, ty) {
        (Json::Null, _) => Ok(None),
        (Json::Bool(b), Ty::Bool) => Ok(Some(Val::Bool(*b))),
        (Json::Number(n), Ty::Int) => match n.as_i64() {
            Some(i) => Ok(Some(Val::Int(i))),
            None => err(format!("{what} is not a 64-bit integer")),
        },
        (Json::String(s), Ty::Sym) => Ok(Some(Val::Sym(nfc(s)))),
        _ => err(format!("{what} is not a {ty}")),
    }
}

impl Snapshot {
    /// Load and validate a snapshot from its JSON text.
    pub fn from_json(text: &str) -> Result<Snapshot, LoadError> {
        let v = strict_json(text).map_err(LoadError)?;
        Snapshot::from_value(&v)
    }

    /// Load and validate a snapshot from parsed JSON.
    pub fn from_value(v: &Json) -> Result<Snapshot, LoadError> {
        let top = obj(v, "the snapshot")?;
        only_keys(
            top,
            &["format", "instant", "schema", "closed", "objects"],
            "the snapshot",
        )?;
        if string(top, "format", "the snapshot")? != SNAPSHOT_FORMAT {
            return err(format!("the format is not {SNAPSHOT_FORMAT}"));
        }
        let instant = int(top, "instant", "the snapshot")?;
        let kinds = load_schema(
            top.get("schema")
                .ok_or_else(|| LoadError("no schema".into()))?,
        )?;

        let mut objects = Vec::new();
        let mut index = BTreeMap::new();
        let mut by_kind: BTreeMap<String, Vec<usize>> = BTreeMap::new();
        let empty = Vec::new();
        let raw = match top.get("objects") {
            Some(Json::Array(a)) => a,
            None => &empty,
            Some(_) => return err("objects is not an array"),
        };
        // First pass: ids and attributes; edges' ends are resolved after
        // every id is known, so an edge may come before its ends.
        let mut pending_ends = Vec::new();
        for (i, o) in raw.iter().enumerate() {
            let (object, ends) = load_object(&kinds, i, o)?;
            if let Some((f, t)) = ends {
                pending_ends.push((objects.len(), f, t));
            }
            if index.insert(object.id.clone(), objects.len()).is_some() {
                return err(format!("the id {:?} is used twice", object.id));
            }
            by_kind
                .entry(object.kind.clone())
                .or_default()
                .push(objects.len());
            objects.push(object);
        }
        resolve_ends(&kinds, &index, &mut objects, pending_ends)?;
        let closed = load_closed(&kinds, top.get("closed"))?;
        Ok(Snapshot {
            instant,
            kinds,
            objects,
            index,
            by_kind,
            closed,
        })
    }
}

fn load_schema(v: &Json) -> Result<BTreeMap<String, KindDecl>, LoadError> {
    let m = obj(v, "the schema")?;
    only_keys(m, &["kinds"], "the schema")?;
    let ks = obj(
        m.get("kinds")
            .ok_or_else(|| LoadError("the schema has no kinds".into()))?,
        "the schema's kinds",
    )?;
    let mut kinds = BTreeMap::new();
    for (name, d) in ks {
        let what = format!("kind {name:?}");
        let dm = obj(d, &what)?;
        only_keys(dm, &["attrs", "from", "to"], &what)?;
        let mut attrs = BTreeMap::new();
        if let Some(a) = dm.get("attrs") {
            for (k, t) in obj(a, &format!("{what}'s attrs"))? {
                let ty = t
                    .as_str()
                    .and_then(Ty::parse)
                    .ok_or_else(|| LoadError(format!("{what}.{k} has no type bool|int|sym")))?;
                attrs.insert(k.clone(), ty);
            }
        }
        let ends = match (dm.get("from"), dm.get("to")) {
            (None, None) => None,
            (Some(Json::String(f)), Some(Json::String(t))) => Some((f.clone(), t.clone())),
            _ => {
                return err(format!(
                    "{what} needs both from and to, as kind names, or neither"
                ))
            }
        };
        kinds.insert(name.clone(), KindDecl { attrs, ends });
    }
    for (name, d) in &kinds {
        if let Some((f, t)) = &d.ends {
            for end in [f, t] {
                match kinds.get(end) {
                    None => {
                        return err(format!("kind {name:?} ends at the undeclared kind {end:?}"))
                    }
                    Some(e) if e.ends.is_some() => {
                        return err(format!("kind {name:?} ends at the relation kind {end:?}"))
                    }
                    Some(_) => {}
                }
            }
        }
    }
    Ok(kinds)
}

/// One object: its id, kind and attributes, and an edge's unresolved ends.
type Loaded = (Object, Option<(String, String)>);

fn load_object(
    kinds: &BTreeMap<String, KindDecl>,
    i: usize,
    o: &Json,
) -> Result<Loaded, LoadError> {
    let what = format!("object #{i}");
    let m = obj(o, &what)?;
    only_keys(m, &["id", "kind", "attrs", "from", "to"], &what)?;
    let id = string(m, "id", &what)?.to_string();
    let kind = string(m, "kind", &what)?.to_string();
    let what = format!("object {id:?}");
    let Some(decl) = kinds.get(&kind) else {
        return err(format!("{what} has the undeclared kind {kind:?}"));
    };
    let mut attrs = BTreeMap::new();
    if let Some(a) = m.get("attrs") {
        for (k, v) in obj(a, &format!("{what}'s attrs"))? {
            let Some(ty) = decl.attrs.get(k) else {
                return err(format!("{what} has the undeclared attribute {k:?}"));
            };
            attrs.insert(k.clone(), value(v, *ty, &format!("{what}.{k}"))?);
        }
    }
    let ends = match (&decl.ends, m.get("from"), m.get("to")) {
        (Some(_), Some(Json::String(f)), Some(Json::String(t))) => Some((f.clone(), t.clone())),
        (Some(_), _, _) => return err(format!("{what} is an edge without string from/to")),
        (None, None, None) => None,
        (None, _, _) => return err(format!("{what} is not an edge but has from/to")),
    };
    let object = Object {
        id,
        kind,
        attrs,
        ends: None,
    };
    Ok((object, ends))
}

/// Resolve each edge's ends to objects of its kind's declared end kinds.
fn resolve_ends(
    kinds: &BTreeMap<String, KindDecl>,
    index: &BTreeMap<String, usize>,
    objects: &mut [Object],
    pending: Vec<(usize, String, String)>,
) -> Result<(), LoadError> {
    for (i, f, t) in pending {
        let (fk, tk) = kinds[&objects[i].kind].ends.clone().expect("an edge kind");
        let end = |id: &str, want: &str, side: &str| -> Result<usize, LoadError> {
            let Some(&j) = index.get(id) else {
                return err(format!(
                    "edge {:?}'s {side} {id:?} does not exist",
                    objects[i].id
                ));
            };
            if objects[j].kind != want {
                return err(format!(
                    "edge {:?}'s {side} {id:?} is a {}, not a {want}",
                    objects[i].id, objects[j].kind
                ));
            }
            Ok(j)
        };
        let ends = (end(&f, &fk, "from")?, end(&t, &tk, "to")?);
        objects[i].ends = Some(ends);
    }
    Ok(())
}

/// The closure claims: each names a declared kind once, with a basis.
fn load_closed(
    kinds: &BTreeMap<String, KindDecl>,
    c: Option<&Json>,
) -> Result<BTreeMap<String, Closure>, LoadError> {
    let mut closed = BTreeMap::new();
    let Some(c) = c else { return Ok(closed) };
    let Json::Array(claims) = c else {
        return err("closed is not an array");
    };
    for (i, claim) in claims.iter().enumerate() {
        let what = format!("closure claim #{i}");
        let m = obj(claim, &what)?;
        only_keys(m, &["kind", "basis", "as_of"], &what)?;
        let kind = string(m, "kind", &what)?.to_string();
        if !kinds.contains_key(&kind) {
            return err(format!("{what} closes the undeclared kind {kind:?}"));
        }
        let basis = match m.get("basis") {
            Some(Json::Array(b)) => b
                .iter()
                .map(|x| x.as_str().map(str::to_string))
                .collect::<Option<Vec<_>>>()
                .ok_or_else(|| LoadError(format!("{what}'s basis is not a list of ids")))?,
            _ => return err(format!("{what} needs a basis list")),
        };
        let as_of = int(m, "as_of", &what)?;
        if closed
            .insert(kind.clone(), Closure { basis, as_of })
            .is_some()
        {
            return err(format!("the kind {kind:?} is closed twice"));
        }
    }
    Ok(closed)
}

/// Parse JSON, refusing an object that repeats a key. `serde_json` keeps
/// the last of two equal keys silently, and another reader may keep the
/// first: then two kernels would read two different snapshots.
pub fn strict_json(text: &str) -> Result<Json, String> {
    use serde::de::{self, Deserializer, MapAccess, SeqAccess, Visitor};

    struct Strict(Json);
    struct V;

    impl<'de> serde::Deserialize<'de> for Strict {
        fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
            d.deserialize_any(V).map(Strict)
        }
    }

    impl<'de> Visitor<'de> for V {
        type Value = Json;
        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("JSON")
        }
        fn visit_bool<E>(self, b: bool) -> Result<Json, E> {
            Ok(Json::Bool(b))
        }
        fn visit_i64<E>(self, n: i64) -> Result<Json, E> {
            Ok(Json::from(n))
        }
        fn visit_u64<E>(self, n: u64) -> Result<Json, E> {
            Ok(Json::from(n))
        }
        fn visit_f64<E>(self, n: f64) -> Result<Json, E> {
            Ok(Json::from(n))
        }
        fn visit_str<E>(self, s: &str) -> Result<Json, E> {
            Ok(Json::String(s.to_string()))
        }
        fn visit_unit<E>(self) -> Result<Json, E> {
            Ok(Json::Null)
        }
        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Json, A::Error> {
            let mut out = Vec::new();
            while let Some(Strict(v)) = seq.next_element()? {
                out.push(v);
            }
            Ok(Json::Array(out))
        }
        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Json, A::Error> {
            let mut out = serde_json::Map::new();
            while let Some(k) = map.next_key::<String>()? {
                let Strict(v) = map.next_value()?;
                if out.contains_key(&k) {
                    return Err(de::Error::custom(format!("the key {k:?} appears twice")));
                }
                out.insert(k, v);
            }
            Ok(Json::Object(out))
        }
    }

    let mut de = serde_json::Deserializer::from_str(text);
    let Strict(v) = serde::Deserialize::deserialize(&mut de).map_err(|e| e.to_string())?;
    de.end().map_err(|e| e.to_string())?;
    Ok(v)
}

/// Read a value from JSON that it reproduces exactly: a field the type does
/// not have, which serde would ignore (it cannot refuse one beside a unit
/// variant's tag), makes the round trip differ and is refused.
pub fn exact<T: serde::Serialize + serde::de::DeserializeOwned>(v: Json) -> Result<T, String> {
    let t: T = serde_json::from_value(v.clone()).map_err(|e| e.to_string())?;
    let back = serde_json::to_value(&t).map_err(|e| e.to_string())?;
    if back != v {
        return Err("the JSON has fields its type does not".to_string());
    }
    Ok(t)
}
