// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! XMP sidecars: the star rating and colour label Imai writes next to its copies.
//!
//! [`merge`] keeps everything already in a sidecar (another program's keywords, develop
//! settings, anything in any namespace) and changes only `xmp:Rating` and `xmp:Label`, in
//! whichever form the file uses (attributes on `rdf:Description` or elements inside it) and
//! under whichever prefix the file binds to the XMP namespace. A file Imai cannot parse is not
//! touched: [`merge`] returns an error and the caller leaves it alone.

use std::fmt::Write as _;

use quick_xml::events::{BytesStart, Event};
use quick_xml::{Reader, Writer};
use serde::{Deserialize, Serialize};

/// The XMP basic namespace (`xmp:Rating`, `xmp:Label`).
pub const NS_XMP: &str = "http://ns.adobe.com/xap/1.0/";
const NS_RDF: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#";

/// A colour label, named as Lightroom and Bridge name them (keys 6–9 and 0 in Imai).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, PartialOrd, Ord)]
pub enum Label {
    /// Key 6.
    Red,
    /// Key 7.
    Yellow,
    /// Key 8.
    Green,
    /// Key 9.
    Blue,
    /// No key; read from files that have it.
    Purple,
}

impl Label {
    /// Every label.
    pub const ALL: [Label; 5] = [
        Label::Red,
        Label::Yellow,
        Label::Green,
        Label::Blue,
        Label::Purple,
    ];

    /// The value written to `xmp:Label`.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Red => "Red",
            Self::Yellow => "Yellow",
            Self::Green => "Green",
            Self::Blue => "Blue",
            Self::Purple => "Purple",
        }
    }

    /// Parses an `xmp:Label` value (case-insensitive).
    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|l| l.as_str().eq_ignore_ascii_case(s.trim()))
    }
}

/// What Imai writes into a sidecar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct XmpMarks {
    /// 0 (none) to 5 stars.
    pub rating: u8,
    /// Colour label.
    pub label: Option<Label>,
}

/// Why a sidecar could not be merged.
#[derive(Debug, thiserror::Error)]
pub enum XmpError {
    /// Not well-formed XML.
    #[error("the XMP sidecar is not valid XML: {0}")]
    Xml(String),
    /// No `rdf:RDF` element to put the values in.
    #[error("the XMP sidecar has no rdf:RDF element")]
    NoRdf,
}

/// Extra fields some editors read for the colour label, besides `xmp:Label`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Extras {
    /// Capture One: `photoshop:Urgency` (Red 1, Green 2, Blue 3, Purple 5, Yellow 7).
    #[serde(default)]
    pub urgency: bool,
    /// digiKam: `digiKam:ColorLabel` (Red 1, Yellow 3, Green 4, Blue 5, Purple 6).
    #[serde(default)]
    pub digikam: bool,
    /// Also clear the extra fields that are not chosen (a sidecar Imai wrote, where any such
    /// field is Imai's own). Off for a sidecar copied from the card, whose fields may be
    /// another program's.
    #[serde(skip)]
    pub clear_unchosen: bool,
}

/// The photoshop namespace (`photoshop:Urgency`).
pub const NS_PHOTOSHOP: &str = "http://ns.adobe.com/photoshop/1.0/";
/// digiKam's namespace (`digiKam:ColorLabel`).
pub const NS_DIGIKAM: &str = "http://www.digikam.org/ns/1.0/";

/// One property Imai manages: removed wherever it is, then written if it has a value.
struct Prop {
    ns: &'static str,
    prefix: &'static str,
    local: &'static str,
    value: Option<String>,
}

fn props(marks: XmpMarks, extras: Extras) -> Vec<Prop> {
    let mut v = vec![
        Prop {
            ns: NS_XMP,
            prefix: "xmp",
            local: "Rating",
            value: (marks.rating > 0).then(|| marks.rating.min(5).to_string()),
        },
        Prop {
            ns: NS_XMP,
            prefix: "xmp",
            local: "Label",
            value: marks.label.map(|l| l.as_str().to_owned()),
        },
    ];
    if extras.urgency || extras.clear_unchosen {
        v.push(Prop {
            ns: NS_PHOTOSHOP,
            prefix: "photoshop",
            local: "Urgency",
            value: marks.label.filter(|_| extras.urgency).map(|l| {
                match l {
                    Label::Red => "1",
                    Label::Green => "2",
                    Label::Blue => "3",
                    Label::Purple => "5",
                    Label::Yellow => "7",
                }
                .to_owned()
            }),
        });
    }
    if extras.digikam || extras.clear_unchosen {
        v.push(Prop {
            ns: NS_DIGIKAM,
            prefix: "digiKam",
            local: "ColorLabel",
            value: marks.label.filter(|_| extras.digikam).map(|l| {
                match l {
                    Label::Red => "1",
                    Label::Yellow => "3",
                    Label::Green => "4",
                    Label::Blue => "5",
                    Label::Purple => "6",
                }
                .to_owned()
            }),
        });
    }
    v
}

/// A fresh sidecar holding only Imai's values.
pub fn fresh(marks: XmpMarks) -> Vec<u8> {
    fresh_with(marks, Extras::default())
}

/// A fresh sidecar holding Imai's values, with the extra label fields asked for.
pub fn fresh_with(marks: XmpMarks, extras: Extras) -> Vec<u8> {
    let mut decls = String::new();
    let mut attrs = String::new();
    let mut declared: Vec<&str> = Vec::new();
    let extras = Extras {
        clear_unchosen: false,
        ..extras
    };
    for p in props(marks, extras) {
        if !declared.contains(&p.prefix) {
            declared.push(p.prefix);
            let _ = write!(decls, "\n    xmlns:{}=\"{}\"", p.prefix, p.ns);
        }
        if let Some(v) = p.value {
            let _ = write!(attrs, "\n    {}:{}=\"{v}\"", p.prefix, p.local);
        }
    }
    format!(
        "<?xpacket begin=\"\u{feff}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\n\
         <x:xmpmeta xmlns:x=\"adobe:ns:meta/\" x:xmptk=\"Imai {}\">\n \
         <rdf:RDF xmlns:rdf=\"{NS_RDF}\">\n  \
         <rdf:Description rdf:about=\"\"{decls}{attrs}/>\n \
         </rdf:RDF>\n</x:xmpmeta>\n<?xpacket end=\"w\"?>\n",
        env!("CARGO_PKG_VERSION")
    )
    .into_bytes()
}

/// The namespace bindings an element declares: (prefix, URI).
fn decls(e: &BytesStart<'_>) -> Vec<(String, String)> {
    e.attributes()
        .with_checks(false)
        .flatten()
        .filter_map(|a| {
            a.key
                .0
                .strip_prefix("xmlns:")
                .map(|p| (p.to_owned(), a.value.to_string()))
        })
        .collect()
}

fn local(qname: &str) -> (&str, &str) {
    qname.split_once(':').unwrap_or(("", qname))
}

/// The prefixes bound to `ns` anywhere in the document, and whether any element is
/// `rdf:Description`.
fn scan(existing: &[u8], ns: &str) -> Result<Vec<String>, XmpError> {
    let mut reader = Reader::from_reader(existing);
    let mut prefixes = Vec::new();
    let mut buf = Vec::new();
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Eof) => break,
            Ok(Event::Start(e) | Event::Empty(e)) => {
                for a in e.attributes().with_checks(false).flatten() {
                    let key = a.key.0;
                    if let Some(p) = key.strip_prefix("xmlns:")
                        && a.value == ns
                        && !prefixes.iter().any(|q: &String| q == p)
                    {
                        prefixes.push(p.to_owned());
                    }
                }
            }
            Ok(_) => {}
            Err(e) => return Err(XmpError::Xml(e.to_string())),
        }
        buf.clear();
    }
    Ok(prefixes)
}

/// Sets Imai's rating and label in an existing sidecar, keeping everything else.
///
/// # Errors
/// [`XmpError`] if the sidecar is not well-formed XML or has no `rdf:RDF`; the caller then
/// leaves it untouched.
pub fn merge(existing: &[u8], marks: XmpMarks) -> Result<Vec<u8>, XmpError> {
    merge_with(existing, marks, Extras::default())
}

/// [`merge`], also managing the extra label fields asked for.
///
/// # Errors
/// As [`merge`].
#[allow(clippy::too_many_lines)] // one pass over the events
pub fn merge_with(existing: &[u8], marks: XmpMarks, extras: Extras) -> Result<Vec<u8>, XmpError> {
    let rdf_prefixes = scan(existing, NS_RDF)?;
    if rdf_prefixes.is_empty() {
        return Err(XmpError::NoRdf);
    }
    let managed = props(marks, extras);
    // For each namespace Imai writes: the prefixes the file binds to it.
    let mut bound: Vec<(&'static str, Vec<String>)> = Vec::new();
    for p in &managed {
        if !bound.iter().any(|(ns, _)| *ns == p.ns) {
            bound.push((p.ns, scan(existing, p.ns)?));
        }
    }
    let prefixes_of = |ns: &str| -> &[String] {
        bound
            .iter()
            .find(|(n, _)| *n == ns)
            .map_or(&[], |(_, v)| v.as_slice())
    };
    let is_managed = |qname: &str| {
        let (p, l) = local(qname);
        managed
            .iter()
            .any(|m| m.local == l && prefixes_of(m.ns).iter().any(|x| x == p))
    };
    let is_rdf = |qname: &str, what: &str| {
        let (p, l) = local(qname);
        l == what && rdf_prefixes.iter().any(|x| x == p)
    };
    let rdf_prefix = rdf_prefixes[0].clone();

    // Imai's values go on the first Description, under a prefix bound *in scope there* (on it
    // or an ancestor). A binding elsewhere in the file (exiftool writes one Description per
    // namespace) does not count: the namespace is then declared on this Description.
    let ours =
        |e: &BytesStart<'_>, scope: &[(String, String)]| -> Result<BytesStart<'static>, XmpError> {
            let mut out = BytesStart::new(e.name().0.to_owned());
            let mut in_scope: Vec<(String, String)> = scope.to_vec();
            in_scope.extend(decls(e));
            for a in e.attributes().with_checks(false) {
                let a = a.map_err(|e| XmpError::Xml(e.to_string()))?;
                if is_managed(a.key.0) {
                    continue;
                }
                out.push_attribute(a);
            }
            let mut added: Vec<(String, &str)> = Vec::new();
            for m in &managed {
                let Some(v) = &m.value else { continue };
                // The innermost binding wins, so search from the end.
                let bound = in_scope
                    .iter()
                    .rev()
                    .find(|(_, uri)| uri == m.ns)
                    .map(|(p, _)| p.clone())
                    .or_else(|| {
                        added
                            .iter()
                            .find(|(_, uri)| *uri == m.ns)
                            .map(|(p, _)| p.clone())
                    });
                let prefix = if let Some(p) = bound {
                    p
                } else {
                    // Imai's usual prefix, unless that name is taken here by another namespace.
                    let taken = |p: &str| {
                        in_scope.iter().any(|(q, _)| q == p) || added.iter().any(|(q, _)| q == p)
                    };
                    let mut p = m.prefix.to_owned();
                    let mut n = 1;
                    while taken(&p) {
                        p = format!("{}{n}", m.prefix);
                        n += 1;
                    }
                    out.push_attribute((format!("xmlns:{p}").as_str(), m.ns));
                    added.push((p.clone(), m.ns));
                    p
                };
                out.push_attribute((format!("{prefix}:{}", m.local).as_str(), v.as_str()));
            }
            Ok(out)
        };
    let strip = |e: &BytesStart<'_>| -> Result<BytesStart<'static>, XmpError> {
        let mut out = BytesStart::new(e.name().0.to_owned());
        for a in e.attributes().with_checks(false) {
            let a = a.map_err(|e| XmpError::Xml(e.to_string()))?;
            if is_managed(a.key.0) {
                continue;
            }
            out.push_attribute(a);
        }
        Ok(out)
    };

    let mut reader = Reader::from_reader(existing);
    let mut writer = Writer::new(Vec::with_capacity(existing.len() + 64));
    let mut buf = Vec::new();
    let mut done = false; // our values written
    let mut skip_depth = 0usize; // inside an old managed element
    let mut scopes: Vec<Vec<(String, String)>> = Vec::new(); // namespace bindings, per open element
    loop {
        let ev = reader
            .read_event_into(&mut buf)
            .map_err(|e| XmpError::Xml(e.to_string()))?;
        if skip_depth > 0 {
            match ev {
                Event::Start(_) => skip_depth += 1,
                Event::End(_) => skip_depth -= 1,
                Event::Eof => return Err(XmpError::Xml("unexpected end".into())),
                _ => {}
            }
            buf.clear();
            continue;
        }
        let out = match ev {
            Event::Eof => break,
            Event::Start(e) if is_managed(e.name().0) => {
                skip_depth = 1;
                buf.clear();
                continue;
            }
            Event::Empty(e) if is_managed(e.name().0) => {
                buf.clear();
                continue;
            }
            Event::Start(e) if is_rdf(e.name().0, "Description") => {
                let scope: Vec<(String, String)> = scopes.iter().flatten().cloned().collect();
                let out = if done {
                    strip(&e)?
                } else {
                    done = true;
                    ours(&e, &scope)?
                };
                scopes.push(decls(&out));
                Event::Start(out)
            }
            Event::Empty(e) if is_rdf(e.name().0, "Description") => {
                let scope: Vec<(String, String)> = scopes.iter().flatten().cloned().collect();
                if done {
                    Event::Empty(strip(&e)?)
                } else {
                    done = true;
                    Event::Empty(ours(&e, &scope)?)
                }
            }
            Event::End(e) if is_rdf(e.name().0, "RDF") && !done => {
                // No Description at all: add one before </rdf:RDF>.
                done = true;
                scopes.pop();
                let scope: Vec<(String, String)> = scopes.iter().flatten().cloned().collect();
                let mut d = BytesStart::new(format!("{rdf_prefix}:Description"));
                d.push_attribute((format!("{rdf_prefix}:about").as_str(), ""));
                let d = ours(&d, &scope)?;
                writer
                    .write_event(Event::Empty(d))
                    .map_err(|e| XmpError::Xml(e.to_string()))?;
                Event::End(e.into_owned())
            }
            Event::Start(e) => {
                scopes.push(decls(&e));
                Event::Start(e.into_owned())
            }
            Event::End(e) => {
                scopes.pop();
                Event::End(e.into_owned())
            }
            other => other.into_owned(),
        };
        writer
            .write_event(out)
            .map_err(|e| XmpError::Xml(e.to_string()))?;
        buf.clear();
    }
    if !done {
        return Err(XmpError::NoRdf);
    }
    Ok(writer.into_inner())
}

/// Reads the rating and label from a sidecar (attribute or element form, any prefix).
///
/// # Errors
/// [`XmpError::Xml`] if it is not well-formed.
pub fn read(existing: &[u8]) -> Result<XmpMarks, XmpError> {
    let xmp_prefixes = scan(existing, NS_XMP)?;
    let is_xmp_name = |qname: &str, what: &str| {
        let (p, l) = local(qname);
        l == what && xmp_prefixes.iter().any(|x| x == p)
    };
    let mut marks = XmpMarks::default();
    let mut reader = Reader::from_reader(existing);
    let mut buf = Vec::new();
    let mut in_elem: Option<&'static str> = None;
    let set = |m: &mut XmpMarks, what: &str, v: &str| match what {
        "Rating" => {
            m.rating = v
                .trim()
                .parse::<i8>()
                .map_or(0, |r| r.clamp(0, 5).cast_unsigned());
        }
        _ => {
            m.label = Label::parse(v);
        }
    };
    loop {
        match reader
            .read_event_into(&mut buf)
            .map_err(|e| XmpError::Xml(e.to_string()))?
        {
            Event::Eof => break,
            Event::Start(e) | Event::Empty(e) => {
                for a in e.attributes().with_checks(false).flatten() {
                    for what in ["Rating", "Label"] {
                        if is_xmp_name(a.key.0, what) {
                            let v = a
                                .normalized_value(quick_xml::XmlVersion::Implicit1_0)
                                .map_err(|e| XmpError::Xml(e.to_string()))?;
                            set(&mut marks, what, &v);
                        }
                    }
                }
                if is_xmp_name(e.name().0, "Rating") {
                    in_elem = Some("Rating");
                } else if is_xmp_name(e.name().0, "Label") {
                    in_elem = Some("Label");
                }
            }
            Event::Text(t) => {
                if let Some(what) = in_elem.take() {
                    let v = t.into_inner();
                    set(&mut marks, what, &v);
                }
            }
            Event::End(_) => in_elem = None,
            _ => {}
        }
        buf.clear();
    }
    Ok(marks)
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIGHTROOM: &str = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/" x:xmptk="Adobe XMP Core 7.0">
 <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
  <rdf:Description rdf:about=""
    xmlns:xmp="http://ns.adobe.com/xap/1.0/"
    xmlns:crs="http://ns.adobe.com/camera-raw-settings/1.0/"
    xmlns:dc="http://purl.org/dc/elements/1.1/"
    xmp:Rating="2"
    xmp:Label="Blue"
    crs:Exposure2012="+0.35"
    crs:WhiteBalance="As Shot">
   <dc:subject>
    <rdf:Bag>
     <rdf:li>kingfisher</rdf:li>
     <rdf:li>Pollachi &amp; Valparai</rdf:li>
    </rdf:Bag>
   </dc:subject>
   <crs:ToneCurvePV2012>
    <rdf:Seq><rdf:li>0, 0</rdf:li><rdf:li>255, 255</rdf:li></rdf:Seq>
   </crs:ToneCurvePV2012>
  </rdf:Description>
 </rdf:RDF>
</x:xmpmeta>"#;

    #[test]
    fn fresh_round_trips() {
        for marks in [
            XmpMarks::default(),
            XmpMarks {
                rating: 4,
                label: Some(Label::Green),
            },
        ] {
            assert_eq!(read(&fresh(marks)).unwrap(), marks);
        }
    }

    #[test]
    fn merge_keeps_foreign_tags_and_sets_ours() {
        let out = merge(
            LIGHTROOM.as_bytes(),
            XmpMarks {
                rating: 5,
                label: Some(Label::Red),
            },
        )
        .unwrap();
        let text = String::from_utf8(out.clone()).unwrap();
        for keep in [
            "crs:Exposure2012=\"+0.35\"",
            "crs:WhiteBalance=\"As Shot\"",
            "<rdf:li>kingfisher</rdf:li>",
            "Pollachi &amp; Valparai",
            "<rdf:li>255, 255</rdf:li>",
            "x:xmptk=\"Adobe XMP Core 7.0\"",
        ] {
            assert!(text.contains(keep), "lost {keep}:\n{text}");
        }
        assert!(
            !text.contains("xmp:Rating=\"2\"") && !text.contains("Blue"),
            "{text}"
        );
        assert_eq!(
            read(&out).unwrap(),
            XmpMarks {
                rating: 5,
                label: Some(Label::Red)
            }
        );
        // Clearing removes them, keeping the rest.
        let cleared = merge(&out, XmpMarks::default()).unwrap();
        assert_eq!(read(&cleared).unwrap(), XmpMarks::default());
        assert!(String::from_utf8(cleared).unwrap().contains("kingfisher"));
    }

    #[test]
    fn element_form_and_other_prefix() {
        let src = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><r:RDF xmlns:r="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
<r:Description r:about="" xmlns:a="http://ns.adobe.com/xap/1.0/" xmlns:foo="urn:foo">
<a:Rating>1</a:Rating><a:Label>Yellow</a:Label><foo:Keep>yes</foo:Keep>
</r:Description></r:RDF></x:xmpmeta>"#;
        let out = merge(
            src.as_bytes(),
            XmpMarks {
                rating: 3,
                label: None,
            },
        )
        .unwrap();
        let text = String::from_utf8(out.clone()).unwrap();
        assert!(text.contains("<foo:Keep>yes</foo:Keep>"), "{text}");
        assert!(text.contains("a:Rating=\"3\""), "{text}");
        assert!(
            !text.contains("<a:Rating>") && !text.contains("Yellow"),
            "{text}"
        );
        assert_eq!(
            read(&out).unwrap(),
            XmpMarks {
                rating: 3,
                label: None
            }
        );
    }

    #[test]
    fn a_sidecar_without_a_description_gets_one_and_broken_ones_are_refused() {
        let src = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"></rdf:RDF></x:xmpmeta>"#;
        let out = merge(
            src.as_bytes(),
            XmpMarks {
                rating: 2,
                label: Some(Label::Purple),
            },
        )
        .unwrap();
        assert_eq!(read(&out).unwrap().rating, 2);
        assert!(merge(b"<x:xmpmeta><unclosed>", XmpMarks::default()).is_err());
        assert!(merge(b"<plain/>", XmpMarks::default()).is_err());
    }

    #[test]
    fn extra_label_fields_for_capture_one_and_digikam() {
        let extras = Extras {
            urgency: true,
            digikam: true,
            ..Default::default()
        };
        let marks = XmpMarks {
            rating: 3,
            label: Some(Label::Blue),
        };
        let fresh = String::from_utf8(fresh_with(marks, extras)).unwrap();
        assert!(fresh.contains("photoshop:Urgency=\"3\""), "{fresh}");
        assert!(fresh.contains("digiKam:ColorLabel=\"5\""), "{fresh}");
        assert_eq!(read(fresh.as_bytes()).unwrap(), marks);
        // Merging into a file that already has them (element form) replaces, not duplicates.
        let src = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
<rdf:Description rdf:about="" xmlns:photoshop="http://ns.adobe.com/photoshop/1.0/" photoshop:City="Valparai">
<photoshop:Urgency>7</photoshop:Urgency></rdf:Description></rdf:RDF></x:xmpmeta>"#;
        let out = String::from_utf8(merge_with(src.as_bytes(), marks, extras).unwrap()).unwrap();
        assert!(out.contains("photoshop:City=\"Valparai\""), "{out}");
        assert!(out.contains("photoshop:Urgency=\"3\""), "{out}");
        assert!(!out.contains(">7<"), "{out}");
        assert_eq!(out.matches("xmlns:photoshop").count(), 1, "{out}");
        assert!(out.contains("digiKam:ColorLabel=\"5\""), "{out}");
        // Clearing the label clears all three.
        let cleared =
            String::from_utf8(merge_with(out.as_bytes(), XmpMarks::default(), extras).unwrap())
                .unwrap();
        assert!(
            !cleared.contains("Urgency=") && !cleared.contains("ColorLabel="),
            "{cleared}"
        );
        assert!(cleared.contains("Valparai"));
    }

    #[test]
    fn values_go_under_a_prefix_bound_where_they_are_written() {
        // exiftool style: one Description per namespace, xmp bound only on the second.
        let src = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
<rdf:Description rdf:about="" xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:format>image/x-nikon-nef</dc:format></rdf:Description>
<rdf:Description rdf:about="" xmlns:xmp="http://ns.adobe.com/xap/1.0/" xmp:Rating="1" xmp:CreatorTool="Z 8"/>
</rdf:RDF></x:xmpmeta>"#;
        let marks = XmpMarks {
            rating: 4,
            label: Some(Label::Red),
        };
        let out = String::from_utf8(merge(src.as_bytes(), marks).unwrap()).unwrap();
        let first = out.split("</rdf:Description>").next().unwrap();
        assert!(
            first.contains("xmlns:xmp=\"http://ns.adobe.com/xap/1.0/\""),
            "{out}"
        );
        assert!(first.contains("xmp:Rating=\"4\""), "{out}");
        assert!(out.contains("xmp:CreatorTool=\"Z 8\""), "{out}");
        assert!(!out.contains("xmp:Rating=\"1\""), "{out}");
        assert_eq!(read(out.as_bytes()).unwrap(), marks);
        // A prefix named xmp bound to something else gets another name.
        let clash = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
<rdf:Description rdf:about="" xmlns:xmp="urn:not-xmp" xmp:Other="keep"/></rdf:RDF></x:xmpmeta>"#;
        let out = String::from_utf8(merge(clash.as_bytes(), marks).unwrap()).unwrap();
        assert!(
            out.contains("xmlns:xmp1=\"http://ns.adobe.com/xap/1.0/\""),
            "{out}"
        );
        assert!(
            out.contains("xmp1:Rating=\"4\"") && out.contains("xmp:Other=\"keep\""),
            "{out}"
        );
    }
}
