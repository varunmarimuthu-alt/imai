// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Models on ONNX Runtime, loaded at run time from the library shipped with Imai
//! (`onnxruntime.dll` on Windows, `libonnxruntime.so` on Linux, next to the program, or the
//! file `ORT_DYLIB_PATH` names).
//!
//! Hardware first: `DirectML` on Windows, CUDA on Linux (when the runtime and a GPU have it),
//! then CPU. If a GPU session fails to load or to run, that model falls back to CPU and stays
//! there.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use ort::session::Session;
use ort::value::TensorRef;

use crate::IdError;
use crate::engine::ModelLoader;
use crate::model::{Model, Tensor};

static ENV: OnceLock<Result<ort::environment::Environment, String>> = OnceLock::new();

/// The runtime library to load: `ORT_DYLIB_PATH`, else next to the program, else the system's.
pub fn library_path() -> PathBuf {
    if let Some(p) = std::env::var_os("ORT_DYLIB_PATH").filter(|p| !p.is_empty()) {
        return PathBuf::from(p);
    }
    let name = if cfg!(windows) {
        "onnxruntime.dll"
    } else if cfg!(target_os = "macos") {
        "libonnxruntime.dylib"
    } else {
        "libonnxruntime.so"
    };
    std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(|d| d.join(name)))
        .filter(|p| p.is_file())
        .unwrap_or_else(|| PathBuf::from(name))
}

fn environment() -> Result<&'static ort::environment::Environment, IdError> {
    ENV.get_or_init(|| {
        let lib = library_path();
        ort::init_from(&lib)
            .map_err(|e| {
                format!(
                    "ONNX Runtime could not be loaded from {}: {e}",
                    lib.display()
                )
            })?
            .with_name("imai")
            // Official builds report usage to Microsoft unless told not to. Imai sends nothing
            // unasked. (Versions that write a device ID before this call takes effect are not
            // shipped: the offline package is checked to write nothing.)
            .with_telemetry(false)
            .build()
            .map_err(|e| e.to_string())
    })
    .as_ref()
    .map_err(|e| IdError::Model(e.clone()))
}

/// Whether to try the GPU.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Device {
    /// GPU first, then CPU.
    Auto,
    /// CPU only.
    Cpu,
}

/// Loads models with ONNX Runtime.
#[derive(Debug, Clone, Copy)]
pub struct OnnxLoader {
    /// GPU or CPU.
    pub device: Device,
    /// Threads per model (0: the runtime decides).
    pub threads: usize,
}

impl Default for OnnxLoader {
    fn default() -> Self {
        Self {
            device: Device::Auto,
            threads: 0,
        }
    }
}

fn err(e: impl std::fmt::Display) -> IdError {
    IdError::Model(e.to_string())
}

// `None` on systems without a GPU provider here (not Windows or Linux).
#[allow(clippy::unnecessary_wraps)]
fn gpu_provider() -> Option<(ort::ep::ExecutionProviderDispatch, &'static str)> {
    #[cfg(windows)]
    {
        if !directml_is_there() {
            return None;
        }
        Some((
            ort::ep::DirectML::default().build().error_on_failure(),
            "DirectML",
        ))
    }
    #[cfg(target_os = "linux")]
    {
        Some((ort::ep::CUDA::default().build().error_on_failure(), "CUDA"))
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        None
    }
}

/// ONNX Runtime loads `DirectML.dll` when it is first used, and a missing one would end the
/// program. The one beside the program is used, else the one Windows has since May 2019.
#[cfg(windows)]
fn directml_is_there() -> bool {
    let beside = std::env::current_exe()
        .ok()
        .and_then(|e| Some(e.parent()?.to_path_buf()));
    let system = std::env::var_os("SystemRoot").map(|r| PathBuf::from(r).join("System32"));
    [beside, system]
        .into_iter()
        .flatten()
        .any(|d| d.join("DirectML.dll").is_file())
}

fn session(path: &Path, threads: usize, gpu: bool) -> Result<(Session, &'static str), IdError> {
    let env = environment()?;
    let mut b = Session::builder(env).map_err(err)?;
    if threads > 0 {
        b = b.with_intra_threads(threads).map_err(err)?;
    }
    let mut name = "CPU";
    if gpu {
        let Some((ep, n)) = gpu_provider() else {
            return Err(IdError::Model("no GPU provider on this system".into()));
        };
        if cfg!(windows) {
            // DirectML needs these off (ONNX Runtime's documented requirement for it).
            b = b.with_memory_pattern(false).map_err(err)?;
            b = b.with_parallel_execution(false).map_err(err)?;
        }
        b = b.with_execution_providers([ep]).map_err(err)?;
        name = n;
    }
    let s = b.commit_from_file(path).map_err(err)?;
    Ok((s, name))
}

/// One model on ONNX Runtime.
pub struct OnnxModel {
    session: Session,
    input: String,
    path: PathBuf,
    threads: usize,
    device: &'static str,
}

impl OnnxModel {
    /// Loads a model, GPU first if `device` allows.
    ///
    /// # Errors
    /// [`IdError::Model`] if the runtime or the model cannot be loaded, or `input` is not one
    /// of its inputs.
    pub fn load(path: &Path, input: &str, device: Device, threads: usize) -> Result<Self, IdError> {
        let (session, device) = match device {
            Device::Auto => session(path, threads, true).or_else(|e| {
                tracing::info!("GPU not used for {}: {e}", file_name(path));
                session(path, threads, false)
            })?,
            Device::Cpu => session(path, threads, false)?,
        };
        if !session.inputs().iter().any(|i| i.name() == input) {
            let names: Vec<&str> = session
                .inputs()
                .iter()
                .map(ort::value::Outlet::name)
                .collect();
            return Err(IdError::Model(format!(
                "{}: expected input '{input}', model has {names:?}",
                file_name(path)
            )));
        }
        tracing::info!("{} runs on {device}", file_name(path));
        let line = serde_json::json!({"op": "model", "file": file_name(path), "runs_on": device});
        tracing::info!(target: crate::CULL_LOG, "{line}");
        Ok(Self {
            session,
            input: input.to_owned(),
            path: path.to_path_buf(),
            threads,
            device,
        })
    }

    fn run_once(&mut self, input: &Tensor) -> Result<Vec<(String, Tensor)>, IdError> {
        let shape: Vec<i64> = input
            .shape
            .iter()
            .map(|&d| i64::try_from(d).unwrap_or(i64::MAX))
            .collect();
        let t = TensorRef::from_array_view((shape, input.data.as_slice())).map_err(err)?;
        let names: Vec<String> = self
            .session
            .outputs()
            .iter()
            .map(|o| o.name().to_owned())
            .collect();
        let outs = self
            .session
            .run(ort::inputs![self.input.as_str() => t])
            .map_err(err)?;
        let mut result = Vec::with_capacity(names.len());
        for n in names {
            let Some(v) = outs.get(n.as_str()) else {
                continue;
            };
            let (shape, data) = v.try_extract_tensor::<f32>().map_err(err)?;
            let shape = shape
                .iter()
                .map(|&d| usize::try_from(d).unwrap_or(0))
                .collect();
            result.push((
                n,
                Tensor {
                    shape,
                    data: data.to_vec(),
                },
            ));
        }
        Ok(result)
    }
}

fn file_name(p: &Path) -> String {
    p.file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned())
}

impl Model for OnnxModel {
    fn run(&mut self, input: &Tensor) -> Result<Vec<(String, Tensor)>, IdError> {
        match self.run_once(input) {
            Ok(r) => Ok(r),
            Err(e) if self.device != "CPU" => {
                tracing::warn!(
                    "{} failed on {}, moving to CPU: {e}",
                    file_name(&self.path),
                    self.device
                );
                let (s, d) = session(&self.path, self.threads, false)?;
                self.session = s;
                self.device = d;
                self.run_once(input)
            }
            Err(e) => Err(e),
        }
    }

    fn device(&self) -> String {
        self.device.into()
    }
}

impl ModelLoader for OnnxLoader {
    fn load(&self, path: &Path, input: &str, processor: bool) -> Result<Box<dyn Model>, IdError> {
        // An int8 model on DirectML takes seconds for each crop, on the processor about one.
        let device = if processor { Device::Cpu } else { self.device };
        Ok(Box::new(OnnxModel::load(
            path,
            input,
            device,
            self.threads,
        )?))
    }
}
