//! The ONNX Runtime backend: vision encoder-decoder models (TexTeller).
//!
//! `ort` is still a release candidate, so it stays inside this module: the
//! rest of the recognizer sees only [`Backend`].

use std::time::Instant;

use inktex_core::render::GrayImage;
use ndarray::{Array, Array2, Axis, IxDyn};
use ort::ep;
use ort::session::{Session, SessionInputValue, builder::GraphOptimizationLevel};
use ort::value::{DynValue, Tensor};

use crate::backend::{Backend, Candidate, Timings};
use crate::detok::Detokenizer;
use crate::manifest::{Architecture, Decoder, Input, Model};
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
}

impl OnnxBackend {
    pub fn load(model: &Model, threads: usize) -> Result<OnnxBackend, Error> {
        let m = &model.manifest;
        if m.architecture != Architecture::VisionEncoderDecoder {
            return Err(Error::new(format!("{:?} is not supported", m.architecture)));
        }
        let env = ort::init().with_name("inktex").build()?;
        let session = |file: &str| -> Result<Session, Error> {
            let path = model.file(file);
            let builder_err = |e: ort::Error<_>| Error::new(format!("onnxruntime: {e}"));
            Session::builder(&env)?
                .with_optimization_level(GraphOptimizationLevel::Level3)
                .map_err(builder_err)?
                .with_intra_threads(threads)
                .map_err(builder_err)?
                // The CPU arena grows in power-of-two chunks and never
                // shrinks: it holds about a third of the int8 model's
                // resident memory, and recognition is no faster with it.
                .with_execution_providers([ep::CPU::default().with_arena_allocator(false).build()])
                .map_err(builder_err)?
                .commit_from_file(&path)
                .map_err(|e| Error::new(format!("{}: {e}", path.display())))
        };
        let encoder = session(&m.files.encoder)?;
        let decoder = session(&m.files.decoder)?;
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
