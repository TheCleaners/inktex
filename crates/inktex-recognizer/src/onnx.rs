//! The ONNX Runtime backend: vision encoder-decoder models (TexTeller).
//!
//! `ort` is still a release candidate, so it stays inside this module: the
//! rest of the recognizer sees only [`Backend`].

use std::time::Instant;

use inktex_core::render::GrayImage;
use ndarray::{Array, Array2, Axis, IxDyn};
use ort::ep::{self, ExecutionProvider};
use ort::session::{Session, SessionInputValue, builder::GraphOptimizationLevel};
use ort::value::{DynValue, Tensor};

use crate::backend::{Backend, Candidate, Timings};
use crate::detok::Detokenizer;
use crate::manifest::{Architecture, Decoder, Files, Input, Model};
use crate::{Error, preprocess};

impl From<ort::Error> for Error {
    fn from(e: ort::Error) -> Error {
        Error::new(format!("onnxruntime: {e}"))
    }
}

pub struct OnnxBackend {
    encoder: Session,
    decoder: Session,
    input: Input,
    decoding: Decoder,
    detok: Detokenizer,
    /// The decoder's `past_key_values.*` inputs, in declaration order.
    past_names: Vec<String>,
    last: Timings,
    encoder_device: Device,
}

/// Where a model part runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Device {
    Cpu,
    WebGpu,
}

impl Device {
    fn name(self) -> &'static str {
        match self {
            Device::Cpu => "cpu",
            Device::WebGpu => "webgpu",
        }
    }
}

/// The encoders to try, in order: the model's GPU encoder on WebGPU when
/// it has one, ONNX Runtime has WebGPU and the GPU is not turned off; then
/// the CPU encoder.
fn encoder_plan(files: &Files, webgpu: bool, gpu_allowed: bool) -> Vec<(&str, Device)> {
    let mut plan = Vec::new();
    if let Some(gpu) = &files.encoder_gpu
        && webgpu
        && gpu_allowed
    {
        plan.push((gpu.as_str(), Device::WebGpu));
    }
    plan.push((files.encoder.as_str(), Device::Cpu));
    plan
}

/// `INKTEX_GPU=0` keeps everything on the CPU.
/// The GPU is used unless the settings or `INKTEX_GPU=0` turn it off.
fn gpu_allowed(settings: bool) -> bool {
    settings && std::env::var_os("INKTEX_GPU").is_none_or(|v| v != "0")
}

fn debug(args: std::fmt::Arguments<'_>) {
    if std::env::var_os("INKTEX_DEBUG").is_some() {
        eprintln!("inktex-recognizer: {args}");
    }
}

impl OnnxBackend {
    pub fn load(model: &Model, threads: usize, gpu: bool) -> Result<OnnxBackend, Error> {
        let m = &model.manifest;
        if m.architecture != Architecture::VisionEncoderDecoder {
            return Err(Error::new(format!("{:?} is not supported", m.architecture)));
        }
        let env = ort::init().with_name("inktex").build()?;
        let session = |file: &str, device: Device| -> Result<Session, Error> {
            let path = model.file(file);
            let builder_err = |e: ort::Error<_>| Error::new(format!("onnxruntime: {e}"));
            // The CPU arena grows in power-of-two chunks and never shrinks:
            // it holds about a third of the int8 model's resident memory,
            // and recognition is no faster with it.
            let cpu = ep::CPU::default().with_arena_allocator(false).build();
            let providers = match device {
                Device::Cpu => vec![cpu],
                // Operators WebGPU lacks run on the CPU.
                Device::WebGpu => vec![ep::WebGPU::default().build().error_on_failure(), cpu],
            };
            Session::builder(&env)?
                .with_optimization_level(GraphOptimizationLevel::Level3)
                .map_err(builder_err)?
                .with_intra_threads(threads)
                .map_err(builder_err)?
                .with_execution_providers(providers)
                .map_err(builder_err)?
                .commit_from_file(&path)
                .map_err(|e| Error::new(format!("{}: {e}", path.display())))
        };
        let webgpu = ep::WebGPU::is_available().unwrap_or(false);
        let mut encoder = None;
        for (file, device) in encoder_plan(&m.files, webgpu, gpu_allowed(gpu)) {
            match session(file, device) {
                Ok(s) => {
                    encoder = Some((s, device));
                    break;
                }
                // The GPU may be missing or failing: the CPU encoder is next.
                Err(e) if device != Device::Cpu => debug(format_args!("{device:?}: {e}")),
                Err(e) => return Err(e),
            }
        }
        let (encoder, encoder_device) =
            encoder.ok_or_else(|| Error::new("no encoder could be loaded"))?;
        let decoder = session(&m.files.decoder, Device::Cpu)?;
        let tokenizer = model.file(&m.files.tokenizer);
        let detok = Detokenizer::from_json(
            &std::fs::read_to_string(&tokenizer)
                .map_err(|e| Error::new(format!("{}: {e}", tokenizer.display())))?,
        )?;
        let past_names = decoder
            .inputs()
            .iter()
            .map(|i| i.name().to_string())
            .filter(|n| n.starts_with("past_key_values."))
            .collect();
        Ok(OnnxBackend {
            encoder,
            decoder,
            input: m.input.clone(),
            decoding: m.decoder.clone(),
            detok,
            past_names,
            last: Timings::default(),
            encoder_device,
        })
    }

    /// Greedy decoding with the KV cache. Returns token ids (without the
    /// start token) and the mean log-probability of the chosen tokens.
    ///
    /// The cache moves from each step's outputs to the next step's inputs
    /// as ONNX Runtime values, without copies; the encoder output and the
    /// cross-attention cache are passed by reference.
    fn decode(&mut self, hidden: &DynValue) -> Result<(Vec<i64>, f64), Error> {
        // The empty first-step cache: [batch, heads, 0, head_dim].
        let mut past: Vec<DynValue> = Vec::with_capacity(self.past_names.len());
        for name in &self.past_names {
            let input = self
                .decoder
                .inputs()
                .iter()
                .find(|i| i.name() == name)
                .ok_or_else(|| Error::new(format!("decoder has no input {name}")))?;
            let dims = input
                .dtype()
                .tensor_shape()
                .ok_or_else(|| Error::new(format!("{name} is not a tensor")))?;
            let shape: Vec<usize> = dims
                .iter()
                .enumerate()
                .map(|(i, &d)| match i {
                    0 => 1,
                    2 => 0,
                    _ => d.max(1) as usize,
                })
                .collect();
            past.push(Tensor::from_array(Array::<f32, _>::zeros(IxDyn(&shape)))?.into_dyn());
        }
        let present_names: Vec<String> = self
            .past_names
            .iter()
            .map(|n| n.replacen("past_key_values", "present", 1))
            .collect();
        // The encoder (cross-attention) cache is computed once, at step 0;
        // later steps return placeholders for it.
        let is_cross: Vec<bool> = self
            .past_names
            .iter()
            .map(|n| n.contains(".encoder."))
            .collect();

        let mut ids = Vec::new();
        let mut token = self.decoding.start_token;
        let mut logprob = 0.0f64;
        for step in 0..self.decoding.max_tokens {
            let input_ids =
                Tensor::from_array(Array2::from_shape_vec((1, 1), vec![token]).expect("1x1"))?;
            let use_cache =
                Tensor::from_array(Array::from_shape_vec(IxDyn(&[1]), vec![step > 0]).expect("1"))?;
            let mut inputs: Vec<(&str, SessionInputValue<'_>)> = vec![
                ("input_ids", input_ids.into()),
                ("encoder_hidden_states", hidden.view().into()),
                ("use_cache_branch", use_cache.into()),
            ];
            for (name, value) in self.past_names.iter().zip(&past) {
                inputs.push((name.as_str(), value.view().into()));
            }
            let mut out = self.decoder.run(inputs)?;
            let (best, logp) = {
                let logits = out["logits"].try_extract_array::<f32>()?;
                let last = logits.index_axis(Axis(1), logits.shape()[1] - 1);
                let (best, best_logit) = last
                    .iter()
                    .copied()
                    .enumerate()
                    .fold((0, f32::MIN), |b, (i, v)| if v > b.1 { (i, v) } else { b });
                let lse = last
                    .iter()
                    .map(|&v| ((v - best_logit) as f64).exp())
                    .sum::<f64>()
                    .ln();
                (best, -lse) // log p(best) = best - (best + lse)
            };
            logprob += logp;
            let mut next = Vec::with_capacity(past.len());
            for (i, name) in present_names.iter().enumerate() {
                if is_cross[i] && step > 0 {
                    next.push(None);
                } else {
                    next.push(Some(out.remove(name.as_str()).ok_or_else(|| {
                        Error::new(format!("decoder has no output {name}"))
                    })?));
                }
            }
            drop(out);
            for (slot, value) in past.iter_mut().zip(next) {
                if let Some(v) = value {
                    *slot = v;
                }
            }
            token = best as i64;
            if token == self.decoding.end_token {
                break;
            }
            ids.push(token);
        }
        let n = (ids.len() + 1) as f64;
        Ok((ids, logprob / n))
    }
}

impl Backend for OnnxBackend {
    fn id(&self) -> &'static str {
        "onnxruntime"
    }

    fn placement(&self) -> String {
        format!("encoder on {}, decoder on cpu", self.encoder_device.name())
    }

    fn last_timings(&self) -> Option<Timings> {
        Some(self.last)
    }

    fn recognize(&mut self, image: &GrayImage, _max: usize) -> Result<Vec<Candidate>, Error> {
        let t = Instant::now();
        let pixels = preprocess::to_tensor(image, &self.input);
        let preprocess = t.elapsed();

        let t = Instant::now();
        let out = self
            .encoder
            .run(ort::inputs!["pixel_values" => Tensor::from_array(pixels)?])?;
        let mut out = out;
        let hidden = out
            .remove("last_hidden_state")
            .ok_or_else(|| Error::new("encoder has no output last_hidden_state"))?;
        drop(out);
        let encode = t.elapsed();

        let t = Instant::now();
        let (ids, score) = self.decode(&hidden)?;
        let decode = t.elapsed();
        self.last = Timings {
            preprocess,
            encode,
            decode,
            tokens: ids.len(),
        };
        let latex = crate::postprocess(&self.detok.decode(&ids));
        Ok(if latex.is_empty() {
            Vec::new()
        } else {
            vec![Candidate { latex, score }]
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(gpu: Option<&str>) -> Files {
        Files {
            encoder: "enc.onnx".into(),
            decoder: "dec.onnx".into(),
            tokenizer: "tok.json".into(),
            encoder_gpu: gpu.map(Into::into),
        }
    }

    #[test]
    fn gpu_encoder_first_when_everything_allows_it() {
        let f = files(Some("enc16.onnx"));
        assert_eq!(
            encoder_plan(&f, true, true),
            [("enc16.onnx", Device::WebGpu), ("enc.onnx", Device::Cpu)]
        );
    }

    #[test]
    fn cpu_encoder_otherwise() {
        let cpu_only = [("enc.onnx", Device::Cpu)];
        // ONNX Runtime without WebGPU (distribution builds), the GPU turned
        // off, or a model without a GPU encoder.
        assert_eq!(
            encoder_plan(&files(Some("enc16.onnx")), false, true),
            cpu_only
        );
        assert_eq!(
            encoder_plan(&files(Some("enc16.onnx")), true, false),
            cpu_only
        );
        assert_eq!(encoder_plan(&files(None), true, true), cpu_only);
    }
}
