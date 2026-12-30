// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! One photo in, a suggestion out: find the subject, embed it once, route it to a group, name
//! the species within that group, and say how sure we are.
//!
//! Status rules (same thresholds as Imai 1.x): a species is *identified* (sorted without asking)
//! only when its probability is at least 0.60, the runner-up is at least 0.20 behind, the
//! group is not in doubt (the router was sure, or the species wins against both groups' lists),
//! the subject was found by the detector, and the species is not
//! unusual for the place. Everything else that shows an animal is *check*.

use std::collections::BTreeMap;
use std::path::Path;

use crate::IdError;
use crate::detector::{self, Detection};
use crate::image::{Box4, Rgb, clip_input, crop, square_around};
use crate::model::{Model, Tensor, output};
use crate::npy::{self, Matrix, normalise};
use crate::pack::{DetectorSpec, EncoderSpec, Group, GroupState, Pack};
use crate::taxonomy::{Species, Taxonomy};

/// Tunable thresholds.
#[derive(Debug, Clone, PartialEq)]
pub struct EngineConfig {
    /// Detector confidence for an animal.
    pub detector_threshold: f32,
    /// Context around the animal, as a fraction of its size, each side.
    pub crop_padding: f64,
    /// Guesses kept.
    pub top_k: usize,
    /// Below this the photo goes to "check".
    pub sure_probability: f32,
    /// … or if the runner-up is this close.
    pub sure_margin: f32,
    /// When the detector finds nothing, crops around the focus point at these sizes (fractions
    /// of the photo's short side): butterflies and small insects are often missed.
    pub focus_crops: [f64; 2],
    /// Name birds and mammals only, and call every other animal "Others". [`Engine::load`] turns
    /// it on unless another group is ready.
    pub others: bool,
}

impl Default for EngineConfig {
    fn default() -> Self {
        Self {
            detector_threshold: 0.2,
            // Tested on 73 photos at 0 to 0.8: 0.4 routes best and names birds as well as any.
            crop_padding: 0.4,
            top_k: 3,
            sure_probability: 0.60,
            sure_margin: 0.20,
            focus_crops: [0.30, 0.12],
            others: false,
        }
    }
}

/// Embeddings of one animal seconds apart are closer than this; of two animals, seldom.
const SAME_SUBJECT: f32 = 0.70;

/// The outcome.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Status {
    /// Sure enough to sort without asking.
    Identified,
    /// An animal, but look at it.
    Check,
    /// No animal found.
    NoAnimal,
}

impl Status {
    /// "identified", "check", "no animal".
    pub fn label(self) -> &'static str {
        match self {
            Self::Identified => "identified",
            Self::Check => "check",
            Self::NoAnimal => "no animal",
        }
    }
}

/// What the subject was named as.
#[derive(Debug, Clone, PartialEq)]
pub enum Subject {
    /// A species of a group (see the guesses).
    Species(Group),
    /// An insect other than a butterfly, named to its order.
    Insect {
        /// Scientific order, e.g. "Odonata".
        order: String,
        /// English name, e.g. "Dragonflies and damselflies".
        name: String,
        /// The order's probability.
        probability: f32,
    },
    /// The router named a group whose pack is off or not installed.
    GroupOnly(Group),
    /// An animal outside every group (a spider, a snail…); with [`EngineConfig::others`], every
    /// one that is neither bird nor mammal.
    OtherAnimal,
    /// Nothing.
    Nothing,
}

/// How the subject was found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FoundBy {
    /// `MegaDetector`.
    Detector,
    /// A crop around the camera's focus point.
    FocusPoint,
    /// The middle or the whole of the frame: the detector and the focus point gave nothing.
    Frame,
    /// Not found.
    None,
}

/// One guess.
#[derive(Debug, Clone, PartialEq)]
pub struct Guess {
    /// The species.
    pub species: Species,
    /// Its index in the group's list.
    pub index: usize,
    /// Its probability within the group.
    pub probability: f32,
}

/// A suggestion for one photo.
#[derive(Debug, Clone, PartialEq)]
pub struct Identification {
    /// Identified, check or no animal.
    pub status: Status,
    /// What it was named as.
    pub subject: Subject,
    /// Top species (best first), when the subject is a species.
    pub guesses: Vec<Guess>,
    /// The router's top labels with probabilities.
    pub route: Vec<(String, f32)>,
    /// The subject, in the photo's pixels.
    pub bbox: Option<Box4>,
    /// How it was found.
    pub found_by: FoundBy,
    /// Animals the detector found.
    pub animals_in_frame: usize,
    /// The detector saw no animal but perhaps a person (monkeys are often taken for one). Such a
    /// photo is named here as usual but never sent to anyone.
    pub perhaps_person: bool,
    /// Why it is "check", in words.
    pub note: String,
    /// Whether the best guess is on the place's list (`None` without a place).
    pub expected_here: Option<bool>,
    /// The image embedding (normalised), kept for search and re-scoring.
    pub embedding: Vec<f32>,
}

impl Identification {
    pub(crate) fn nothing(note: &str) -> Self {
        Self {
            status: Status::NoAnimal,
            subject: Subject::Nothing,
            guesses: Vec::new(),
            route: Vec::new(),
            bbox: None,
            found_by: FoundBy::None,
            animals_in_frame: 0,
            perhaps_person: false,
            note: note.into(),
            expected_here: None,
            embedding: Vec::new(),
        }
    }

    /// The best guess.
    pub fn best(&self) -> Option<&Guess> {
        self.guesses.first()
    }

    /// How sure the router is that this is neither bird nor mammal, of its top labels.
    pub fn others(&self) -> f32 {
        let of = |l: &str| matches!(route_of(l), Route::Group(g) if Group::NAMED.contains(&g));
        self.route
            .iter()
            .filter(|(l, _)| !of(l) && route_of(l) != Route::Nothing)
            .map(|(_, p)| p)
            .sum()
    }

    /// One line for the user: "Indian Pitta (Pitta brachyura) 92%", "Insect: Odonata".
    pub fn headline(&self) -> String {
        match (&self.subject, self.best()) {
            (Subject::Species(_), Some(g)) => format!(
                "{} ({}) {:.0}%",
                g.species.common,
                g.species.scientific,
                g.probability * 100.0
            ),
            (Subject::Insect { order, name, .. }, _) => format!("Insect: {name} ({order})"),
            (Subject::GroupOnly(g), _) => format!("{g} (no species list installed)"),
            (Subject::OtherAnimal, _) => "Others".into(),
            _ => "No animal".into(),
        }
    }
}

/// What the detector did not find is never sorted without asking.
fn not_without_asking(r: &mut Identification) {
    let why = match r.found_by {
        FoundBy::FocusPoint => "found only by the focus point",
        FoundBy::Frame => "found only by looking at the whole frame",
        FoundBy::Detector | FoundBy::None => return,
    };
    if r.status == Status::Identified {
        r.status = Status::Check;
        r.note = why.into();
    }
}

/// Where each label of the router leads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Route {
    Group(Group),
    Insect,
    Other,
    Nothing,
}

fn route_of(label: &str) -> Route {
    match label.trim().to_lowercase().as_str() {
        "bird" => Route::Group(Group::Birds),
        "mammal" => Route::Group(Group::Mammals),
        "reptile" => Route::Group(Group::Reptiles),
        "amphibian" => Route::Group(Group::Amphibians),
        "butterfly" => Route::Group(Group::Butterflies),
        "moth" | "other insect" | "insect" => Route::Insect,
        "no animal" | "nothing" | "empty" => Route::Nothing,
        _ => Route::Other,
    }
}

/// Softmax in float32, as numpy does it.
pub fn softmax(x: &[f32]) -> Vec<f32> {
    let m = x.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let e: Vec<f32> = x.iter().map(|v| (v - m).exp()).collect();
    let s: f32 = e.iter().sum();
    e.iter().map(|v| v / s).collect()
}

fn dot(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

/// Each label once, in order of first appearance, with the best of its prompts' logits: a label
/// may have several prompts (a dragonfly and a beetle are both "other insect"), and a photo
/// needs to match only one of them.
fn best_per_label<'a>(labels: &'a [String], logits: &[f32]) -> Vec<(&'a str, f32)> {
    let mut out: Vec<(&str, f32)> = Vec::new();
    for (label, &v) in labels.iter().zip(logits) {
        match out.iter_mut().find(|(l, _)| *l == label.as_str()) {
            Some(known) => known.1 = known.1.max(v),
            None => out.push((label, v)),
        }
    }
    out
}

/// Indices of the `k` largest values, largest first (ties: lower index first).
pub(crate) fn top(p: &[f32], k: usize) -> Vec<usize> {
    let mut idx: Vec<usize> = (0..p.len()).collect();
    idx.sort_by(|&a, &b| p[b].total_cmp(&p[a]).then(a.cmp(&b)));
    idx.truncate(k);
    idx
}

/// A group ready to name species.
pub struct GroupModel {
    /// Its species.
    pub taxonomy: Taxonomy,
    /// Its text embeddings, normalised.
    pub text: Matrix,
}

impl GroupModel {
    /// A group from its species and embeddings.
    ///
    /// # Errors
    /// [`IdError::Pack`] if the counts differ.
    pub fn new(taxonomy: Taxonomy, text: Matrix) -> Result<Self, IdError> {
        if taxonomy.len() != text.rows {
            return Err(IdError::Pack(format!(
                "species list has {} rows but there are {} embeddings",
                taxonomy.len(),
                text.rows
            )));
        }
        Ok(Self {
            taxonomy,
            text: text.normalised(),
        })
    }

    /// Probabilities over every species, with an optional log prior per species.
    pub fn probabilities(&self, emb: &[f32], logit_scale: f32, prior: Option<&[f32]>) -> Vec<f32> {
        let logits: Vec<f32> = (0..self.text.rows)
            .map(|i| {
                dot(self.text.row(i), emb) * logit_scale
                    + prior.and_then(|p| p.get(i)).copied().unwrap_or(0.0)
            })
            .collect();
        softmax(&logits)
    }
}

/// The router's prompts and the insect orders.
pub struct RouterModel {
    /// One label per prompt; a label with several prompts appears several times.
    pub labels: Vec<String>,
    /// Their text embeddings, normalised.
    pub text: Matrix,
    /// Insect orders (scientific), one per prompt like the labels.
    pub orders: Vec<String>,
    /// Their English names.
    pub order_names: Vec<String>,
    /// Their text embeddings, normalised.
    pub order_text: Matrix,
}

/// Loads models from files (ONNX Runtime in the app, fakes in tests).
pub trait ModelLoader {
    /// Loads one model. `processor`: it must not go to the graphics card.
    ///
    /// # Errors
    /// [`IdError::Model`] if it cannot be loaded.
    fn load(&self, path: &Path, input: &str, processor: bool) -> Result<Box<dyn Model>, IdError>;
}

/// The engine: shared models, the router and every ready group.
pub struct Engine {
    /// Thresholds.
    pub config: EngineConfig,
    /// Which image encoder this is (its file's SHA-256): embeddings of another cannot be
    /// compared with its own.
    pub encoder_id: String,
    encoder: Box<dyn Model>,
    encoder_spec: EncoderSpec,
    detector: Option<(Box<dyn Model>, DetectorSpec)>,
    router: Option<RouterModel>,
    groups: BTreeMap<Group, GroupModel>,
    /// Groups known but not usable (off or not installed): routed photos say so.
    unavailable: BTreeMap<Group, String>,
}

/// One candidate route's result, before the status is decided.
struct Scored {
    subject: Subject,
    guesses: Vec<Guess>,
    score: f32,
    sure: bool,
    expected: Option<bool>,
    note: String,
}

impl Engine {
    /// An engine from parts (tests, and [`Engine::load`]).
    pub fn new(
        config: EngineConfig,
        encoder: Box<dyn Model>,
        encoder_spec: EncoderSpec,
        detector: Option<(Box<dyn Model>, DetectorSpec)>,
        router: Option<RouterModel>,
        groups: BTreeMap<Group, GroupModel>,
        unavailable: BTreeMap<Group, String>,
    ) -> Self {
        Self {
            config,
            encoder_id: encoder_spec.file.clone(),
            encoder,
            encoder_spec,
            detector,
            router,
            groups,
            unavailable,
        }
    }

    /// Loads the installed pack's ready groups.
    ///
    /// # Errors
    /// [`IdError`] if the shared models or a ready group cannot be read.
    pub fn load(
        pack: &Pack,
        loader: &dyn ModelLoader,
        mut config: EngineConfig,
    ) -> Result<Self, IdError> {
        let m = &pack.manifest;
        let read = |name: &str| std::fs::read(pack.path(name)).map_err(IdError::from);
        let text = |name: &str| {
            String::from_utf8(read(name)?)
                .map_err(|_| IdError::Pack(format!("{name} is not UTF-8")))
        };
        let encoder = loader.load(
            &pack.path(&m.encoder.file),
            &m.encoder.input,
            m.encoder.int8,
        )?;
        let detector = match &m.detector {
            Some(d) => Some((
                loader.load(&pack.path(&d.file), &d.input, false)?,
                d.clone(),
            )),
            None => None,
        };
        let router = match (&m.router, &pack.router) {
            (Some(r), Some(Ok(()))) => Some(RouterModel {
                labels: r.labels.clone(),
                text: npy::read(&read(&r.embeddings)?, &r.embeddings)?.normalised(),
                orders: r.insect_orders.clone(),
                order_names: r.insect_order_names.clone(),
                order_text: npy::read(
                    &read(&r.insect_order_embeddings)?,
                    &r.insect_order_embeddings,
                )?
                .normalised(),
            }),
            (Some(_), _) => {
                return Err(IdError::Pack(
                    "the router is missing or damaged; download the shared part again".into(),
                ));
            }
            (None, _) => None,
        };
        if let Some(r) = &router
            && (r.text.rows != r.labels.len() || r.order_text.rows != r.orders.len())
        {
            return Err(IdError::Pack(
                "router labels and embeddings differ in count".into(),
            ));
        }
        let mut groups = BTreeMap::new();
        let mut unavailable = BTreeMap::new();
        for spec in &m.groups {
            match pack.groups.get(&spec.group) {
                Some(GroupState::Ready) => {
                    let tax = Taxonomy::from_csv(&text(&spec.species)?, &spec.species)?;
                    let emb = npy::read(&read(&spec.embeddings)?, &spec.embeddings)?;
                    groups.insert(spec.group, GroupModel::new(tax, emb)?);
                }
                Some(GroupState::Off) => {
                    unavailable.insert(spec.group, format!("{} are turned off", spec.group));
                }
                Some(GroupState::Unusable(p)) => {
                    unavailable.insert(
                        spec.group,
                        format!("the {} pack is {p}", spec.group.name().to_lowercase()),
                    );
                }
                None => {}
            }
        }
        config.others |= router.is_some() && groups.keys().all(|g| Group::NAMED.contains(g));
        let mut engine = Self::new(
            config,
            encoder,
            m.encoder.clone(),
            detector,
            router,
            groups,
            unavailable,
        );
        if let Some(f) = m.shared_files.get(&m.encoder.file) {
            engine.encoder_id.clone_from(&f.sha256);
        }
        Ok(engine)
    }

    /// What the encoder's likeness to a name is multiplied by before the softmax.
    pub fn logit_scale(&self) -> f32 {
        self.encoder_spec.logit_scale
    }

    /// Groups that can name species.
    pub fn groups(&self) -> Vec<Group> {
        self.groups.keys().copied().collect()
    }

    /// A species of any ready group by name: every group's own names before anyone's others (a
    /// butterfly called Common Raven is not looked for among the birds' nicknames first).
    pub fn find(&self, name: &str) -> Option<(Group, usize)> {
        let own = |(g, m): (&Group, &GroupModel)| Some((*g, m.taxonomy.find_own(name)?));
        let any = |(g, m): (&Group, &GroupModel)| Some((*g, m.taxonomy.find(name)?));
        self.groups
            .iter()
            .find_map(own)
            .or_else(|| self.groups.iter().find_map(any))
    }

    /// A ready group.
    pub fn group(&self, g: Group) -> Option<&GroupModel> {
        self.groups.get(&g)
    }

    /// An insect order the router knows, by its scientific name: (scientific, English).
    pub fn insect_order_name(&self, order: &str) -> Option<(String, String)> {
        let r = self.router.as_ref()?;
        let i = r
            .orders
            .iter()
            .position(|o| o.eq_ignore_ascii_case(order.trim()))?;
        Some((r.orders[i].clone(), r.order_names.get(i)?.clone()))
    }

    /// Several looks at one animal (picks of one moment), decided together: the mean of their
    /// embeddings evens out what one pose or one frame's light hides. Frames whose subject looks
    /// unlike the best frame's are left out, and if two frames each surely name a different
    /// species, the moment is left to check. The box is the best frame's.
    pub fn together(
        &self,
        looks: &[Identification],
        priors: &BTreeMap<Group, Vec<f32>>,
    ) -> Option<Identification> {
        let first = looks
            .iter()
            .find(|l| l.found_by == FoundBy::Detector && !l.embedding.is_empty())
            .or_else(|| looks.iter().find(|l| !l.embedding.is_empty()))
            .or_else(|| looks.first())?;
        let same: Vec<&Identification> = looks
            .iter()
            .filter(|l| {
                l.found_by == first.found_by
                    && l.embedding.len() == first.embedding.len()
                    && dot(&l.embedding, &first.embedding) >= SAME_SUBJECT
            })
            .collect();
        if same.len() < 2 {
            return Some(first.clone());
        }
        let mut mean = vec![0.0f32; first.embedding.len()];
        for l in &same {
            for (m, v) in mean.iter_mut().zip(&l.embedding) {
                *m += v;
            }
        }
        normalise(&mut mean);
        let mut r = self.rescore(
            &Identification {
                embedding: mean,
                ..first.clone()
            },
            priors,
        );
        r.bbox = first.bbox;
        let sure = |l: &&&Identification| l.status == Status::Identified;
        let names: std::collections::BTreeSet<Option<usize>> = same
            .iter()
            .filter(sure)
            .map(|l| l.best().map(|g| g.index))
            .collect();
        if names.len() > 1 && r.status == Status::Identified {
            r.status = Status::Check;
            r.note = "frames of this moment disagree".into();
        }
        Some(r)
    }

    /// Where the models run.
    pub fn device(&self) -> String {
        let naming = self.encoder.device();
        match self.detector.as_ref().map(|d| d.0.device()) {
            Some(finding) if finding != naming => {
                format!("{finding} (finding the animal) and {naming} (naming it)")
            }
            _ => naming,
        }
    }

    /// Embeddings of crops, each the mean of the crop and its mirror image, normalised.
    fn embed(&mut self, crops: &[Rgb]) -> Result<Vec<Vec<f32>>, IdError> {
        let mut views: Vec<Rgb> = crops.to_vec();
        views.extend(crops.iter().map(Rgb::flipped));
        let spec = &self.encoder_spec;
        let input = Tensor::new(
            vec![views.len(), 3, spec.size, spec.size],
            clip_input(&views, spec.size, spec.mean, spec.std),
        )
        .ok_or_else(|| IdError::Model("encoder input".into()))?;
        let outs = self.encoder.run(&input)?;
        let emb = output(&outs, "embeddings")
            .ok_or_else(|| IdError::Model("encoder gave no output".into()))?;
        let dim = emb.shape.last().copied().unwrap_or(0);
        if dim == 0 || emb.data.len() != views.len() * dim {
            return Err(IdError::Model(format!(
                "encoder output has shape {:?}",
                emb.shape
            )));
        }
        let count = crops.len();
        Ok((0..count)
            .map(|i| {
                let mut plain = emb.data[i * dim..(i + 1) * dim].to_vec();
                let mut mirror = emb.data[(i + count) * dim..(i + count + 1) * dim].to_vec();
                normalise(&mut plain);
                normalise(&mut mirror);
                let mut mean: Vec<f32> = plain
                    .iter()
                    .zip(&mirror)
                    .map(|(x, y)| (x + y) / 2.0)
                    .collect();
                normalise(&mut mean);
                mean
            })
            .collect())
    }

    /// Identifies one photo. `focus`: the camera's focus point as fractions of width and
    /// height. `priors`: soft place weights per group (from [`crate::lists::place_prior`]).
    ///
    /// # Errors
    /// If a model fails.
    pub fn identify(
        &mut self,
        img: &Rgb,
        focus: Option<(f64, f64)>,
        priors: &BTreeMap<Group, Vec<f32>>,
    ) -> Result<Identification, IdError> {
        let cfg = self.config.clone();
        #[allow(clippy::cast_precision_loss)] // image sizes
        let (w, h) = (img.width as f64, img.height as f64);
        let fpx = focus.map(|(x, y)| (x * w, y * h));
        let seen = match &mut self.detector {
            Some((m, spec)) => {
                detector::detect(m.as_mut(), img, spec, cfg.detector_threshold, 0.5)?
            }
            None => detector::Seen::default(),
        };
        let dets: Vec<Detection> = seen.animals;
        if let Some(subject) = detector::choose_subject(&dets, fpx) {
            let region = square_around(subject.bbox, img.width, img.height, cfg.crop_padding, 64.0);
            let emb = self.embed(&[crop(img, region)])?.remove(0);
            let mut r = self.score(&emb, priors, true);
            r.bbox = Some(subject.bbox);
            r.found_by = FoundBy::Detector;
            r.animals_in_frame = dets.len();
            return Ok(r);
        }
        // Nothing detected: two crops around the focus point, or without one the middle and the
        // whole frame; the better is kept. Only the router can say "no animal" of a crop, so a
        // birds-only pack does not try.
        let around = |(x, y): (f64, f64), side: f64| {
            let half = side / 2.0;
            let b = (x - half, y - half, x + half, y + half);
            square_around(b, img.width, img.height, 0.0, 64.0)
        };
        let (found_by, boxes): (FoundBy, Vec<Box4>) = match fpx {
            Some(at) => (
                FoundBy::FocusPoint,
                cfg.focus_crops
                    .iter()
                    .map(|f| around(at, f * w.min(h)))
                    .collect(),
            ),
            None if self.router.is_some() => (
                FoundBy::Frame,
                vec![
                    around((w / 2.0, h / 2.0), 0.5 * w.min(h)),
                    square_around((0.0, 0.0, w, h), img.width, img.height, 0.0, 64.0),
                ],
            ),
            None => return Ok(Identification::nothing("no animal found")),
        };
        let crops: Vec<Rgb> = boxes.iter().map(|b| crop(img, *b)).collect();
        let embs = self.embed(&crops)?;
        let mut best: Option<(f32, Identification)> = None;
        for (emb, b) in embs.iter().zip(&boxes) {
            let (mut r, score) = self.score_ranked(emb, priors, false);
            r.bbox = Some(*b);
            r.found_by = found_by;
            let rank = if r.status == Status::NoAnimal {
                -1.0
            } else {
                score
            };
            if best.as_ref().is_none_or(|(s, _)| rank > *s) {
                best = Some((rank, r));
            }
        }
        let mut r = best.map_or_else(|| Identification::nothing("no animal found"), |b| b.1);
        not_without_asking(&mut r);
        r.perhaps_person = seen.person;
        Ok(r)
    }

    /// The same photo scored again for other priors (another place, or none), from the kept
    /// embedding: no model is run.
    pub fn rescore(
        &self,
        id: &Identification,
        priors: &BTreeMap<Group, Vec<f32>>,
    ) -> Identification {
        if id.embedding.is_empty() {
            return id.clone();
        }
        let mut r = self.score(&id.embedding, priors, id.found_by == FoundBy::Detector);
        r.bbox = id.bbox;
        r.found_by = id.found_by;
        r.animals_in_frame = id.animals_in_frame;
        r.perhaps_person = id.perhaps_person;
        not_without_asking(&mut r);
        r
    }

    /// Names the subject from its embedding: separate from [`Engine::identify`] so one photo
    /// can be scored again for another place. `detected`: the detector saw an animal, so "no
    /// animal" is not a route.
    pub fn score(
        &self,
        emb: &[f32],
        priors: &BTreeMap<Group, Vec<f32>>,
        detected: bool,
    ) -> Identification {
        self.score_ranked(emb, priors, detected).0
    }

    fn score_ranked(
        &self,
        emb: &[f32],
        priors: &BTreeMap<Group, Vec<f32>>,
        detected: bool,
    ) -> (Identification, f32) {
        let cfg = &self.config;
        let ls = self.encoder_spec.logit_scale;
        let (route, candidates, router_sure) = match &self.router {
            // Format 1 pack: birds only, as in Imai 1.x.
            None => (Vec::new(), vec![(Route::Group(Group::Birds), 1.0)], true),
            Some(r) => {
                let logits: Vec<f32> = (0..r.text.rows)
                    .map(|i| dot(r.text.row(i), emb) * ls)
                    .collect();
                let labels = best_per_label(&r.labels, &logits);
                let p = softmax(&labels.iter().map(|l| l.1).collect::<Vec<_>>());
                let order = top(&p, p.len());
                let shown: Vec<(String, f32)> = order
                    .iter()
                    .take(3)
                    .map(|&i| (labels[i].0.to_owned(), p[i]))
                    .collect();
                // One entry per route: "moth" and "other insect" both lead to the insect orders,
                // so a split between them is no doubt about the group.
                let mut ranked: Vec<(Route, f32)> = Vec::new();
                for &i in &order {
                    let rt = self.within(route_of(labels[i].0));
                    if detected && rt == Route::Nothing {
                        continue;
                    }
                    match ranked.iter_mut().find(|(c, _)| *c == rt) {
                        Some(known) => known.1 += p[i],
                        None => ranked.push((rt, p[i])),
                    }
                }
                let total = ranked.iter().map(|x| x.1).sum::<f32>().max(1e-12);
                for x in &mut ranked {
                    x.1 /= total;
                }
                ranked.sort_by(|a, b| b.1.total_cmp(&a.1));
                let (p1, p2) = (
                    ranked.first().map_or(0.0, |x| x.1),
                    ranked.get(1).map_or(0.0, |x| x.1),
                );
                let sure = p1 >= cfg.sure_probability && p1 - p2 >= cfg.sure_margin;
                // Unsure between two groups: score both and keep the better.
                ranked.truncate(if sure { 1 } else { 2 });
                let cands = ranked;
                (shown, cands, sure)
            }
        };
        let settled = (!router_sure)
            .then(|| self.settle(&candidates, emb, priors))
            .flatten();
        let best = settled.or_else(|| {
            candidates
                .iter()
                .map(|&(rt, pr)| self.evaluate(rt, pr, router_sure, emb, priors))
                .reduce(|a, b| if b.score > a.score { b } else { a })
        });
        let Some(s) = best else {
            let mut r = Identification::nothing("no animal found");
            r.embedding = emb.to_vec();
            return (r, 0.0);
        };
        let status = match s.subject {
            Subject::Nothing => Status::NoAnimal,
            Subject::Species(_) | Subject::Insect { .. } | Subject::OtherAnimal if s.sure => {
                Status::Identified
            }
            _ => Status::Check,
        };
        let r = Identification {
            status,
            subject: s.subject,
            guesses: s.guesses,
            route,
            bbox: None,
            found_by: FoundBy::None,
            animals_in_frame: 0,
            perhaps_person: false,
            note: if status == Status::Identified {
                String::new()
            } else {
                s.note
            },
            expected_here: s.expected,
            embedding: emb.to_vec(),
        };
        (r, s.score)
    }

    /// A route, or "Others" for one that is not named for now.
    fn within(&self, route: Route) -> Route {
        match route {
            Route::Group(g) if !Group::NAMED.contains(&g) && self.config.others => Route::Other,
            Route::Insect if self.config.others => Route::Other,
            r => r,
        }
    }

    /// Two groups in doubt, both with a list: their species compete in one softmax. When one
    /// species wins it clearly, the species itself has answered which group it was. (45 labelled
    /// photos: 27 settled instead of 22, the five more all right.) `None` when it is not clear.
    fn settle(
        &self,
        candidates: &[(Route, f32)],
        emb: &[f32],
        priors: &BTreeMap<Group, Vec<f32>>,
    ) -> Option<Scored> {
        let cfg = &self.config;
        let ls = self.encoder_spec.logit_scale;
        let mut logits: Vec<f32> = Vec::new();
        let mut from: Vec<(Group, usize)> = Vec::new();
        for &(route, p) in candidates {
            let Route::Group(g) = route else { return None };
            let gm = self.groups.get(&g)?;
            from.push((g, logits.len()));
            let prior = priors.get(&g).filter(|p| p.len() == gm.taxonomy.len());
            logits.extend((0..gm.text.rows).map(|i| {
                dot(gm.text.row(i), emb) * ls + prior.map_or(0.0, |w| w[i]) + p.max(1e-9).ln()
            }));
        }
        let p = softmax(&logits);
        let order = top(&p, 2);
        let (first, second) = (*order.first()?, order.get(1).map_or(0.0, |&i| p[i]));
        if from.len() < 2 || p[first] < cfg.sure_probability || p[first] - second < cfg.sure_margin
        {
            return None;
        }
        let &(group, start) = from.iter().rev().find(|(_, s)| *s <= first)?;
        let taxonomy = &self.groups[&group].taxonomy;
        let own = &p[start..start + taxonomy.len()];
        let guesses: Vec<Guess> = top(own, cfg.top_k)
            .into_iter()
            .map(|i| Guess {
                species: taxonomy.species[i].clone(),
                index: i,
                probability: own[i],
            })
            .collect();
        let why_not = priors
            .get(&group)
            .filter(|w| w.len() == taxonomy.len())
            .map(|w| crate::lists::why_not(w[first - start]));
        let expected = why_not.map(|w| w.is_none());
        Some(Scored {
            subject: Subject::Species(group),
            guesses,
            score: p[first],
            sure: expected != Some(false),
            expected,
            note: why_not.flatten().unwrap_or_default().into(),
        })
    }

    fn evaluate(
        &self,
        route: Route,
        p_route: f32,
        router_sure: bool,
        emb: &[f32],
        priors: &BTreeMap<Group, Vec<f32>>,
    ) -> Scored {
        let cfg = &self.config;
        let ls = self.encoder_spec.logit_scale;
        let unsure_note = |sure_group: bool| {
            if sure_group {
                "not sure"
            } else {
                "not sure of the group"
            }
        };
        // A route with no list to compare against counts as a just-sure answer.
        let flat = |subject: Subject, note: String| Scored {
            subject,
            guesses: Vec::new(),
            score: p_route * cfg.sure_probability,
            sure: false,
            expected: None,
            note,
        };
        match route {
            Route::Group(g) if self.groups.contains_key(&g) => {
                let gm = &self.groups[&g];
                let prior = priors.get(&g).filter(|p| p.len() == gm.taxonomy.len());
                let p = gm.probabilities(emb, ls, prior.map(Vec::as_slice));
                let guesses: Vec<Guess> = top(&p, cfg.top_k)
                    .into_iter()
                    .map(|i| Guess {
                        species: gm.taxonomy.species[i].clone(),
                        index: i,
                        probability: p[i],
                    })
                    .collect();
                let p1 = guesses.first().map_or(0.0, |g| g.probability);
                let p2 = guesses.get(1).map_or(0.0, |g| g.probability);
                let why_not = prior
                    .zip(guesses.first())
                    .map(|(pr, g)| crate::lists::why_not(pr[g.index]));
                let expected = why_not.map(|w| w.is_none());
                let sure_species = p1 >= cfg.sure_probability && p1 - p2 >= cfg.sure_margin;
                let sure = sure_species && router_sure && expected != Some(false);
                let note = why_not
                    .flatten()
                    .unwrap_or_else(|| unsure_note(!sure_species || router_sure))
                    .into();
                Scored {
                    subject: Subject::Species(g),
                    guesses,
                    score: p_route * p1,
                    sure,
                    expected,
                    note,
                }
            }
            Route::Group(Group::Butterflies) | Route::Insect => match &self.router {
                Some(r) if r.order_text.rows > 0 => {
                    let logits: Vec<f32> = (0..r.order_text.rows)
                        .map(|i| dot(r.order_text.row(i), emb) * ls)
                        .collect();
                    let orders = best_per_label(&r.orders, &logits);
                    let p = softmax(&orders.iter().map(|o| o.1).collect::<Vec<_>>());
                    let t = top(&p, 2);
                    let (p1, p2) = (p[t[0]], t.get(1).map_or(0.0, |&i| p[i]));
                    let sure_order = p1 >= cfg.sure_probability && p1 - p2 >= cfg.sure_margin;
                    Scored {
                        subject: Subject::Insect {
                            order: orders[t[0]].0.to_owned(),
                            name: r
                                .orders
                                .iter()
                                .position(|o| o == orders[t[0]].0)
                                .and_then(|i| r.order_names.get(i))
                                .cloned()
                                .unwrap_or_default(),
                            probability: p1,
                        },
                        guesses: Vec::new(),
                        score: p_route * p1,
                        sure: sure_order && router_sure,
                        expected: None,
                        note: unsure_note(!sure_order || router_sure).into(),
                    }
                }
                _ => flat(Subject::OtherAnimal, "an insect".into()),
            },
            Route::Group(g) => flat(
                Subject::GroupOnly(g),
                self.unavailable
                    .get(&g)
                    .cloned()
                    .unwrap_or_else(|| format!("no {} pack", g.name().to_lowercase())),
            ),
            // Neither bird nor mammal is all there is to say.
            Route::Other if cfg.others => Scored {
                sure: router_sure,
                ..flat(Subject::OtherAnimal, unsure_note(false).into())
            },
            Route::Other => flat(Subject::OtherAnimal, "not in any group".into()),
            Route::Nothing => flat(Subject::Nothing, "no animal found".into()),
        }
    }
}
