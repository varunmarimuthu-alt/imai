// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! The one place models are called. The engine sees a model only as [`Model`], so tests use
//! plain functions ([`FnModel`]) and the app uses ONNX Runtime (`onnx` feature).

use crate::IdError;

/// A float tensor, row-major.
#[derive(Debug, Clone, PartialEq)]
pub struct Tensor {
    /// Dimensions.
    pub shape: Vec<usize>,
    /// `shape.iter().product()` values.
    pub data: Vec<f32>,
}

impl Tensor {
    /// A tensor; `None` if the data does not fill the shape.
    pub fn new(shape: Vec<usize>, data: Vec<f32>) -> Option<Self> {
        (shape.iter().product::<usize>() == data.len()).then_some(Self { shape, data })
    }
}

/// A model with one image input and named outputs.
pub trait Model: Send {
    /// Runs the model.
    ///
    /// # Errors
    /// [`IdError::Model`] if it fails.
    fn run(&mut self, input: &Tensor) -> Result<Vec<(String, Tensor)>, IdError>;

    /// Where it runs, e.g. "`DirectML`" or "CPU", for the log and the accuracy report.
    fn device(&self) -> String {
        "test".into()
    }
}

/// A model made of a function (tests and fakes).
pub struct FnModel<F>(pub F);

impl<F> Model for FnModel<F>
where
    F: FnMut(&Tensor) -> Vec<(String, Tensor)> + Send,
{
    fn run(&mut self, input: &Tensor) -> Result<Vec<(String, Tensor)>, IdError> {
        Ok((self.0)(input))
    }
}

/// The output called `name`, else the first.
pub fn output<'a>(outs: &'a [(String, Tensor)], name: &str) -> Option<&'a Tensor> {
    outs.iter()
        .find(|(n, _)| n == name)
        .or_else(|| outs.first())
        .map(|(_, t)| t)
}
