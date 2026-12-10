//! IBus's serialized objects.
//!
//! Every IBus object travels as a variant holding a struct that starts with
//! the type name and an `a{sv}` of attachments; nested objects are variants
//! again. Field order follows the `serialize` functions in IBus's sources
//! (ibustext.c, ibusattribute.c, ibuslookuptable.c, ibusenginedesc.c,
//! ibuscomponent.c).

use std::collections::HashMap;

use serde::Serialize;
use zbus::{OwnedVariant, Type, as_variant::to_owned_variant};

type Attachments = HashMap<String, OwnedVariant>;

fn variant<T: Serialize + Type>(value: &T) -> OwnedVariant {
    to_owned_variant(value).expect("IBus objects always serialize")
}

/// `IBusAttribute` types.
pub const ATTR_TYPE_UNDERLINE: u32 = 1;
/// `IBusAttrUnderline` values.
pub const ATTR_UNDERLINE_SINGLE: u32 = 1;

#[derive(Serialize, Type)]
struct Attribute {
    type_name: &'static str,
    attachments: Attachments,
    kind: u32,
    value: u32,
    start: u32,
    end: u32,
}

#[derive(Serialize, Type)]
struct AttrList {
    type_name: &'static str,
    attachments: Attachments,
    attributes: Vec<OwnedVariant>,
}

#[derive(Serialize, Type)]
struct Text {
    type_name: &'static str,
    attachments: Attachments,
    text: String,
    attrs: OwnedVariant,
}

/// An `IBusText` without attributes.
pub fn text(s: &str) -> OwnedVariant {
    text_with_attrs(s, Vec::new())
}

/// An `IBusText` underlined from start to end, as preedits are shown.
pub fn underlined_text(s: &str) -> OwnedVariant {
    let len = s.chars().count() as u32;
    let underline = variant(&Attribute {
        type_name: "IBusAttribute",
        attachments: Attachments::new(),
        kind: ATTR_TYPE_UNDERLINE,
        value: ATTR_UNDERLINE_SINGLE,
        start: 0,
        end: len,
    });
    text_with_attrs(s, vec![underline])
}

fn text_with_attrs(s: &str, attributes: Vec<OwnedVariant>) -> OwnedVariant {
    let attrs = variant(&AttrList {
        type_name: "IBusAttrList",
        attachments: Attachments::new(),
        attributes,
    });
    variant(&Text {
        type_name: "IBusText",
        attachments: Attachments::new(),
        text: s.to_owned(),
        attrs,
    })
}

#[derive(Serialize, Type)]
struct LookupTableWire {
    type_name: &'static str,
    attachments: Attachments,
    page_size: u32,
    cursor_pos: u32,
    cursor_visible: bool,
    round: bool,
    orientation: i32,
    candidates: Vec<OwnedVariant>,
    labels: Vec<OwnedVariant>,
}

/// `IBusOrientation`: let the panel decide.
pub const ORIENTATION_SYSTEM: i32 = 2;

/// An `IBusLookupTable`. The panel pages through it itself.
pub fn lookup_table(candidates: &[String], page_size: u32, cursor: Option<usize>) -> OwnedVariant {
    variant(&LookupTableWire {
        type_name: "IBusLookupTable",
        attachments: Attachments::new(),
        page_size,
        cursor_pos: cursor.unwrap_or(0) as u32,
        cursor_visible: cursor.is_some(),
        round: false,
        orientation: ORIENTATION_SYSTEM,
        candidates: candidates.iter().map(|c| text(c)).collect(),
        labels: Vec::new(),
    })
}

/// What an engine is, for `RegisterComponent` and the component XML.
#[derive(Clone, Debug)]
pub struct EngineInfo {
    pub name: &'static str,
    pub longname: &'static str,
    pub description: &'static str,
    pub language: &'static str,
    pub license: &'static str,
    pub author: &'static str,
    pub icon: &'static str,
    pub layout: &'static str,
    pub rank: u32,
    pub symbol: &'static str,
    pub version: &'static str,
}

#[derive(Serialize, Type)]
struct EngineDescWire {
    type_name: &'static str,
    attachments: Attachments,
    name: &'static str,
    longname: &'static str,
    description: &'static str,
    language: &'static str,
    license: &'static str,
    author: &'static str,
    icon: &'static str,
    layout: &'static str,
    rank: u32,
    hotkeys: &'static str,
    symbol: &'static str,
    setup: &'static str,
    layout_variant: &'static str,
    layout_option: &'static str,
    version: &'static str,
    textdomain: &'static str,
    icon_prop_key: &'static str,
}

/// An `IBusEngineDesc`.
pub fn engine_desc(e: &EngineInfo) -> OwnedVariant {
    variant(&EngineDescWire {
        type_name: "IBusEngineDesc",
        attachments: Attachments::new(),
        name: e.name,
        longname: e.longname,
        description: e.description,
        language: e.language,
        license: e.license,
        author: e.author,
        icon: e.icon,
        layout: e.layout,
        rank: e.rank,
        hotkeys: "",
        symbol: e.symbol,
        setup: "",
        layout_variant: "",
        layout_option: "",
        version: e.version,
        textdomain: "",
        icon_prop_key: "",
    })
}

/// What a component is, for `RegisterComponent`.
#[derive(Clone, Debug)]
pub struct ComponentInfo {
    pub name: &'static str,
    pub description: &'static str,
    pub version: &'static str,
    pub license: &'static str,
    pub author: &'static str,
    pub homepage: &'static str,
    pub exec: String,
    pub engines: Vec<EngineInfo>,
}

#[derive(Serialize, Type)]
struct ComponentWire {
    type_name: &'static str,
    attachments: Attachments,
    name: &'static str,
    description: &'static str,
    version: &'static str,
    license: &'static str,
    author: &'static str,
    homepage: &'static str,
    exec: String,
    textdomain: &'static str,
    observed_paths: Vec<OwnedVariant>,
    engines: Vec<OwnedVariant>,
}

/// An `IBusComponent`.
pub fn component(c: &ComponentInfo) -> OwnedVariant {
    variant(&ComponentWire {
        type_name: "IBusComponent",
        attachments: Attachments::new(),
        name: c.name,
        description: c.description,
        version: c.version,
        license: c.license,
        author: c.author,
        homepage: c.homepage,
        exec: c.exec.clone(),
        textdomain: "",
        observed_paths: Vec::new(),
        engines: c.engines.iter().map(engine_desc).collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use zbus::{Structure, Variant};

    /// The struct inside a variant, and its type name.
    fn unwrap(v: &OwnedVariant) -> (String, &Structure<'_>) {
        let Variant::Structure(s) = &**v else {
            panic!("not a structure: {v:?}");
        };
        let Variant::Str(name) = &s.fields()[0] else {
            panic!("no type name");
        };
        (name.to_string(), s)
    }

    #[test]
    fn signatures_match_ibus() {
        let sig = |v: &OwnedVariant| v.value_signature().to_string();
        assert_eq!(sig(&text("x")), "(sa{sv}sv)");
        assert_eq!(
            sig(&lookup_table(&["a".into()], 9, None)),
            "(sa{sv}uubbiavav)"
        );
        let e = EngineInfo {
            name: "n",
            longname: "l",
            description: "d",
            language: "other",
            license: "MIT",
            author: "a",
            icon: "",
            layout: "default",
            rank: 0,
            symbol: "s",
            version: "1",
        };
        assert_eq!(sig(&engine_desc(&e)), "(sa{sv}ssssssssussssssss)");
        let c = ComponentInfo {
            name: "c",
            description: "d",
            version: "1",
            license: "MIT",
            author: "a",
            homepage: "h",
            exec: "x".into(),
            engines: vec![e],
        };
        assert_eq!(sig(&component(&c)), "(sa{sv}ssssssssavav)");
    }

    #[test]
    fn text_contents() {
        let t = underlined_text("\\alpha");
        let (name, s) = unwrap(&t);
        assert_eq!(name, "IBusText");
        assert_eq!(s.fields()[2], Variant::from("\\alpha"));
        // The attribute list, one underline over all 6 characters.
        let Variant::Variant(attrs) = &s.fields()[3] else {
            panic!("attrs not a variant");
        };
        let Variant::Structure(attrs) = &**attrs else {
            panic!("attrs not a struct");
        };
        let Variant::Array(list) = &attrs.fields()[2] else {
            panic!("no attribute array");
        };
        assert_eq!(list.len(), 1);
        let Variant::Variant(attr) = &list[0] else {
            panic!("attribute not a variant");
        };
        let Variant::Structure(attr) = &**attr else {
            panic!("attribute not a struct");
        };
        assert_eq!(attr.fields()[5], Variant::from(6u32));
    }
}
