// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Synthetic RAW-like files for tests, fuzz seeds and benchmarks (feature `fixtures`).
//!
//! Each builder writes a tiny file with the container structure of one format: TIFF IFDs,
//! EXIF, a maker note with the fields Imai reads, and real (small) JPEG previews. They carry no
//! sensor data and are not photos; they exist to prove the parsers find what a camera writes.
//! Layouts follow the public format descriptions cited in each parser module.
//!
//! `cargo run -p imai-raw --example gen_fixtures --features fixtures -- <dir>` writes them all.

use std::io::Cursor;

pub use crate::bytes::Endian;
use crate::model::Format;

// ---------------------------------------------------------------------------------------
// JPEG
// ---------------------------------------------------------------------------------------

/// A baseline JPEG of `w` × `h` with a gradient and a bright square at (`mark_x`, `mark_y`).
pub fn jpeg(w: u32, h: u32) -> Vec<u8> {
    jpeg_marked(w, h, None)
}

/// A JPEG with a white 1/8-size square centred at the given pixel, for orientation tests.
pub fn jpeg_marked(w: u32, h: u32, mark: Option<(u32, u32)>) -> Vec<u8> {
    let mut img = image::RgbImage::new(w.max(1), h.max(1));
    let s = (w.min(h) / 8).max(1);
    for (x, y, p) in img.enumerate_pixels_mut() {
        let r = u8::try_from(x * 200 / w.max(1)).unwrap_or(0);
        let g = u8::try_from(y * 200 / h.max(1)).unwrap_or(0);
        *p = image::Rgb([r, g, 60]);
        if let Some((mx, my)) = mark
            && x.abs_diff(mx) < s
            && y.abs_diff(my) < s
        {
            *p = image::Rgb([255, 255, 255]);
        }
    }
    let mut out = Vec::new();
    let enc = image::codecs::jpeg::JpegEncoder::new_with_quality(Cursor::new(&mut out), 85);
    if img.write_with_encoder(enc).is_err() {
        out.clear();
    }
    out
}

/// A JPEG of one colour.
pub fn plain_jpeg(w: u32, h: u32, rgb: [u8; 3]) -> Vec<u8> {
    let img = image::RgbImage::from_pixel(w.max(1), h.max(1), image::Rgb(rgb));
    let mut out = Vec::new();
    let enc = image::codecs::jpeg::JpegEncoder::new_with_quality(Cursor::new(&mut out), 90);
    if img.write_with_encoder(enc).is_err() {
        out.clear();
    }
    out
}

/// Inserts an EXIF APP1 segment (`tiff` is a complete TIFF block) right after SOI.
pub fn with_exif(jpeg: &[u8], tiff: &[u8]) -> Vec<u8> {
    let len = u16::try_from(tiff.len() + 8).unwrap_or(u16::MAX);
    let mut out = Vec::with_capacity(jpeg.len() + tiff.len() + 10);
    out.extend_from_slice(jpeg.get(..2).unwrap_or(&[0xFF, 0xD8]));
    out.extend_from_slice(&[0xFF, 0xE1]);
    out.extend_from_slice(&len.to_be_bytes());
    out.extend_from_slice(b"Exif\0\0");
    out.extend_from_slice(tiff);
    out.extend_from_slice(jpeg.get(2..).unwrap_or(&[]));
    out
}

// ---------------------------------------------------------------------------------------
// TIFF writer
// ---------------------------------------------------------------------------------------

/// A value in a synthetic IFD.
#[derive(Debug, Clone)]
pub enum Val {
    /// BYTE values.
    Byte(Vec<u8>),
    /// SHORT values.
    Short(Vec<u16>),
    /// SSHORT values.
    SShort(Vec<i16>),
    /// LONG values.
    Long(Vec<u32>),
    /// RATIONAL values.
    Rational(Vec<(u32, u32)>),
    /// SRATIONAL values.
    SRational(Vec<(i32, i32)>),
    /// ASCII text (NUL added).
    Ascii(String),
    /// UNDEFINED bytes.
    Undef(Vec<u8>),
    /// A LONG offset to a child IFD written after this one.
    Ifd(Box<Spec>),
    /// LONG offsets to several child IFDs (`SubIFDs`).
    SubIfds(Vec<Spec>),
    /// A LONG offset to a blob appended to the file.
    Blob(Vec<u8>),
    /// An UNDEFINED value holding `prefix` followed by an IFD whose offsets are relative to
    /// the enclosing TIFF (Canon, Sony, Pentax maker notes).
    InlineIfd(Vec<u8>, Box<Spec>),
}

/// A synthetic IFD: (tag, value) pairs, written sorted by tag.
#[derive(Debug, Clone, Default)]
pub struct Spec(pub Vec<(u16, Val)>);

impl Spec {
    /// Adds an entry.
    #[must_use]
    pub fn with(mut self, tag: u16, v: Val) -> Self {
        self.0.push((tag, v));
        self
    }
}

struct W {
    buf: Vec<u8>,
    base: usize,
    endian: Endian,
}

impl W {
    fn u16(&self, v: u16) -> [u8; 2] {
        if self.endian == Endian::Little {
            v.to_le_bytes()
        } else {
            v.to_be_bytes()
        }
    }
    fn u32(&self, v: u32) -> [u8; 4] {
        if self.endian == Endian::Little {
            v.to_le_bytes()
        } else {
            v.to_be_bytes()
        }
    }
    fn rel(&self, abs: usize) -> u32 {
        u32::try_from(abs - self.base).unwrap_or(u32::MAX)
    }
    fn align(&mut self) {
        if self.buf.len() % 2 == 1 {
            self.buf.push(0);
        }
    }
    fn patch(&mut self, at: usize, bytes: &[u8]) {
        self.buf[at..at + bytes.len()].copy_from_slice(bytes);
    }

    /// Writes `spec` at the end of the buffer; returns its offset relative to `base`.
    fn ifd(&mut self, spec: &Spec, next: u32) -> u32 {
        self.align();
        let mut entries = spec.0.clone();
        entries.sort_by_key(|(t, _)| *t);
        let at = self.buf.len();
        let n = entries.len();
        self.buf.resize(at + 2 + 12 * n + 4, 0);
        let count = self.u16(u16::try_from(n).unwrap_or(0));
        self.patch(at, &count);
        let nx = self.u32(next);
        self.patch(at + 2 + 12 * n, &nx);
        for (i, (tag, v)) in entries.iter().enumerate() {
            let e = at + 2 + 12 * i;
            let (typ, cnt, data): (u16, usize, Vec<u8>) = match v {
                Val::Byte(b) => (1, b.len(), b.clone()),
                Val::Short(s) => (3, s.len(), s.iter().flat_map(|&x| self.u16(x)).collect()),
                Val::SShort(s) => (
                    8,
                    s.len(),
                    s.iter()
                        .flat_map(|&x| self.u16(x.cast_unsigned()))
                        .collect(),
                ),
                Val::Long(s) => (4, s.len(), s.iter().flat_map(|&x| self.u32(x)).collect()),
                Val::Rational(s) => (
                    5,
                    s.len(),
                    s.iter()
                        .flat_map(|&(a, b)| [self.u32(a), self.u32(b)].concat())
                        .collect(),
                ),
                Val::SRational(s) => (
                    10,
                    s.len(),
                    s.iter()
                        .flat_map(|&(a, b)| {
                            [self.u32(a.cast_unsigned()), self.u32(b.cast_unsigned())].concat()
                        })
                        .collect(),
                ),
                Val::Ascii(s) => {
                    let mut b = s.as_bytes().to_vec();
                    b.push(0);
                    (2, b.len(), b)
                }
                Val::Undef(b) => (7, b.len(), b.clone()),
                Val::Ifd(child) => {
                    let off = self.ifd(child, 0);
                    (4, 1, self.u32(off).to_vec())
                }
                Val::SubIfds(children) => {
                    let offs: Vec<u32> = children.iter().map(|c| self.ifd(c, 0)).collect();
                    (
                        4,
                        offs.len(),
                        offs.iter().flat_map(|&o| self.u32(o)).collect(),
                    )
                }
                Val::Blob(b) => {
                    self.align();
                    let off = self.rel(self.buf.len());
                    self.buf.extend_from_slice(b);
                    (4, 1, self.u32(off).to_vec())
                }
                Val::InlineIfd(prefix, child) => {
                    self.align();
                    let start = self.buf.len();
                    self.buf.extend_from_slice(prefix);
                    self.ifd(child, 0);
                    let len = self.buf.len() - start;
                    let off = self.rel(start);
                    let typ = self.u16(7);
                    let tg = self.u16(*tag);
                    let c = self.u32(u32::try_from(len).unwrap_or(0));
                    let o = self.u32(off);
                    self.patch(e, &tg);
                    self.patch(e + 2, &typ);
                    self.patch(e + 4, &c);
                    self.patch(e + 8, &o);
                    continue;
                }
            };
            let tg = self.u16(*tag);
            let ty = self.u16(typ);
            let c = self.u32(u32::try_from(cnt).unwrap_or(0));
            self.patch(e, &tg);
            self.patch(e + 2, &ty);
            self.patch(e + 4, &c);
            if data.len() <= 4 {
                let mut inline = data.clone();
                inline.resize(4, 0);
                self.patch(e + 8, &inline);
            } else {
                self.align();
                let off = self.rel(self.buf.len());
                self.buf.extend_from_slice(&data);
                let o = self.u32(off);
                self.patch(e + 8, &o);
            }
        }
        self.rel(at)
    }
}

/// A complete TIFF: header (with `magic`) plus an IFD chain.
pub fn tiff(endian: Endian, magic: u16, ifds: &[Spec]) -> Vec<u8> {
    tiff_with_header(endian, magic, &[], ifds)
}

/// A TIFF whose 8-byte header is followed by `extra` header bytes (CR2's "CR" marker).
pub fn tiff_with_header(endian: Endian, magic: u16, extra: &[u8], ifds: &[Spec]) -> Vec<u8> {
    let mut w = W {
        buf: Vec::new(),
        base: 0,
        endian,
    };
    w.buf.extend_from_slice(if endian == Endian::Little {
        b"II"
    } else {
        b"MM"
    });
    let m = w.u16(magic);
    w.buf.extend_from_slice(&m);
    w.buf.extend_from_slice(&[0; 4]);
    w.buf.extend_from_slice(extra);
    // Write the chain back to front so each IFD knows its successor.
    let mut next = 0u32;
    let mut offsets = Vec::new();
    for spec in ifds.iter().rev() {
        next = w.ifd(spec, next);
        offsets.push(next);
    }
    let first = w.u32(next);
    w.patch(4, &first);
    w.buf
}

/// A maker note that carries its own TIFF header after `prefix` (Nikon type 3: base is the
/// header; Fujifilm and Olympus: base is the start of the note).
pub fn self_relative_note(
    prefix: &[u8],
    endian: Endian,
    base_at_prefix: bool,
    spec: &Spec,
) -> Vec<u8> {
    let mut w = W {
        buf: prefix.to_vec(),
        base: 0,
        endian,
    };
    if !base_at_prefix {
        // Nikon: a TIFF header right after the prefix; offsets relative to that header.
        w.base = w.buf.len();
        w.buf.extend_from_slice(if endian == Endian::Little {
            b"II"
        } else {
            b"MM"
        });
        let m = w.u16(42);
        w.buf.extend_from_slice(&m);
        let eight = w.u32(8);
        w.buf.extend_from_slice(&eight);
    }
    let first = w.ifd(spec, 0);
    if base_at_prefix && prefix.starts_with(b"FUJIFILM") {
        let f = first.to_le_bytes();
        w.patch(8, &f);
    }
    w.buf
}

// ---------------------------------------------------------------------------------------
// What the fixtures record
// ---------------------------------------------------------------------------------------

/// The values every fixture is built with, so tests can check them.
pub mod expect {
    /// ISO in every fixture.
    pub const ISO: u32 = 800;
    /// Exposure time: 1/2000 s.
    pub const SHUTTER: (u32, u32) = (1, 2000);
    /// f/5.6.
    pub const APERTURE: (u32, u32) = (56, 10);
    /// 600 mm.
    pub const FOCAL: (u32, u32) = (600, 1);
    /// −0.7 EV.
    pub const EV: (i32, i32) = (-7, 10);
    /// Capture time.
    pub const DATE: &str = "2026:03:14 06:41:07";
    /// Sub-seconds.
    pub const SUBSEC: &str = "25";
    /// UTC offset.
    pub const OFFSET: &str = "+05:30";
    /// Lens.
    pub const LENS: &str = "NIKKOR Z 600mm f/6.3 VR S";
    /// Preview size.
    pub const PREVIEW: (u32, u32) = (640, 424);
    /// Thumbnail size.
    pub const THUMB: (u32, u32) = (160, 106);
    /// Focus centre in the sensor frame, as fractions: right of centre, a bit high.
    pub const FOCUS: (f64, f64) = (0.75, 0.25);
}

/// How a pretend photo was taken.
#[derive(Debug, Clone)]
pub struct Shot {
    /// ISO.
    pub iso: u16,
    /// Exposure time in seconds, as a fraction.
    pub shutter: (u32, u32),
    /// f-number, as a fraction.
    pub aperture: (u32, u32),
    /// Focal length in mm, as a fraction.
    pub focal: (u32, u32),
    /// Exposure compensation in EV, as a fraction.
    pub ev: (i32, i32),
    /// Capture time, as EXIF writes it.
    pub date: String,
    /// Sub-seconds.
    pub subsec: String,
    /// Lens.
    pub lens: String,
}

impl Default for Shot {
    fn default() -> Self {
        Self {
            iso: u16::try_from(expect::ISO).unwrap_or(0),
            shutter: expect::SHUTTER,
            aperture: expect::APERTURE,
            focal: expect::FOCAL,
            ev: expect::EV,
            date: expect::DATE.into(),
            subsec: expect::SUBSEC.into(),
            lens: expect::LENS.into(),
        }
    }
}

fn exif_ifd(maker: Option<Val>) -> Spec {
    exif_of(&Shot::default(), maker)
}

fn exif_of(shot: &Shot, maker: Option<Val>) -> Spec {
    let mut s = Spec::default()
        .with(0x829A, Val::Rational(vec![shot.shutter]))
        .with(0x829D, Val::Rational(vec![shot.aperture]))
        .with(0x8827, Val::Short(vec![shot.iso]))
        .with(0x9003, Val::Ascii(shot.date.clone()))
        .with(0x9011, Val::Ascii(expect::OFFSET.into()))
        .with(0x9204, Val::SRational(vec![shot.ev]))
        .with(0x920A, Val::Rational(vec![shot.focal]))
        .with(0x9291, Val::Ascii(shot.subsec.clone()))
        .with(0xA434, Val::Ascii(shot.lens.clone()));
    if let Some(m) = maker {
        s = s.with(0x927C, m);
    }
    s
}

fn gps_ifd() -> Spec {
    // 10°19'12" N, 76°57'0" E (Valparai), 1100 m.
    Spec::default()
        .with(1, Val::Ascii("N".into()))
        .with(2, Val::Rational(vec![(10, 1), (19, 1), (12, 1)]))
        .with(3, Val::Ascii("E".into()))
        .with(4, Val::Rational(vec![(76, 1), (57, 1), (0, 1)]))
        .with(5, Val::Byte(vec![0]))
        .with(6, Val::Rational(vec![(1100, 1)]))
}

fn ifd0(make: &str, model: &str, orientation: u16) -> Spec {
    Spec::default()
        .with(0x010F, Val::Ascii(make.into()))
        .with(0x0110, Val::Ascii(model.into()))
        .with(0x0112, Val::Short(vec![orientation]))
}

fn jpeg_pair(spec: Spec, jpeg: Vec<u8>) -> Spec {
    let len = u32::try_from(jpeg.len()).unwrap_or(0);
    spec.with(0x0201, Val::Blob(jpeg))
        .with(0x0202, Val::Long(vec![len]))
}

/// Nikon `AFInfo2` version 0400 (Z8/Z9) with the focus at [`expect::FOCUS`].
pub fn nikon_afinfo2_0400(endian: Endian) -> Vec<u8> {
    let mut b = vec![0u8; 80];
    b[..4].copy_from_slice(b"0400");
    b[4] = 2; // hybrid
    b[5] = 193; // single-point
    b[7] = 1; // AF coordinates available
    let put = |b: &mut Vec<u8>, at: usize, v: u16| {
        let x = if endian == Endian::Little {
            v.to_le_bytes()
        } else {
            v.to_be_bytes()
        };
        b[at..at + 2].copy_from_slice(&x);
    };
    let (fw, fh) = (8256u16, 5504u16);
    put(&mut b, 62, fw);
    put(&mut b, 64, fh);
    put(&mut b, 66, 6192); // 0.75 × 8256
    put(&mut b, 68, 1376); // 0.25 × 5504
    put(&mut b, 70, 400);
    put(&mut b, 72, 400);
    b[74] = 1; // in focus
    b
}

/// Where a maker note keeps `NEFCompression`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NefCompressionTag {
    /// Tag 0x0093 (DSLRs, early Z bodies).
    Classic,
    /// Byte 10 of tag 0x0051, little-endian (Z 8 and newer; real Z 8 files have no 0x0093).
    Z51,
}

/// A Nikon type-3 maker note.
pub fn nikon_note(
    pre_release: bool,
    nef_compression: u16,
    tag: NefCompressionTag,
    preview: Option<Vec<u8>>,
) -> Vec<u8> {
    note(pre_release, nef_compression, tag, preview, true)
}

fn note(
    pre_release: bool,
    nef_compression: u16,
    tag: NefCompressionTag,
    preview: Option<Vec<u8>>,
    focus: bool,
) -> Vec<u8> {
    let e = Endian::Big;
    let shooting_mode = 1 | if pre_release { 1 << 11 } else { 0 };
    let mut s = Spec::default()
        .with(0x0002, Val::Short(vec![0, 800]))
        .with(0x0089, Val::Short(vec![shooting_mode]));
    s = match tag {
        NefCompressionTag::Classic => s.with(0x0093, Val::Short(vec![nef_compression])),
        NefCompressionTag::Z51 => {
            let mut z = vec![0u8; 16];
            z[10..12].copy_from_slice(&nef_compression.to_le_bytes());
            s.with(0x0051, Val::Undef(z))
        }
    };
    let mut s = s.with(0x00A7, Val::Long(vec![123_456]));
    if focus {
        s = s.with(0x00B7, Val::Undef(nikon_afinfo2_0400(e)));
    }
    if let Some(p) = preview {
        s = s.with(0x0011, Val::Ifd(Box::new(jpeg_pair(Spec::default(), p))));
    }
    self_relative_note(b"Nikon\0\x02\x11\0\0", e, false, &s)
}

/// Nikon Z 8 NEF: thumbnail in IFD0, full-size JPEG in `SubIFD0`, `PreviewIFD` in the maker note.
pub fn nef(orientation: u16, nef_compression: u16) -> Vec<u8> {
    let (pw, ph) = expect::PREVIEW;
    nef_with(
        orientation,
        nef_compression,
        jpeg(pw, ph),
        jpeg(320, 212),
        jpeg(expect::THUMB.0, expect::THUMB.1),
    )
}

/// [`nef`] with given JPEGs as its full-size preview, maker-note preview (320 × 212) and
/// thumbnail (160 × 106), for pictures that look like photos, as in the app's screenshots.
pub fn nef_with(
    orientation: u16,
    nef_compression: u16,
    preview: Vec<u8>,
    note_preview: Vec<u8>,
    thumbnail: Vec<u8>,
) -> Vec<u8> {
    let note = nikon_note(
        false,
        nef_compression,
        NefCompressionTag::Z51,
        Some(note_preview),
    );
    nef_of(orientation, preview, thumbnail, note, &Shot::default())
}

/// A NEF around a photo's own JPEGs, taken as `shot` says, with no focus point recorded: to
/// try the app on pretend RAW files that look like photos.
pub fn nef_shot(preview: Vec<u8>, note_preview: Vec<u8>, thumb: Vec<u8>, shot: &Shot) -> Vec<u8> {
    let note = note(
        false,
        13, // High Efficiency
        NefCompressionTag::Z51,
        Some(note_preview),
        false,
    );
    nef_of(1, preview, thumb, note, shot)
}

fn nef_of(
    orientation: u16,
    preview: Vec<u8>,
    thumbnail: Vec<u8>,
    note: Vec<u8>,
    shot: &Shot,
) -> Vec<u8> {
    let sub0 = jpeg_pair(Spec::default().with(0x00FE, Val::Long(vec![1])), preview);
    let raw = Spec::default()
        .with(0x00FE, Val::Long(vec![0]))
        .with(0x0103, Val::Short(vec![34713]))
        .with(0x0111, Val::Long(vec![8]))
        .with(0x0117, Val::Long(vec![16]));
    let i0 = jpeg_pair(
        ifd0("NIKON CORPORATION", "NIKON Z 8", orientation),
        thumbnail,
    )
    .with(0x014A, Val::SubIfds(vec![sub0, raw]))
    .with(
        0x8769,
        Val::Ifd(Box::new(exif_of(shot, Some(Val::Undef(note))))),
    )
    .with(0x8825, Val::Ifd(Box::new(gps_ifd())));
    tiff(Endian::Little, 42, &[i0])
}

/// A standalone Nikon JPEG (e.g. a pre-release capture frame) with EXIF, maker note and an
/// EXIF thumbnail.
pub fn nikon_jpeg(pre_release: bool) -> Vec<u8> {
    let (pw, ph) = expect::PREVIEW;
    let note = nikon_note(pre_release, 0, NefCompressionTag::Classic, None);
    let i0 = ifd0("NIKON CORPORATION", "NIKON Z 8", 1)
        .with(0x8769, Val::Ifd(Box::new(exif_ifd(Some(Val::Undef(note))))));
    let i1 = jpeg_pair(
        Spec::default().with(0x0103, Val::Short(vec![6])),
        jpeg(expect::THUMB.0, expect::THUMB.1),
    );
    let exif = tiff(Endian::Big, 42, &[i0, i1]);
    with_exif(&jpeg(pw, ph), &exif)
}

/// Canon `AFInfo2` with 3 points; point 1 is in focus at [`expect::FOCUS`].
pub fn canon_afinfo2() -> Vec<i16> {
    let (fw, fh) = (6000i16, 4000i16);
    let n = 3i16;
    // x relative to centre; y positive upward.
    let x = 1500; // 0.75 × 6000 − 3000
    let y = 1000; // 2000 − 0.25 × 4000
    let mut v = vec![0, 1, n, n, fw, fh, fw, fh];
    v.extend([100, 300, 100]); // widths
    v.extend([100, 300, 100]); // heights
    v.extend([-1000, x, 1000]); // x
    v.extend([0, y, 0]); // y
    v.push(0b010); // in focus: point 1
    v.push(0b010); // selected
    v
}

fn canon_note() -> Spec {
    let mut cs = vec![0i16; 30];
    cs[5] = 1; // continuous drive
    Spec::default()
        .with(0x0001, Val::SShort(cs))
        // Cameras write AFInfo2 as unsigned SHORTs even though the positions are signed.
        .with(
            0x0026,
            Val::Short(
                canon_afinfo2()
                    .into_iter()
                    .map(i16::cast_unsigned)
                    .collect(),
            ),
        )
        .with(0x0095, Val::Ascii("RF100-500mm F4.5-7.1 L IS USM".into()))
}

/// Canon CR2: full-size JPEG as IFD0's strip, thumbnail in IFD1.
pub fn cr2(orientation: u16) -> Vec<u8> {
    let (pw, ph) = expect::PREVIEW;
    let big = jpeg(pw, ph);
    let len = u32::try_from(big.len()).unwrap_or(0);
    let i0 = ifd0("Canon", "Canon EOS 5D Mark IV", orientation)
        .with(0x0103, Val::Short(vec![6]))
        .with(0x0111, Val::Blob(big))
        .with(0x0117, Val::Long(vec![len]))
        .with(
            0x8769,
            Val::Ifd(Box::new(exif_ifd(Some(Val::InlineIfd(
                vec![],
                Box::new(canon_note()),
            ))))),
        );
    let i1 = jpeg_pair(Spec::default(), jpeg(expect::THUMB.0, expect::THUMB.1));
    tiff_with_header(Endian::Little, 42, b"CR\x02\0\0\0\0\0", &[i0, i1])
}

fn bmff_box(kind: [u8; 4], body: &[u8]) -> Vec<u8> {
    let mut v = u32::try_from(body.len() + 8)
        .unwrap_or(0)
        .to_be_bytes()
        .to_vec();
    v.extend_from_slice(&kind);
    v.extend_from_slice(body);
    v
}

fn bmff_uuid(uuid: &[u8; 16], body: &[u8]) -> Vec<u8> {
    let mut b = uuid.to_vec();
    b.extend_from_slice(body);
    bmff_box(*b"uuid", &b)
}

/// Canon CR3: CMT1–4 TIFFs and THMB in the Canon uuid box, PRVW in the preview uuid box,
/// full-size JPEG as track 1's sample in `mdat`.
pub fn cr3(orientation: u16) -> Vec<u8> {
    let canon_uuid = [
        0x85, 0xC0, 0xB6, 0x87, 0x82, 0x0F, 0x11, 0xE0, 0x81, 0x11, 0xF4, 0xCE, 0x46, 0x2B, 0x6A,
        0x48,
    ];
    let prev_uuid = [
        0xEA, 0xF4, 0x2B, 0x5E, 0x1C, 0x98, 0x4B, 0x88, 0xB9, 0xFB, 0xB7, 0xDC, 0x40, 0x6E, 0x4D,
        0x16,
    ];
    let (pw, ph) = expect::PREVIEW;
    let full = jpeg(pw, ph);
    let prvw_jpeg = jpeg(320, 212);
    let thmb_jpeg = jpeg(expect::THUMB.0, expect::THUMB.1);

    let cmt1 = tiff(
        Endian::Little,
        42,
        &[ifd0("Canon", "Canon EOS R5", orientation)],
    );
    let cmt2 = tiff(Endian::Little, 42, &[exif_ifd(None)]);
    let cmt3 = tiff(Endian::Little, 42, &[canon_note()]);
    let cmt4 = tiff(Endian::Little, 42, &[gps_ifd()]);
    let mut thmb = vec![0u8; 16];
    thmb.extend_from_slice(&thmb_jpeg);
    let canon_box = bmff_uuid(
        &canon_uuid,
        &[
            bmff_box(*b"CMT1", &cmt1),
            bmff_box(*b"CMT2", &cmt2),
            bmff_box(*b"CMT3", &cmt3),
            bmff_box(*b"CMT4", &cmt4),
            bmff_box(*b"THMB", &thmb),
        ]
        .concat(),
    );
    let trak = |offset: u64| {
        let mut stsz = vec![0u8; 4];
        stsz.extend_from_slice(&u32::try_from(full.len()).unwrap_or(0).to_be_bytes());
        stsz.extend_from_slice(&1u32.to_be_bytes());
        let mut co64 = vec![0u8; 4];
        co64.extend_from_slice(&1u32.to_be_bytes());
        co64.extend_from_slice(&offset.to_be_bytes());
        let stbl = bmff_box(
            *b"stbl",
            &[bmff_box(*b"stsz", &stsz), bmff_box(*b"co64", &co64)].concat(),
        );
        bmff_box(*b"trak", &bmff_box(*b"mdia", &bmff_box(*b"minf", &stbl)))
    };
    let ftyp = bmff_box(*b"ftyp", b"crx \0\0\0\x01crx isom");
    let mut prvw = vec![0u8; 16];
    prvw.extend_from_slice(&prvw_jpeg);
    let mut prev_body = vec![0u8; 8];
    prev_body.extend_from_slice(&bmff_box(*b"PRVW", &prvw));
    let prev = bmff_uuid(&prev_uuid, &prev_body);
    let moov_len = bmff_box(*b"moov", &[canon_box.clone(), trak(0)].concat()).len();
    let jpeg_at = (ftyp.len() + moov_len + prev.len() + 8) as u64;
    let moov = bmff_box(*b"moov", &[canon_box, trak(jpeg_at)].concat());
    [ftyp, moov, prev, bmff_box(*b"mdat", &full)].concat()
}

fn sony_note() -> Spec {
    Spec::default()
        .with(0x2027, Val::Short(vec![8640, 5760, 6480, 1440])) // 0.75, 0.25
        .with(0x2037, Val::Short(vec![300, 300, 1])) // width, height, valid
        .with(0xB049, Val::Short(vec![2]))
        .with(0xB04A, Val::Short(vec![3]))
}

/// Sony ARW: preview in IFD0, thumbnail in IFD1.
pub fn arw(orientation: u16) -> Vec<u8> {
    let (pw, ph) = expect::PREVIEW;
    let i0 = jpeg_pair(ifd0("SONY", "ILCE-1", orientation), jpeg(pw, ph)).with(
        0x8769,
        Val::Ifd(Box::new(exif_ifd(Some(Val::InlineIfd(
            b"SONY DSC \0\0\0".to_vec(),
            Box::new(sony_note()),
        ))))),
    );
    let i1 = jpeg_pair(Spec::default(), jpeg(expect::THUMB.0, expect::THUMB.1));
    tiff(Endian::Little, 42, &[i0, i1])
}

/// Fujifilm RAF: header plus an embedded JPEG whose EXIF has the Fujifilm maker note.
pub fn raf(orientation: u16) -> Vec<u8> {
    let (pw, ph) = expect::PREVIEW;
    let fuji = Spec::default()
        .with(0x1101, Val::Short(vec![4]))
        .with(0x1103, Val::Long(vec![2]));
    let note = self_relative_note(b"FUJIFILM\0\0\0\0", Endian::Little, true, &fuji);
    let i0 = ifd0("FUJIFILM", "X-H2S", orientation)
        .with(0x8769, Val::Ifd(Box::new(exif_ifd(Some(Val::Undef(note))))));
    let i1 = jpeg_pair(Spec::default(), jpeg(expect::THUMB.0, expect::THUMB.1));
    let exif = tiff(Endian::Little, 42, &[i0, i1]);
    let embedded = with_exif(&jpeg(pw, ph), &exif);
    let mut f = b"FUJIFILMCCD-RAW 0201FF383501".to_vec();
    let mut name = b"X-H2S".to_vec();
    name.resize(32, 0);
    f.extend_from_slice(&name);
    f.resize(84, 0);
    let off = 160u32;
    f.extend_from_slice(&off.to_be_bytes());
    f.extend_from_slice(&u32::try_from(embedded.len()).unwrap_or(0).to_be_bytes());
    f.resize(160, 0);
    f.extend_from_slice(&embedded);
    f
}

/// A DNG: JPEG preview as a strip in IFD0 (`NewSubFileType` 1), raw in a `SubIFD` whose strip is
/// lossless JPEG (must not be taken as a preview).
pub fn dng(orientation: u16) -> Vec<u8> {
    let (pw, ph) = expect::PREVIEW;
    let big = jpeg(pw, ph);
    let len = u32::try_from(big.len()).unwrap_or(0);
    let lossless = vec![
        0xFF, 0xD8, 0xFF, 0xC3, 0, 11, 16, 0x10, 0, 0x18, 0, 1, 1, 0x11, 0, 0xFF, 0xD9,
    ];
    let raw = Spec::default()
        .with(0x00FE, Val::Long(vec![0]))
        .with(0x0103, Val::Short(vec![7]))
        .with(0x0111, Val::Blob(lossless.clone()))
        .with(
            0x0117,
            Val::Long(vec![u32::try_from(lossless.len()).unwrap_or(0)]),
        );
    let i0 = ifd0("Google", "Pixel 9 Pro", orientation)
        .with(0x00FE, Val::Long(vec![1]))
        .with(0x0103, Val::Short(vec![7]))
        .with(0x0111, Val::Blob(big))
        .with(0x0117, Val::Long(vec![len]))
        .with(0x014A, Val::SubIfds(vec![raw]))
        .with(0xC612, Val::Byte(vec![1, 6, 0, 0]))
        .with(0x8769, Val::Ifd(Box::new(exif_ifd(None))));
    tiff(Endian::Little, 42, &[i0])
}

/// OM System ORF: "IIRO" header; preview in the Olympus maker note's `CameraSettings` IFD.
pub fn orf(orientation: u16) -> Vec<u8> {
    let (pw, ph) = expect::PREVIEW;
    let cs = jpeg_pair(
        Spec::default().with(0x0100, Val::Long(vec![1])),
        jpeg(pw, ph),
    );
    // Renumber the preview tags to the Olympus ones (0x0101 start, 0x0102 length).
    let cs = Spec(
        cs.0.into_iter()
            .map(|(t, v)| {
                (
                    match t {
                        0x0201 => 0x0101,
                        0x0202 => 0x0102,
                        t => t,
                    },
                    v,
                )
            })
            .collect(),
    );
    let note = self_relative_note(
        b"OLYMPUS\0II\x03\0",
        Endian::Little,
        true,
        &Spec::default().with(0x2020, Val::Ifd(Box::new(cs))),
    );
    let i0 = ifd0("OM Digital Solutions", "OM-1", orientation)
        .with(0x8769, Val::Ifd(Box::new(exif_ifd(Some(Val::Undef(note))))));
    let i1 = jpeg_pair(Spec::default(), jpeg(expect::THUMB.0, expect::THUMB.1));
    tiff(Endian::Little, 0x4F52, &[i0, i1])
}

/// Panasonic RW2: "IIU" header; full JPEG (with its own EXIF) in IFD0 tag 0x002E.
pub fn rw2(orientation: u16) -> Vec<u8> {
    let (pw, ph) = expect::PREVIEW;
    let i0e =
        ifd0("Panasonic", "DC-G9M2", orientation).with(0x8769, Val::Ifd(Box::new(exif_ifd(None))));
    let exif = tiff(Endian::Little, 42, &[i0e]);
    let embedded = with_exif(&jpeg(pw, ph), &exif);
    let i0 = ifd0("Panasonic", "DC-G9M2", orientation).with(0x002E, Val::Undef(embedded));
    tiff(Endian::Little, 0x55, &[i0])
}

/// Pentax PEF: preview in the "AOC" maker note.
pub fn pef(orientation: u16) -> Vec<u8> {
    let (pw, ph) = expect::PREVIEW;
    let big = jpeg(pw, ph);
    let len = u32::try_from(big.len()).unwrap_or(0);
    let note = Spec::default()
        .with(0x0003, Val::Long(vec![len]))
        .with(0x0004, Val::Blob(big));
    let i0 = ifd0(
        "RICOH IMAGING COMPANY, LTD.",
        "PENTAX K-3 Mark III",
        orientation,
    )
    .with(
        0x8769,
        Val::Ifd(Box::new(exif_ifd(Some(Val::InlineIfd(
            b"AOC\0II".to_vec(),
            Box::new(note),
        ))))),
    );
    let i1 = jpeg_pair(Spec::default(), jpeg(expect::THUMB.0, expect::THUMB.1));
    tiff(Endian::Little, 42, &[i0, i1])
}

/// One fixture of every container, upright, as (format, file name, bytes).
pub fn all() -> Vec<(Format, &'static str, Vec<u8>)> {
    vec![
        (Format::Nef, "z8.nef", nef(1, 3)),
        (Format::Nef, "z8-he-star.nef", nef(1, 14)),
        (Format::Cr2, "5d4.cr2", cr2(1)),
        (Format::Cr3, "r5.cr3", cr3(1)),
        (Format::Arw, "a1.arw", arw(1)),
        (Format::Raf, "xh2s.raf", raf(1)),
        (Format::Dng, "pixel.dng", dng(1)),
        (Format::Orf, "om1.orf", orf(1)),
        (Format::Rw2, "g9m2.rw2", rw2(1)),
        (Format::Pef, "k3iii.pef", pef(1)),
        (Format::Jpeg, "z8-prerelease.jpg", nikon_jpeg(true)),
    ]
}

/// A Z8-sized NEF for benchmarks: an 8256 × 5504 full-size JPEG in `SubIFD0`.
pub fn big_nef() -> Vec<u8> {
    let sub0 = jpeg_pair(
        Spec::default().with(0x00FE, Val::Long(vec![0])),
        jpeg(8256, 5504),
    );
    let note = nikon_note(false, 3, NefCompressionTag::Classic, Some(jpeg(640, 424)));
    let i0 = jpeg_pair(ifd0("NIKON CORPORATION", "NIKON Z 8", 1), jpeg(160, 106))
        .with(0x014A, Val::SubIfds(vec![sub0]))
        .with(0x8769, Val::Ifd(Box::new(exif_ifd(Some(Val::Undef(note))))));
    let mut f = tiff(Endian::Little, 42, &[i0]);
    // Pad to a realistic NEF size so the mapping is as large as a real file's.
    f.resize(f.len() + 40 * 1024 * 1024, 0);
    f
}

// ---------------------------------------------------------------------------------------
// More formats: the TIFF family by maker, and the non-TIFF containers
// ---------------------------------------------------------------------------------------

/// A TIFF-family raw with the preview in IFD0, a thumbnail in IFD1 and full EXIF (the layout
/// most makers use: NRW, SRW, IIQ, MOS, MEF, 3FR/FFF, ERF, KDC).
pub fn tiff_family(make: &str, model: &str, orientation: u16) -> Vec<u8> {
    let (pw, ph) = expect::PREVIEW;
    let i0 = jpeg_pair(ifd0(make, model, orientation), jpeg(pw, ph))
        .with(0x8769, Val::Ifd(Box::new(exif_ifd(None))));
    let i1 = jpeg_pair(Spec::default(), jpeg(expect::THUMB.0, expect::THUMB.1));
    tiff(Endian::Little, 42, &[i0, i1])
}

/// Leica RWL: Panasonic-style ("IIU"), full JPEG in IFD0 tag 0x002E.
pub fn rwl(orientation: u16) -> Vec<u8> {
    let (pw, ph) = expect::PREVIEW;
    let i0e =
        ifd0("LEICA", "D-LUX 7", orientation).with(0x8769, Val::Ifd(Box::new(exif_ifd(None))));
    let embedded = with_exif(&jpeg(pw, ph), &tiff(Endian::Little, 42, &[i0e]));
    tiff(
        Endian::Little,
        0x55,
        &[ifd0("LEICA", "D-LUX 7", orientation).with(0x002E, Val::Undef(embedded))],
    )
}

/// An older raw whose only preview is uncompressed 8-bit RGB in IFD0 (Kodak style).
pub fn rgb_only(w: u32, h: u32) -> Vec<u8> {
    let mut px = Vec::with_capacity((w * h * 3) as usize);
    for y in 0..h {
        for x in 0..w {
            px.extend_from_slice(&[
                u8::try_from(x % 256).unwrap_or(0),
                u8::try_from(y % 256).unwrap_or(0),
                90,
            ]);
        }
    }
    let len = u32::try_from(px.len()).unwrap_or(0);
    let i0 = ifd0("EASTMAN KODAK COMPANY", "KODAK DCS Pro 14N", 1)
        .with(0x0100, Val::Long(vec![w]))
        .with(0x0101, Val::Long(vec![h]))
        .with(0x0102, Val::Short(vec![8, 8, 8]))
        .with(0x0103, Val::Short(vec![1]))
        .with(0x0106, Val::Short(vec![2]))
        .with(0x0111, Val::Blob(px))
        .with(0x0115, Val::Short(vec![3]))
        .with(0x0117, Val::Long(vec![len]))
        .with(0x8769, Val::Ifd(Box::new(exif_ifd(None))));
    tiff(Endian::Little, 42, &[i0])
}

/// Minolta MRW: PRD and TTW blocks; the maker note's thumbnail starts with the wrong byte.
pub fn mrw() -> Vec<u8> {
    let mut thumb = jpeg(expect::PREVIEW.0, expect::PREVIEW.1);
    thumb[0] = 0x00;
    let len = u32::try_from(thumb.len()).unwrap_or(0);
    let note = Spec::default()
        .with(0x0088, Val::Blob(thumb))
        .with(0x0089, Val::Long(vec![len]));
    let i0 = ifd0("KONICA MINOLTA", "DYNAX 7D", 1).with(
        0x8769,
        Val::Ifd(Box::new(exif_ifd(Some(Val::InlineIfd(
            vec![],
            Box::new(note),
        ))))),
    );
    let ttw = tiff(Endian::Big, 42, &[i0]);
    let block = |name: &[u8; 4], body: &[u8]| {
        let mut v = name.to_vec();
        v.extend_from_slice(&u32::try_from(body.len()).unwrap_or(0).to_be_bytes());
        v.extend_from_slice(body);
        v
    };
    let blocks = [block(b"\0PRD", &[0; 24]), block(b"\0TTW", &ttw)].concat();
    let mut f = b"\0MRM".to_vec();
    f.extend_from_slice(&u32::try_from(blocks.len()).unwrap_or(0).to_be_bytes());
    f.extend_from_slice(&blocks);
    f.extend_from_slice(&[0; 64]); // stands in for the raw data
    f
}

/// One CIFF heap: `items` are (tag, data); in-entry values (tag bit 14 set) must be ≤ 8 bytes.
fn ciff_heap(items: &[(u16, Vec<u8>)]) -> Vec<u8> {
    let mut data = Vec::new();
    let mut entries = Vec::new();
    for (tag, value) in items {
        let mut e = tag.to_le_bytes().to_vec();
        if tag & 0xC000 == 0x4000 {
            let mut v = value.clone();
            v.resize(8, 0);
            e.extend_from_slice(&v);
        } else {
            e.extend_from_slice(&u32::try_from(value.len()).unwrap_or(0).to_le_bytes());
            e.extend_from_slice(&u32::try_from(data.len()).unwrap_or(0).to_le_bytes());
            data.extend_from_slice(value);
        }
        entries.push(e);
    }
    let dir_at = u32::try_from(data.len()).unwrap_or(0);
    data.extend_from_slice(&u16::try_from(entries.len()).unwrap_or(0).to_le_bytes());
    for e in entries {
        data.extend_from_slice(&e);
    }
    data.extend_from_slice(&dir_at.to_le_bytes());
    data
}

/// Canon CRW (CIFF): `JpgFromRaw` in the root heap; make/model, time and rotation in a sub-heap.
pub fn crw(rotation: i32) -> Vec<u8> {
    let mut info = vec![0u8; 28];
    info[12..16].copy_from_slice(&rotation.to_le_bytes());
    let props = ciff_heap(&[
        (0x080A, b"Canon\0Canon EOS 300D DIGITAL\0".to_vec()),
        (0x580E, 1_773_470_467u32.to_le_bytes().to_vec()),
        (0x1810, info),
    ]);
    let root = ciff_heap(&[
        (0x2007, jpeg(expect::PREVIEW.0, expect::PREVIEW.1)),
        (0x300A, props),
    ]);
    let mut f = b"II".to_vec();
    f.extend_from_slice(&26u32.to_le_bytes());
    f.extend_from_slice(b"HEAPCCDR");
    f.extend_from_slice(&0x0001_0002u32.to_le_bytes());
    f.extend_from_slice(&[0; 8]);
    f.extend_from_slice(&root);
    f
}

/// Sigma X3F: an IMA2 JPEG preview section and a PROP section.
pub fn x3f() -> Vec<u8> {
    let le = |v: u32| v.to_le_bytes();
    let jpg = jpeg(expect::PREVIEW.0, expect::PREVIEW.1);
    let mut ima = b"SECi".to_vec();
    for v in [0x0002_0000, 2, 18, expect::PREVIEW.0, expect::PREVIEW.1, 0] {
        ima.extend_from_slice(&le(v));
    }
    ima.extend_from_slice(&jpg);
    let props = [
        ("CAMMANUF", "SIGMA"),
        ("CAMMODEL", "SIGMA DP2 Merrill"),
        ("TIME", "1773470467"),
        ("ISO", "800"),
        ("APERTURE", "5.6"),
        ("SHUTTER", "0.0005"),
        ("FLENGTH", "30"),
    ];
    let mut chars: Vec<u16> = Vec::new();
    let mut table = Vec::new();
    for (n, v) in props {
        table.push(u32::try_from(chars.len()).unwrap_or(0));
        chars.extend(n.encode_utf16());
        chars.push(0);
        table.push(u32::try_from(chars.len()).unwrap_or(0));
        chars.extend(v.encode_utf16());
        chars.push(0);
    }
    let mut prop = b"SECp".to_vec();
    for v in [
        0x0002_0000,
        u32::try_from(props.len()).unwrap_or(0),
        0,
        0,
        u32::try_from(chars.len()).unwrap_or(0),
    ] {
        prop.extend_from_slice(&le(v));
    }
    for v in table {
        prop.extend_from_slice(&le(v));
    }
    for c in chars {
        prop.extend_from_slice(&c.to_le_bytes());
    }
    let mut f = b"FOVb".to_vec();
    f.resize(256, 0);
    let ima_at = u32::try_from(f.len()).unwrap_or(0);
    f.extend_from_slice(&ima);
    let prop_at = u32::try_from(f.len()).unwrap_or(0);
    f.extend_from_slice(&prop);
    let dir_at = u32::try_from(f.len()).unwrap_or(0);
    f.extend_from_slice(b"SECd");
    f.extend_from_slice(&le(0x0002_0000));
    f.extend_from_slice(&le(2));
    for (off, len, kind) in [(ima_at, ima.len(), b"IMA2"), (prop_at, prop.len(), b"PROP")] {
        f.extend_from_slice(&le(off));
        f.extend_from_slice(&le(u32::try_from(len).unwrap_or(0)));
        f.extend_from_slice(kind);
    }
    f.extend_from_slice(&le(dir_at));
    f
}

/// One fixture of every further format, as (format, file name, bytes). Unlike [`all`], their
/// metadata varies with what each format records.
pub fn extra() -> Vec<(Format, &'static str, Vec<u8>)> {
    vec![
        (
            Format::Nrw,
            "p7800.nrw",
            tiff_family("NIKON", "COOLPIX P7800", 1),
        ),
        (Format::Srw, "nx1.srw", tiff_family("SAMSUNG", "NX1", 1)),
        (
            Format::Iiq,
            "iq4.iiq",
            tiff_family("Phase One", "IQ4 150MP", 1),
        ),
        (Format::Mos, "credo.mos", tiff_family("Leaf", "Credo 80", 1)),
        (Format::Mef, "zd.mef", tiff_family("Mamiya", "ZD", 1)),
        (
            Format::Fff,
            "x2d.3fr",
            tiff_family("Hasselblad", "X2D 100C", 1),
        ),
        (
            Format::Erf,
            "rd1.erf",
            tiff_family("SEIKO EPSON CORP.", "R-D1", 1),
        ),
        (Format::Kdc, "14n.dcr", rgb_only(320, 212)),
        (Format::Rwl, "dlux7.rwl", rwl(1)),
        (Format::Mrw, "7d.mrw", mrw()),
        (Format::Crw, "300d.crw", crw(0)),
        (Format::X3f, "dp2m.x3f", x3f()),
    ]
}
