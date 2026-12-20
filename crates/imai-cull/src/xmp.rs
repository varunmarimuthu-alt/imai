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

/// A fresh sidecar holding only Imai's values.
pub fn fresh(marks: XmpMarks) -> Vec<u8> {
    let mut attrs = String::new();
    if marks.rating > 0 {
        let _ = write!(attrs, "\n    xmp:Rating=\"{}\"", marks.rating.min(5));
    }
    if let Some(l) = marks.label {
        let _ = write!(attrs, "\n    xmp:Label=\"{}\"", l.as_str());
    }
    format!(
        "<?xpacket begin=\"\u{feff}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\n\
         <x:xmpmeta xmlns:x=\"adobe:ns:meta/\" x:xmptk=\"Imai {}\">\n \
         <rdf:RDF xmlns:rdf=\"{NS_RDF}\">\n  \
         <rdf:Description rdf:about=\"\"\n    xmlns:xmp=\"{NS_XMP}\"{attrs}/>\n \
         </rdf:RDF>\n</x:xmpmeta>\n<?xpacket end=\"w\"?>\n",
        env!("CARGO_PKG_VERSION")
    )
    .into_bytes()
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
#[allow(clippy::too_many_lines)] // one pass over the events
pub fn merge(existing: &[u8], marks: XmpMarks) -> Result<Vec<u8>, XmpError> {
    let xmp_prefixes = scan(existing, NS_XMP)?;
    let rdf_prefixes = scan(existing, NS_RDF)?;
    if rdf_prefixes.is_empty() {
        return Err(XmpError::NoRdf);
    }
    let is_xmp_name = |qname: &str, what: &str| {
        let (p, l) = local(qname);
        l == what && xmp_prefixes.iter().any(|x| x == p)
    };
    let is_rdf = |qname: &str, what: &str| {
        let (p, l) = local(qname);
        l == what && rdf_prefixes.iter().any(|x| x == p)
    };
    // The prefix Imai writes with: the file's own, or `xmp` declared on the Description.
    let (prefix, declare) = match xmp_prefixes.first() {
        Some(p) => (p.clone(), false),
        None => ("xmp".to_owned(), true),
    };
    let rdf_prefix = rdf_prefixes[0].clone();

    let ours = |e: &BytesStart<'_>| -> Result<BytesStart<'static>, XmpError> {
        let mut out = BytesStart::new(e.name().0.to_owned());
        for a in e.attributes().with_checks(false) {
            let a = a.map_err(|e| XmpError::Xml(e.to_string()))?;
            let k = a.key.0;
            if is_xmp_name(k, "Rating") || is_xmp_name(k, "Label") {
                continue;
            }
            out.push_attribute(a);
        }
        if declare {
            out.push_attribute((format!("xmlns:{prefix}").as_str(), NS_XMP));
        }
        if marks.rating > 0 {
            out.push_attribute((
                format!("{prefix}:Rating").as_str(),
                marks.rating.min(5).to_string().as_str(),
            ));
        }
        if let Some(l) = marks.label {
            out.push_attribute((format!("{prefix}:Label").as_str(), l.as_str()));
        }
        Ok(out)
    };
    let strip = |e: &BytesStart<'_>| -> Result<BytesStart<'static>, XmpError> {
        let mut out = BytesStart::new(e.name().0.to_owned());
        for a in e.attributes().with_checks(false) {
            let a = a.map_err(|e| XmpError::Xml(e.to_string()))?;
            let k = a.key.0;
            if is_xmp_name(k, "Rating") || is_xmp_name(k, "Label") {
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
    let mut skip_depth = 0usize; // inside an old <xmp:Rating> or <xmp:Label> element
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
            Event::Start(e)
                if is_xmp_name(e.name().0, "Rating") || is_xmp_name(e.name().0, "Label") =>
            {
                skip_depth = 1;
                buf.clear();
                continue;
            }
            Event::Empty(e)
                if is_xmp_name(e.name().0, "Rating") || is_xmp_name(e.name().0, "Label") =>
            {
                buf.clear();
                continue;
            }
            Event::Start(e) if is_rdf(e.name().0, "Description") => {
                if done {
                    Event::Start(strip(&e)?)
                } else {
                    done = true;
                    Event::Start(ours(&e)?)
                }
            }
            Event::Empty(e) if is_rdf(e.name().0, "Description") => {
                if done {
                    Event::Empty(strip(&e)?)
                } else {
                    done = true;
                    Event::Empty(ours(&e)?)
                }
            }
            Event::End(e) if is_rdf(e.name().0, "RDF") && !done => {
                // No Description at all: add one before </rdf:RDF>.
                done = true;
                let mut d = BytesStart::new(format!("{rdf_prefix}:Description"));
                d.push_attribute((format!("{rdf_prefix}:about").as_str(), ""));
                let d = ours(&d)?;
                writer
                    .write_event(Event::Empty(d))
                    .map_err(|e| XmpError::Xml(e.to_string()))?;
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
}
